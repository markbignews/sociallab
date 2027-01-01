//! 设定核对：说话的人此时知不知道这件事，有没有做自己“绝不会做”的事，前后说法是否打架。
//!
//! 能从“谁知道什么”直接推出来的，由程序查（facts_told，进静态检查）；
//! 台词里有没有说漏嘴，要读懂文字，由模型逐句指认，再由程序核实：
//! 引文必须逐字在那一句里，说话人必须真的没有途径知道那条信息。核实不了的不报。

use crate::expr;
use crate::llm::Llm;
use crate::scenario::{Effect, Scenario, Storylet, TargetKind};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Duration;

fn informs(effects: &[Effect], who: &str, fact: &str, present: bool) -> bool {
    effects.iter().any(|e| e.inform.as_ref().is_some_and(|i| i.fact == fact && i.to.iter().any(|t| t == who || t == "all" || (present && t == "present"))))
}

fn here(s: &Storylet, sc: &Scenario, who: &str) -> bool {
    s.target.as_deref() == Some(who) || s.to.as_deref() == Some(who) || sc.card(&s.card).is_some_and(|c| c.scope == crate::scenario::Scope::Public)
}

/// 条件成立时，who 一定知道 fact 吗（只认能推出来的）。
fn implied(sc: &Scenario, when: &Option<String>, who: &str, fact: &str) -> bool {
    let mut ps = Vec::new();
    if let Some(e) = when.as_deref().and_then(|c| expr::parse(c).ok()) {
        expr::paths(&e, &mut ps);
    }
    ps.iter().any(|p| match p.as_slice() {
        [k, w, f] => k == "knows" && w == who && f == fact,
        [k, x] if k == "flag" || k == "seen" => {
            let set: Vec<&Storylet> = sc.storylets.iter().filter(|s| if k == "seen" { &s.id == x } else { s.effects.iter().any(|e| e.flag.as_deref() == Some(x)) }).collect();
            !set.is_empty() && set.iter().all(|s| informs(&s.effects, who, fact, here(s, sc, who)) || s.target.as_deref() == Some(fact) && here(s, sc, who))
        }
        _ => false,
    })
}

/// 说这句话时，who 有没有依据知道 fact。
fn can_know(sc: &Scenario, who: &str, fact: &str, when: &Option<String>, effects: &[Effect], about: Option<&str>) -> bool {
    sc.fact(fact).is_some_and(|f| f.known_by.iter().any(|p| p == who))
        || about == Some(fact) // 玩家正在说的就是这件事
        || sc.nodes.iter().any(|n| informs(&n.effects, who, fact, true) || n.presentations.iter().any(|p| informs(&p.effects, who, fact, true))) // 关键节点会让大家知道
        || implied(sc, when, who, fact)
        // 这一步由别人或旁白带出来、同时也告诉了他。只告诉在场者不算：那可能正是他自己说的
        || informs(effects, who, fact, false)
}

