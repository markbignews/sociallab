//! 写作质量评审：另一个模型对照 CRAFT 的 8 条逐条看，给出“有 / 弱 / 缺”、原文依据和一句改法。
//!
//! 评审写的依据必须能在情景里逐字找到（忽略空白和标点），找不到就标成“未核实”，不让评审编依据。
//! 只评不改：改由作者或写作助手决定。

use crate::llm::Llm;
use serde_json::{json, Value};
use std::time::Duration;

pub const RULES: [&str; 8] = ["贯穿的物件", "埋伏与回响", "人物的反差", "转折时刻", "结局是自己挣来的", "结局落在画面上", "短台词与潜台词", "会被记住的一句"];

const SYSTEM: &str = "你是校园社交情景的编辑，只评不改。对照给出的 8 条写法，逐条判断这个情景做到了没有。\
判断要严格：只有一处勉强沾边算“弱”；真正做到、而且学生玩的时候能感受到才算“有”。\
每一条都要给依据：从情景原文里逐字摘一小段（不超过 40 个字，必须原样出现在原文里，不能改写、不能拼接）；“缺”的条目依据写空字符串。\
第 2 条（埋伏与回响）要给两段原文：evidence 是前面的埋伏，payoff 是后面让它变了意思的回响。第 8 条的依据就是那一句话本身。\
改法写一句具体的话：改哪一条（写出 id）、改成什么样，不写空泛的建议；改法只用情景里已有的人物和设定，不新增家庭情况、疾病、意外这类新设定；判为“有”的条目也写一句怎样能更好。\
就算 8 条都做到了，也必须挑出相对最弱的两条（weakest），并从中选出最值得先改的一条（first）。\
只输出 json：{\"items\": [{\"rule\": 编号1到8, \"verdict\": \"有|弱|缺\", \"evidence\": 原文摘录, \"payoff\": 只有第2条需要, \"fix\": 改法}], \"weakest\": [两个编号], \"first\": 编号}";

/// 情景里所有学生会读到、或决定读到什么的文字，按部分标好 id。
pub fn texts(doc: &Value) -> String {
    let mut out = Vec::new();
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    out.push(format!("标题：{}\n冲突：{}", s(&doc["title"]), s(&doc["conflict"])));
    for r in doc["roles"].as_array().into_iter().flatten() {
        out.push(format!("【角色 {}】{}（{}）想要：{}；害怕：{}；说话：{}；秘密：{}；心结：{}", s(&r["id"]), s(&r["name"]), s(&r["title"]), s(&r["wants"]), s(&r["fears"]), s(&r["style"]), s(&r["secret"]), s(&r["knot"])));
    }
    for f in doc["facts"].as_array().into_iter().flatten() {
        out.push(format!("【信息 {}】{}", s(&f["id"]), s(&f["text"])));
    }
    for r in doc["roles"].as_array().into_iter().flatten() {
        if r["inner"].is_string() || r["never"].is_array() {
            out.push(format!("【{} 的心里话口吻】{}；绝不会：{}", s(&r["id"]), s(&r["inner"]), r["never"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("；")).unwrap_or_default()));
        }
    }
    for a in doc["acts"].as_array().into_iter().flatten() {
        out.push(format!("【人物行动 {}】{}：{}；痕迹：{}；心里：{}", s(&a["id"]), s(&a["by"]), s(&a["label"]), s(&a["trace"]), s(&a["thought"])));
    }
    for p in doc["promises"].as_array().into_iter().flatten() {
        out.push(format!("【约定 {}】答应{}：{}；做到：{}；没做到：{}；来不及：{}", s(&p["id"]), s(&p["to"]), s(&p["text"]), s(&p["kept"]), s(&p["broken"]), s(&p["late"])));
    }
    for m in doc["musts"].as_array().into_iter().flatten().filter(|m| m["bring"].is_object()) {
        out.push(format!("【兜底场面 {}】（{}）{}", s(&m["id"]), s(&m["bring"]["by"]), s(&m["bring"]["text"])));
    }
    for p in doc["props"].as_array().into_iter().flatten() {
        out.push(format!("【桌上的东西 {}】{}：{}", s(&p["id"]), s(&p["name"]), s(&p["text"])));
    }
    for st in doc["storylets"].as_array().into_iter().flatten() {
        let mut t = format!("【素材 {}】（{}→{}）", s(&st["id"]), s(&st["card"]), s(&st["target"]));
        if let Some(n) = st["narrate"].as_str() {
            t.push_str(&format!("旁白：{n} "));
        }
        for l in st["say"].as_array().into_iter().flatten() {
            t.push_str(&format!("{}：{} ", s(&l["role"]), s(&l["text"])));
        }
        out.push(t);
    }
    for n in doc["nodes"].as_array().into_iter().flatten() {
        let mut t = format!("【节点 {}】{}；", s(&n["id"]), s(&n["purpose"]));
        for p in n["presentations"].as_array().into_iter().flatten() {
            t.push_str(&format!("{} ", s(&p["text"])));
        }
        for l in n["landings"].as_array().into_iter().flatten() {
            if let Some(r) = l["recap"].as_str() {
                t.push_str(&format!("（{}）{r} ", s(&l["id"])));
            }
        }
        out.push(t);
    }
    for e in doc["endings"].as_array().into_iter().flatten() {
        out.push(format!("【结局 {}】{}：{}", s(&e["id"]), s(&e["label"]), s(&e["summary"])));
    }
    out.join("\n")
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && !"，。、？！…“”‘’「」：；,.?!:;\"'—-（）()【】".contains(*c)).collect()
}

