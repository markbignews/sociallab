//! 三个版本：同一份底稿，按版本补上各自要用的内容。
//!
//! Lite 用底稿本身；Standard 的导演要知道每个人想要什么、怎么说话，以及哪几句不能改；
//! Pro 的人物要有亲疏、心结、心里话的口吻，和自己会做的事。
//! 补的时候只填空白，已有的字一个不动；缺什么由程序数，不听模型说。

use crate::llm::Llm;
use crate::scenario::Scenario;
use serde_json::{json, Map, Value};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
pub enum Tier {
    Lite,
    Standard,
    Pro,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Lite, Tier::Standard, Tier::Pro];

    pub fn parse(s: &str) -> Option<Tier> {
        Self::ALL.into_iter().find(|t| t.id() == s.trim().to_ascii_lowercase())
    }
    pub fn id(self) -> &'static str {
        match self {
            Tier::Lite => "lite",
            Tier::Standard => "standard",
            Tier::Pro => "pro",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Tier::Lite => "Lite",
            Tier::Standard => "Standard",
            Tier::Pro => "Pro",
        }
    }
}

/// 生成过程中告诉作者现在到哪一步。
pub type Say<'a> = &'a (dyn Fn(&str) + Send + Sync);

fn named<'a>(it: impl Iterator<Item = &'a crate::scenario::Role>) -> String {
    it.map(|r| r.name.as_str()).collect::<Vec<_>>().join("、")
}

/// 离这个版本还缺什么。空的就是可以用这个版本玩了。
pub fn missing(sc: &Scenario, t: Tier) -> Vec<String> {
    let mut out = Vec::new();
    let mut lack = |what: &str, who: String| {
        if !who.is_empty() {
            out.push(format!("{what}：{who}"));
        }
    };
    if t >= Tier::Standard {
        lack("缺“想要什么”", named(sc.roles.iter().filter(|r| r.wants.is_empty())));
        lack("缺“害怕什么”", named(sc.roles.iter().filter(|r| r.fears.is_empty())));
        lack("缺“说话习惯”", named(sc.roles.iter().filter(|r| r.style.is_empty())));
        lack("缺称呼（他 / 她）", named(sc.roles.iter().filter(|r| r.pronoun.is_none())));
        // 揭开信息的台词导演本来就不能改；两种都没有，才需要标
        if !sc.storylets.iter().any(|s| !s.say.is_empty() && (s.say.iter().any(|l| l.keep) || s.effects.iter().any(|e| e.inform.is_some()))) {
            lack("没有标出不能改的台词", "至少一句".into());
        }
    }
    if t >= Tier::Pro {
        let bond = |a: &str, b: &str| sc.roles.iter().any(|r| (r.id == a && r.bonds.contains_key(b)) || (r.id == b && r.bonds.contains_key(a)));
        lack("缺和其他人的亲疏", named(sc.roles.iter().filter(|r| sc.roles.len() > 1 && !sc.roles.iter().any(|o| o.id != r.id && bond(&r.id, &o.id)))));
        lack("缺“心结”", named(sc.roles.iter().filter(|r| r.knot.is_empty())));
        lack("缺“心里话的口吻”", named(sc.roles.iter().filter(|r| r.inner.is_empty())));
        lack("缺“绝不会做的事”", named(sc.roles.iter().filter(|r| r.never.is_empty())));
        // 一半以上的人会自己行动，群体才动得起来；不必人人都有
        let still: Vec<_> = sc.roles.iter().filter(|r| !sc.acts.iter().any(|a| a.by == r.id)).collect();
        if still.len() * 2 > sc.roles.len() {
            lack("没有自己会做的事", named(still.into_iter()));
        }
        if !sc.acts.is_empty() && !sc.acts.iter().any(|a| a.trace.is_some()) {
            lack("人物做的事都没有留下痕迹，玩家看不出变化", "至少一件写 trace".into());
        }
    }
    out
}