/// 原有的信息里，后来被加成“一开始就知道”的人：（信息，谁）。
pub fn early(before: &Value, after: &Value) -> Vec<(String, String)> {
    let list = |f: &Value| f["known_by"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>();
    let mut out = Vec::new();
    for f in after["facts"].as_array().into_iter().flatten() {
        let Some(old) = before["facts"].as_array().into_iter().flatten().find(|o| o["id"] == f["id"]) else { continue };
        let had = list(old);
        out.extend(list(f).into_iter().filter(|w| !had.contains(w)).map(|w| (f["id"].as_str().unwrap_or("").to_string(), w)));
    }
    out
}

/// 故事里有一步专门让他得知这件事，他就不能一开始就知道。这样的改动退回去。
pub fn keep_late(before: &Value, after: &mut Value, log: &mut Vec<String>) {
    fn tells(v: &Value, fact: &str, who: &str) -> bool {
        match v {
            Value::Object(o) => o.get("inform").is_some_and(|i| i["fact"] == fact && i["to"].as_array().is_some_and(|t| t.iter().any(|x| x == who))) || o.values().any(|x| tells(x, fact, who)),
            Value::Array(a) => a.iter().any(|x| tells(x, fact, who)),
            _ => false,
        }
    }
    for (fact, who) in early(before, after) {
        if !tells(after, &fact, &who) {
            continue;
        }
        for f in after["facts"].as_array_mut().into_iter().flatten().filter(|f| f["id"] == fact.as_str()) {
            if let Some(a) = f["known_by"].as_array_mut() {
                a.retain(|x| x != who.as_str());
            }
        }
        log.push(format!("{who} 是在故事里才得知 {fact} 的，没有改成一开始就知道"));
    }
}

/// 程序能直接推出来的矛盾：这个人把一件他自己不知道的事告诉了玩家。
pub fn facts_told(sc: &Scenario) -> Vec<String> {
    let name = |id: &str| sc.role(id).map_or(id.to_string(), |r| r.name.clone());
    let text = |id: &str| sc.fact(id).map_or(id.to_string(), |f| f.text.clone());
    let mut out = Vec::new();
    for s in &sc.storylets {
        // 只看私下、只有他一个人开口的：旁白带出来的（看到本子、捡到纸条）不算他说的
        let card = sc.card(&s.card);
        if s.say.is_empty() || !card.is_some_and(|c| c.target == TargetKind::Role && c.scope == crate::scenario::Scope::Private) {
            continue;
        }
        let Some(who) = s.target.as_deref().filter(|t| s.say.iter().all(|l| l.role == *t)) else { continue };
        for f in s.effects.iter().filter_map(|e| e.inform.as_ref()).filter(|i| i.to.iter().any(|t| t == "player" || t == "present" || t == "all")).map(|i| i.fact.as_str()) {
            if s.narrate.is_none() && !can_know(sc, who, f, &s.when, &[], None) {
                out.push(format!("设定：事件素材 {} 里{}告诉玩家“{}”（{f}），可{}自己没有途径知道这件事。换一个知道的人来说；或者在这之前让别人告诉他（那条素材加 inform，to 写 {who}），这一条用 when: knows.{who}.{f} 接在后面", s.id, name(who), text(f), name(who)));
            }
        }
    }
    for m in &sc.musts {
        let Some(b) = &m.bring else { continue };
        for f in b.effects.iter().filter_map(|e| e.inform.as_ref()).map(|i| i.fact.as_str()) {
            if !can_know(sc, &b.by, f, &None, &[], None) {
                out.push(format!("设定：必经体验 {} 的兜底场面由{}带来“{}”（{f}），可这个人没有途径知道这件事。换一个知道的人来", m.id, name(&b.by), text(f)));
            }
        }
    }
    out
}

const HOLLOW: &str = "你是剧本核对员。每条“必经体验”是学生一定要经历的一件事；下面列出剧本里算作“经历过”的素材，和学生在那条素材里实际看到的全部文字。\
逐条判断：只看这段文字，学生有没有真的经历到那件事，或者它的一个明确部分？\
delivers 为 true：文字里说出了、演出了那件事，哪怕很短、很含蓄。核心的事有了就算，附带的说法（比如“而且不能往外说”“得决定怎么办”）没提到不算缺。\
delivers 为 false：文字讲的是别的事，只是同一个人物或同一个话题，学生看完并不知道、也没碰到那件事。\
只输出 json：{\"items\": [{\"n\": 编号, \"reason\": 十几个字的理由, \"delivers\": true 或 false}]}";

/// 每条必经体验靠哪些素材算“经历过”。
pub fn must_sources(sc: &Scenario) -> BTreeSet<(String, String)> {
    sc.musts.iter().flat_map(|m| crate::musts::providers(sc, &m.when).into_iter().map(|s| (m.id.clone(), s.id.clone()))).collect()
}

/// 算作“经历过”、文字里却没有那件事的素材：条件没有放宽，标记却挂到了不相干的地方。
/// 只核 only 里的；两遍都这样认为才报。没跑成返回 None。
pub async fn hollow(llm: &Llm, sc: &Scenario, only: &BTreeSet<(String, String)>) -> Option<Vec<Value>> {
    let pairs: Vec<_> = only.iter().filter_map(|(m, s)| Some((sc.musts.iter().find(|x| &x.id == m)?, sc.storylets.iter().find(|x| &x.id == s)?))).collect();
    if pairs.is_empty() {
        return Some(vec![]);
    }
    let text = |s: &Storylet| s.narrate.iter().cloned().chain(s.say.iter().map(|l| format!("{}：“{}”", sc.role(&l.role).map_or(l.role.as_str(), |r| r.name.as_str()), l.text))).collect::<Vec<_>>().join(" ");
    let item = |i: usize, (m, s): &(&crate::scenario::Must, &Storylet)| {
        let act = sc.card(&s.card).map_or("", |c| c.name.as_str());
        let about = s.target.as_deref().and_then(|t| sc.role(t).map(|r| r.name.clone()).or(sc.fact(t).map(|f| f.text.clone()))).unwrap_or_default();
        format!("{}. 必经体验：{}\n   学生做的：{act} {about}\n   看到的：{}", i + 1, m.text, text(s))
    };
    let ask = |ns: &[usize]| format!("背景：{}\n\n{}\n\n请输出 json。", sc.conflict, ns.iter().enumerate().map(|(i, n)| item(i, &pairs[*n])).collect::<Vec<_>>().join("\n"));
    let no = |v: &Value| -> Vec<(u64, String)> { v["items"].as_array().into_iter().flatten().filter(|x| x["delivers"] == false).filter_map(|x| Some((x["n"].as_u64()?, x["reason"].as_str().unwrap_or("").to_string()))).collect() };
    let all: Vec<usize> = (0..pairs.len()).collect();
    let first = no(&llm.json_again(HOLLOW, &ask(&all), 4000, Duration::from_secs(120)).await.ok()?);
    let named: Vec<usize> = all.into_iter().filter(|i| first.iter().any(|(n, _)| *n as usize == i + 1)).collect();
    if named.is_empty() {
        return Some(vec![]);
    }
    let again = no(&llm.json_again(HOLLOW, &ask(&named), 4000, Duration::from_secs(120)).await.ok()?);
    Some(again.into_iter().filter_map(|(n, why)| {
        let (m, s) = pairs.get(*named.get((n as usize).wrapping_sub(1))?)?;
        Some(json!({ "must": m.id, "storylet": s.id, "at": format!("事件素材 {}", s.id), "who": "", "kind": "算作经历过，却没有演出那件事", "quote": text(s), "basis": format!("必经体验 {}：{}", m.id, m.text), "why": why }))
    }).collect())
}

/// 有人开口的一句话，连同它的出处。
struct Said {
    at: String,
    who: String,
    text: String,
    when: Option<String>,
    effects: Vec<Effect>,
    about: Option<String>,
}

fn lines(sc: &Scenario) -> Vec<Said> {
    let mut out = Vec::new();
    for s in &sc.storylets {
        let about = sc.card(&s.card).filter(|c| c.target == TargetKind::Fact).and(s.target.clone());
        for l in &s.say {
            out.push(Said { at: format!("事件素材 {}", s.id), who: l.role.clone(), text: l.text.clone(), when: s.when.clone(), effects: s.effects.clone(), about: about.clone() });
        }
    }
    for n in &sc.nodes {
        for p in &n.presentations {
            out.push(Said { at: format!("节点 {}", n.id), who: p.by.clone(), text: p.text.clone(), when: p.when.clone(), effects: n.effects.iter().chain(&p.effects).cloned().collect(), about: None });
        }
    }
    for p in &sc.promises {
        for (k, t, when) in [("做到", &p.kept, &p.when), ("没做到", &p.broken, &p.when), ("来不及", &p.late, &p.void)] {
            if !t.is_empty() {
                out.push(Said { at: format!("约定 {} {k}之后", p.id), who: p.to.clone(), text: t.clone(), when: when.clone(), effects: vec![], about: None });
            }
        }
    }
    for m in &sc.musts {
        if let Some(b) = &m.bring {
            out.push(Said { at: format!("必经体验 {} 的兜底场面", m.id), who: b.by.clone(), text: b.text.clone(), when: None, effects: vec![], about: None });
        }
    }
    out
}

const PLEDGE: &str = "你是剧本核对员。学生在故事里可以答应别人一件事，后来做没做到，程序看学生出了哪张行动卡，再放出对应的一小段文字。逐条核对：\
action：列出的行动并不是答应的那件事（答应的是 A，行动做的是 B；或者做了那个行动，别人也不会认为他履行或违背了这件事）；\
result：某一段文字说了一件换一种玩法就不一定成立的事。程序放出文字时只知道“做到了 / 没做到 / 来不及”这一点，除此之外，\
断定学生还做了什么（“你直接去问别人了？”）、别人后来做了什么（“她已经自己去问过了”）、关键场面或结局的结果，都算；来不及的文字写得像已经做到了，或者没做到的文字写得像做到了，也算；\
preach：文字在说教、责备学生，或点明道理；\
odd：“你答应过某某：……”读不通，或者那个人根本没有理由在意这件事。\
那个人表现出失望、松一口气、收起东西这类反应是应该有的，不算问题；来不及的文字提到标出来的“来不及的原因”，不算。拿不准就算没问题。\
只输出 json：{\"items\": [{\"n\": 编号, \"reason\": 二十几个字的判断, \"problem\": null 或 \"action\" / \"result\" / \"preach\" / \"odd\"}]}";

/// 约定的行动和文字对不对得上。只核 only 里的。没跑成返回 None。
/// `strict`：刚生成的，重写一次很便宜，两遍里有一遍认为不对就报；作者的稿子要两遍都这样认为才报。
pub async fn pledges(llm: &Llm, sc: &Scenario, only: &BTreeSet<String>, strict: bool) -> Option<Vec<Value>> {
    let ps: Vec<_> = sc.promises.iter().filter(|p| only.contains(&p.id)).collect();
    if ps.is_empty() {
        return Some(vec![]);
    }
    let name = |id: &str| sc.role(id).map(|r| r.name.clone()).or(sc.fact(id).map(|f| format!("“{}”", f.text))).unwrap_or_default();
    let acts = |ms: &[crate::scenario::Match]| {
        ms.iter()
            .map(|m| format!("{}{}{}", sc.card(&m.card).map_or("", |c| c.name.as_str()), m.target.as_deref().map(|t| format!(" {}", name(t))).unwrap_or_default(), m.to.as_deref().map(|t| format!("，告诉{}", name(t))).unwrap_or_default()))
            .collect::<Vec<_>>()
            .join("；或 ")
    };
    let item = |i: usize, p: &crate::scenario::PromiseDef| {
        let how = if p.keep.is_empty() { "答应的是不做某事，违背它的行动程序已经列好，不用核对行动，只看文字".to_string() } else { format!("做了就算做到的行动：{}", acts(&p.keep)) };
        let late = if p.late.is_empty() { String::new() } else { {
            let why = p.void.as_deref().map(|v| sc.nodes.iter().find(|n| v.contains(&format!("node.{}", n.id))).map_or(v.to_string(), |n| format!("“{}”已经发生", n.purpose))).unwrap_or_else(|| "一直没有机会做".into());
            format!("\n   来不及（原因：{why}）时看到：{}", p.late)
        } };
        format!("{}. 你答应过{}：{}\n   {how}\n   做到之后看到：{}\n   没做到时看到：{}{late}", i + 1, name(&p.to), p.text, p.kept, p.broken)
    };
    let scenes: Vec<String> = sc.nodes.iter().map(|n| format!("- {}（可能的结果：{}）", n.purpose, n.landings.iter().map(|l| l.label.as_str()).collect::<Vec<_>>().join(" / "))).collect();
    let ends: Vec<&str> = sc.endings.iter().map(|e| e.label.as_str()).collect();
    let head = format!("背景：{}\n关键场面：\n{}\n结局：{}\n", sc.conflict, scenes.join("\n"), ends.join(" / "));
    let ask = |ns: &[usize]| format!("{head}\n{}\n\n请输出 json。", ns.iter().enumerate().map(|(i, n)| item(i, ps[*n])).collect::<Vec<_>>().join("\n"));
    let kind = |k: &str| match k {
        "action" => Some("行动和答应的事不是一回事"),
        "result" => Some("文字替别的事下了结论"),
        "preach" => Some("文字在说教或责备"),
        "odd" => Some("这件事读不通"),
        _ => None,
    };
    // ns 是这次问的那几条，编号从 1 起
    let bad = |v: &Value, ns: &[usize]| -> Vec<(usize, &'static str, String)> {
        v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| x["problem"] != "action" || x["n"].as_u64().and_then(|n| ns.get((n as usize).wrapping_sub(1))).is_some_and(|i| !ps[*i].keep.is_empty()))
            .filter_map(|x| Some((x["n"].as_u64()? as usize, kind(x["problem"].as_str()?)?, x["reason"].as_str().unwrap_or("").to_string())))
            .collect()
    };
    let all: Vec<usize> = (0..ps.len()).collect();
    let first = bad(&llm.json_again(PLEDGE, &ask(&all), 3000, Duration::from_secs(120)).await.ok()?, &all);
    let named: Vec<usize> = all.iter().copied().filter(|i| strict || first.iter().any(|(n, ..)| *n == i + 1)).collect();
    if named.is_empty() {
        return Some(vec![]);
    }
    let mut again = bad(&llm.json_again(PLEDGE, &ask(&named), 3000, Duration::from_secs(120)).await.ok()?, &named);
    if strict {
        again.extend(first.into_iter().filter(|(n, ..)| !again.iter().any(|(m, ..)| m == n)).collect::<Vec<_>>());
    }
    Some(again.into_iter().filter_map(|(n, kind, why)| {
        let p = ps[*named.get(n.wrapping_sub(1))?];
        Some(json!({ "promise": p.id, "at": format!("约定 {}", p.id), "who": "", "kind": kind, "quote": p.text, "basis": format!("你答应过{}：{}", name(&p.to), p.text), "why": why }))
    }).collect())
}

