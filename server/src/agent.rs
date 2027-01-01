//! 作者助手：像编程助手那样在一个循环里读、改、检查、试走情景，拿不准或该由作者决定的事就停下来问。
//!
//! 每一步模型输出一个 JSON：{"say": 给作者的一句话（可空）, "tool": 工具名, "args": {...}}。
//! 工具：outline / read / edit / check / walk / draft / ask / done。ask 和 done 会结束本轮，把控制权交回作者。
//! 情景始终是作者编辑器里那份未保存的内容；助手的修改回到编辑器，由作者决定是否保存，也可以整轮撤销。
//! 发给模型的只有情景内容和作者在对话里写的话。

use crate::draft;
use crate::engine::{self, ActionReq};
use crate::llm::Llm;
use crate::scenario::Scenario;
use crate::scenario::{bounds, Stage, Topic};
use serde_json::{json, Value};
use std::time::Duration;

/// 一轮里最多走几步工具，防止原地打转。
pub const MAX_STEPS: usize = 24;
const RESULT_CHARS: usize = 9000;
/// 往来记录超过这么长就收短一次。
const HISTORY_CHARS: usize = 60_000;

#[derive(Default)]
pub struct Session {
    /// 与模型的往来记录（user / assistant）。
    pub msgs: Vec<Value>,
    pub doc: Value,
    /// 问过作者的问题和作者的回答（程序据此拦下重复的问题）。
    pub asked: Vec<(String, String)>,
    /// 上一轮停下来问的问题，等作者这一轮的回答。
    pub pending: Option<String>,
}

impl Session {
    pub fn new() -> Self {
        Self { doc: Value::Null, ..Default::default() }
    }
}

/// 一轮的结果，交给作者工具界面。
#[derive(Default, serde::Serialize)]
pub struct Turn {
    /// 过程记录：{kind: say / tool / result / note, text}
    pub log: Vec<Value>,
    /// 助手要问作者的问题（本轮因此停下）。
    pub question: Option<Value>,
    pub done: Option<String>,
    pub changed: bool,
}

fn system() -> String {
    format!(
        "你是“YUYU Social Lab”情景作者的写作助手，工作方式像编程助手：先了解现状，再动手，改完一定检查，用检查和模拟结果说话。\n\
每一步只输出一个 JSON：{{\"say\": \"给作者的一句话，可为空\", \"tool\": \"工具名\", \"args\": {{...}}}}。\n\
工具：\n\
- outline {{}}：各部分有哪些条目（id 和名字）。\n\
- read {{\"section\": \"meta|roles|facts|cards|storylets|nodes|endings|props|survey|open_items|acts|musts|promises\", \"ids\": [可选，只看这几条]}}：读完整内容。\n\
- edit {{\"upsert\": {{\"storylets\": [条目]}}, \"remove\": {{\"storylets\": [id]}}, \"set\": {{\"title\": 新值}}}}：修改。upsert 按 id 合并到原条目（只写要改的字段，写 null 删除字段），没有同 id 就新增（新条目要写全）。改完程序会自动检查和模拟，结果附在返回里。\n\
- why {{}}：诊断结局：每个结局的条件、条件里每一小句在模拟章末成立的比例、条件成立却被前面结局抢走的比例。调结局难易时先用它找瓶颈。\n\
- check {{}}：格式校验 + 静态检查 + 模拟（结局分布和需要处理的问题）；有 Pro 内容时附上规则版 Pro 的统计。\n\
- review {{}}：请另一位编辑对照 8 条写法逐条评审（有 / 弱 / 缺，附原文依据和改法）。作者要“更有意思、更打动人”，或写完一版想看看质量时先用它。\n\
- canon {{}}：设定核对：有没有人说出自己不该知道的事、做了“绝不会做”的事、前后说法打架。新写或改了台词之后、done 之前用一次。结果可能有误报：先看原文，确实矛盾再改，拿不准就问作者。\n\
- pro {{}}：规则版 Pro 跑几百局：结局分布、每件人物行动发生的比例、信息被私下传开的比例、有人来找主角的比例。调 Pro 字段后用。\n\
- walk {{\"steps\": [{{\"card\": \"ask_private\", \"target\": \"B\"}}, {{\"finish\": true}}, ...]}}：按指定玩法从头走一遍，看到学生会看到的台词和结局。用来确认“学生这样做会发生什么”。\n\
- equip {{\"tier\": \"standard 或 pro\"}}：把现有情景补成这个版本（只填空白，不改已有内容）。\n\
- draft {{\"premise\": \"整理好的设想\", \"tier\": \"lite / standard / pro\", \"stage\": \"k12 / college\", \"topics\": [可选，作者明确要写恋爱时 \"romance\"，明确要写性教育时 \"sex_ed\"，后者只用于大学]}}（作者没说要哪个版本、给中学还是大学用，就先 ask；没提题材就留空）：从零写一份完整初稿（耗时一两分钟）。只能在空白情景上用；作者要新写情景时，先用 ask 把关键设定问清楚（一次问一个），再把答案整理进 premise。\n\
- ask {{\"question\": \"问题\", \"options\": [可选，2 到 4 个简短选项]}}：问作者，然后停下等回答。\n\
- done {{\"summary\": \"为什么这样改、检查结果如何、还有什么没解决\"}}：本轮结束。程序会自动在后面附上实际改动清单和结局变化，不用逐条罗列改动。还有格式问题时 done 会被退回一次。\n\
只做作者这次要求的事。途中发现别的问题（比如某条素材从不出现），不要顺手去修，在 done 的 summary 里列出来，问作者要不要处理。\n\
upsert 一个数组字段（effects、say、landings 等）会整体替换它：要保留原有的项，就把原有的项一起写上。\n\
什么时候问：涉及人物性格、关系、秘密、结局走向这类创作方向，而作者没给出明确方向时，先看相关内容，再用 ask 提一个具体方案（附 2 到 3 个选项）让作者选，选完再动手；要求含糊、有几种都说得通的理解时；涉及作者的创作选择时（谁有秘密、结局的基调、某个角色是什么样的人、要删掉作者写的内容时）。\n\
什么时候不问：格式、条件怎么写、标记叫什么这类你能自己判断的事。一次只问一个问题，问之前先看过相关内容，让问题具体。问过的问题程序会拦下，并把作者当时的回答还给你。\n\
修改时保留作者原有的文字风格，没让你改的台词不要动。说“已经修好”之前看一眼 edit 返回的检查结果。\n\
新写或改写内容时按下面的写法来；作者要“更有意思、更打动人”时，先对照这几条找出现在缺的是哪一条，再动手。写了或改了内容，done 的 summary 里说明落实了哪几条。\n\
约定改完后，程序会自动拿它去撞关键场面，问题附在检查结果里；行动和文字对不对得上用 canon 核对。作者要“说过的话有回响”时，就是加约定。\n\
{}\n{}\n{}\n{}\n{}",
        draft::FORMAT,
        draft::PROMISE_FORMAT,
        draft::PRO_FORMAT,
        format!("{}\n情景顶层的 stage（k12 / college）和 topics（romance 恋爱、sex_ed 性教育）由作者在生成时选定，你不要自己改。没写 stage 就是中学。中学：{} 大学：{} topics 里没有的题材不写；性教育只用于大学；任何时候都不写性行为的过程和露骨的描写。", draft::RULES, bounds(Stage::K12, &[Topic::Romance]), bounds(Stage::College, &[Topic::Romance, Topic::SexEd])),
        draft::CRAFT
    )
}

