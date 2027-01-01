//! 三个版本：同一份底稿，按版本补上各自要用的内容。
//!
//! Lite 用底稿本身；Standard 的导演要知道每个人想要什么、怎么说话，以及哪几句不能改；
//! Pro 的人物要有亲疏、心结、心里话的口吻，和自己会做的事。
//! 补的时候只填空白，已有的字一个不动；缺什么由程序数，不听模型说。

use crate::llm::Llm;
use crate::scenario::Scenario;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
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

/// 至少要有几件学生可以答应的事；生成时按 AIM 件来写，留出淘汰的余地。
const LEAST: usize = 2;
const AIM: usize = 4;
const NO_PROMISE: &str = "学生可以答应别人的事不够";

/// 够不够用、偏不偏。光有“不说出去”不行：那等于教学生别开口；都答应给同一个人也不行：一局里几乎只用得上一件。
fn promise_gap(sc: &Scenario) -> Option<&'static str> {
    let ps = &sc.promises;
    let to: BTreeSet<&str> = ps.iter().map(|p| p.to.as_str()).collect();
    match () {
        _ if ps.len() < LEAST => Some("至少要有两件"),
        _ if ps.iter().all(|p| p.keep.is_empty()) => Some("现有的全是“不说出去”，至少一件是答应去做某事（用 keep）"),
        _ if to.len() < 2 && sc.roles.len() > 1 => Some("现有的都是答应同一个人，至少要有两个不同的人"),
        _ => None,
    }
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
    if t >= Tier::Standard {
        lack(crate::scene::SHORT, crate::scene::thin(sc).join("、"));
    }
    if let Some(why) = promise_gap(sc).filter(|_| t >= Tier::Standard) {
        lack(NO_PROMISE, why.into());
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
    fit_out(llm, v, t, false, log, say, paper).await
}