/// 初审跑两遍取并集：单遍会随机漏，多出来的误报由复核去掉。
const PASSES: usize = 2;

const ONE: &str = "你是剧本的设定核对员，只找矛盾，不评价好坏，不改写。这次只核对一个人说的话。给你他“不知道的事”、他“绝不会做的事”，和他在剧本里说的每一句。\
逐句对照，只报两种：\
knowledge：这句话说出了一件他不知道的事。明说算；话里的意思只有知道那件事（或亲眼见过那样东西）才说得出来，也算。只是提问、猜测、否认、应付，或者听玩家刚说完之后的反应，不算；说得很笼统、不知道那件事的人也会这么说的，不算。\
never：这句话做了他绝不会做的事。\
先在 checks 里给每一句写几个字的判断，再把有问题的写进 issues；没有就输出空列表。\
只输出 json：{\"checks\": [\"编号：几个字\"], \"issues\": [{\"line\": 句子编号, \"kind\": \"knowledge|never\", \"quote\": 这句话里出问题的原文（逐字）, \"fact\": knowledge 时写那件事的 id, \"never\": never 时逐字抄那一条, \"why\": 一句话说明}]}";

const CLASH: &str = "你是剧本的设定核对员，只找前后矛盾，不评价好坏，不改写。先看“不能改变的设定”，再逐句对照：有没有哪句话和设定、或和另一句话说法相反，不可能同时成立（时间、地点、人数、谁做了什么）。\
设定和信息写的是开局时的状态：后来说出来了、改了、做完了，不算矛盾。撒谎、嘴硬、装不知道、故意瞒着不算；人物改变主意不算；条件不同的两种走向各说各的不算；玩家做了不同选择后的不同结果不算。拿不准就不报，没有就输出空列表。\
只输出 json：{\"issues\": [{\"line\": 句子编号, \"kind\": \"contradiction\", \"quote\": 这句话里出问题的原文（逐字）, \"other\": 逐字抄与它打架的那条设定或那句话，不带编号, \"why\": 一句话说明}]}";