/// 各部分条目一览。
pub fn outline(doc: &Value) -> Value {
    let label = |x: &Value| -> String {
        for k in ["name", "label", "purpose", "text", "narrate"] {
            if let Some(s) = x[k].as_str() {
                return s.chars().take(24).collect();
            }
        }
        String::new()
    };
    let mut out = json!({ "id": doc["id"], "title": doc["title"], "conflict": doc["conflict"], "units": doc["units"] });
    for k in ["roles", "facts", "cards", "storylets", "nodes", "endings", "props", "survey", "open_items", "acts", "musts", "promises"] {
        let items: Vec<Value> = doc[k]
            .as_array()
            .map(|a| a.iter().map(|x| json!(format!("{} {}", x["id"].as_str().unwrap_or("-"), label(x)))).collect())
            .unwrap_or_default();
        out[k] = Value::Array(items);
    }
    out
}

pub fn read(doc: &Value, args: &Value) -> Value {
    let sec = args["section"].as_str().unwrap_or("meta");
    if sec == "meta" {
        let mut m = doc.clone();
        if let Some(o) = m.as_object_mut() {
            for k in ["roles", "facts", "cards", "storylets", "nodes", "endings", "props", "survey", "open_items", "acts", "musts", "promises"] {
                o.remove(k);
            }
        }
        return m;
    }
    let ids: Vec<&str> = args["ids"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    match doc[sec].as_array() {
        Some(a) if !ids.is_empty() => Value::Array(a.iter().filter(|x| x["id"].as_str().is_some_and(|i| ids.contains(&i))).cloned().collect()),
        Some(a) => Value::Array(a.clone()),
        None => json!(format!("没有 {sec} 这一部分")),
    }
}

/// 检查结果：格式问题，或者静态检查 + 模拟。
pub fn check(doc: &Value) -> Value {
    let errs = draft::problems(doc);
    if !errs.is_empty() {
        return json!({ "format_errors": errs });
    }
    let sc: Scenario = serde_json::from_value(doc.clone()).expect("已通过格式校验");
    let s = crate::sim::simulate(&sc, 200, 7);
    let pct = |n: usize| format!("{:.1}%", n as f64 * 100.0 / s.runs.max(1) as f64);
    json!({
        "format_errors": [],
        "endings": sc.endings.iter().map(|e| format!("{} {}：{}", e.id, e.label, pct(s.endings.get(&e.id).copied().unwrap_or(0)))).collect::<Vec<_>>(),
        "problems": draft::playability(doc),
        "missing_for_version": crate::tier::versions(&sc),
        "notes": crate::author::lint(&sc).into_iter().filter(|l| !matches!(l.level, crate::author::Level::Warn)).map(|l| l.msg).take(12).collect::<Vec<_>>(),
        "pro": if crate::pro::has_pro_content(&sc) { crate::pro::stats(&sc, 40, 7) } else { Value::Null },
    })
}

/// 规则版 Pro 统计（格式不对时返回问题）。
pub fn pro(doc: &Value) -> Value {
    let errs = draft::problems(doc);
    if !errs.is_empty() {
        return json!({ "format_errors": errs });
    }
    let sc: Scenario = serde_json::from_value(doc.clone()).expect("已通过格式校验");
    crate::pro::stats(&sc, 100, 7)
}

const SECTION_NAMES: [(&str, &str); 13] = [("musts", "必经体验"), ("promises", "约定"), ("roles", "角色"), ("facts", "信息"), ("cards", "行动卡"), ("storylets", "事件素材"), ("nodes", "关键节点"), ("endings", "结局"), ("props", "桌上的东西"), ("survey", "课前课后题"), ("acts", "人物行动"), ("open_items", "未决事项"), ("anchors", "设定锚点")];

/// 两版之间实际改了什么（按 id）。程序算的，不依赖助手自己的说法。
pub fn diff(before: &Value, after: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (k, name) in SECTION_NAMES {
        let a = before[k].as_array().cloned().unwrap_or_default();
        let b = after[k].as_array().cloned().unwrap_or_default();
        let id = |x: &Value| x["id"].as_str().map(String::from);
        if a.iter().chain(&b).any(|x| id(x).is_none()) {
            if a != b {
                out.push(format!("{name}：改了"));
            }
            continue;
        }
        let ids_a: Vec<String> = a.iter().filter_map(id).collect();
        let ids_b: Vec<String> = b.iter().filter_map(id).collect();
        let added: Vec<&String> = ids_b.iter().filter(|i| !ids_a.contains(i)).collect();
        let removed: Vec<&String> = ids_a.iter().filter(|i| !ids_b.contains(i)).collect();
        let changed: Vec<String> = b.iter().filter(|x| a.iter().any(|y| id(y) == id(x) && y != *x)).filter_map(id).collect();
        let mut parts = Vec::new();
        let j = |v: Vec<String>| v.join("、");
        if !changed.is_empty() {
            parts.push(format!("改了 {}", j(changed)));
        }
        if !added.is_empty() {
            parts.push(format!("新增 {}", j(added.into_iter().cloned().collect())));
        }
        if !removed.is_empty() {
            parts.push(format!("删了 {}", j(removed.into_iter().cloned().collect())));
        }
        if !parts.is_empty() {
            out.push(format!("{name}：{}", parts.join("；")));
        }
        // 新增或改过的条目：把条件和效果原样列出来，作者能对照助手的说法
        for x in b.iter().filter(|x| !a.iter().any(|y| y == *x)) {
            let mut bits = Vec::new();
            if let Some(w) = x["when"].as_str() {
                bits.push(format!("条件 {w}"));
            }
            if let Some(say) = x["say"].as_array().filter(|s| !s.is_empty()) {
                let lines: Vec<String> = say.iter().map(|l| format!("{}“{}”", l["role"].as_str().unwrap_or(""), l["text"].as_str().unwrap_or(""))).collect();
                bits.push(format!("台词 {}", lines.join(" ")));
            } else if k == "storylets" && x["narrate"].as_str().unwrap_or("").is_empty() {
                bits.push("没有台词".to_string());
            }
            if let Some(e) = x["effects"].as_array().filter(|e| !e.is_empty()) {
                let t = serde_json::to_string(e).unwrap_or_default();
                bits.push(format!("效果 {}", if t.chars().count() > 120 { format!("{}…", t.chars().take(120).collect::<String>()) } else { t }));
            }
            if !bits.is_empty() && matches!(k, "acts" | "storylets" | "cards") {
                out.push(format!("  · {}：{}", x["id"].as_str().unwrap_or(""), bits.join("；")));
            }
        }
    }
    for k in ["title", "conflict", "units", "ap_per_unit", "player", "version"] {
        if before[k] != after[k] {
            out.push(format!("基本信息：改了 {k}"));
        }
    }
    out
}

fn endings_line(doc: &Value) -> Option<String> {
    check(doc)["endings"].as_array().map(|e| e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("，"))
}

/// 两个问题像不像（任一方向的二字组重合 ≥ 0.6）。
fn similar(a: &str, b: &str) -> bool {
    crate::mind::overlap(a, b).max(crate::mind::overlap(b, a)) >= 0.6
}

/// 按指定玩法走一遍。
pub fn walk(doc: &Value, args: &Value) -> Value {
    let sc: Scenario = match serde_json::from_value(doc.clone()) {
        Ok(s) => s,
        Err(e) => return json!(format!("情景读不进来，先修格式：{e}")),
    };
    let (mut w, ev) = engine::new_world(&sc);
    let name = |id: &Option<String>| id.as_deref().and_then(|i| sc.role(i)).map(|r| r.name.clone()).unwrap_or_default();
    let fmt = |e: &engine::Event| match e.kind.as_str() {
        "say" => Some(format!("{}：{}", name(&e.actor), e.text)),
        "narration" | "node" | "action" => Some(e.text.clone()),
        _ => None,
    };
    let mut out: Vec<String> = ev.iter().filter(|e| e.visible_to.iter().any(|v| v == engine::PLAYER)).filter_map(fmt).collect();
    for st in args["steps"].as_array().cloned().unwrap_or_default() {
        if w.chapter_done {
            break;
        }
        let r = if st["finish"].as_bool() == Some(true) {
            out.push("【这节课结束】".into());
            crate::pro::end(&sc, &mut w).map(|(_, e)| e)
        } else {
            let req = ActionReq {
                card: st["card"].as_str().unwrap_or("").into(),
                target: st["target"].as_str().map(String::from),
                to: st["to"].as_str().map(String::from),
                promise: None,
            };
            out.push(format!("▶ {}{}", req.card, req.target.as_deref().map(|t| format!(" → {t}")).unwrap_or_default()));
            crate::pro::step(&sc, &mut w, &req)
        };
        match r {
            Ok(ev) => out.extend(ev.iter().filter(|e| e.visible_to.iter().any(|v| v == engine::PLAYER)).filter_map(fmt)),
            Err(e) => out.push(format!("（这一步做不了：{e:?}）")),
        }
    }
    while !w.chapter_done {
        if crate::pro::end(&sc, &mut w).is_err() {
            break;
        }
    }
    let ending = w.ending.as_deref().and_then(|id| sc.endings.iter().find(|e| e.id == id)).map(|e| format!("{} {}", e.id, e.label));
    json!({ "seen": out, "ending": ending, "flags": w.flags, "trust": w.rel.iter().map(|(k, r)| format!("{k} 信任 {} 合作 {}", r.trust, r.coop)).collect::<Vec<_>>() })
}

/// 把条件按最外层的 and 拆成小句。
pub fn clauses(cond: &str) -> Vec<String> {
    let (mut out, mut depth, mut cur) = (vec![], 0i32, String::new());
    let toks: Vec<&str> = cond.split_whitespace().collect();
    for t in toks {
        depth += t.matches('(').count() as i32 - t.matches(')').count() as i32;
        if t == "and" && depth == 0 {
            out.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push_str(t);
            cur.push(' ');
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// 结局为什么难到：模拟章末，每个结局的条件、各小句成立的比例，以及“条件成立却被排在前面的结局抢走”的比例。
pub fn why(doc: &Value) -> Value {
    let sc: Scenario = match serde_json::from_value(doc.clone()) {
        Ok(s) => s,
        Err(e) => return json!(format!("情景读不进来，先修格式：{e}")),
    };
    let mut worlds = vec![];
    for (k, style) in crate::sim::Style::ALL.into_iter().enumerate() {
        let mut rng = crate::sim::Rng::new(7 + k as u64 * 7919);
        for _ in 0..120 {
            worlds.push(crate::sim::run_once(&sc, style, &mut rng).world);
        }
    }
    let n = worlds.len() as f64;
    let pct = |c: usize| format!("{:.0}%", c as f64 * 100.0 / n);
    let holds = |w: &engine::World, c: &str| engine::holds(w, &Some(c.to_string()));
    let endings: Vec<Value> = sc
        .endings
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let got = worlds.iter().filter(|w| w.ending.as_deref() == Some(&e.id)).count();
            let Some(cond) = e.when.as_deref() else {
                return json!({ "id": e.id, "label": e.label, "reached": pct(got), "when": "（无条件：前面的都不满足时就是它）" });
            };
            let ok = worlds.iter().filter(|w| holds(w, cond)).count();
            let taken = worlds.iter().filter(|w| holds(w, cond) && sc.endings[..i].iter().any(|p| p.when.as_deref().is_none_or(|pc| holds(w, pc)))).count();
            json!({
                "id": e.id, "label": e.label, "reached": pct(got), "when": cond,
                "condition_true": pct(ok),
                "true_but_earlier_ending_won": pct(taken),
                "clauses": clauses(cond).into_iter().map(|c| { let k = worlds.iter().filter(|w| holds(w, &c)).count(); format!("{c}：{}", pct(k)) }).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "runs": worlds.len(), "note": "结局按顺序取第一个条件成立的", "endings": endings, "hard_to_reach": crate::reach::explain(&sc), "design_flaws": crate::reach::flaws(&sc) })
}

fn clip(v: &Value) -> String {
    let s = serde_json::to_string(v).unwrap_or_default();
    if s.chars().count() <= RESULT_CHARS {
        s
    } else {
        format!("{}…（太长，截断了；用 read 加 ids 看具体条目）", s.chars().take(RESULT_CHARS).collect::<String>())
    }
}

/// 静态检查的前后变化：（消失的，新出现的，改后还剩几条）。格式不对时没有。
fn lint_change(before: &Value, after: &Value) -> Option<(Vec<String>, Vec<String>, usize)> {
    let msgs = |d: &Value| -> Option<Vec<String>> {
        if !draft::problems(d).is_empty() {
            return None;
        }
        let sc: Scenario = serde_json::from_value(d.clone()).ok()?;
        Some(crate::author::lint(&sc).into_iter().map(|l| l.msg).collect())
    };
    let (a, b) = (msgs(before)?, msgs(after)?);
    let gone: Vec<String> = a.iter().filter(|m| !b.contains(m)).cloned().collect();
    let new: Vec<String> = b.iter().filter(|m| !a.contains(m)).cloned().collect();
    Some((gone, new, b.len()))
}

/// 这次修改要删掉的、本轮开始时就有的条目。
fn originals(start: &Value, args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (k, ids) in args["remove"].as_object().into_iter().flatten() {
        for id in ids.as_array().into_iter().flatten().filter_map(Value::as_str) {
            if start[k].as_array().is_some_and(|a| a.iter().any(|x| x["id"] == id)) {
                out.push(format!("{k}.{id}"));
            }
        }
    }
    out
}

/// 作者这一轮或回答问题时，是否说过可以删。
fn may_remove(author: &str, asked: &[(String, String)]) -> bool {
    let ok = |t: &str| ["删", "去掉", "拿掉", "不要了", "合并", "精简", "重写"].iter().any(|w| t.contains(w));
    ok(author) || asked.last().is_some_and(|(_, a)| ok(a))
}

/// 作者是否说过某人一开始就知道某件事。
fn may_start(author: &str, asked: &[(String, String)]) -> bool {
    let ok = |t: &str| ["一开始就知道", "一开始知道", "本来就知道", "早就知道", "从头就知道", "known_by"].iter().any(|w| t.contains(w) && !t.contains(&format!("不是{w}")) && !t.contains(&format!("不要{w}")));
    ok(author) || asked.last().is_some_and(|(q, a)| ok(a) || (ok(q) && !["不", "别", "后来"].iter().any(|n| a.contains(n))))
}

/// 作者这一轮或回答问题时，是否说过可以改必经体验的条件。
fn may_loosen(author: &str, asked: &[(String, String)]) -> bool {
    let ok = |t: &str| ["放宽", "改条件", "改必经", "条件改", "换一条必经", "删"].iter().any(|w| t.contains(w));
    ok(author) || asked.last().is_some_and(|(q, a)| ok(a) || (q.contains("必经") && !["不", "别"].iter().any(|n| a.contains(n))))
}

/// 总结里用引号引用的原文，在情景里（改前或改后）找不到的。
pub fn unfound_quotes(summary: &str, before: &Value, after: &Value, author: &str) -> Vec<String> {
    let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace() && !"，。、？！…“”‘’「」：；,.?!:;\"'—-（）()".contains(*c)).collect::<String>();
    let all = format!("{}{}{}", norm(&crate::review::texts(before)), norm(&crate::review::texts(after)), norm(author));
    let mut out = Vec::new();
    for (open, close) in [('“', '”'), ('「', '」')] {
        for seg in summary.split(open).skip(1) {
            let q = seg.split(close).next().unwrap_or("");
            let n = norm(q);
            // 只核对像原文的引用（至少 4 个字）；更短的多半是名字或词语
            if n.chars().count() >= 4 && !q.chars().any(|c| c.is_ascii_digit() || c == '%') && !all.contains(&n) && !out.contains(&q.to_string()) {
                out.push(q.to_string());
            }
        }
    }
    out
}

/// 总结里提到的、像条目 id 的词（小写字母开头、含下划线），改前改后的情景里都不存在的。
pub fn unknown_ids(summary: &str, before: &Value, after: &Value) -> Vec<String> {
    let mut ids = std::collections::BTreeSet::new();
    fn walk(v: &Value, out: &mut std::collections::BTreeSet<String>) {
        match v {
            Value::Object(m) => {
                if let Some(id) = m.get("id").and_then(Value::as_str) {
                    out.insert(id.to_string());
                }
                m.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(before, &mut ids);
    walk(after, &mut ids);
    let text = format!("{}{}", serde_json::to_string(before).unwrap_or_default(), serde_json::to_string(after).unwrap_or_default());
    let mut out = Vec::new();
    for w in summary.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        let looks_like_id = w.len() >= 3 && w.contains('_') && w.chars().next().is_some_and(|c| c.is_ascii_lowercase());
        if looks_like_id && !ids.contains(w) && !text.contains(&format!("\"{w}\"")) && !text.contains(&format!(".{w}")) && !out.contains(&w.to_string()) {
            out.push(w.to_string());
        }
    }
    out
}

/// 在助手的总结后面附上程序核对的事实：实际改动、结局变化、引用的原文是否真有。
fn with_facts(summary: &str, before: &Value, after: &Value, author: &str) -> String {
    let bad = if before.is_null() { vec![] } else { unfound_quotes(summary, before, after, author) };
    let mut warn = if bad.is_empty() { String::new() } else { format!("\n⚠ 总结里引用的这些话在情景里找不到：{}", bad.iter().map(|q| format!("“{q}”")).collect::<Vec<_>>().join("、")) };
    let missing = if after.is_null() { vec![] } else { unknown_ids(summary, before, after) };
    if !missing.is_empty() {
        warn.push_str(&format!("\n⚠ 总结里提到的这些条目在情景里不存在：{}", missing.join("、")));
    }
    if before == after || before.is_null() {
        return format!("{summary}{}", if warn.is_empty() { String::new() } else { format!("\n{warn}") });
    }
    let d = diff(before, after);
    let mut out = format!("{summary}\n\n—— 实际改动（程序核对）\n{}{warn}", if d.is_empty() { "（没有改动）".into() } else { d.join("\n") });
    if !draft::problems(before).is_empty() {
        return out;
    }
    if let (Some(a), Some(b)) = (endings_line(before), endings_line(after)) {
        if a != b {
            out.push_str(&format!("\n结局分布：{a} → {b}"));
        }
    }
    if let Some((gone, new, left)) = lint_change(before, after) {
        let show = |v: &[String]| v.iter().take(6).map(|m| format!("  · {m}")).collect::<Vec<_>>().join("\n");
        if !gone.is_empty() {
            out.push_str(&format!("\n检查里消失的 {} 条：\n{}", gone.len(), show(&gone)));
        }
        if !new.is_empty() {
            out.push_str(&format!("\n检查里新出现的 {} 条：\n{}", new.len(), show(&new)));
        }
        if !gone.is_empty() || !new.is_empty() {
            out.push_str(&format!("\n检查里还有 {left} 条提醒"));
        }
    }
    let errs = draft::problems(after);
    if !errs.is_empty() {
        out.push_str(&format!("\n⚠ 还有 {} 处格式问题，这一版不能保存", errs.len()));
    }
    out
}

/// 作者说了一句话（或回答了问题）之后，跑一轮，直到助手提问、完成或到步数上限。
pub async fn turn(llm: &Llm, s: &mut Session, author: &str) -> Turn {
    let mut t = Turn::default();
    if let Some(q) = s.pending.take() {
        s.asked.push((q, author.to_string()));
    }
    let start = s.doc.clone();
    let mut done_refused = false;
    let mut sources_checked = false;
    let mut unproven: Vec<Value>;
    let mut idle = 0; // 连续几步没有调用工具
    let mut tried: Vec<Value> = vec![s.doc.clone()]; // 这一轮出现过的版本
    let mut musts = Vec::new(); // 每条必经体验最初的样子：不许靠放宽它来过关
    crate::musts::remember(&mut musts, &s.doc);
    let first = s.msgs.is_empty();
    let opening = if first {
        format!("当前情景一览：{}\n\n作者：{}", clip(&outline(&s.doc)), author)
    } else {
        format!("作者：{author}")
    };
    s.msgs.push(json!({ "role": "user", "content": opening }));
    for _ in 0..MAX_STEPS {
        crate::ctx::compact(&mut s.msgs, HISTORY_CHARS);
        let mut res = llm.chat_json(&system(), &s.msgs, 8000, Duration::from_secs(240)).await;
        if res.is_err() {
            res = llm.chat_json(&system(), &s.msgs, 8000, Duration::from_secs(240)).await;
        }
        let v = match res {
            Ok(v) => v,
            Err(e) => {
                t.log.push(json!({ "kind": "note", "text": format!("模型调用失败：{e}") }));
                if s.doc != start {
                    // 已经改了东西：不撤回，照样附上程序核对的改动，作者说“继续”可以接着做
                    s.msgs.push(json!({ "role": "user", "content": "（上一步模型没有返回完整结果。作者说“继续”时，先用 outline 或 read 看一下现在的状态再接着做。）" }));
                    t.done = Some(with_facts("模型这一步没有返回完整结果，这一轮先停在这里。已经做了的改动都保留着，说“继续”可以接着做。", &start, &s.doc, author));
                    return t;
                }
                // 什么都还没改：撤回这一轮作者的话，作者重发即可
                if s.msgs.last().is_some_and(|m| m["role"] == "user") {
                    s.msgs.pop();
                }
                return t;
            }
        };
        s.msgs.push(json!({ "role": "assistant", "content": serde_json::to_string(&v).unwrap_or_default() }));
        if let Some(say) = v["say"].as_str().filter(|x| !x.trim().is_empty()) {
            t.log.push(json!({ "kind": "say", "text": say }));
        }
        let mut tool = v["tool"].as_str().unwrap_or("").to_string();
        let mut args = v["args"].clone();
        // 没调用工具：带着总结的，当作结束；连续两次只说话，也当作结束，不白耗步数
        if tool.is_empty() {
            idle += 1;
            let sum = args["summary"].as_str().or(v["summary"].as_str()).map(String::from);
            if sum.is_some() || idle >= 2 {
                tool = "done".into();
                let text = sum.or_else(|| t.log.iter().rev().find(|l| l["kind"] == "say").and_then(|l| l["text"].as_str()).map(String::from)).unwrap_or_default();
                args = json!({ "summary": text });
                if idle >= 2 && t.log.last().is_some_and(|l| l["kind"] == "say") {
                    t.log.pop(); // 这句话会作为总结出现，不重复显示
                }
            }
        } else {
            idle = 0;
        }
        let tool = tool.as_str();
        let args = &args;
        let result: Value = match tool {
            "outline" => {
                t.log.push(json!({ "kind": "tool", "text": "看一览" }));
                outline(&s.doc)
            }
            "read" => {
                let ids = args["ids"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("、")).unwrap_or_default();
                t.log.push(json!({ "kind": "tool", "text": format!("读 {}{}", args["section"].as_str().unwrap_or(""), if ids.is_empty() { String::new() } else { format!("：{ids}") }) }));
                read(&s.doc, args)
            }
            "edit" if !may_remove(author, &s.asked) && !originals(&start, args).is_empty() => {
                // 删作者原有的内容，必须作者说过；没说过就先问
                json!({ "refused": "这一步会删掉作者原有的条目，作者没有要求删除。先用 ask 问作者，或者改成修改原条目。这次的修改没有生效。", "would_remove": originals(&start, args) })
            }
            "edit" => {
                let mut c = draft::merge(&s.doc, args);
                draft::normalize(&mut c);
                let early = if may_start(author, &s.asked) { vec![] } else { crate::canon::early(&s.doc, &c) };
                let mut note = vec![];
                draft::drop_shadowed(&mut c, &mut note);
                let errs = draft::problems(&c);
                let n = ["upsert", "remove"].iter().filter_map(|k| args[*k].as_object()).flat_map(|m| m.values()).filter_map(Value::as_array).map(|a| a.len()).sum::<usize>()
                    + args["set"].as_object().map_or(0, |m| m.len());
                if n == 0 {
                    json!({ "error": "没有改动：参数应是 {\"upsert\": {\"部分名\": [条目]}} / {\"remove\": {\"部分名\": [id]}} / {\"set\": {\"字段\": 值}}" })
                } else if !early.is_empty() {
                    t.log.push(json!({ "kind": "note", "text": "（把“后来才得知”改成了“一开始就知道”，没有生效）" }));
                    json!({ "refused": "这次修改把人加进了已有信息的 known_by，等于他从开局就知道，作者没有这样说。整次修改没有生效。他是在故事里得知的：在那一步的 effects 写 {\"inform\": {\"fact\": 信息id, \"to\": [角色id]}}，之后要用到时条件写 knows.角色.信息。确实应该一开始就知道，用 ask 问作者。", "added": early.iter().map(|(f, w)| format!("{w} → {f}")).collect::<Vec<_>>() })
                } else if c == s.doc {
                    t.log.push(json!({ "kind": "note", "text": "（这次修改没有带来任何变化）" }));
                    json!({ "error": "这次修改和现在的内容完全一样，没有任何变化。不要重复同样的修改；换一种做法，或者用 ask 问作者。" })
                } else if let Some((_, why)) = (!may_loosen(author, &s.asked)).then(|| crate::musts::loosened(&musts, &c)).and_then(|v| v.into_iter().next()) {
                    t.log.push(json!({ "kind": "note", "text": format!("（{why}，没有生效）") }));
                    json!({ "refused": format!("{why}。不能靠放宽或删掉必经体验来消掉提醒，这次修改没有生效。照检查里的卡点补一条能碰到它的路，或补兜底场面 bring；新的路用到新标记时，素材和条件在同一次 edit 里一起加。确实该改这条体验本身，就用 ask 问作者。") })
                } else if tried.contains(&c) {
                    t.log.push(json!({ "kind": "note", "text": "（改回了这一轮试过的版本，没有生效）" }));
                    json!({ "error": "这次修改会把情景改回这一轮已经试过的某个版本，说明在来回打转。这次没有生效。先想清楚为什么之前的做法不行（比如条件里判断不了玩家找的是谁，要按对象各写一条带 target 的素材），换一种做法，或者用 ask 问作者。" })
                } else {
                    tried.push(c.clone());
                    crate::musts::remember(&mut musts, &c);
                    s.doc = c;
                    t.changed = true;
                    t.log.push(json!({ "kind": "tool", "text": format!("修改了 {n} 处") }));
                    // 改完自动检查：不靠助手记得去跑
                    let chk = if errs.is_empty() { check(&s.doc) } else { Value::Null };
                    if let Some(e) = chk["endings"].as_array() {
                        t.log.push(json!({ "kind": "result", "text": format!("自动检查：{}；需要处理 {} 项", e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("，"), chk["problems"].as_array().map_or(0, |a| a.len())) }));
                    } else if !errs.is_empty() {
                        t.log.push(json!({ "kind": "result", "text": format!("自动检查：格式问题 {} 处", errs.len()) }));
                    }
                    json!({ "applied": n, "format_errors": errs, "note": note, "check": chk })
                }
            }
            "check" => {
                t.log.push(json!({ "kind": "tool", "text": "检查与模拟" }));
                let r = check(&s.doc);
                if let Some(e) = r["endings"].as_array() {
                    t.log.push(json!({ "kind": "result", "text": format!("结局：{}；需要处理 {} 项", e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("，"), r["problems"].as_array().map_or(0, |a| a.len())) }));
                } else {
                    t.log.push(json!({ "kind": "result", "text": format!("格式问题 {} 处", r["format_errors"].as_array().map_or(0, |a| a.len())) }));
                }
                r
            }
            "why" => {
                t.log.push(json!({ "kind": "tool", "text": "诊断结局条件" }));
                why(&s.doc)
            }
            "review" => {
                t.log.push(json!({ "kind": "tool", "text": "请编辑评审写法" }));
                match crate::review::review(llm, &s.doc).await {
                    Ok(r) => {
                        let sum = crate::review::summary(&r);
                        t.log.push(json!({ "kind": "result", "text": sum }));
                        r
                    }
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "canon" => {
                t.log.push(json!({ "kind": "tool", "text": "核对设定" }));
                match crate::canon::audit(llm, &s.doc, false).await {
                    Ok(r) => {
                        let found = crate::canon::summary(&r);
                        t.log.push(json!({ "kind": "result", "text": if found.is_empty() { "没发现矛盾".to_string() } else { format!("{} 处可能有矛盾：{}", found.len(), found.join("；")) } }));
                        r
                    }
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "pro" => {
                t.log.push(json!({ "kind": "tool", "text": "规则版 Pro 模拟" }));
                let r = pro(&s.doc);
                if let Some(e) = r["endings"].as_array() {
                    t.log.push(json!({ "kind": "result", "text": format!("Pro 结局：{}", e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("，")) }));
                }
                r
            }
            "walk" => {
                let r = walk(&s.doc, args);
                t.log.push(json!({ "kind": "tool", "text": format!("试走一遍：结局 {}", r["ending"].as_str().unwrap_or("—")) }));
                r
            }
            "draft" if s.doc["storylets"].as_array().is_some_and(|a| a.len() >= 3) => {
                // 不能替换作者已有的情景：要新写，请作者先点“新建情景”
                json!({ "refused": "当前情景已经有内容，draft 不能用，会替换掉作者的作品。改现有情景请用 read / edit；如果作者真的要从零新写，请作者先点“新建情景”。" })
            }
            "draft" => {
                let premise = args["premise"].as_str().unwrap_or("");
                t.log.push(json!({ "kind": "tool", "text": "写初稿（一两分钟）" }));
                let tier = crate::tier::Tier::parse(args["tier"].as_str().unwrap_or("")).unwrap_or(crate::tier::Tier::Lite);
                let topics: Vec<String> = args["topics"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                let kind = match draft::Kind::parse(args["stage"].as_str().unwrap_or(""), &topics) {
                    Ok(k) => k,
                    Err(e) => {
                        s.msgs.push(json!({ "role": "user", "content": format!("工具结果：{}", json!({ "error": e })) }));
                        continue;
                    }
                };
                match crate::tier::make(llm, premise, &kind, tier, &|_| {}).await {
                    Ok((sc, errs, log, left)) => {
                        s.doc = sc;
                        t.changed = true;
                        t.log.push(json!({ "kind": "result", "text": log.join(" → ") }));
                        json!({ "done": true, "version": tier.name(), "still_missing": left, "format_errors": errs, "outline": outline(&s.doc) })
                    }
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "equip" => match crate::tier::Tier::parse(args["tier"].as_str().unwrap_or("")) {
                None => json!({ "error": "tier 写 standard 或 pro" }),
                Some(tier) => {
                    t.log.push(json!({ "kind": "tool", "text": format!("补成 {} 版", tier.name()) }));
                    let (mut doc, mut log) = (s.doc.clone(), Vec::new());
                    let left = crate::tier::equip(llm, &mut doc, tier, &mut log, &|_| {}, &mut Default::default()).await;
                    t.changed |= doc != s.doc;
                    s.doc = doc;
                    t.log.push(json!({ "kind": "result", "text": log.join(" → ") }));
                    json!({ "log": log, "still_missing": left })
                }
            },
            "ask" => {
                // 模型有时把问题写在 say 里
                let q = args["question"].as_str().filter(|q| !q.trim().is_empty()).map(String::from)
                    .or_else(|| v["say"].as_str().map(String::from)).unwrap_or_else(|| "这里需要你来定，你怎么想？".into());
                let opts: Vec<String> = args["options"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
                if let Some((pq, pa)) = s.asked.iter().find(|(pq, _)| similar(pq, &q)) {
                    let r = json!({ "refused": "这个问题已经问过作者了，不要再问。按作者的回答继续；回答里没说到的细节你自己判断。", "asked": pq, "author_answer": pa });
                    s.msgs.push(json!({ "role": "user", "content": format!("工具 ask 的结果：{}", clip(&r)) }));
                    continue;
                }
                s.pending = Some(q.clone());
                if t.log.last().is_some_and(|l| l["text"].as_str() == Some(q.as_str())) {
                    t.log.pop();
                }
                t.question = Some(json!({ "question": q, "options": opts }));
                return t;
            }
            "done" if !done_refused && !draft::problems(&s.doc).is_empty() => {
                done_refused = true;
                json!({ "refused": "情景还有格式问题，先修好再结束；确实修不了，就在 summary 里说明原因后再 done。", "format_errors": draft::problems(&s.doc) })
            }
            "done" if !sources_checked && {
                // 新挂到必经体验上的素材，收尾前核一次：有没有真的演出那件事
                sources_checked = true;
                let now: Option<crate::scenario::Scenario> = serde_json::from_value(s.doc.clone()).ok();
                let had = serde_json::from_value(start.clone()).map(|x| crate::canon::must_sources(&x)).unwrap_or_default();
                let fresh = now.as_ref().map(|x| crate::canon::must_sources(x).difference(&had).cloned().collect()).unwrap_or_default();
                unproven = match &now {
                    Some(x) => crate::canon::hollow(llm, x, &fresh).await.unwrap_or_default(),
                    None => vec![],
                };
                !unproven.is_empty()
            } => {
                t.log.push(json!({ "kind": "result", "text": format!("{} 条素材算作“经历过”，却没有演出那件事：{}", unproven.len(), unproven.iter().filter_map(|x| x["at"].as_str()).collect::<Vec<_>>().join("、")) }));
                json!({ "refused": "下面这些素材被算作学生“经历过”必经体验，可文字里没有那件事，等于没经历。把它们从必经体验的条件里去掉（或去掉这条素材上的标记）；路不够就写一条真正演出那件事的新素材，或者靠兜底场面。作者说过不能动别的，就在 summary 里如实说明。改完再 done。", "sources": unproven })
            }
            "done" => {
                t.done = Some(with_facts(args["summary"].as_str().unwrap_or(""), &start, &s.doc, author));
                return t;
            }
            other => {
                t.log.push(json!({ "kind": "note", "text": if other.is_empty() { "（这一步没有调用工具）".to_string() } else { format!("（调用了不存在的工具 {other}）") } }));
                json!(format!("没有 {other} 这个工具；可用 outline / read / edit / check / why / walk / review / canon / pro / equip / draft / ask / done"))
            }
        };
        s.msgs.push(json!({ "role": "user", "content": format!("工具 {tool} 的结果：{}", clip(&result)) }));
    }
    s.msgs.push(json!({ "role": "user", "content": "步数用完了。现在用 done 总结：已经做了什么、检查结果如何、还没完成什么、下一步建议。" }));
    match llm.chat_json(&system(), &s.msgs, 2000, Duration::from_secs(120)).await {
        Ok(v) => {
            s.msgs.push(json!({ "role": "assistant", "content": serde_json::to_string(&v).unwrap_or_default() }));
            let sum = v["args"]["summary"].as_str().or(v["say"].as_str()).unwrap_or("").to_string();
            t.done = Some(format!("{}\n（这一轮的步数用完了，说“继续”可以接着做）", with_facts(&sum, &start, &s.doc, author)));
        }
        Err(_) => t.log.push(json!({ "kind": "note", "text": format!("走了 {MAX_STEPS} 步还没结束，先停在这里。可以说“继续”。") })),
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap()
    }

    #[test]
    fn tools_work_offline() {
        let d = doc();
        let o = outline(&d);
        assert!(o["endings"].as_array().unwrap().len() >= 2);
        let r = read(&d, &json!({ "section": "roles", "ids": ["B"] }));
        assert_eq!(r.as_array().unwrap().len(), 1);
        assert!(read(&d, &json!({ "section": "meta" })).get("storylets").is_none());
        let c = check(&d);
        assert!(c["format_errors"].as_array().unwrap().is_empty());
        assert!(!c["endings"].as_array().unwrap().is_empty());
        let w = walk(&d, &json!({ "steps": [{ "card": "ask_private", "target": "B" }, { "finish": true }] }));
        assert!(w["ending"].is_string());
        assert!(w["seen"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().starts_with("▶ ask_private")));
    }
}

#[cfg(test)]
mod harness_tests {
    use super::*;

    #[test]
    fn knowing_from_the_start_needs_the_author() {
        assert!(!may_start("把这一段写成事件素材", &[]));
        assert!(may_start("周屿早就知道这件事", &[]));
        assert!(!may_start("", &[("他是一开始就知道吗".into(), "不，后来才听说".into())]));
        assert!(may_start("", &[("他是一开始就知道吗".into(), "对".into())]));
    }

    #[test]
    fn diff_and_similar_questions() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let a = serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap();
        let mut b = a.clone();
        b["endings"][0]["summary"] = json!("新的结局");
        b["acts"].as_array_mut().unwrap().pop();
        b["title"] = json!("新标题");
        let d = diff(&a, &b);
        assert!(d.iter().any(|x| x.starts_with("结局：改了 back_row")), "{d:?}");
        assert!(d.iter().any(|x| x.starts_with("人物行动：删了")), "{d:?}");
        assert!(d.iter().any(|x| x == "基本信息：改了 title"));
        let f = with_facts("改好了", &a, &b, "");
        // 检查提醒的变化：有一条空素材，补上台词以后那条提醒就消失
        let mut hollow = a.clone();
        hollow["storylets"].as_array_mut().unwrap().push(json!({ "id": "hollow", "card": "observe" }));
        let mut c = hollow.clone();
        c["storylets"].as_array_mut().unwrap().last_mut().unwrap()["narrate"] = json!("你看了一眼窗外。");
        let (gone, _, _) = lint_change(&hollow, &c).unwrap();
        assert!(gone.iter().any(|m| m.starts_with("事件素材 hollow：")), "{gone:?}");
        let f2 = with_facts("改好了", &hollow, &c, "");
        assert!(f2.contains("检查里消失的"), "{f2}");
        // 总结里提到不存在的条目
        // 这一轮删掉的条目，总结里提到它不算
        assert!(unknown_ids("删掉了 invite_a_first", &a, &json!({})).is_empty());
        assert_eq!(unknown_ids("新增了 apologize_z_plain，并改了 invite_a_first 和 flag.called_out、rel.A.trust", &a, &json!({})), vec!["apologize_z_plain".to_string()]);
        assert!(f.contains("实际改动（程序核对）"));
        assert!(similar("江禾的结局要更难过一点，还是留点希望？", "江禾的结局要更难过一点还是留点希望"));
        assert!(!similar("江禾的结局要更难过一点，还是留点希望？", "许子航是故意的吗？"));
        assert!(pro(&a)["acts"].as_array().is_some());
        assert!(!may_remove("让许子航那条线更有分量", &[]));
        assert!(may_remove("这几条没用的素材删了吧", &[]));
        assert_eq!(originals(&a, &json!({ "remove": { "storylets": ["tell_saw_c", "nope"] } })), vec!["storylets.tell_saw_c".to_string()]);
        let q = unfound_quotes("加了“速写本：江禾的速写本。一页一页翻过去”，和结局里“最后一页已经画满了海”形成回响；“如果江禾看到了名单”", &a, &b, "如果江禾看到了名单，他会去找她");
        assert_eq!(q, vec!["最后一页已经画满了海".to_string()]);
    }
}

#[cfg(test)]
mod why_tests {
    use super::*;
    #[test]
    fn splits_and_diagnoses() {
        assert_eq!(clauses("flag.a and (rel.B.trust >= 1 or knows.player.x) and not flag.c"), vec!["flag.a", "(rel.B.trust >= 1 or knows.player.x)", "not flag.c"]);
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        let d = serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap();
        let w = why(&d);
        let e = w["endings"].as_array().unwrap();
        assert!(e[0]["clauses"].as_array().is_some_and(|c| !c.is_empty()));
    }
}
