//! 必经体验：哪种玩法会漏掉、卡在哪、条件是不是写得太宽，以及不让模型靠放宽条件来过关。
//!
//! 判断都由程序做：模拟得出每一项是被哪条素材、哪个节点或兜底场面带出来的；
//! 卡点从条件里用到的标记、信息倒推能设置它们的素材。

use crate::engine::{self, World, PLAYER};
use crate::expr::{self, Expr, Op};
use crate::scenario::{Effect, Must, Scenario};
use crate::sim::{self, Style, Summary};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// 每种风格漏掉多少算需要处理（百分数）。
pub const MISS_WARN: f64 = 5.0;
/// 条件里并列的来源超过这个数，多半是把各种行为都算进去了。
const TOO_MANY: usize = 8;

fn sets(effects: &[Effect], p: &[String], by_target: bool) -> bool {
    match p {
        [k, f] if k == "flag" => effects.iter().any(|e| e.flag.as_deref() == Some(f)),
        [k, t] if k == "task" => effects.iter().any(|e| e.task.as_ref().is_some_and(|x| &x.id == t && x.delta > 0)),
        [k, who, f] if k == "knows" => effects.iter().any(|e| {
            e.inform.as_ref().is_some_and(|i| &i.fact == f && i.to.iter().any(|t| t == who || t == "all" || (t == "present" && (who == PLAYER || by_target))))
        }),
        _ => false,
    }
}

fn atoms(cond: &str) -> Vec<Vec<String>> {
    let mut ps = Vec::new();
    if let Ok(e) = expr::parse(cond) {
        expr::paths(&e, &mut ps);
    }
    ps
}

/// 能让这个条件里的某一小项成立的事件素材。
pub fn providers<'a>(sc: &'a Scenario, cond: &str) -> Vec<&'a crate::scenario::Storylet> {
    let ps = atoms(cond);
    sc.storylets
        .iter()
        .filter(|s| ps.iter().any(|p| matches!(p.as_slice(), [k, id] if k == "seen" && id == &s.id) || sets(&s.effects, p, matches!(p.as_slice(), [_, who, _] if s.target.as_ref() == Some(who)))))
        .collect()
}

/// 至少要走几步才可能让条件成立（下界）。None 表示没有任何途径。
fn depth(sc: &Scenario, e: &Expr, on_path: &mut Vec<String>) -> Option<u32> {
    match e {
        Expr::Num(_) | Expr::Not(_) => Some(0),
        Expr::And(l, r) => Some(depth(sc, l, on_path)?.max(depth(sc, r, on_path)?)),
        Expr::Or(l, r) => match (depth(sc, l, on_path), depth(sc, r, on_path)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        },
        Expr::Cmp(l, Op::Ge | Op::Gt | Op::Eq, _) => depth(sc, l, on_path),
        Expr::Cmp(..) => Some(0),
        Expr::Path(p) => {
            let known = matches!(p.as_slice(), [k, who, f] if k == "knows" && sc.fact(f).is_some_and(|x| x.known_by.contains(who)));
            if known || !matches!(p[0].as_str(), "flag" | "task" | "knows" | "seen") || sc.nodes.iter().any(|n| sets(&n.effects, p, true)) {
                return Some(0);
            }
            let key = p.join(".");
            if on_path.contains(&key) || on_path.len() > 12 {
                return None;
            }
            on_path.push(key);
            let best = providers(sc, &p.join(".")).into_iter().filter_map(|s| Some(1 + cond_depth(sc, &s.when, on_path)?)).min();
            on_path.pop();
            best
        }
    }
}

fn cond_depth(sc: &Scenario, cond: &Option<String>, on_path: &mut Vec<String>) -> Option<u32> {
    match cond {
        None => Some(0),
        Some(c) => depth(sc, &expr::parse(c).ok()?, on_path),
    }
}

/// 素材写成人看得懂的一步：“私下聊聊”周晚（ask_d_parents）。
fn step_name(sc: &Scenario, s: &crate::scenario::Storylet) -> String {
    let card = sc.card(&s.card).map_or(s.card.as_str(), |c| c.name.as_str());
    let t = s.target.as_deref().map(|t| sc.role(t).map(|r| r.name.clone()).or_else(|| sc.fact(t).map(|f| format!("“{}”", f.text.chars().take(12).collect::<String>()))).unwrap_or_default()).unwrap_or_default();
    format!("“{card}”{t}（{}）", s.id)
}