fn line(i: usize, l: &Said) -> String {
    let when = l.when.as_deref().map(|w| format!("（条件 {w}）")).unwrap_or_default();
    let about = l.about.as_deref().map(|a| format!("（玩家刚说了 {a}）")).unwrap_or_default();
    format!("{} {}{when}{about}：{}", i + 1, l.who, l.text)
}

/// 一个人的核对单。没有开过口、或没有可对照的，就不用核。
fn sheet(sc: &Scenario, ls: &[Said], who: &str) -> Option<String> {
    let r = sc.role(who)?;
    let said: Vec<String> = ls.iter().enumerate().filter(|(_, l)| l.who == who).map(|(i, l)| line(i, l)).collect();
    let no: Vec<String> = sc.facts.iter().filter(|f| !can_know(sc, who, &f.id, &None, &[], None)).map(|f| format!("- {}：{}", f.id, f.text)).collect();
    let yes: Vec<String> = sc.facts.iter().filter(|f| can_know(sc, who, &f.id, &None, &[], None)).map(|f| format!("- {}", f.text)).collect();
    if said.is_empty() || (no.is_empty() && r.never.is_empty()) {
        return None;
    }
    Some(format!("背景：{}\n这个人：{}，{}\n\n他知道的事（说出来没问题）：\n{}\n\n他不知道的事：\n{}\n\n他绝不会做的事：{}\n\n他说的话：\n{}", sc.conflict, r.name, r.title, yes.join("\n"), no.join("\n"), if r.never.is_empty() { "（没写）".into() } else { r.never.join("；") }, said.join("\n")))
}