const ABSTRACT: [&str; 9] = ["明白", "懂得", "意识到", "终于知道", "学会", "成长", "原来友谊", "道理", "珍惜"];

/// 程序能核对的几条：返回 (编号, 说明)；说明非空表示没过，“有”降为“弱”。
pub fn metrics(doc: &Value) -> Vec<(usize, String)> {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let endings: Vec<(String, String)> = doc["endings"].as_array().into_iter().flatten().map(|e| (s(&e["id"]), s(&e["summary"]))).collect();
    let mut out = Vec::new();
    // 1 贯穿的物件：至少一件桌上的东西在结局里出现
    let props: Vec<String> = doc["props"].as_array().into_iter().flatten().map(|p| s(&p["name"])).filter(|n| !n.is_empty()).collect();
    if props.is_empty() {
        out.push((1, "程序核对：没有“桌上的东西”，贯穿的物件没有落到桌上".to_string()));
    } else if !props.iter().any(|p| endings.iter().any(|(_, t)| t.contains(p.as_str()))) {
        out.push((1, format!("程序核对：桌上的东西（{}）没有一件在结局里再出现", props.join("、"))));
    }
    // 6 结局落在画面上：最后一句不用总结词
    let bad: Vec<String> = endings
        .iter()
        .filter(|(_, t)| {
            let last = crate::ending::coda(t);
            ABSTRACT.iter().any(|w| last.contains(w))
        })
        .map(|(id, _)| id.clone())
        .collect();
    if !bad.is_empty() {
        out.push((6, format!("程序核对：结局 {} 的最后一句是总结，不是画面", bad.join("、"))));
    }
    // 7 短台词：超过 40 字的台词不超过三成
    let lines: Vec<usize> = doc["storylets"].as_array().into_iter().flatten().flat_map(|st| st["say"].as_array().cloned().unwrap_or_default()).map(|l| s(&l["text"]).chars().count()).collect();
    if !lines.is_empty() {
        let long = lines.iter().filter(|n| **n > 40).count();
        if long * 10 > lines.len() * 3 {
            out.push((7, format!("程序核对：{} 句台词里有 {long} 句超过 40 个字", lines.len())));
        }
    }
    out
}

/// 核对评审结果：编号、判断、依据是否真在原文里；再用程序能核对的几条把关。
pub fn verify(doc: &Value, v: &Value) -> Value {
    let all = norm(&texts(doc));
    let found = |ev: &str| !ev.is_empty() && norm(ev).chars().count() >= 4 && all.contains(&norm(ev));
    let checks = metrics(doc);
    let mut items = Vec::new();
    for (i, name) in RULES.iter().enumerate() {
        let it = v["items"].as_array().into_iter().flatten().find(|x| x["rule"].as_u64() == Some(i as u64 + 1));
        let Some(it) = it else {
            items.push(json!({ "rule": i + 1, "name": name, "verdict": "未评", "evidence": "", "fix": "" }));
            continue;
        };
        let mut verdict = it["verdict"].as_str().filter(|x| ["有", "弱", "缺"].contains(x)).unwrap_or("未评").to_string();
        let ev = it["evidence"].as_str().unwrap_or("").trim().to_string();
        let payoff = it["payoff"].as_str().unwrap_or("").trim().to_string();
        let ok = found(&ev);
        let mut note = String::new();
        if verdict != "缺" && !ok {
            verdict = "未核实".into(); // 说做到了，却拿不出原文
        }
        // 埋伏与回响：两处都要在原文里
        if i == 1 && verdict == "有" && !found(&payoff) {
            verdict = "未核实".into();
            note = "没有找到回响的原文".into();
        }
        // 会被记住的一句：得是一句短话
        if i == 7 && verdict == "有" && ev.chars().count() > 30 {
            verdict = "弱".into();
            note = "程序核对：给出的那一句太长，不像会被复述的话".into();
        }
        if let Some((_, why)) = checks.iter().find(|(n, _)| *n == i + 1) {
            if verdict == "有" {
                verdict = "弱".into();
            }
            note = why.clone();
        }
        items.push(json!({ "rule": i + 1, "name": name, "verdict": verdict, "evidence": if ok { ev } else { String::new() }, "payoff": if found(&payoff) { payoff } else { String::new() }, "fix": it["fix"].as_str().unwrap_or(""), "check": note }));
    }
    // 最值得先改：优先在没做到的里面挑；都做到了，才用评审挑的“最弱”
    let rank = |x: &Value| match x["verdict"].as_str() { Some("缺") => 0, Some("未核实") => 1, Some("弱") => 2, Some("未评") => 3, _ => 4 };
    let worst = items.iter().map(rank).min().unwrap_or(4);
    let pick = v["first"].as_u64().filter(|n| (1..=8).contains(n)).map(|n| n as usize);
    let first = match pick {
        Some(n) if rank(&items[n - 1]) == worst => n,
        _ => items.iter().position(|x| rank(x) == worst).map(|i| i + 1).unwrap_or(1),
    };
    let weakest: Vec<u64> = v["weakest"].as_array().into_iter().flatten().filter_map(Value::as_u64).filter(|n| (1..=8).contains(n)).take(2).collect();
    json!({ "items": items, "first": first, "weakest": weakest, "rules": crate::draft::CRAFT })
}