/// 为什么会漏掉：能带出它的素材、各自出现的比例、至少要几步、卡在什么条件上。
pub fn diagnose(sc: &Scenario, s: &Summary, m: &Must) -> String {
    let rate = |id: &str| s.storylets.get(id).copied().unwrap_or(0) as f64 * 100.0 / s.runs.max(1) as f64;
    let mut ps = providers(sc, &m.when);
    if ps.is_empty() {
        return "没有任何事件素材能让它的条件成立".into();
    }
    ps.sort_by(|a, b| rate(&b.id).total_cmp(&rate(&a.id)));
    let n = ps.len();
    let list: Vec<String> = ps
        .iter()
        .take(4)
        .map(|st| {
            let why = match (cond_depth(sc, &st.when, &mut vec![]), &st.when) {
                (None, Some(w)) => format!("，条件 {w} 没有途径成立"),
                (Some(d), Some(w)) if d > 0 => format!("，前面至少还要先走对 {d} 步，条件 {w}"),
                (_, Some(w)) => format!("，条件 {w}"),
                _ => String::new(),
            };
            format!("{} 只在 {:.0}% 的局里出现{why}", step_name(sc, st), rate(&st.id))
        })
        .collect();
    format!("能带出它的素材有 {n} 条：{}", list.join("；"))
}

/// 这一步之后新成立的必经体验，是被什么带出来的。
pub(crate) fn note_sources(sc: &Scenario, w: &World, ev: &[engine::Event], got: &mut std::collections::BTreeMap<String, String>) {
    for m in &sc.musts {
        if got.contains_key(&m.id) || !engine::holds(w, &Some(m.when.clone())) {
            continue;
        }
        let bring = format!("bring:{}", m.id);
        let st = ev.iter().filter_map(|e| e.storylet.as_deref()).find(|x| !x.starts_with("bring:") && !x.starts_with("promise:"));
        let node = ev.iter().find_map(|e| e.node.as_deref());
        let src = if ev.iter().any(|e| e.storylet.as_deref() == Some(&bring)) {
            "bring".to_string()
        } else {
            match (st, node) {
                (Some(s), _) if providers(sc, &m.when).iter().any(|p| p.id == s) => format!("s:{s}"),
                (_, Some(n)) => format!("n:{n}"),
                (Some(s), None) => format!("s:{s}"),
                _ if ev.iter().all(|e| e.kind == "system") => "start".into(),
                _ => "other".into(),
            }
        };
        got.insert(m.id.clone(), src);
    }
}

