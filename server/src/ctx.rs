//! 上下文管理：让发给模型的内容尽量命中缓存。
//!
//! 模型服务按“开头相同的部分”算缓存，命中的输入便宜得多。所以所有提示都按一个顺序拼：
//! 不变的（格式、设定、人物）→ 只在末尾增加的（经过、改动）→ 每次都变的（这一步、问题、选项）。
//! 会变的东西放到前面，它后面的全部要重新计费。

use serde_json::{json, Map, Value};

/// 最近的记录。窗口成段地往前挪，而不是每次挪一条：两次挪动之间开头不变。
/// 返回最后 keep 到 keep + step - 1 条。
pub fn recent<T>(all: &[T], keep: usize, step: usize) -> &[T] {
    &all[all.len().saturating_sub(keep) / step * step..]
}

/// 反复修改一份情景时的底稿：底稿原样放在最前面，之后的改动列在后面。
#[derive(Default)]
pub struct Base {
    doc: Value,
    text: String,
}

impl Base {
    /// 现在这份情景的写法。改动攒到底稿的三分之一以上，就换一份新底稿。
    pub fn show(&mut self, now: &Value) -> String {
        if !self.doc.is_null() {
            let d = changes(&self.doc, now);
            if d.as_object().is_some_and(Map::is_empty) {
                return format!("情景底稿：\n{}\n", self.text);
            }
            let d = d.to_string();
            if d.len() * 3 <= self.text.len() {
                return format!("情景底稿：\n{}\n\n底稿之后已经改过的地方（以这里为准；changed 是改后的整条，removed 是已删掉的 id，set 是整个字段的现值）：\n{d}\n", self.text);
            }
        }
        self.doc = now.clone();
        self.text = now.to_string();
        format!("情景底稿：\n{}\n", self.text)
    }
}

/// 从 a 到 b 改了什么，以条目为单位。
fn changes(a: &Value, b: &Value) -> Value {
    let (mut changed, mut removed, mut set) = (Map::new(), Map::new(), Map::new());
    let none = Map::new();
    let (ao, bo) = (a.as_object().unwrap_or(&none), b.as_object().unwrap_or(&none));
    fn ids(v: &Value) -> Option<Vec<&str>> {
        v.as_array().filter(|x| !x.is_empty())?.iter().map(|x| x["id"].as_str()).collect()
    }
    for (k, y) in bo {
        let x = ao.get(k).unwrap_or(&Value::Null);
        if x == y {
            continue;
        }
        let (Some(xi), Some(yi)) = (ids(x), ids(y)) else {
            set.insert(k.clone(), y.clone());
            continue;
        };
        // 先后有意义（结局、节点呈现按顺序判断）：留下来的顺序变了就给整段
        let stay: Vec<&&str> = xi.iter().filter(|i| yi.contains(i)).collect();
        let now: Vec<&&str> = yi.iter().filter(|i| xi.contains(i)).collect();
        if stay != now || (k == "endings" && stay.len() != yi.len()) {
            set.insert(k.clone(), y.clone());
            continue;
        }
        let diff: Vec<Value> = y.as_array().into_iter().flatten().filter(|i| !x.as_array().is_some_and(|a| a.contains(i))).cloned().collect();
        let gone: Vec<&str> = xi.into_iter().filter(|i| !yi.contains(i)).collect();
        if !diff.is_empty() {
            changed.insert(k.clone(), Value::Array(diff));
        }
        if !gone.is_empty() {
            removed.insert(k.clone(), json!(gone));
        }
    }
    for k in ao.keys().filter(|k| !bo.contains_key(*k)) {
        set.insert(k.clone(), Value::Null);
    }
    let mut out = Map::new();
    for (k, m) in [("changed", changed), ("removed", removed), ("set", set)] {
        if !m.is_empty() {
            out.insert(k.into(), Value::Object(m));
        }
    }
    Value::Object(out)
}

