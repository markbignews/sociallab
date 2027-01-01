//! 模型调用：DeepSeek（OpenAI 兼容接口）。只做一件事：发一段提示，拿回一个 JSON 对象。
//!
//! 密钥读取顺序：环境变量 YUYU_LLM_KEY，其次 ~/.config/yuyu/llm.env 里的 YUYU_LLM_KEY=...。
//! 可选：YUYU_LLM_BASE（默认 https://api.deepseek.com）、YUYU_LLM_MODEL（默认 deepseek-chat）。
//! 发给模型的只有情景内容和学生输入的那句话，不含账号、姓名等身份信息。

use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// 一类请求的用量。cached 是命中缓存、按低价计的输入。
#[derive(Debug, Default, Clone, Copy, serde::Serialize)]
pub struct Used {
    pub calls: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
}

/// 对方报过不支持的参数（原始报错），之后的请求直接照改。
static LEARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

static BY_KIND: std::sync::Mutex<std::collections::BTreeMap<String, Used>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// 各类请求（按系统提示的开头区分）的累计用量。
pub fn used() -> std::collections::BTreeMap<String, Used> {
    BY_KIND.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 从 before 到现在用了多少，一类一行，最后是合计。
pub fn used_since(before: &std::collections::BTreeMap<String, Used>) -> Vec<String> {
    let line = |k: &str, u: Used| format!("{k}：{} 次，输入 {}（缓存 {:.0}%），输出 {}", u.calls, u.input, u.cached as f64 * 100.0 / u.input.max(1) as f64, u.output);
    let mut sum = Used::default();
    let mut out = Vec::new();
    for (k, u) in used() {
        let b = before.get(&k).copied().unwrap_or_default();
        let d = Used { calls: u.calls - b.calls, input: u.input - b.input, cached: u.cached - b.cached, output: u.output - b.output };
        if d.calls > 0 {
            sum = Used { calls: sum.calls + d.calls, input: sum.input + d.input, cached: sum.cached + d.cached, output: sum.output + d.output };
            out.push(line(&k, d));
        }
    }
    out.push(line("合计", sum));
    out
}

static PROMPT_TOKENS: AtomicU64 = AtomicU64::new(0);
static OUTPUT_TOKENS: AtomicU64 = AtomicU64::new(0);

/// 本进程累计用掉的词元（输入，输出）。
pub fn usage() -> (u64, u64) {
    (PROMPT_TOKENS.load(Ordering::Relaxed), OUTPUT_TOKENS.load(Ordering::Relaxed))
}

pub struct Llm {
    key: String,
    base: String,
    pub model: String,
    /// 附加的请求参数（YUYU_LLM_EXTRA，一个 json 对象），例如关掉思考模式。
    extra: Value,
    /// 导演和人物是否接成连续对话。总输入会变多，缓存价低于原价约四分之一时才划算：
    /// DeepSeek 默认开，其他供应商默认关；YUYU_LLM_CHAT=1 或 0 可以改。
    pub chat: bool,
    http: reqwest::Client,
}

/// 按报错去掉或替换对方不支持的参数。没有可改的返回 false。
fn adapt(body: &mut Value, err: &str) -> bool {
    let Some(o) = body.as_object_mut() else { return false };
    if err.contains("max_tokens") {
        if let Some(n) = o.remove("max_tokens") {
            o.insert("max_completion_tokens".into(), n);
            return true;
        }
    }
    ["temperature", "response_format"].into_iter().any(|k| err.contains(k) && o.remove(k).is_some())
}

/// 没有 JSON 模式的模型常把结果包在 ``` 里。
fn unfence(t: &str) -> &str {
    let t = t.trim();
    match (t.starts_with("```"), t.find('{'), t.rfind('}')) {
        (true, Some(a), Some(b)) if a < b => &t[a..=b],
        _ => t,
    }
}

const BUSY: &str = "模型接口太忙（请求太频繁），稍等再试";

impl Llm {
    /// 没有配置密钥时返回 None：自由输入关闭（只能用卡），单元生成使用作者预写内容。
    pub fn from_env() -> Option<Self> {
        // 先看环境变量，再看 ~/.config/yuyu/llm.env（每行 名字=值）
        let file = std::env::var("HOME").ok().and_then(|h| std::fs::read_to_string(format!("{h}/.config/yuyu/llm.env")).ok()).unwrap_or_default();
        let get = |k: &str| {
            std::env::var(k).ok().filter(|v| !v.trim().is_empty()).or_else(|| file.lines().find_map(|l| l.trim().strip_prefix(k)?.trim_start().strip_prefix('=').map(|v| v.trim().trim_matches('"').to_string())).filter(|v| !v.is_empty()))
        };
        let key = get("YUYU_LLM_KEY")?;
        let base = get("YUYU_LLM_BASE").unwrap_or_else(|| "https://api.deepseek.com".into());
        Some(Self {
            key,
            chat: get("YUYU_LLM_CHAT").map_or(base.contains("deepseek"), |v| v == "1"),
            base,
            model: get("YUYU_LLM_MODEL").unwrap_or_else(|| "deepseek-chat".into()),
            extra: get("YUYU_LLM_EXTRA").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null),
            http: reqwest::Client::builder().timeout(Duration::from_secs(45)).build().ok()?,
        })
    }

    /// 要求模型只输出一个 JSON 对象。超时或输出不是 JSON 时返回错误，由调用方降级。
    pub async fn json(&self, system: &str, user: &str, max_tokens: u32, timeout: Duration) -> anyhow::Result<Value> {
        self.chat_json(system, &[json!({ "role": "user", "content": user })], max_tokens, timeout).await
    }

    /// 同上，但输出不是完整 json 时（偶尔会返回半截）再试一次。超时、接口错误不重试。
    pub async fn json_retry(&self, system: &str, user: &str, max_tokens: u32, timeout: Duration) -> anyhow::Result<Value> {
        match self.json(system, user, max_tokens, timeout).await {
            Err(e) if e.downcast_ref::<serde_json::Error>().is_some() => self.json(system, user, max_tokens, timeout).await,
            r => r,
        }
    }

    /// 多轮对话版的 json_retry。
    pub async fn chat_retry(&self, system: &str, messages: &[Value], max_tokens: u32, timeout: Duration) -> anyhow::Result<Value> {
        match self.chat_json(system, messages, max_tokens, timeout).await {
            Err(e) if e.downcast_ref::<serde_json::Error>().is_some() => self.chat_json(system, messages, max_tokens, timeout).await,
            r => r,
        }
    }

    /// 作者工具的长任务用：不管是截断、半截还是接口偶发错误，都再试一次。
    pub async fn json_again(&self, system: &str, user: &str, max_tokens: u32, timeout: Duration) -> anyhow::Result<Value> {
        match self.json(system, user, max_tokens, timeout).await {
            // 余额、密钥的问题再试也没用；太忙就等一会儿
            Err(e) if e.to_string().contains("余额不足") || e.to_string().contains("密钥无效") => Err(e),
            Err(e) => {
                if e.to_string() == BUSY {
                    tokio::time::sleep(Duration::from_secs(8)).await;
                }
                self.json(system, user, max_tokens, timeout).await
            }
            r => r,
        }
    }

    /// 多轮对话版：messages 是 {role: user/assistant, content} 的列表。
    pub async fn chat_json(&self, system: &str, messages: &[Value], max_tokens: u32, timeout: Duration) -> anyhow::Result<Value> {
        let mut all = vec![json!({ "role": "system", "content": system })];
        all.extend(messages.iter().cloned());
        let mut body = json!({
            "model": self.model,
            "response_format": { "type": "json_object" },
            "temperature": 0.7,
            "max_tokens": max_tokens,
            "messages": all,
        });
        for (k, x) in self.extra.as_object().into_iter().flatten() {
            body[k.as_str()] = x.clone();
        }
        for e in LEARNED.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            adapt(&mut body, e);
        }
        // 各家对可选参数的支持不一样：对方说不认哪个，就换掉哪个再发
        let (status, v) = loop {
            let resp = self.http.post(format!("{}/chat/completions", self.base.trim_end_matches('/'))).bearer_auth(&self.key).timeout(timeout).json(&body).send().await?;
            let status = resp.status();
            let v: Value = resp.json().await?;
            let err = v["error"].to_string();
            if !(status.as_u16() == 400 && adapt(&mut body, &err)) {
                break (status, v);
            }
            LEARNED.lock().unwrap_or_else(|e| e.into_inner()).push(err);
        };
        if !status.is_success() {
            match status.as_u16() {
                402 => anyhow::bail!("模型账户余额不足，充值后再试"),
                401 => anyhow::bail!("模型密钥无效，检查 ~/.config/yuyu/llm.env"),
                429 => anyhow::bail!("{BUSY}"),
                _ => {}
            }
            anyhow::bail!("模型接口返回 {status}：{}", v["error"]["message"].as_str().unwrap_or(""));
        }
        {
            let u = &v["usage"];
            let n = |x: &Value| x.as_u64().unwrap_or(0);
            let kind: String = system.trim_start_matches("你是").chars().take(14).collect();
            let mut m = BY_KIND.lock().unwrap_or_else(|e| e.into_inner());
            let e = m.entry(kind).or_default();
            e.calls += 1;
            e.input += n(&u["prompt_tokens"]);
            // DeepSeek 与 OpenAI 的写法不同
            e.cached += n(&u["prompt_cache_hit_tokens"]).max(n(&u["prompt_tokens_details"]["cached_tokens"]));
            e.output += n(&u["completion_tokens"]);
            if std::env::var_os("YUYU_DEBUG").is_some() {
                eprintln!("[模型用量] {} 输入 {} 缓存 {} 输出 {}", system.trim_start_matches("你是").chars().take(14).collect::<String>(), u["prompt_tokens"], n(&u["prompt_cache_hit_tokens"]).max(n(&u["prompt_tokens_details"]["cached_tokens"])), u["completion_tokens"]);
            }
        }
        PROMPT_TOKENS.fetch_add(v["usage"]["prompt_tokens"].as_u64().unwrap_or(0), Ordering::Relaxed);
        OUTPUT_TOKENS.fetch_add(v["usage"]["completion_tokens"].as_u64().unwrap_or(0), Ordering::Relaxed);
        let text = v["choices"][0]["message"]["content"].as_str().ok_or_else(|| anyhow::anyhow!("模型没有返回内容"))?;
        if v["choices"][0]["finish_reason"].as_str() == Some("length") {
            anyhow::bail!("输出超过长度上限（{} 个词元）被截断", v["usage"]["completion_tokens"]);
        }
        Ok(serde_json::from_str(unfence(text))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_providers_are_accommodated() {
        let mut b = json!({ "max_tokens": 9, "temperature": 0.7, "response_format": {} });
        assert!(adapt(&mut b, "Unsupported parameter: 'max_tokens', use 'max_completion_tokens'"));
        assert!(adapt(&mut b, "'temperature' does not support 0.7"));
        assert!(adapt(&mut b, "response_format is not supported"));
        assert_eq!(b, json!({ "max_completion_tokens": 9 }));
        assert!(!adapt(&mut b, "max_tokens"), "改过就不再改，不会死循环");
        assert_eq!(unfence("```json\n{\"a\":1}\n```"), "{\"a\":1}");
    }
}