pub async fn review(llm: &Llm, doc: &Value) -> anyhow::Result<Value> {
    let prompt = format!("8 条写法：\n{}\n\n情景原文：\n{}\n\n请输出 json。", crate::draft::CRAFT, texts(doc));
    let v = llm.json_retry(SYSTEM, &prompt, 2500, Duration::from_secs(120)).await?;
    Ok(verify(doc, &v))
}

/// 给人看的一段文字。
pub fn summary(r: &Value) -> String {
    let mut out = Vec::new();
    for it in r["items"].as_array().into_iter().flatten() {
        let mut line = format!("{}. {}：{}", it["rule"], it["name"].as_str().unwrap_or(""), it["verdict"].as_str().unwrap_or(""));
        if let Some(e) = it["evidence"].as_str().filter(|x| !x.is_empty()) {
            line.push_str(&format!("（“{e}”）"));
        }
        if let Some(p) = it["payoff"].as_str().filter(|x| !x.is_empty()) {
            line.push_str(&format!(" → 回响（“{p}”）"));
        }
        if let Some(c) = it["check"].as_str().filter(|x| !x.is_empty()) {
            line.push_str(&format!("［{c}］"));
        }
        let weak = r["weakest"].as_array().is_some_and(|w| w.contains(&it["rule"]));
        if let Some(f) = it["fix"].as_str().filter(|x| !x.is_empty()) {
            if it["verdict"] != "有" || weak {
                line.push_str(&format!(" → {f}"));
            }
        }
        out.push(line);
    }
    if let Some(n) = r["first"].as_u64() {
        out.push(format!("最值得先改：第 {n} 条"));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_must_be_in_the_text() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let doc = serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap();
        let v = json!({ "items": [
            { "rule": 1, "verdict": "有", "evidence": "江禾的速写本里画满了海，她从没去过海边", "fix": "" },
            { "rule": 2, "verdict": "有", "evidence": "江禾在结局里拥抱了每一个人", "fix": "" },
            { "rule": 8, "verdict": "有", "evidence": "在海边拍合影的时候，苏晴说了一句“江禾的位置留着”，大家往两边挪了挪，中间空出一个人的地方。", "fix": "" },
            { "rule": 3, "verdict": "缺", "evidence": "", "fix": "给 C 加一句" },
            { "rule": 9, "verdict": "有", "evidence": "x", "fix": "" }
        ], "first": 3 });
        let r = verify(&doc, &v);
        let it = r["items"].as_array().unwrap();
        assert_eq!(it.len(), 8);
        assert_eq!(it[0]["verdict"], "有");
        assert_eq!(it[1]["verdict"], "未核实", "编出来的依据不算");
        assert_eq!(it[1]["evidence"], "");
        assert_eq!(it[2]["verdict"], "缺");
        assert_eq!(it[3]["verdict"], "未评");
        assert_eq!(it[7]["verdict"], "弱", "太长的不算会被记住的一句");
        assert_eq!(r["first"], 3, "缺的最先改");
        assert!(metrics(&doc).iter().all(|(n, _)| *n != 1), "速写本在结局里出现了");
        assert!(summary(&r).contains("未核实"));
    }
}