/// 各版本还缺什么，给界面和外部工具看。
pub fn versions(sc: &Scenario) -> Value {
    Value::Object(Tier::ALL.into_iter().map(|t| (t.id().to_string(), json!(missing(sc, t)))).collect::<Map<_, _>>())
}

/// 去掉照抄在开头的字段说明，例如“（心里话的口吻）”。
fn unlabel(x: &str) -> &str {
    let x = x.trim();
    ["心里话的口吻", "心结", "说话习惯", "想要什么", "害怕什么"]
        .iter()
        .find_map(|k| x.trim_start_matches(['（', '(', '【']).strip_prefix(k))
        .map_or(x, |r| r.trim_start_matches(['）', ')', '】', '：', ':', ' ']))
}

const TEXTS: [&str; 5] = ["wants", "fears", "style", "knot", "inner"];

fn blank(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// 把模型给的补充填进空白处。不认识的人、不合格式的行动、原文里没有的台词都不要。返回不要的条数。
fn fill(v: &mut Value, add: &Value, t: Tier) -> usize {
    let mut bad = 0;
    let ids: Vec<String> = v["roles"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_str().map(String::from)).collect();
    for r in v.get_mut("roles").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
        let id = r.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let a = &add["roles"][id.as_str()];
        let empty = |r: &Map<String, Value>, k: &str| r.get(k).is_none_or(blank);
        for k in TEXTS.into_iter().filter(|k| t == Tier::Pro || !matches!(*k, "knot" | "inner")) {
            if let Some(x) = a[k].as_str().map(unlabel).filter(|x| !x.is_empty() && empty(r, k)) {
                r.insert(k.into(), json!(x));
            }
        }
        if let Some(p) = a["pronoun"].as_str().filter(|p| matches!(*p, "他" | "她") && empty(r, "pronoun")) {
            r.insert("pronoun".into(), json!(p));
        }
        if t == Tier::Pro {
            let never: Vec<&str> = a["never"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|x| !x.trim().is_empty()).take(4).collect();
            if empty(r, "never") && !never.is_empty() {
                r.insert("never".into(), json!(never));
            }
            if empty(r, "bonds") {
                let b: Map<String, Value> = a["bonds"].as_object().into_iter().flatten().filter(|(k, _)| **k != id && ids.contains(k)).filter_map(|(k, x)| Some((k.clone(), json!((x.as_f64()?.round() as i64).clamp(-3, 3))))).collect();
                if !b.is_empty() {
                    r.insert("bonds".into(), Value::Object(b));
                }
            }
        }
    }
    // 不能改的台词：必须逐字就是情景里的某一句
    let has_keep = v["storylets"].as_array().into_iter().flatten().flat_map(|s| s["say"].as_array().into_iter().flatten()).any(|l| l["keep"] == true);
    if !has_keep {
        let keep: Vec<&str> = add["keep"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).take(6).collect();
        let mut hit = 0;
        for l in v.get_mut("storylets").and_then(Value::as_array_mut).into_iter().flatten().filter_map(|s| s.get_mut("say")?.as_array_mut()).flatten() {
            if l["text"].as_str().is_some_and(|x| keep.contains(&x.trim())) {
                l["keep"] = json!(true);
                hit += 1;
            }
        }
        bad += keep.len().saturating_sub(hit);
    }
    if t == Tier::Pro {
        // 一件一件放进去，放进去之后情景读不进来或校验多出问题，就不要这一件
        for a in add["acts"].as_array().into_iter().flatten() {
            let id = a["id"].as_str().unwrap_or("");
            let taken = v["acts"].as_array().into_iter().flatten().any(|x| x["id"] == a["id"]);
            let mut c = v.clone();
            if c["acts"].as_array().is_none() {
                c["acts"] = json!([]);
            }
            let mut act = a.clone();
            crate::draft::normalize(&mut act);
            if let Some(o) = act.as_object_mut() {
                o.retain(|_, x| !x.is_null());
            }
            c["acts"].as_array_mut().unwrap().push(act);
            // 每个人最多两件：太多就顾不上玩家了
            let busy = v["acts"].as_array().into_iter().flatten().filter(|x| x["by"] == a["by"]).count() >= 2;
            if busy {
                continue;
            }
            if id.is_empty() || taken || crate::draft::problems(&c).len() > crate::draft::problems(v).len() {
                bad += 1;
            } else {
                *v = c;
            }
        }
    }
    bad
}