fn clash_sheet(sc: &Scenario, ls: &[Said]) -> String {
    let known: Vec<String> = sc.anchors.iter().cloned().chain(sc.facts.iter().filter(|f| f.kind == crate::scenario::FactKind::Fact).map(|f| f.text.clone())).collect();
    format!("背景：{}\n\n不能改变的设定：\n{}\n\n台词：\n{}", sc.conflict, known.join("\n"), ls.iter().enumerate().map(|(i, l)| line(i, l)).collect::<Vec<_>>().join("\n"))
}

const AGAIN: &str = "你是复核员。下面每一条是初审指出的剧本矛盾，有真有假，逐条独立判断 keep。\
引文里有的是旁白在写动作和画面，不是这个人说的话，这种一律 keep 为 false。\
“说出了不该知道的事”：已经确认说话人没有途径知道“那件事”，你只判断那句话有没有把它说出来。说出其中一部分、或说自己亲眼见过其中的东西（本子、名单、消息），就是说出来了，keep 为 true；\
那句话讲的其实是另一件事，或者不知道那件事的人也会很自然地这么说，keep 为 false。\
“做了绝不会做的事”：那句话就是在做那件事，keep 为 true；只是沾边，keep 为 false。\
“前后说法打架”：两边说的是同一件事，而且不可能同时为真（比如时间、地点改了），keep 为 true；能同时成立、只是详略不同、其中一句是在提问，或者是人物在撒谎、嘴硬、装不知道，或者设定写的是开局状态、后来才变的，keep 为 false。\
只输出 json：{\"items\": [{\"n\": 编号, \"reason\": 十几个字的理由, \"keep\": true 或 false}]}";