/// fresh：刚生成的稿子，条件可以由程序调；作者自己的情景只填空白。
async fn fit_out(llm: &Llm, v: &mut Value, t: Tier, fresh: bool, log: &mut Vec<String>, say: Say<'_>, paper: &mut crate::ctx::Base) -> Vec<String> {
    let read = |v: &Value| serde_json::from_value::<Scenario>(v.clone()).ok();
    let Some(sc) = read(v) else { return vec!["情景还有格式问题，先修好".into()] };
    // 约定单独写：要拿去撞一遍节点才知道行不行
    let missing_words = |sc: &Scenario| missing(sc, t).into_iter().filter(|m| !m.starts_with(NO_PROMISE) && !m.starts_with(crate::scene::SHORT)).collect::<Vec<_>>();
    let mut lack = missing_words(&sc);
    let had: Vec<String> = sc.acts.iter().map(|a| a.id.clone()).collect();
    let mut idle: Vec<String> = Vec::new();
    for round in 1..=3 {
        if lack.is_empty() && idle.is_empty() {
            break;
        }
        say(&format!("补 {} 要用的内容{}", t.name(), if round > 1 { format!("（第 {round} 次）") } else { String::new() }));
        match llm.json_again(&crate::draft::system(&crate::draft::Kind::of(v)), &ask(&paper.show(v), t, &lack, &idle), 6000, Duration::from_secs(180)).await {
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
        lack = missing_words(&sc);
        idle = if t == Tier::Pro && round < 3 { crate::pro::idle_acts(&sc).into_iter().filter(|i| !had.contains(i)).collect() } else { vec![] };
    }
    // 先定场面再写约定：约定要拿去撞场面
    if t >= Tier::Standard && read(v).is_some_and(|s| !crate::scene::thin(&s).is_empty()) {
        crate::scene::arrange(llm, v, log, say, paper).await;
    }
    if t == Tier::Pro {
        crate::weave::weave(llm, v, fresh, log, say, paper).await;
    }
    // 场面带来的后果会改变结局的比例，约定之前再分一次
    if fresh {
        crate::draft::spread(v, t == Tier::Pro, log);
    }
    if t >= Tier::Standard && read(v).is_some_and(|s| promise_gap(&s).is_some()) {
        pledge(llm, v, log, say, paper).await;
    }
    let left = read(v).map(|s| missing(&s, t)).unwrap_or_default();
    log.push(if left.is_empty() { format!("{} 版的内容齐了", t.name()) } else { format!("{} 版还缺：{}", t.name(), left.join("；")) });
    left
}

/// 把模型写的约定逐条放进去。作者已有的不动；放进去格式就坏的不要。返回（放进去的 id，不要的和原因）。
fn take(v: &mut Value, add: &Value, theirs: &BTreeSet<String>) -> (BTreeSet<String>, Vec<(Value, String)>) {
    let (mut ok, mut no) = (BTreeSet::new(), Vec::new());
    for p in add["promises"].as_array().into_iter().flatten() {
        let mut p = p.clone();
        crate::draft::normalize(&mut p);
        if let Some(o) = p.as_object_mut() {
            o.retain(|_, x| !blank(x));
        }
        // 两种都写了：看答应的是做还是不做，留下对得上的那种
        let hush = p["text"].as_str().is_some_and(|t| ["不跟", "不和", "不对", "不说", "不把", "不告诉", "不往外", "别说", "保密"].iter().any(|k| t.contains(k)));
        if let Some(o) = p.as_object_mut().filter(|o| o.contains_key("keep") && o.contains_key("avoid")) {
            o.remove(if hush { "keep" } else { "avoid" });
        }
        // 卡本来就不用选对象，写了对象就去掉
        let plain: Vec<&str> = v["cards"].as_array().into_iter().flatten().filter(|c| c["target"].as_str().unwrap_or("none") == "none").filter_map(|c| c["id"].as_str()).collect();
        for m in ["keep", "avoid"].iter().filter_map(|k| p.get(*k)?.as_array().map(|_| *k)).collect::<Vec<_>>().into_iter().flat_map(|k| p[k].as_array().cloned().unwrap_or_default().into_iter().enumerate().map(move |(i, m)| (k, i, m))).collect::<Vec<_>>() {
            if m.2["card"].as_str().is_some_and(|c| plain.contains(&c)) {
                if let Some(o) = p[m.0][m.1].as_object_mut() {
                    o.remove("target");
                    o.remove("to");
                }
            }
        }
        let id = p["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() || theirs.contains(&id) {
            no.push((p, "id 空着，或和已有的重复：换一个新 id".into()));
            continue;
        }
        // 开头多写的“你”去掉就通顺：“你答应过某某：替她去问”
        if let Some(t) = p["text"].as_str().and_then(|t| t.strip_prefix('你')).map(String::from) {
            p["text"] = json!(t);
        }
        let text = p["text"].as_str().unwrap_or("");
        if text.contains("之前") || (text.contains('先') && text.contains('再')) {
            no.push((p, "程序只看得出做没做，看不出先后：换成一件做了就算数的事".into()));
            continue;
        }
        // “你”是主角自己；用来叫答应的那个人就读不通
        if ["你的", "替你", "帮你", "陪你", "给你", "把你"].iter().any(|k| text.contains(k)) {
            no.push((p, "text 里不用“你”：它接在“你答应过某某：”后面，那个人用名字或他 / 她".into()));
            continue;
        }
        // 答应不说出去的事：凡是能把它说出去的卡都算，说给谁都算
        // 说的是别当众、别在大群里说：私下告诉一个人就不算
        let public = ["大群", "当众", "全班", "全组", "公开", "面前"].iter().any(|k| text.contains(k));
        let cards: Vec<(String, bool)> = v["cards"].as_array().into_iter().flatten().filter(|c| !public || c["scope"] == "public").filter_map(|c| Some((c["id"].as_str()?.to_string(), c["target"] == "fact"))).collect();
        if let Some(ms) = p.get_mut("avoid").and_then(Value::as_array_mut) {
            let says = |m: &Value| cards.iter().any(|(c, fact)| *fact && m["card"] == c.as_str());
            let facts: BTreeSet<String> = ms.iter().filter(|m| says(m)).filter_map(|m| m["target"].as_str().map(String::from)).collect();
            ms.retain(|m| !says(m) || m["target"].is_null());
            ms.extend(facts.iter().flat_map(|f| cards.iter().filter(|(_, fact)| *fact).map(move |(c, _)| json!({ "card": c, "target": f }))));
        }
        // 不能靠把私事说出去来兑现：这样的行动不算
        let (p_when, p_to) = (p["when"].as_str().unwrap_or("").to_string(), p["to"].clone());
        let private: Vec<&str> = v["facts"].as_array().into_iter().flatten().filter(|f| f["kind"] == "private").filter_map(|f| f["id"].as_str()).collect();
        if let Some(ms) = p.get_mut("keep").and_then(Value::as_array_mut) {
            let n = ms.len();
            ms.retain(|m| !m["target"].as_str().is_some_and(|t| private.contains(&t)));
            if ms.is_empty() && n > 0 {
                no.push((p, "只有把私密的事说出去才算做到：换一件不用泄露别人私事的".into()));
                continue;
            }
            // 听到由头的那个行动，再做一遍不算兑现：那只是又聊了一次
            let heard: Vec<&Value> = v["storylets"].as_array().into_iter().flatten().filter(|s| s["id"].as_str().is_some_and(|i| p_when.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w == i))).collect();
            let n = ms.len();
            ms.retain(|m| !(m["target"] == p_to && heard.iter().any(|s| s["card"] == m["card"])));
            if ms.is_empty() && n > 0 {
                no.push((p, "跟答应的那个人再聊一次不算做到：写要为这件事去找谁、做什么".into()));
                continue;
            }
        }
        // 答应不做的事：到期没做就是守住了，不存在来不及
        if !p["avoid"].as_array().is_none_or(Vec::is_empty) && p.get("keep").is_none() {
            if let Some(o) = p.as_object_mut() {
                o.remove("void");
                o.remove("late");
            }
        }
        // 同一个人、行动有重合的，是同一件事
        let moves = |x: &Value| -> Vec<Value> { ["keep", "avoid"].iter().flat_map(|k| x[*k].as_array().cloned().unwrap_or_default()).collect() };
        let mine = moves(&p);
        if let Some(o) = v["promises"].as_array().into_iter().flatten().find(|o| o["id"] != p["id"] && o["to"] == p["to"] && moves(o).iter().any(|m| mine.contains(m))) {
            let why = format!("和已有的“{}”是同一件事：换一件", o["text"].as_str().unwrap_or(""));
            no.push((p, why));
            continue;
        }
        let mut c = v.clone();
        if !c["promises"].is_array() {
            c["promises"] = json!([]);
        }
        let list = c["promises"].as_array_mut().expect("刚放好");
        list.retain(|x| x["id"] != id.as_str());
        list.push(p.clone());
        // 模型偶尔带上不认识的字段、把信息写成素材：先让程序机械地改
        crate::draft::mend(&mut c, &mut Vec::new());
        let old = crate::draft::problems(v);
        let new: Vec<String> = crate::draft::problems(&c).into_iter().filter(|e| !old.contains(e)).collect();
        if new.is_empty() {
            *v = c;
            ok.insert(id);
        } else {
            no.push((p, new.join("；")));
        }
    }
    (ok, no)
}

