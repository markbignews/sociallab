//! 圆满的结局来得合不合理：画面里的和好、解决，前面有没有发生过能带出它的事。
//! 条件由程序读出来写成人话，再请模型对照文字；引文必须逐字在结局里，核实不了的不算。

use crate::llm::Llm;
use crate::scenario::{Mood, Scenario};
use serde_json::{json, Value};
use std::time::Duration;

const CHECK: &str = "你是剧本的核对员，不改写，不评价好坏。下面是故事里圆满的结局，附上走到它之前一定发生过的事。只看它来得合不合理：\n\
leap：画面里有人和好、原谅、改变主意，可前面一定发生过的事里找不到促成它的那一步；\n\
skip：前面还悬着的关键问题，画面当成已经解决了，却没说怎么解决的；\n\
claim：画面说学生或某个人做过一件事，而前提保证不了。\n\
画面里新出现的小动作、小物件不算问题。关系变好本身可以是“信任”“亲近”换来的，不算 leap。拿不准就不报。\
只输出 json：{\"items\": [{\"id\": 结局id, \"problem\": \"leap|skip|claim\", \"quote\": 结局里有问题的原文，逐字抄, \"reason\": 一句话}]}，没有就给空列表。";

/// 条件里的每一项是什么意思。
fn because(sc: &Scenario, when: &str) -> String {
    let name = |id: &str| sc.role(id).map_or(id.to_string(), |r| r.name.clone());
    let story = |s: &crate::scenario::Storylet| format!("{}{}", s.narrate.clone().unwrap_or_default(), s.say.iter().map(|l| format!("{}“{}”", name(&l.role), l.text)).collect::<String>());
    let mut out: Vec<String> = Vec::new();
    for t in when.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')) {
        let p: Vec<&str> = t.split('.').collect();
        let say = match p[..] {
            ["flag", f] => {
                let by: Vec<String> = sc.storylets.iter().filter(|s| s.effects.iter().any(|e| e.flag.as_deref() == Some(f))).take(3).map(|s| format!("学生{}：{}", sc.card(&s.card).map_or("", |c| c.name.as_str()), story(s)))
                    .chain(sc.acts.iter().filter(|a| a.effects.iter().any(|e| e.flag.as_deref() == Some(f))).map(|a| a.label.clone()))
                    .chain(sc.nodes.iter().flat_map(|n| n.presentations.iter().filter(|x| x.effects.iter().any(|e| e.flag.as_deref() == Some(f))).map(|x| x.text.clone()))).collect();
                format!("{t} 是发生过：{}", by.join(" 或 "))
            }
            ["seen", id] => sc.storylets.iter().find(|s| s.id == id).map(|s| format!("{t} 是学生经历过：{}", story(s))).unwrap_or_default(),
            ["knows", who, f] => format!("{t} 是{}知道了：{}", if who == "player" { "学生".into() } else { name(who) }, sc.fact(f).map_or("", |f| f.text.as_str())),
            ["rel", r, "trust"] => format!("{t} 是{}对学生的信任（-3 到 3）", name(r)),
            ["rel", r, "coop"] => format!("{t} 是{}愿不愿意配合（-3 到 3）", name(r)),
            ["bond", a, b] => format!("{t} 是{}和{}之间的亲疏（-3 到 3）", name(a), name(b)),
            ["landing", n, ..] => sc.node(n).map(|n| format!("{t} 是“{}”的结果：{}", n.purpose, n.landings.iter().map(|l| format!("{}＝{}", l.id, l.label)).collect::<Vec<_>>().join("；"))).unwrap_or_default(),
            _ => String::new(),
        };
        if !say.is_empty() && !out.contains(&say) {
            out.push(say);
        }
    }
    out.join("\n   ")
}

/// 不合理的地方：（结局 id，原文，原因）。没跑成返回 None。
pub async fn check(llm: &Llm, sc: &Scenario) -> Option<Vec<(String, String, String)>> {
    let bright: Vec<_> = sc.endings.iter().filter(|e| e.mood == Some(Mood::Bright)).collect();
    if bright.is_empty() {
        return Some(vec![]);
    }
    let q = format!(
        "背景：{}\n每一局都会发生：{}\n可能还悬着的事：{}\n\n{}\n\n请输出 json。",
        sc.conflict,
        sc.nodes.iter().map(|n| n.purpose.as_str()).collect::<Vec<_>>().join("；"),
        sc.open_items.iter().map(|o| o.text.as_str()).collect::<Vec<_>>().join("；"),
        bright.iter().map(|e| { let w = e.when.as_deref().unwrap_or(""); format!("结局 {}（{}）\n   走到它的条件：{w}\n   {}\n   画面：{}", e.id, e.label, because(sc, w), e.summary) }).collect::<Vec<_>>().join("\n")
    );
    let v = llm.json_again(CHECK, &q, 1500, Duration::from_secs(90)).await.ok()?;
    Some(real(sc, &v))
}

/// 只留引文逐字对得上的。
fn real(sc: &Scenario, v: &Value) -> Vec<(String, String, String)> {
    v["items"].as_array().into_iter().flatten().filter_map(|x| {
        let (id, q) = (x["id"].as_str()?, x["quote"].as_str()?.trim());
        let what = match x["problem"].as_str()? {
            "leap" => "前面没有促成它的事",
            "skip" => "没解决的事当成解决了",
            "claim" => "说了前面保证不了的事",
            _ => return None,
        };
        let e = sc.endings.iter().find(|e| e.id == id && e.mood == Some(Mood::Bright))?;
        (q.chars().count() >= 2 && e.summary.contains(q)).then(|| (id.to_string(), q.to_string(), format!("{what}：{}", x["reason"].as_str().unwrap_or(""))))
    }).collect()
}