/// 独立复核一遍，只留站得住的。复核没跑成时全部保留。
async fn confirm(llm: &Llm, issues: Vec<Value>, dropped: &mut Vec<Value>) -> Vec<Value> {
    if issues.is_empty() {
        return issues;
    }
    let list: Vec<String> = issues.iter().enumerate().map(|(i, x)| format!("{}. 类型：{}。{}说：“{}”。对照：{}", i + 1, x["kind"].as_str().unwrap_or(""), x["who"].as_str().unwrap_or(""), x["line"].as_str().unwrap_or(""), x["against"].as_str().unwrap_or(""))).collect();
    let Ok(v) = llm.json_again(AGAIN, &format!("{}\n\n请输出 json。", list.join("\n")), 2000, Duration::from_secs(90)).await else { return issues };
    let no: Vec<u64> = v["items"].as_array().into_iter().flatten().filter(|x| x["keep"] == false).filter_map(|x| x["n"].as_u64()).collect();
    let (mut keep, mut i) = (Vec::new(), 0);
    for x in issues {
        i += 1;
        if no.contains(&i) { dropped.push(x) } else { keep.push(x) }
    }
    keep
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// 核实模型指认的矛盾。返回（站得住的，核实不了的）。
fn verify(sc: &Scenario, ls: &[Said], v: &Value) -> (Vec<Value>, Vec<Value>) {
    let name = |id: &str| sc.role(id).map_or(id.to_string(), |r| r.name.clone());
    let (mut ok, mut dropped) = (Vec::new(), Vec::new());
    for it in v["issues"].as_array().into_iter().flatten() {
        let s = |k: &str| it[k].as_str().unwrap_or("").trim().to_string();
        let found = it["line"].as_u64().and_then(|n| ls.get((n as usize).wrapping_sub(1))).filter(|l| {
            let q = norm(&s("quote"));
            q.chars().count() >= 2 && norm(&l.text).contains(&q)
        });
        let Some(l) = found else {
            dropped.push(it.clone());
            continue;
        };
        let basis = match s("kind").as_str() {
            "knowledge" => sc.fact(&s("fact")).filter(|f| !can_know(sc, &l.who, &f.id, &l.when, &l.effects, l.about.as_deref())).map(|f| ("说出了不该知道的事", format!("那件事是“{}”", f.text), format!("{}一开始不知道“{}”，这里也看不出是从哪知道的", name(&l.who), f.text))),
            "never" => {
                let n = norm(&s("never"));
                sc.role(&l.who).and_then(|r| r.never.iter().find(|x| !n.is_empty() && norm(x) == n)).map(|x| ("做了绝不会做的事", format!("绝不会：{x}"), format!("{}绝不会：{x}", name(&l.who))))
            }
            "contradiction" => {
                let o = norm(&s("other"));
                // 两句话之间：只有都不带条件、又不是节点的不同走向，才一定会在同一局里同时出现
                let always = |x: &Said| x.when.is_none() && !x.at.starts_with("节点");
                let src = ls.iter().filter(|x| !std::ptr::eq(*x, l) && always(x) && always(l)).map(|x| (x.at.clone(), x.text.clone())).chain(sc.anchors.iter().map(|a| ("设定".to_string(), a.clone()))).chain(sc.facts.iter().filter(|f| f.kind == crate::scenario::FactKind::Fact).map(|f| (format!("信息 {}", f.id), f.text.clone()))).chain([("核心冲突".to_string(), sc.conflict.clone())]);
                src.into_iter().find(|(_, t)| o.chars().count() >= 4 && norm(t).contains(&o)).map(|(at, t)| ("前后说法打架", format!("{at}“{t}”"), format!("{at}：“{t}”")))
            }
            _ => None,
        };
        match basis {
            Some((kind, against, basis)) => ok.push(json!({ "at": l.at, "line": l.text, "against": against, "who": name(&l.who), "kind": kind, "quote": s("quote"), "basis": basis, "why": s("why") })),
            None => dropped.push(it.clone()),
        }
    }
    (ok, dropped)
}

/// 完整核对：程序推得出的 + 模型指认且核实过的。只提醒，不改。
///
/// `proven`：必经体验的素材刚核过，不重复核。
pub async fn audit(llm: &Llm, doc: &Value, proven: bool) -> anyhow::Result<Value> {
    let sc: Scenario = serde_json::from_value(doc.clone())?;
    let ls = lines(&sc);
    // 每个人单独核一遍，前后矛盾另核一遍：一次只对照一张清单，不容易漏
    let wait = Duration::from_secs(120);
    let sheets: Vec<String> = sc.roles.iter().filter_map(|r| sheet(&sc, &ls, &r.id)).collect();
    let clash = clash_sheet(&sc, &ls);
    let mut replies = Vec::new();
    for _ in 0..PASSES {
        // 一遍之内并行，两遍之间先后：第二遍的输入能整段命中缓存
        let asks = sheets.iter().map(|t| (ONE, t)).chain([(CLASH, &clash)]).map(|(sys, t)| async move { llm.json_again(sys, &format!("{t}\n\n请输出 json。"), 3000, wait).await });
        replies.extend(futures_util::future::join_all(asks).await);
    }
    let (mut issues, mut dropped, mut failed) = (Vec::new(), Vec::new(), 0);
    for r in replies {
        match r {
            Ok(v) => {
                let (a, b) = verify(&sc, &ls, &v);
                issues.extend(a);
                dropped.extend(b);
            }
            Err(_) => failed += 1,
        }
    }
    if failed >= (sheets.len() + 1) * PASSES {
        anyhow::bail!("模型没有返回结果");
    }
    // 两遍里说的是同一句、同一类，只留一条
    let mut seen = BTreeSet::new();
    issues.retain(|x| seen.insert((x["at"].to_string(), x["line"].to_string(), x["kind"].to_string())));
    let mut issues = confirm(llm, issues, &mut dropped).await;
    match if proven { Some(vec![]) } else { hollow(llm, &sc, &must_sources(&sc)).await } {
        Some(v) => issues.extend(v),
        None => failed += 1,
    }
    match pledges(llm, &sc, &sc.promises.iter().map(|p| p.id.clone()).collect(), false).await {
        Some(v) => issues.extend(v),
        None => failed += 1,
    }
    Ok(json!({ "certain": facts_told(&sc), "issues": issues, "unverified": dropped, "calls_failed": failed, "lines": ls.len(), "must_sources": must_sources(&sc).len(), "note": "issues 是读台词得出的，可能有误报；改之前先看原文，拿不准就问作者" }))
}

pub fn summary(r: &Value) -> Vec<String> {
    let failed = r["calls_failed"].as_u64().unwrap_or(0);
    let mut out: Vec<String> = r["certain"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    for i in r["issues"].as_array().into_iter().flatten() {
        let s = |k: &str| i[k].as_str().unwrap_or("");
        out.push(format!("{}，{}{}：“{}”。依据：{}。{}", s("at"), s("who"), s("kind"), s("quote"), s("basis"), s("why")));
    }
    if failed > 0 {
        out.push(format!("有 {failed} 路核对没跑成，这次不完整，可以再核一次"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::load_file;

    fn load(f: &str) -> Scenario {
        load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../scenarios/{f}.yaml"))).unwrap()
    }

    #[test]
    fn learning_later_is_not_turned_into_knowing_from_the_start() {
        let old = serde_json::json!({ "facts": [{ "id": "f", "known_by": ["A"] }], "storylets": [] });
        let mut new = serde_json::json!({ "facts": [{ "id": "f", "known_by": ["A", "B", "C"] }, { "id": "g", "known_by": ["B"] }], "storylets": [{ "effects": [{ "inform": { "fact": "f", "to": ["B"] } }] }] });
        assert_eq!(early(&old, &new), vec![("f".to_string(), "B".to_string()), ("f".into(), "C".into())]);
        keep_late(&old, &mut new, &mut Vec::new());
        assert_eq!(new["facts"][0]["known_by"], serde_json::json!(["A", "C"]), "只退回故事里才得知的那个人");
    }

    #[test]
    fn someone_telling_what_they_do_not_know_is_caught() {
        for f in ["grad_trip", "campus_fair"] {
            assert_eq!(facts_told(&load(f)), Vec::<String>::new(), "{f} 里没有这种矛盾");
        }
        let mut sc = load("grad_trip");
        sc.facts.iter_mut().find(|f| f.id == "parents_ok").unwrap().known_by.retain(|p| p != "D");
        let e = facts_told(&sc);
        assert!(e.len() == 1 && e[0].contains("ask_d_parents") && e[0].contains("周晚自己没有途径"), "{e:?}");
    }

    #[test]
    fn claims_are_only_kept_when_the_records_back_them() {
        let mut sc = load("grad_trip");
        // 之前助手真写出来过的一句：周晚不知道小群，也没看过房间表
        sc.storylets.iter_mut().find(|s| s.id == "call_d").unwrap().say[0].text = "……那名单，我看到了。我没说。".into();
        let ls = lines(&sc);
        let at = |id: &str| ls.iter().position(|l| l.at == format!("事件素材 {id}")).unwrap() + 1;
        let v = json!({ "issues": [
            { "line": at("call_d"), "kind": "knowledge", "fact": "parents_ok", "quote": "那名单，我看到了" },   // 她本来就知道
            { "line": at("call_d"), "kind": "knowledge", "fact": "jiang_saw", "quote": "那名单，我看到了" },     // 站得住
            { "line": at("call_d"), "kind": "knowledge", "fact": "jiang_saw", "quote": "我都看见你们的小群了" }, // 引文是编的
            { "line": at("tell_saw_a"), "kind": "knowledge", "fact": "jiang_saw", "quote": "她看到了" },        // 玩家刚告诉她
            { "line": at("ask_a_first"), "kind": "contradiction", "quote": "正好二十九个人", "other": "最终名单我今晚十点交，就按现在这样了" }, // 不同走向
            { "line": at("ask_c_first"), "kind": "never", "never": "这一条并不存在", "quote": "早排好了啊" }
        ] });
        let (ok, dropped) = verify(&sc, &ls, &v);
        assert_eq!((ok.len(), dropped.len()), (1, 5), "{ok:?}");
        assert!(ok[0]["basis"].as_str().unwrap().contains("周晚一开始不知道"));
    }
}