/// 去掉这一条，连同原文返回。
fn pull(v: &mut Value, id: &str) -> Option<Value> {
    let a = v.get_mut("promises")?.as_array_mut()?;
    let i = a.iter().position(|p| p["id"] == id)?;
    Some(a.remove(i))
}

/// 学生多半会碰到的、有人开口的时刻：约定要从这里长出来，才有机会说得出口。
fn moments(sc: &Scenario) -> String {
    let s = crate::sim::simulate(sc, 100, 7);
    let rate = |id: &str| s.storylets.get(id).copied().unwrap_or(0) * 100 / s.runs.max(1);
    let mut v: Vec<_> = sc.storylets.iter().filter(|x| !x.say.is_empty() && x.priority >= 0 && rate(&x.id) >= 15).collect();
    v.sort_by_key(|x| std::cmp::Reverse(rate(&x.id)));
    v.iter().take(16).map(|x| format!("- seen.{}（{}% 的局会碰到）{}", x.id, rate(&x.id), x.say.iter().map(|l| format!("{}（{}）：“{}”", sc.role(&l.role).map_or("", |r| r.name.as_str()), l.role, l.text)).collect::<Vec<_>>().join(" "))).collect::<Vec<_>>().join("\n")
}

/// “答应去做某事”能挑的行动：模拟里真有人做、又不是随手就会做的。模型自己想的常常和行动对不上，不如让它从这里面挑。
fn doable(sc: &Scenario) -> String {
    let mut seen: std::collections::BTreeMap<(String, String, String), usize> = Default::default();
    let mut all = 0;
    for (k, style) in crate::sim::Style::ALL.into_iter().enumerate() {
        let mut rng = crate::sim::Rng::new(7 + k as u64 * 7919);
        for _ in 0..60 {
            let r = crate::sim::run_once(sc, style, &mut rng);
            let did: BTreeSet<_> = r.world.history.iter().filter_map(|s| match s {
                crate::engine::Step::Act(a) if a.card != "observe" && a.card != "call_out" && a.card != "apologize" => Some((a.card.clone(), a.target.clone().unwrap_or_default(), a.to.clone().unwrap_or_default())),
                _ => None,
            }).collect();
            did.into_iter().for_each(|d| *seen.entry(d).or_default() += 1);
            all += 1;
        }
    }
    let name = |id: &str| sc.role(id).map(|r| r.name.clone()).or(sc.fact(id).map(|f| format!("“{}”", f.text))).unwrap_or_default();
    let mut v: Vec<_> = seen.into_iter().map(|(a, n)| (a, n * 100 / all.max(1))).filter(|(_, p)| (4..=70).contains(p)).collect();
    v.sort_by_key(|(_, p)| std::cmp::Reverse(*p));
    v.iter()
        .take(24)
        .map(|((c, t, o), _)| {
            let m: Map<String, Value> = [("card", c), ("target", t), ("to", o)].into_iter().filter(|(_, x)| !x.is_empty()).map(|(k, x)| (k.to_string(), json!(x))).collect();
            format!("- {}　{}{}{}", Value::Object(m), sc.card(c).map_or("", |c| c.name.as_str()), if t.is_empty() { String::new() } else { format!(" {}", name(t)) }, if o.is_empty() { String::new() } else { format!("，告诉{}", name(o)) })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 写约定：模型写，程序拿去撞节点（每种爱捣乱的玩家各跑几十局），编辑核对行动和文字对不对得上；
/// 有问题的拿掉，连原因一起退回去重写。只有过了这几关的才留在情景里，作者自己写的一条不动。
async fn pledge(llm: &Llm, v: &mut Value, log: &mut Vec<String>, say: Say<'_>, paper: &mut crate::ctx::Base) {
    let read = |v: &Value| serde_json::from_value::<Scenario>(v.clone()).ok();
    let ids = |v: &Value| -> BTreeSet<String> { v["promises"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(String::from)).collect() };
    let theirs = ids(v);
    let when = read(v).map(|s| moments(&s)).unwrap_or_default();
    let acts = read(v).map(|s| doable(&s)).unwrap_or_default();
    let mut tried: Vec<String> = vec![];
    let (mut back, mut sent_back): (Vec<(Value, String)>, usize) = (vec![], 0);
    for round in 1..=5 {
        let n = ids(v).len();
        // 前三轮尽量写满，之后够用就行
        let gap = read(v).and_then(|s| promise_gap(&s));
        if gap.is_none() && (n >= AIM || round > 3) {
            break;
        }
        say(&format!("写学生可以答应的事，拿去撞关键场面{}", if round > 1 { format!("（第 {round} 次）") } else { String::new() }));
        let redo = if back.is_empty() {
            String::new()
        } else {
            format!("\n\n上一次写的这几条没有通过，已经拿掉。按原因改好再写，改不好就换一件事：\n{}\n到现在试过没通过的：{}。", back.iter().map(|(p, why)| format!("{p}\n  原因：{why}")).collect::<Vec<_>>().join("\n"), tried.join("；"))
        };
        let q = format!(
            "{}\n{}\n\n上面是写好的情景。再写 {} 件学生可以答应别人的事，别的都不改。从人物在台词里流露过的需要长出来：他托过、问过、怕过、没好意思开口的事。\n尽量答应给不同的人；至少一件是去做某事，至少一件是替人守住某事。答应的人必须是说那句话的人。when 从下面这些学生常碰到的时刻里选（可以用 or 连起来）：\n{when}\n答应去做某事时，keep 只从下面这些行动里挑一个（照抄），再按它写 text：答应的就是去做这一件，例如挑了“私下聊聊 某某”，就写“去问问某某……”。不要挑跟答应的那个人自己聊的：\n{acts}\n{}{redo}\n\n输出 {{\"promises\": [...]}}。",
            paper.show(v),
            crate::draft::PROMISE_FORMAT,
            // 多写几件再挑：淘汰率不低
            AIM.saturating_sub(n).max(if gap.is_some() { 3 } else { 1 }),
            match gap {
                Some(g) if n > 0 => format!("{g}。"),
                _ if n > 0 => "不要和已有的重复。".into(),
                _ => String::new(),
            },
        );
        let add = match llm.json_again(&crate::draft::system(&crate::draft::Kind::of(v)), &q, 5000, Duration::from_secs(180)).await {
            Ok(a) => a,
            Err(e) => {
                log.push(format!("写约定没跑成：{e}"));
                break;
            }
        };
        let (new, no) = take(v, &add, &theirs);
        back = no;
        let Some(sc) = read(v) else { break };
        // 先撞节点，撞不过的不必再请人读
        // 常见的毛病是“没意义了”的条件来得太早，想做也来不及：去掉它再试一次，改好了就留着
        let slow: Vec<String> = crate::clash::faults(&sc).into_iter().filter(|m| m.contains("想做也常常做不到")).filter_map(|m| new.iter().find(|i| m.starts_with(&format!("约定 {i}（"))).cloned()).collect();
        let mut sc = sc;
        for i in slow {
            let mut c = v.clone();
            let Some(o) = c["promises"].as_array_mut().and_then(|a| a.iter_mut().find(|p| p["id"] == i.as_str())).and_then(Value::as_object_mut) else { continue };
            if o.remove("void").is_none() {
                continue;
            }
            if let Some(s) = read(&c).filter(|s| !crate::clash::faults(s).iter().any(|m| m.starts_with(&format!("约定 {i}（")))) {
                *v = c;
                sc = s;
            }
        }
        let mut why: Vec<(String, String)> = crate::clash::faults(&sc).into_iter().filter_map(|m| new.iter().find(|i| m.starts_with(&format!("约定 {i}（"))).map(|i| (i.clone(), m.clone()))).collect();
        let pass: BTreeSet<String> = new.iter().filter(|i| !why.iter().any(|(w, _)| w == *i)).cloned().collect();
        match crate::canon::pledges(llm, &sc, &pass, true).await {
            Some(bad) => why.extend(bad.iter().map(|b| (b["promise"].as_str().unwrap_or("").to_string(), format!("{}：{}", b["kind"].as_str().unwrap_or(""), b["why"].as_str().unwrap_or(""))))),
            None => log.push("约定的文字没能核对，可以稍后再核一次".into()),
        }
        for i in &new {
            let w: Vec<&str> = why.iter().filter(|(x, _)| x == i).map(|(_, m)| m.as_str()).collect();
            if !w.is_empty() {
                if let Some(p) = pull(v, i) {
                    back.push((p, w.join("；")));
                }
            }
        }
        tried.extend(back.iter().filter_map(|(p, _)| p["text"].as_str().map(String::from)));
        sent_back += back.len();
        for (p, why) in &back {
            log.push(format!("退回约定“{}”：{why}", p["text"].as_str().unwrap_or("")));
        }
    }
    let n = ids(v).difference(&theirs).count();
    log.push(format!("写好 {n} 件可以答应的事，都撞过关键场面{}", if sent_back > 0 { format!("；中途退回 {sent_back} 次") } else { String::new() }));
}

/// 从一段设想生成指定版本。返回（情景，格式问题，过程记录，这个版本还缺什么）。
pub async fn make(llm: &Llm, premise: &str, kind: &crate::draft::Kind, t: Tier, say: Say<'_>) -> anyhow::Result<(Value, Vec<String>, Vec<String>, Vec<String>)> {
    let mut paper = crate::ctx::Base::default();
    let (mut v, errs, mut log) = crate::draft::draft(llm, premise, kind, say, &mut paper).await?;
    if errs.is_empty() {
        crate::draft::prune(&mut v, &mut log);
    }
    let left = if errs.is_empty() { fit_out(llm, &mut v, t, true, &mut log, say, &mut paper).await } else { vec!["先修好格式问题".into()] };
    if errs.is_empty() {
        crate::draft::tidy(&mut v, t == Tier::Pro, &mut log);
        say("核对圆满的结局来得合不合理");
        crate::earned::mend(llm, &mut v, &mut log, &mut paper).await;
    }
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
        v.as_object_mut().unwrap().remove("promises");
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
        assert_eq!(st.len(), 6, "{st:?}");
        assert!(pro.len() > st.len() && pro.iter().any(|x| x.starts_with("没有自己会做的事")), "{pro:?}");
        // 样例是早先写的，还没有给场面备几种走法
        let mut full = crate::promise::with_promises(sc(&grad()));
        assert_eq!(missing(&full, Tier::Pro).len(), 1);
        for n in &mut full.nodes {
            let p = crate::scenario::Presentation { fits: "试".into(), ..n.presentations[0].clone() };
            n.presentations.splice(0..0, vec![p; 3]);
        }
        assert_eq!(missing(&full, Tier::Pro), Vec::<String>::new(), "样例情景三个版本都齐");
    }

    #[test]
    fn promises_from_the_model_are_screened() {
        let mut v = bare();
        v["promises"] = json!([{ "id": "mine", "to": "B", "text": "作者写的", "keep": [{ "card": "ask_private", "target": "A" }], "kept": "好。", "broken": "唉。", "late": "晚了。" }]);
        let theirs = BTreeSet::from(["mine".to_string()]);
        let p = |id: &str, to: &str, keep: Value| json!({ "id": id, "to": to, "text": "帮忙问问", "keep": keep, "avoid": [], "void": null, "kept": "她点点头。", "broken": "她没说话。", "late": "她收起手机。" });
        let add = json!({ "promises": [
            p("ok", "B", json!({ "card": "tell_private", "to": "A", "target": null })),
            p("mine", "B", json!([{ "card": "ask_private", "target": "A" }])),
            p("nobody", "Q", json!([{ "card": "ask_private", "target": "A" }])),
            p("no_card", "B", json!([{ "card": "没有这张卡" }])),
            p("again", "B", json!([{ "card": "ask_private", "target": "A" }])),
        ] });
        let (ok, no) = take(&mut v, &add, &theirs);
        assert_eq!(ok, BTreeSet::from(["ok".to_string()]), "{no:?}");
        assert_eq!(no.len(), 4);
        assert_eq!(v["promises"].as_array().unwrap().len(), 2);
        assert_eq!(v["promises"][0]["text"], "作者写的");
        assert!(pull(&mut v, "ok").is_some() && v["promises"].as_array().unwrap().len() == 1);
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