/// 多轮对话太长时一次收短：旧的工具结果和大段修改收起来，作者说过的话都留着。
/// 一次收到一半以下，之后很久不用再收，开头又能一直命中缓存。
pub fn compact(msgs: &mut Vec<Value>, max_chars: usize) -> bool {
    let len = |m: &Value| m["content"].as_str().map_or(0, |t| t.chars().count());
    let total = |ms: &[Value]| ms.iter().map(len).sum::<usize>();
    if total(msgs) <= max_chars {
        return false;
    }
    let author = |m: &Value| m["role"] == "user" && !m["content"].as_str().unwrap_or("").starts_with("工具 ");
    let old = msgs.len().saturating_sub(6);
    for m in &mut msgs[..old] {
        if author(m) || len(m) <= 300 {
            continue;
        }
        let t = m["content"].as_str().unwrap_or("").to_string();
        m["content"] = json!(match t.split_once("的结果：") {
            Some((head, _)) if m["role"] == "user" => format!("{head}的结果：（较早的结果，已收起；需要时重新查）"),
            _ => match serde_json::from_str::<Value>(&t) {
                Ok(v) => json!({ "say": v["say"], "tool": v["tool"], "args": {} }).to_string(),
                Err(_) => t.chars().take(300).collect(),
            },
        });
    }
    // 还是太长：从最早的开始去掉来回，只留作者的话
    let mut i = 0;
    while total(msgs) > max_chars / 2 && i + 6 < msgs.len() {
        if author(&msgs[i]) { i += 1 } else { msgs.remove(i); }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_moves_in_steps() {
        let v: Vec<usize> = (0..40).collect();
        assert_eq!(recent(&v[..9], 10, 10).first(), Some(&0));
        assert_eq!(recent(&v[..19], 10, 10).first(), Some(&0));
        assert_eq!(recent(&v[..20], 10, 10).first(), Some(&10));
        assert_eq!(recent(&v[..29], 10, 10).first(), Some(&10), "中间不挪");
    }

    #[test]
    fn base_stays_first_and_changes_follow() {
        let pad = "很长的台词".repeat(60);
        let a = json!({ "title": "甲", "storylets": [{ "id": "x", "t": pad }, { "id": "y", "t": pad }, { "id": "z", "t": "短" }], "endings": [{ "id": "e1" }, { "id": "e2" }] });
        let mut b = Base::default();
        let first = b.show(&a);
        assert_eq!(b.show(&a), first);
        let mut c = a.clone();
        c["storylets"][2]["t"] = json!("改了");
        c["storylets"].as_array_mut().unwrap().push(json!({ "id": "w" }));
        c["endings"] = json!([{ "id": "e2" }, { "id": "e1" }]);
        let t = b.show(&c);
        assert!(t.starts_with(first.trim_end()), "开头一字不变");
        let tail = &t[first.len()..];
        assert!(tail.contains("改了") && tail.contains("\"w\"") && !tail.contains("很长") && tail.contains("\"endings\""));
        c["storylets"][0]["t"] = json!("也改了".repeat(200));
        assert!(!b.show(&c).contains("底稿之后"), "改得多了就换底稿");
    }

    #[test]
    fn compact_keeps_what_the_author_said() {
        let mut m = vec![json!({ "role": "user", "content": "作者：别动林夏的台词" })];
        for _ in 0..12 {
            m.push(json!({ "role": "assistant", "content": json!({ "say": "看看", "tool": "read", "args": { "a": "字".repeat(400) } }).to_string() }));
            m.push(json!({ "role": "user", "content": format!("工具 read 的结果：{}", "字".repeat(900)) }));
        }
        assert!(!compact(&mut m.clone(), 100_000));
        assert!(compact(&mut m, 12_000));
        assert!(m[0]["content"].as_str().unwrap().contains("别动林夏"));
        assert!(m.last().unwrap()["content"].as_str().unwrap().chars().count() > 900, "最近的不动");
        assert!(!compact(&mut m, 12_000), "收过一次，不会每步都收");
    }
}