fn ask(paper: &str, t: Tier, lack: &[String], never_done: &[String]) -> String {
    let mut want = String::from(
        "\"roles\": {角色id: {\"wants\": 想要什么, \"fears\": 害怕什么, \"style\": 说话习惯（句子长短、口头禅、回避时怎么说）, \"pronoun\": \"他\" 或 \"她\"",
    );
    if t == Tier::Pro {
        want.push_str(", \"bonds\": {其他角色id: -3 到 3}, \"knot\": 心结, \"inner\": 心里话的口吻，带一两句样例, \"never\": [1 到 3 件绝不会说或做的事]");
    }
    want.push_str("}}, \"keep\": [2 到 4 句最关键、一个字都不能改的台词，从事件素材的 say 里逐字抄]");
    if t == Tier::Pro {
        want.push_str(", \"acts\": [每个角色 1 到 2 件自己会做的事，按上面的格式；一半以上写 trace]");
    }
    let redo = if never_done.is_empty() { String::new() } else { format!("\n这些行动在模拟里一次都没发生，换成新 id、条件更容易成立的写法：{}", never_done.join("；")) };
    format!(
        "{paper}\n{}\n\n上面是写好的情景。现在把它补成 {} 版：只补缺的内容，不改已有的任何文字。人物的补充要从他已经说过的话、做过的事里长出来，不能和设定、台词矛盾。\n还缺：\n{}{redo}\n\n输出 {{{want}}}，只写缺的。",
        crate::draft::PRO_FORMAT,
        t.name(),
        lack.join("\n")
    )
}

/// 把情景补成指定的版本。已有内容不动。返回仍然缺的。
pub async fn equip(llm: &Llm, v: &mut Value, t: Tier, log: &mut Vec<String>, say: Say<'_>, paper: &mut crate::ctx::Base) -> Vec<String> {
    let read = |v: &Value| serde_json::from_value::<Scenario>(v.clone()).ok();
    let Some(sc) = read(v) else { return vec!["情景还有格式问题，先修好".into()] };
    let mut lack = missing(&sc, t);
    let had: Vec<String> = sc.acts.iter().map(|a| a.id.clone()).collect();
    let mut idle: Vec<String> = Vec::new();
    for round in 1..=3 {
        if lack.is_empty() && idle.is_empty() {
            break;
        }
        say(&format!("补 {} 要用的内容{}", t.name(), if round > 1 { format!("（第 {round} 次）") } else { String::new() }));
        match llm.json_again(&crate::draft::system(), &ask(&paper.show(v), t, &lack, &idle), 6000, Duration::from_secs(180)).await {
            Ok(add) => {
                // 上一轮补的、从没发生过的行动，换掉
                if let Some(a) = v.get_mut("acts").and_then(Value::as_array_mut) {
                    a.retain(|x| !idle.iter().any(|i| Some(i.as_str()) == x["id"].as_str()));
                }
                let bad = fill(v, &add, t);
                if bad > 0 {
                    log.push(format!("{bad} 条补充不合格式，没有采用"));
                }
            }
            Err(e) => {
                log.push(format!("补 {} 内容没跑成：{e}", t.name()));
                break;
            }
        }
        let Some(sc) = read(v) else { break };
        lack = missing(&sc, t);
        idle = if t == Tier::Pro && round < 3 { crate::pro::idle_acts(&sc).into_iter().filter(|i| !had.contains(i)).collect() } else { vec![] };
    }
    let left = read(v).map(|s| missing(&s, t)).unwrap_or_default();
    log.push(if left.is_empty() { format!("{} 版的内容齐了", t.name()) } else { format!("{} 版还缺：{}", t.name(), left.join("；")) });
    left
}