/// 模拟之后，必经体验需要处理的问题。
pub fn findings(sc: &Scenario, s: &Summary) -> Vec<String> {
    let mut out = Vec::new();
    for m in &sc.musts {
        let head = format!("必经体验 {}（{}）", m.id, m.text);
        let routes = s.routes.get(&m.id).cloned().unwrap_or_default();
        let share = |n: usize| n as f64 * 100.0 / s.runs.max(1) as f64;
        // 条件太宽：怎么玩都算，等于没要求
        let wide = atoms(&m.when).into_iter().filter(|p| matches!(p[0].as_str(), "flag" | "seen" | "knows" | "task")).collect::<BTreeSet<_>>().len();
        if routes.contains_key("start") {
            out.push(format!("{head}条件太宽：一开局就成立，等于没有要求。写成玩家真的碰到那件事才成立"));
            continue;
        }
        if wide > TOO_MANY {
            out.push(format!("{head}条件太宽：并列了 {wide} 种情况，几乎做什么都算。只留真正等于经历到这件事的那几种"));
        }
        let miss: Vec<(Style, f64)> = Style::ALL.into_iter().map(|st| (st, s.missed(&m.id, st))).filter(|x| x.1 >= MISS_WARN).collect();
        if !miss.is_empty() {
            let who = miss.iter().map(|(st, p)| format!("{} {p:.0}%", st.name())).collect::<Vec<_>>().join("、");
            let bring = match &m.bring {
                None => "还没有兜底场面 bring",
                Some(_) => "兜底场面 bring 出现之后，条件仍然不成立：检查它的 effects",
            };
            out.push(format!("{head}有人会漏掉，漏掉的比例：{who}。{}。{bring}", diagnose(sc, s, m)));
        }
        // 玩家自己走到的路
        let own: usize = routes.iter().filter(|(k, _)| k.starts_with("s:")).map(|(_, n)| n).sum();
        let by_node: usize = routes.iter().filter(|(k, _)| k.starts_with("n:")).map(|(_, n)| n).sum();
        let pair = |id: &str| sc.storylets.iter().find(|x| x.id == id).map(|x| (x.card.clone(), x.target.clone()));
        let ways: BTreeSet<_> = routes.keys().filter_map(|k| k.strip_prefix("s:")).filter_map(pair).collect();
        if by_node == 0 && ways.len() < 2 {
            out.push(format!("{head}玩家自己能走到它的路只有 {} 条，至少要两条（找不同的人，或用不同的行动）。{}", ways.len(), diagnose(sc, s, m)));
        } else if by_node == 0 && m.bring.is_some() && share(own) < 20.0 {
            out.push(format!("{head}只有 {:.0}% 的局是玩家自己走到的，其余全靠兜底：把线索往前放，或降低素材的条件。{}", share(own), diagnose(sc, s, m)));
        }
    }
    out
}

/// 初稿必须满足的结构：有必经体验、每项有兜底场面，而且兜底放出来真的能让它成立。
pub fn gaps(v: &Value) -> Vec<String> {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return vec![] };
    let mut out = Vec::new();
    if sc.musts.len() < 2 {
        out.push("必经体验 musts 至少写 2 条".into());
    }
    for m in &sc.musts {
        let Some(b) = &m.bring else {
            out.push(format!("必经体验 {}：缺兜底场面 bring（unit, by, scope, text, effects）", m.id));
            continue;
        };
        // 结局和落地状态看的标记，代表玩家做了什么；兜底只能带来处境，不能替玩家设上
        let decided: Vec<&str> = b
            .effects
            .iter()
            .filter_map(|e| e.flag.as_deref())
            .filter(|f| sc.endings.iter().filter_map(|e| e.when.as_deref()).any(|c| atoms(c).iter().any(|p| p.len() == 2 && p[0] == "flag" && p[1] == *f)))
            .collect();
        if !decided.is_empty() {
            out.push(format!("必经体验 {}：兜底场面直接设置了决定结局的标记 {}，等于替玩家做了选择。兜底只把事情带到面前（告诉一条信息，或设一个“碰到了这件事”的新标记），when 也相应写成“面对过”而不是“选完了”", m.id, decided.join("、")));
        }
        let (mut w, _) = engine::new_world(&sc);
        engine::apply_effects(&sc, &mut w, &b.effects, &[PLAYER.to_string(), b.by.clone()], "兜底");
        if !engine::holds(&w, &Some(m.when.clone())) {
            out.push(format!("必经体验 {}：兜底场面 bring 的 effects 发生之后，条件 {} 还是不成立。让 effects 直接设置条件里的标记或信息", m.id, m.when));
        }
    }
    out
}