/// 生成时用：不合理的请模型改画面或补条件，改完再核对。改到还是不行，就写进记录提醒作者。
pub async fn mend(llm: &Llm, v: &mut Value, log: &mut Vec<String>, paper: &mut crate::ctx::Base) {
    let parse = |v: &Value| serde_json::from_value::<Scenario>(v.clone()).ok();
    let Some(mut bad) = (match parse(v) { Some(s) => check(llm, &s).await, None => return }) else {
        log.push("圆满的结局没能核对，可以稍后再核一次".into());
        return;
    };
    let first = bad.len();
    for _ in 0..3 {
        if bad.is_empty() {
            break;
        }
        let q = format!(
            "{}\n\n上面是写好的情景。圆满的结局有几处来得不合理：\n{}\n\n改这几个结局，让圆满是前面那些事自然带出来的：优先改 summary，只写条件里那些事能带出来的变化，没解决的就让它还在；也可以在 when 后面用 and 补一项已有的、真能促成它的条件。画面保持具体，不解释，不说教，不加伤感的尾巴。\n输出 {{\"endings\": [{{\"id\", \"summary\", \"when\"}}]}}，只写要改的字段。",
            paper.show(v),
            bad.iter().map(|(id, q, why)| format!("- {id}：“{q}” {why}")).collect::<Vec<_>>().join("\n")
        );
        let Ok(a) = llm.json_again(&crate::draft::system(&crate::draft::Kind::of(v)), &q, 2000, Duration::from_secs(120)).await else { break };
        let c = apply(v, &a, &bad);
        if c == *v || !crate::draft::problems(&c).is_empty() || crate::draft::score(&c) > crate::draft::score(v) + 4 {
            continue;
        }
        let Some(now) = (match parse(&c) { Some(s) => check(llm, &s).await, None => None }) else { break };
        if now.len() < bad.len() {
            *v = c;
            bad = now;
        }
    }
    log.push(match (first, bad.len()) {
        (0, _) => "圆满的结局都由前面的事带出来".into(),
        (n, 0) => format!("圆满的结局有 {n} 处来得突然，已经改好并重新核对"),
        (_, k) => format!("圆满的结局还有 {k} 处来得突然，请看一眼：{}", bad.iter().map(|(id, q, why)| format!("{id}“{q}”{why}")).collect::<Vec<_>>().join("；")),
    });
}

/// 只改被点名的结局，只改文字和条件；条件只能在原来的后面加。
fn apply(v: &Value, a: &Value, bad: &[(String, String, String)]) -> Value {
    let mut c = v.clone();
    for x in a["endings"].as_array().into_iter().flatten() {
        let id = x["id"].as_str().unwrap_or("");
        let Some(e) = c["endings"].as_array_mut().and_then(|l| l.iter_mut().find(|e| e["id"] == id)).filter(|_| bad.iter().any(|b| b.0 == id)) else { continue };
        if let Some(t) = x["summary"].as_str().map(str::trim).filter(|t| t.chars().count() >= 20) {
            e["summary"] = json!(t);
        }
        let old = e["when"].as_str().unwrap_or("").to_string();
        if let Some(w) = x["when"].as_str().map(str::trim).filter(|w| *w != old && w.contains(&old) && !w.contains(" or ") | old.contains(" or ")) {
            e["when"] = json!(if old.contains(" or ") { format!("({old}){}", w.replacen(&old, "", 1).trim_matches(['(', ')'])) } else { w.to_string() });
        }
    }
    crate::draft::quotes(&mut c);
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lights() -> Value {
        serde_json::to_value(crate::scenario::load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/lights_out.yaml")).unwrap()).unwrap()
    }

    #[test]
    fn only_verbatim_quotes_from_happy_endings_count() {
        let sc: Scenario = serde_json::from_value(lights()).unwrap();
        let v = json!({ "items": [
            { "id": "e_bright_long_cord", "problem": "leap", "quote": "外放的声音没了", "reason": "x" },
            { "id": "e_bright_long_cord", "problem": "leap", "quote": "他们抱在一起", "reason": "原文没有" },
            { "id": "e_mixed_signed", "problem": "skip", "quote": "公约交上去了", "reason": "不是圆满的" }
        ] });
        assert_eq!(real(&sc, &v).len(), 1);
        assert!(because(&sc, "rel.A.trust >= 1 and knows.player.zhou_reason").contains("周屿的母亲住院了"));
    }

    #[test]
    fn a_fix_touches_only_the_named_ending_and_never_loosens_it() {
        let v = lights();
        let bad = vec![("e_bright_long_cord".to_string(), String::new(), String::new())];
        let text = "周屿把新耳机线插上，朝林夏那边看了一眼。林夏没抬头，把台灯往回收了收。";
        let c = apply(&v, &json!({ "endings": [{ "id": "e_bright_long_cord", "summary": text, "when": "rel.A.trust >= 1" }, { "id": "e_mixed_signed", "summary": text }] }), &bad);
        assert_eq!(c["endings"][0]["summary"], text);
        assert_eq!(c["endings"][0]["when"], v["endings"][0]["when"], "条件不许放宽");
        assert_eq!(c["endings"][1], v["endings"][1]);
    }
}