/// 从一段设想生成指定版本。返回（情景，格式问题，过程记录，这个版本还缺什么）。
pub async fn make(llm: &Llm, premise: &str, t: Tier, say: Say<'_>) -> anyhow::Result<(Value, Vec<String>, Vec<String>, Vec<String>)> {
    let mut paper = crate::ctx::Base::default();
    let (mut v, errs, mut log) = crate::draft::draft(llm, premise, say, &mut paper).await?;
    let left = if errs.is_empty() { equip(llm, &mut v, t, &mut log, say, &mut paper).await } else { vec!["先修好格式问题".into()] };
    Ok((v, errs, log, left))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grad() -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap()
    }
    fn sc(v: &Value) -> Scenario {
        serde_json::from_value(v.clone()).unwrap()
    }
    /// 去掉 Standard 和 Pro 的内容，只剩底稿
    fn bare() -> Value {
        let mut v = grad();
        v["acts"] = json!([]);
        for r in v["roles"].as_array_mut().unwrap() {
            for k in ["wants", "fears", "style", "pronoun", "bonds", "knot", "inner", "never"] {
                r.as_object_mut().unwrap().remove(k);
            }
        }
        for l in v["storylets"].as_array_mut().unwrap().iter_mut().filter_map(|s| s.get_mut("say")?.as_array_mut()).flatten() {
            l.as_object_mut().unwrap().remove("keep");
        }
        v
    }

    #[test]
    fn each_version_asks_for_its_own_content() {
        let s = sc(&bare());
        assert!(missing(&s, Tier::Lite).is_empty(), "底稿就能当 Lite 用");
        let (st, pro) = (missing(&s, Tier::Standard), missing(&s, Tier::Pro));
        assert_eq!(st.len(), 4, "{st:?}");
        assert!(pro.len() > st.len() && pro.iter().any(|x| x.starts_with("没有自己会做的事")), "{pro:?}");
        assert_eq!(missing(&sc(&grad()), Tier::Pro), Vec::<String>::new(), "样例情景三个版本都齐");
    }

    #[test]
    fn filling_only_touches_blanks_and_drops_what_does_not_fit() {
        let mut v = bare();
        v["roles"][0]["wants"] = json!("作者写的");
        let before = v.clone();
        let line = v["storylets"].as_array().unwrap().iter().find_map(|s| s["say"][0]["text"].as_str()).unwrap().to_string();
        let role = |p: &str| json!({ "wants": "模型写的", "fears": "怕", "style": "短句", "pronoun": p, "knot": "放不下", "inner": "（心里话的口吻）算了。", "never": ["当众哭"], "bonds": { "A": 1, "B": 9, "Z": 2 } });
        let add = json!({
            "roles": { "A": role("她"), "B": role("她"), "C": role("他"), "D": role("它"), "Q": role("他") },
            "keep": [line, "情景里没有的一句"],
            "acts": [
                { "id": "act_ok", "by": "C", "label": "许子航去找苏晴", "when": "unit >= 1", "effects": [{ "flag": "c_went" }], "trace": "许子航在走廊里站了一会儿。" },
                { "id": "act_bad", "by": "Q", "label": "没有这个人" }
            ]
        });
        let bad = fill(&mut v, &add, Tier::Pro);
        assert_eq!(bad, 2, "编出来的台词和不认识的人");
        assert_eq!(v["roles"][0]["wants"], "作者写的");
        assert_eq!(v["roles"][0]["bonds"], json!({ "B": 3 }), "去掉自己和不存在的人，超出范围的收回来");
        assert!(v["roles"][3].get("pronoun").is_none());
        assert_eq!(v["roles"][1]["inner"], "算了。");
        assert_eq!(v["acts"].as_array().unwrap().len(), 1);
        for k in ["facts", "cards", "nodes", "endings", "musts", "anchors"] {
            assert_eq!(v[k], before[k], "{k} 不动");
        }
        let mut st = before.clone();
        fill(&mut st, &add, Tier::Standard);
        assert!(st["roles"][1].get("knot").is_none() && st["acts"] == json!([]), "Standard 不加 Pro 的内容");
    }
}