/// 初稿常把必经体验写成“碰到了，并且选完了”，或者让兜底场面替玩家选。这两种都由程序改成“碰到了”。
/// 只在条件锁定之前（写初稿时）用。
pub fn face(v: &mut Value, log: &mut Vec<String>) {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return };
    let choices: BTreeSet<String> = sc.endings.iter().filter_map(|e| e.when.as_deref()).flat_map(atoms).filter(|p| p.len() == 2 && p[0] == "flag").map(|p| p[1].clone()).collect();
    for (i, m) in sc.musts.iter().enumerate() {
        let Some(b) = &m.bring else { continue };
        let keep: Vec<bool> = b.effects.iter().map(|e| !e.flag.as_ref().is_some_and(|f| choices.contains(f))).collect();
        let effects: Vec<Effect> = b.effects.iter().zip(&keep).filter(|(_, k)| **k).map(|(e, _)| e.clone()).collect();
        let (mut w, _) = engine::new_world(&sc);
        engine::apply_effects(&sc, &mut w, &effects, &[PLAYER.to_string(), b.by.clone()], "兜底");
        let ok = |c: &str| engine::holds(&w, &Some(c.to_string()));
        if effects.len() == b.effects.len() && ok(&m.when) {
            continue;
        }
        let must = &mut v["musts"][i];
        if let Some(a) = must["bring"]["effects"].as_array_mut() {
            let mut k = keep.iter();
            a.retain(|_| *k.next().unwrap_or(&true));
        }
        if !ok(&m.when) {
            let left: Vec<&str> = clauses(&m.when).into_iter().filter(|c| ok(c)).collect();
            if left.is_empty() {
                let f = format!("faced_{}", m.id);
                must["when"] = serde_json::json!(format!("({}) or flag.{f}", m.when));
                if let Some(a) = must["bring"]["effects"].as_array_mut() {
                    a.push(serde_json::json!({ "flag": f }));
                }
            } else {
                must["when"] = serde_json::json!(left.join(" and "));
            }
        }
        log.push(format!("必经体验 {} 改成“面对过”就算，不要求选完", m.id));
    }
}

/// 最外层用 and 连着的几小句。最外层有 or 时整句算一句。
fn clauses(cond: &str) -> Vec<&str> {
    let (mut depth, mut from, mut out) = (0, 0, Vec::new());
    for (i, c) in cond.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ' ' if depth == 0 && cond[i..].starts_with(" or ") => return vec![cond.trim()],
            ' ' if depth == 0 && cond[i..].starts_with(" and ") => {
                out.push(cond[from..i].trim());
                from = i + 5;
            }
            _ => {}
        }
    }
    out.push(cond[from..].trim());
    out
}

/// 一条必经体验第一次出现时的样子。以后改它，都拿这个比。
#[derive(Debug, Clone)]
pub struct Base {
    pub id: String,
    text: String,
    when: String,
    doc: Value,
}

/// 把还没登记过的必经体验登记下来。
pub fn remember(base: &mut Vec<Base>, doc: &Value) {
    for m in doc["musts"].as_array().into_iter().flatten() {
        let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
        if !s("id").is_empty() && !base.iter().any(|b| b.id == s("id")) {
            base.push(Base { id: s("id"), text: s("text"), when: s("when"), doc: doc.clone() });
        }
    }
}

/// 同一份内容下，新条件是不是比旧条件更容易成立。是的话返回（旧，新）成立的百分比。
fn widened(doc: &Value, old: &str, new: &str) -> Option<(f64, f64)> {
    if old == new || old.trim().is_empty() {
        return None;
    }
    let mut sc: Scenario = serde_json::from_value(doc.clone()).ok()?;
    sc.musts.clear();
    if !sc.validate().is_empty() {
        return None;
    }
    let (mut a, mut b, mut n) = (0, 0, 0);
    for (k, style) in Style::ALL.into_iter().enumerate() {
        let mut rng = sim::Rng::new(19 + k as u64 * 7919);
        for _ in 0..60 {
            let w = sim::run_once(&sc, style, &mut rng).world;
            n += 1;
            a += engine::holds(&w, &Some(old.into())) as usize;
            b += engine::holds(&w, &Some(new.into())) as usize;
        }
    }
    let p = |x: usize| x as f64 * 100.0 / n as f64;
    (p(b) > p(a) + 2.0).then(|| (p(a), p(b)))
}

/// 修改后的情景有没有靠放宽、删掉必经体验来过关。返回（编号，说明）。
pub fn loosened(base: &[Base], doc: &Value) -> Vec<(String, String)> {
    let now: Vec<&Value> = doc["musts"].as_array().into_iter().flatten().collect();
    let mut out = Vec::new();
    for b in base {
        let same = now.iter().find(|m| m["id"] == b.id.as_str());
        // 换个编号重写同一条，也按同一条比
        let renamed = || now.iter().find(|m| !base.iter().any(|x| m["id"] == x.id.as_str()) && m["text"].as_str().is_some_and(|t| crate::mind::overlap(t, &b.text) >= 0.5));
        let Some(m) = same.or_else(renamed) else {
            out.push((b.id.clone(), format!("必经体验 {} 被删掉了", b.id)));
            continue;
        };
        if let Some((x, y)) = widened(&b.doc, &b.when, m["when"].as_str().unwrap_or("")) {
            out.push((b.id.clone(), format!("必经体验 {} 的条件被放宽了：内容没变，成立的比例从 {x:.0}% 变成 {y:.0}%", b.id)));
        }
    }
    out
}

/// 初稿自动修正用：把被放宽或删掉的必经体验恢复成原来的条件，保留新加的兜底场面。
pub fn restore(base: &[Base], doc: &mut Value, log: &mut Vec<String>) {
    for (id, why) in loosened(base, doc) {
        let Some(b) = base.iter().find(|b| b.id == id) else { continue };
        if !doc["musts"].is_array() {
            doc["musts"] = json!([]);
        }
        if let Some(arr) = doc["musts"].as_array_mut() {
            match arr.iter_mut().find(|m| m["id"] == id.as_str()) {
                Some(m) => m["when"] = json!(b.when),
                None => arr.extend(b.doc["musts"].as_array().into_iter().flatten().find(|m| m["id"] == id.as_str()).cloned()),
            }
        }
        log.push(format!("{why}，已恢复"));
    }
}

/// 漏掉得越多分越高，用来比较修正前后（每条 0 到 20）。
pub fn penalty(sc: &Scenario, s: &Summary) -> usize {
    sc.musts.iter().map(|m| Style::ALL.iter().map(|st| s.missed(&m.id, *st)).sum::<f64>() / Style::ALL.len() as f64 / 5.0).sum::<f64>().round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{load_file, Bring};

    fn grad() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let mut sc = load_file(&p).unwrap();
        sc.musts = vec![Must { id: "knew".into(), text: "知道家里其实同意".into(), when: "knows.player.parents_ok".into(), bring: None }];
        sc
    }
    fn bring(effects: Value) -> Option<Bring> {
        serde_json::from_value(json!({ "unit": 2, "by": "D", "scope": "private", "text": "周晚来找你。", "effects": effects })).unwrap()
    }

    #[test]
    fn diagnosis_names_the_blocking_step() {
        let sc = grad();
        let f = findings(&sc, &sim::simulate(&sc, 60, 5));
        assert!(f[0].contains("有人会漏掉") && f[0].contains("ask_d_parents") && f[0].contains("至少还要先走对 1 步") && f[0].contains("还没有兜底场面"), "{f:?}");
        assert!(f.iter().any(|m| m.contains("路只有 1 条")), "{f:?}");
    }

    #[test]
    fn a_fallback_scene_brings_it_to_everyone_and_leaves_time_to_act() {
        let mut sc = grad();
        sc.musts[0].bring = bring(json!([{ "inform": { "fact": "parents_ok", "to": ["present"] } }]));
        assert!(sc.validate().is_empty(), "{:?}", sc.validate());
        let s = sim::simulate(&sc, 60, 5);
        for st in Style::ALL {
            assert_eq!(s.missed("knew", st), 0.0);
        }
        assert!(s.routes["knew"]["bring"] > 0 && s.routes["knew"].keys().any(|k| k.starts_with("s:")));
        // 已经自己碰到的人，不会再看到兜底
        let mut rng = sim::Rng::new(3);
        for _ in 0..40 {
            let r = sim::run_once(&sc, Style::Quiet, &mut rng);
            assert_eq!(r.must_src["knew"] == "bring", r.world.brought.contains("knew"));
        }
        sc.musts[0].bring.as_mut().unwrap().unit = 3;
        assert!(!sc.validate().is_empty(), "最后一节课才兜底，来不及做决定");
    }

    #[test]
    fn a_fallback_that_does_not_deliver_is_a_gap() {
        let mut sc = grad();
        sc.musts[0].bring = bring(json!([{ "flag": "something_else" }]));
        let g = gaps(&serde_json::to_value(&sc).unwrap());
        assert!(g.iter().any(|m| m.contains("至少写 2 条")) && g.iter().any(|m| m.contains("还是不成立")), "{g:?}");
    }

    #[test]
    fn a_fallback_may_not_choose_for_the_player() {
        let mut sc = grad();
        sc.endings[0].when = Some("flag.told_truth".into());
        sc.musts[0].when = "flag.told_truth or knows.player.parents_ok".into();
        sc.musts[0].bring = bring(json!([{ "flag": "told_truth" }]));
        assert!(gaps(&serde_json::to_value(&sc).unwrap()).iter().any(|m| m.contains("替玩家做了选择")));
    }

    #[test]
    fn loosening_is_caught_but_a_new_route_is_not() {
        let doc = serde_json::to_value(grad()).unwrap();
        let mut base = vec![];
        remember(&mut base, &doc);
        // 靠并列别的行为来过关
        let mut c = doc.clone();
        c["musts"][0]["when"] = json!("knows.player.parents_ok or flag.asked_b or flag.asked_a");
        assert_eq!(loosened(&base, &c).len(), 1);
        // 换个编号也算
        c["musts"][0]["id"] = json!("knew2");
        assert_eq!(loosened(&base, &c).len(), 1);
        let mut log = vec![];
        restore(&base, &mut c, &mut log);
        assert!(c["musts"].as_array().unwrap().iter().any(|m| m["id"] == "knew" && m["when"] == "knows.player.parents_ok"));
        // 删掉
        let mut d = doc.clone();
        d["musts"] = json!([]);
        assert_eq!(loosened(&base, &d).len(), 1);
        // 真的加了一条新路（新标记），不算放宽
        let mut e = doc.clone();
        e["storylets"].as_array_mut().unwrap().push(json!({ "id": "form_trace", "card": "observe", "priority": 5, "once": true, "narrate": "报名表上有擦过的痕迹。", "effects": [{ "flag": "saw_erased" }] }));
        e["musts"][0]["when"] = json!("knows.player.parents_ok or flag.saw_erased");
        assert!(loosened(&base, &e).is_empty(), "{:?}", loosened(&base, &e));
    }

    #[test]
    fn conditions_that_accept_anything_are_flagged() {
        let mut sc = grad();
        sc.musts[0].when = "knows.player.jiang_no".into();
        assert!(findings(&sc, &sim::simulate(&sc, 10, 1))[0].contains("一开局就成立"));
        sc.musts[0].when = ["asked_a", "asked_b", "asked_d", "b_open", "called_out", "cornered_b", "group_known", "in_group", "open_plan"].map(|f| format!("flag.{f}")).join(" or ");
        assert!(findings(&sc, &sim::simulate(&sc, 10, 1))[0].contains("条件太宽"));
    }

    #[test]
    fn facing_it_is_enough() {
        let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml")).unwrap();
        let mut v: Value = serde_yaml::from_str(&text).unwrap();
        let who = v["roles"][0]["id"].clone();
        v["endings"][0]["when"] = serde_json::json!("flag.sent_it");
        let bring = |e: Value| serde_json::json!({ "unit": 2, "by": who, "scope": "private", "text": "他把名单递给你。", "effects": e });
        v["musts"] = serde_json::json!([
            { "id": "a", "text": "名单到了手里", "when": "flag.got_it and (flag.sent_it or flag.kept_it)", "bring": bring(serde_json::json!([{ "flag": "got_it" }, { "flag": "sent_it" }])) },
            { "id": "b", "text": "得决定交不交", "when": "flag.sent_it or flag.kept_it", "bring": bring(serde_json::json!([{ "flag": "sent_it" }])) },
        ]);
        assert_eq!(gaps(&v).len(), 2);
        face(&mut v, &mut vec![]);
        assert_eq!(gaps(&v), Vec::<String>::new());
        assert_eq!(v["musts"][0]["when"], "flag.got_it");
        assert_eq!(v["musts"][0]["bring"]["effects"], serde_json::json!([{ "flag": "got_it" }]));
        assert_eq!(v["musts"][1]["when"], "(flag.sent_it or flag.kept_it) or flag.faced_b");
        let same = v.clone();
        face(&mut v, &mut vec![]);
        assert_eq!(v, same, "改好的不再动");
    }
}
