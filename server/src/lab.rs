//! Pro 的实验与研究特性：幕后视图、条件对比、导出模拟数据。
//!
//! - 幕后视图：一局里每个人私下做了什么，按时间排开；复盘课给学生看，作者工具里给研究者看。
//! - 条件对比：只改情景里的一个条件，其余不变，用同一批模拟玩家、同一组随机数各跑一遍。
//! - 导出：只有模拟局。真实学生的记录不从这里出去。

use crate::engine::{Event, World, PLAYER};
use crate::scenario::{FactKind, Reveal, Scenario};
use crate::sim::{Rng, Run, Style};
use serde::Serialize;
use serde_json::{json, Value};

// ───────── 幕后视图 ─────────

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Beat {
    pub unit: u32,
    /// 课上 / 课间
    pub when: &'static str,
    pub who: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// 做了什么，接在名字后面读
    pub what: String,
    /// 说的原话（模型人物才有）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// 说的是哪件事，作者写的原文。和 said 对照，能看出走样
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fact: Option<String>,
    /// 这之后两个人的亲疏
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bond: Option<&'static str>,
    /// 玩家当时看得到
    pub seen: bool,
}

fn name(sc: &Scenario, id: &str) -> String {
    if id == PLAYER { "你".into() } else { sc.role(id).map_or(id, |r| r.name.as_str()).to_string() }
}

/// 一局的幕后，按时间排；玩家自己的行动也在里面，看得出前因后果。
/// open 为假时（给学生）不出现“永不揭示”而玩家又没得知的信息。
pub fn backstage(sc: &Scenario, w: &World, events: &[Event], open: bool) -> Vec<Beat> {
    let shown = |id: &str| open || w.knows.get(PLAYER).is_some_and(|k| k.contains(id)) || sc.fact(id).is_some_and(|f| f.reveal != Reveal::Never);
    let mut out: Vec<((u32, u64, u8), Beat)> = Vec::new();
    for e in events.iter().filter(|e| e.kind == "action") {
        let b = Beat { unit: e.unit, when: "课上", who: PLAYER.into(), name: "你".into(), to: None, what: e.text.clone(), said: None, fact: None, bond: None, seen: true };
        out.push(((e.unit, e.seq, 0), b));
    }
    for m in &w.agents.moves {
        if m.fact.as_deref().is_some_and(|f| !shown(f)) {
            continue;
        }
        let to = m.to.as_deref().map(|t| name(sc, t)).unwrap_or_default();
        let what = match m.kind.as_str() {
            "tell" if m.to.as_deref() == Some(PLAYER) => "告诉你".to_string(),
            "tell" => format!("私下告诉{to}"),
            "approach" => format!("走近{to}"),
            "avoid" => format!("躲开{to}"),
            "seek" => "想来找你".into(),
            "act" => m.act.as_deref().and_then(|id| sc.acts.iter().find(|a| a.id == id)).map(|a| a.label.clone()).unwrap_or_default(),
            _ if m.phase == "visit" => "来找你".into(),
            _ if m.line.is_some() => "对你说".into(),
            _ => continue,
        };
        let b = Beat {
            unit: m.unit,
            when: if m.phase == "reaction" { "课上" } else { "课间" },
            who: m.who.clone(),
            name: name(sc, &m.who),
            to: m.to.clone(),
            what,
            said: m.line.clone(),
            fact: m.fact.as_deref().and_then(|f| sc.fact(f)).map(|f| f.text.clone()),
            bond: m.bond.map(crate::mind::bond_word),
            seen: m.shown || m.phase != "offscreen" || m.act.as_deref().and_then(|id| sc.acts.iter().find(|a| a.id == id)).is_some_and(|a| a.trace.is_some()),
        };
        out.push(((m.unit, m.seq, 1), b));
    }
    out.sort_by_key(|(k, _)| *k);
    out.into_iter().map(|(_, b)| b).collect()
}

// ───────── 条件 ─────────

#[derive(Debug, Clone, Serialize)]
pub struct Level {
    pub value: String,
    pub label: String,
}

/// 情景里可以单独改的一个条件。
#[derive(Debug, Clone, Serialize)]
pub struct Factor {
    pub id: String,
    pub label: String,
    /// 情景现在的取值
    pub base: String,
    pub levels: Vec<Level>,
}

const TRUST: [&str; 7] = ["很不信任", "不信任", "有点戒备", "一般", "有点信任", "信任", "很信任"];

fn scale(words: impl Fn(i32) -> String) -> Vec<Level> {
    (-3..=3).map(|v| Level { value: v.to_string(), label: words(v) }).collect()
}

fn yes_no(yes: &str, no: &str) -> Vec<Level> {
    vec![Level { value: "1".into(), label: yes.into() }, Level { value: "0".into(), label: no.into() }]
}

fn start_bond(sc: &Scenario, a: &str, b: &str) -> i32 {
    // 与 pro::init 一致：后写的为准
    sc.roles.iter().filter_map(|r| if r.id == a { r.bonds.get(b) } else if r.id == b { r.bonds.get(a) } else { None }).next_back().copied().unwrap_or(0)
}

pub fn factors(sc: &Scenario) -> Vec<Factor> {
    let mut out = Vec::new();
    for r in &sc.roles {
        out.push(Factor { id: format!("trust:{}", r.id), label: format!("{}一开始对你的信任", r.name), base: r.trust.to_string(), levels: scale(|v| TRUST[(v + 3) as usize].into()) });
    }
    for (i, a) in sc.roles.iter().enumerate() {
        for b in &sc.roles[i + 1..] {
            out.push(Factor { id: format!("bond:{}:{}", a.id, b.id), label: format!("{}和{}一开始的亲疏", a.name, b.name), base: start_bond(sc, &a.id, &b.id).to_string(), levels: scale(|v| crate::mind::bond_word(v).into()) });
        }
    }
    for f in &sc.facts {
        for r in &sc.roles {
            let base = if f.known_by.contains(&r.id) { "1" } else { "0" };
            out.push(Factor { id: format!("knows:{}:{}", f.id, r.id), label: format!("{}一开始知不知道：{}", r.name, f.text), base: base.into(), levels: yes_no("知道", "不知道") });
        }
    }
    for a in &sc.acts {
        out.push(Factor { id: format!("act:{}", a.id), label: format!("这件事会不会发生：{}", a.label), base: "1".into(), levels: yes_no("可能发生", "不会发生") });
    }
    out
}

/// 只改这一个条件，别的一字不动。
pub fn with(sc: &Scenario, factor: &str, value: &str) -> Result<Scenario, String> {
    let f = factors(sc).into_iter().find(|f| f.id == factor).ok_or("没有这个条件")?;
    if !f.levels.iter().any(|l| l.value == value) {
        return Err("没有这个取值".into());
    }
    let mut s = sc.clone();
    if value == f.base {
        return Ok(s);
    }
    let parts: Vec<&str> = factor.split(':').collect();
    let n: i32 = value.parse().map_err(|_| "没有这个取值")?;
    match parts[..] {
        ["trust", r] => s.roles.iter_mut().filter(|x| x.id == r).for_each(|x| x.trust = n),
        ["bond", a, b] => {
            for r in &mut s.roles {
                if r.id == a {
                    r.bonds.insert(b.into(), n);
                } else if r.id == b {
                    r.bonds.remove(a);
                }
            }
        }
        ["knows", fact, r] => {
            for x in s.facts.iter_mut().filter(|x| x.id == fact) {
                x.known_by.retain(|k| k != r);
                if n == 1 {
                    x.known_by.push(r.into());
                }
            }
        }
        ["act", id] => s.acts.retain(|a| a.id != id),
        _ => return Err("没有这个条件".into()),
    }
    let errs = s.validate();
    if errs.is_empty() { Ok(s) } else { Err(format!("这样改之后情景不成立：{}", errs.join("；"))) }
}

// ───────── 模拟 ─────────

/// 第 i 局：同一个种子、玩法、局号在每一组里用同一串随机数，差别只来自改掉的条件。
pub fn play(sc: &Scenario, style: Style, seed: u64, i: u64) -> Run {
    let k = Style::ALL.iter().position(|s| *s == style).unwrap_or(0) as u64;
    let s = seed.wrapping_mul(1_000_003) ^ k.wrapping_mul(7919) ^ i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut rng = Rng::new(s);
    let picks = crate::sim::any_picks(sc, &mut rng);
    crate::sim::run_salted(sc, style, &mut rng, true, picks, s | 1)
}

/// 一局模拟的完整状态和事件。
pub fn replayed(sc: &Scenario, w: &World) -> (World, Vec<Event>) {
    crate::whatif::replay(sc, &w.history, w)
}

struct Group {
    value: String,
    label: String,
    runs: Vec<(Style, Run)>,
}

pub struct Trial {
    factor: Factor,
    groups: Vec<Group>,
    seed: u64,
    scenarios: Vec<Scenario>,
}

/// 各组各跑 per_style × 5 种玩法。第一组永远是情景原样。
pub fn run(sc: &Scenario, factor: &str, values: &[String], per_style: usize, seed: u64) -> Result<Trial, String> {
    let f = factors(sc).into_iter().find(|f| f.id == factor).ok_or("没有这个条件")?;
    let mut vs = vec![f.base.clone()];
    for v in values {
        if !vs.contains(v) {
            vs.push(v.clone());
        }
    }
    if vs.len() < 2 {
        return Err("选一个和现在不同的取值".into());
    }
    if vs.len() > 4 {
        return Err("一次最多比四组".into());
    }
    let (mut groups, mut scenarios) = (Vec::new(), Vec::new());
    for v in vs {
        let s = with(sc, factor, &v)?;
        let label = f.levels.iter().find(|l| l.value == v).map(|l| l.label.clone()).unwrap_or_default();
        let runs = Style::ALL.into_iter().flat_map(|st| (0..per_style).map(move |i| (st, i))).map(|(st, i)| (st, play(&s, st, seed, i as u64))).collect();
        groups.push(Group { value: v, label, runs });
        scenarios.push(s);
    }
    Ok(Trial { factor: f, groups, seed, scenarios })
}

fn tells(w: &World) -> impl Iterator<Item = &crate::pro::MoveLog> {
    w.agents.moves.iter().filter(|m| m.kind == "tell" && m.to.as_deref() != Some(PLAYER))
}

/// 均值与方差。
fn stat(v: &[f64]) -> (f64, f64) {
    let n = v.len().max(1) as f64;
    let m = v.iter().sum::<f64>() / n;
    (m, v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n)
}

type Measure<'a> = Box<dyn Fn(&Run) -> f64 + 'a>;

/// 对比表。big 表示和原样那组的差别超过三倍标准误，不像是碰巧。
pub fn table(sc: &Scenario, t: &Trial) -> Value {
    let yes = |b: bool| if b { 1.0 } else { 0.0 };
    let mut ms: Vec<(&str, String, bool, Measure)> = Vec::new();
    for e in &sc.endings {
        ms.push(("结局", e.label.clone(), true, Box::new(move |r| yes(r.ending == e.id))));
    }
    for n in &sc.nodes {
        for l in &n.landings {
            ms.push(("关键场面", if sc.nodes.iter().filter(|x| x.landings.iter().any(|y| y.label == l.label)).count() > 1 { format!("第 {} 节课：{}", n.window[0], l.label) } else { l.label.clone() }, true, Box::new(move |r| yes(r.landings.get(&n.id).is_some_and(|x| x.0 == l.id)))));
        }
    }
    ms.push(("传话", "每局私下传话几次".into(), false, Box::new(|r| tells(&r.world).count() as f64)));
    ms.push(("传话", "有人来找你".into(), true, Box::new(move |r| yes(r.world.agents.moves.iter().any(|m| m.phase == "visit")))));
    for f in sc.facts.iter().filter(|f| f.kind != FactKind::Fact) {
        ms.push(("传话", format!("私下传开：{}", f.text), true, Box::new(move |r| yes(tells(&r.world).any(|m| m.fact.as_deref() == Some(&f.id))))));
    }
    for p in &sc.roles {
        ms.push(("关系", format!("{}最后对你的信任", p.name), false, Box::new(move |r| r.world.rel.get(&p.id).map_or(0.0, |x| x.trust as f64))));
    }
    for (i, a) in sc.roles.iter().enumerate() {
        for b in &sc.roles[i + 1..] {
            ms.push(("关系", format!("{}和{}最后的亲疏", a.name, b.name), false, Box::new(move |r| crate::pro::bond(&r.world, &a.id, &b.id) as f64)));
        }
    }
    let rows: Vec<Value> = ms
        .iter()
        .map(|(sec, label, pct, f)| {
            let st: Vec<(f64, f64)> = t.groups.iter().map(|g| stat(&g.runs.iter().map(|(_, r)| f(r)).collect::<Vec<_>>())).collect();
            let cells: Vec<Value> = st
                .iter()
                .zip(&t.groups)
                .map(|(&(m, v), g)| {
                    let n = g.runs.len().max(1) as f64;
                    let d = m - st[0].0;
                    json!({ "text": if *pct { format!("{:.0}%", m * 100.0) } else { format!("{m:.1}") }, "value": m, "big": d.abs() > 1e-9 && d.abs() > 3.0 * ((v + st[0].1) / n).sqrt() })
                })
                .collect();
            json!({ "section": sec, "label": label, "cells": cells })
        })
        .collect();
    json!({
        "factor": t.factor.label,
        "seed": t.seed,
        "runs": t.groups[0].runs.len(),
        "groups": t.groups.iter().map(|g| json!({ "value": g.value, "label": g.label, "base": g.value == t.factor.base })).collect::<Vec<_>>(),
        "rows": rows,
    })
}

// ───────── 导出 ─────────

fn csv_line(out: &mut String, cells: &[String]) {
    let q = |c: &String| if c.contains([',', '"', '\n', '\r']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c.clone() };
    out.push_str(&cells.iter().map(q).collect::<Vec<_>>().join(","));
    out.push_str("\r\n");
}

/// 一个 zip，里面几张表：每局一行、经过、人物行动、谁得知了什么、关系变化。都标明是模拟数据。
pub fn export(sc: &Scenario, t: &Trial) -> Vec<u8> {
    let s = |x: &str| x.to_string();
    let head = |cols: &[&str]| {
        let mut o = String::from("\u{feff}");
        csv_line(&mut o, &["取值", "局", "玩法"].iter().chain(cols).map(|c| c.to_string()).collect::<Vec<_>>());
        o
    };
    let mut cols = vec![s("结局"), s("私下传话次数"), s("有人来找玩家")];
    cols.extend(sc.roles.iter().flat_map(|r| [format!("{}最后的信任", r.name), format!("{}最后的合作意愿", r.name)]));
    cols.extend(sc.nodes.iter().map(|n| format!("关键场面：{}", n.purpose)));
    let mut runs = head(&cols.iter().map(String::as_str).collect::<Vec<_>>());
    let mut events = head(&["节课", "序号", "类型", "谁", "内容", "谁看得到"]);
    let mut moves = head(&["节课", "时候", "谁", "做了什么", "对谁", "哪件事", "信息原文", "玩家看得到", "之后的亲疏"]);
    let mut learns = head(&["节课", "谁", "哪件事", "信息原文", "从哪得知"]);
    let mut rels = head(&["节课", "谁", "信任或合作", "变化", "原因"]);
    let text = |id: &str| sc.fact(id).map_or(String::new(), |f| f.text.clone());
    for (g, gs) in t.groups.iter().zip(&t.scenarios) {
        for (i, (st, r)) in g.runs.iter().enumerate() {
            let w = &r.world;
            let pre = [g.label.clone(), (i + 1).to_string(), s(st.name())];
            let put = |o: &mut String, rest: Vec<String>| csv_line(o, &pre.iter().cloned().chain(rest).collect::<Vec<_>>());
            let mut row = vec![
                sc.endings.iter().find(|e| e.id == r.ending).map_or(r.ending.clone(), |e| e.label.clone()),
                tells(w).count().to_string(),
                s(if w.agents.moves.iter().any(|m| m.phase == "visit") { "是" } else { "否" }),
            ];
            row.extend(sc.roles.iter().flat_map(|p| {
                let x = w.rel.get(&p.id).cloned().unwrap_or_default();
                [x.trust.to_string(), x.coop.to_string()]
            }));
            row.extend(sc.nodes.iter().map(|n| {
                let id = w.nodes.get(&n.id).and_then(|x| x.landing.clone()).unwrap_or_default();
                n.landings.iter().find(|l| l.id == id).map_or(id.clone(), |l| l.label.clone())
            }));
            put(&mut runs, row);
            let (_, evs) = crate::whatif::replay(gs, &w.history, w);
            for e in evs.iter().filter(|e| e.kind != "check") {
                let kind = match e.kind.as_str() {
                    "action" => "玩家行动",
                    "say" => "台词",
                    "node" => "关键场面",
                    "system" => "进程",
                    _ => "旁白",
                };
                let who = e.actor.as_deref().map(|a| name(sc, a)).unwrap_or_default();
                put(&mut events, vec![e.unit.to_string(), e.seq.to_string(), s(kind), who, e.text.clone(), e.visible_to.iter().map(|v| name(sc, v)).collect::<Vec<_>>().join("、")]);
            }
            for m in &w.agents.moves {
                let what = match m.kind.as_str() {
                    "tell" => s("告诉"),
                    "approach" => s("走近"),
                    "avoid" => s("躲开"),
                    "seek" => s("想来找玩家"),
                    "act" => m.act.as_deref().and_then(|id| sc.acts.iter().find(|a| a.id == id)).map(|a| a.label.clone()).unwrap_or_default(),
                    _ => s("什么都没做"),
                };
                let when = match m.phase.as_str() {
                    "reaction" => "课上",
                    "visit" => "来找玩家",
                    _ => "课间",
                };
                let f = m.fact.clone().unwrap_or_default();
                put(&mut moves, vec![m.unit.to_string(), s(when), name(sc, &m.who), what, m.to.as_deref().map(|x| name(sc, x)).unwrap_or_default(), f.clone(), text(&f), s(if m.shown { "是" } else { "否" }), m.bond.map_or(String::new(), |b| b.to_string())]);
            }
            for l in &w.learn_log {
                put(&mut learns, vec![l.unit.to_string(), name(sc, &l.who), l.fact.clone(), text(&l.fact), l.via.clone()]);
            }
            for c in &w.rel_log {
                put(&mut rels, vec![c.unit.to_string(), name(sc, &c.role), s(if c.field == "trust" { "信任" } else { "合作意愿" }), c.delta.to_string(), c.cause.clone()]);
            }
        }
    }
    let about = format!(
        "这是模拟数据：人物和玩家都由程序扮演，没有真人参与，不能当作关于真实人群的结论。\r\n\r\n情景：{}（{}，第 {} 版）\r\n改的条件：{}\r\n各组：{}\r\n人物：固定（按规则反应，不用模型）\r\n每组局数：{}（五种玩法各 {}）\r\n随机种子：{}\r\n\r\n同一个情景、条件和种子再跑一次，结果完全一样。\r\n",
        sc.title, sc.id, sc.version, t.factor.label,
        t.groups.iter().map(|g| if g.value == t.factor.base { format!("{}（原样）", g.label) } else { g.label.clone() }).collect::<Vec<_>>().join("、"),
        t.groups[0].runs.len(), t.groups[0].runs.len() / Style::ALL.len(), t.seed
    );
    zip(&[("说明.txt", format!("\u{feff}{about}")), ("每局一行.csv", runs), ("经过.csv", events), ("人物行动.csv", moves), ("得知信息.csv", learns), ("关系变化.csv", rels)])
}

fn crc32(data: &[u8]) -> u32 {
    let table: Vec<u32> = (0..256u32).map(|i| (0..8).fold(i, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })).collect();
    !data.iter().fold(!0u32, |c, b| table[((c ^ *b as u32) & 0xff) as usize] ^ (c >> 8))
}

/// 不压缩的 zip，文件名用 UTF-8。
fn zip(files: &[(&str, String)]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, text) in files {
        let (at, n) = (out.len() as u32, text.len() as u32);
        let mut h = Vec::new();
        h.extend(20u16.to_le_bytes()); // 解压需要的版本
        h.extend(0x0800u16.to_le_bytes()); // 文件名是 UTF-8
        h.extend([0, 0, 0, 0]); // 不压缩、时间
        h.extend(0x21u16.to_le_bytes()); // 日期：1980-01-01，导出内容因此可以逐字节重现
        h.extend(crc32(text.as_bytes()).to_le_bytes());
        h.extend(n.to_le_bytes());
        h.extend(n.to_le_bytes());
        h.extend((name.len() as u16).to_le_bytes());
        h.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&h);
        out.extend(name.as_bytes());
        out.extend(text.as_bytes());
        dir.extend(b"PK\x01\x02");
        dir.extend(20u16.to_le_bytes());
        dir.extend(&h);
        dir.extend([0; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let (at, k) = (out.len() as u32, files.len() as u16);
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(k.to_le_bytes());
    out.extend(k.to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grad() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        crate::scenario::load_file(&p).unwrap()
    }

    #[test]
    fn one_condition_changes_one_thing() {
        let sc = grad();
        let j = |s: &Scenario| serde_json::to_value(s).unwrap();
        for f in factors(&sc) {
            assert_eq!(j(&with(&sc, &f.id, &f.base).unwrap()), j(&sc), "{}", f.id);
            let v = &f.levels.iter().find(|l| l.value != f.base).unwrap().value;
            if let Ok(s) = with(&sc, &f.id, v) {
                // 改完再看，这个条件是新值（人物行动去掉后就没有了），别的条件都没动
                for g in factors(&s) {
                    let was = factors(&sc).into_iter().find(|x| x.id == g.id).unwrap().base;
                    assert_eq!(g.base, if g.id == f.id { v.clone() } else { was }, "改 {} 时 {} 变了", f.id, g.id);
                }
            }
        }
        assert!(with(&sc, "trust:A", "9").is_err());
        assert!(with(&sc, "nope", "1").is_err());
    }

    #[test]
    fn same_seed_same_result_and_runs_differ() {
        let sc = grad();
        let f = factors(&sc).into_iter().find(|f| f.id.starts_with("bond:")).unwrap();
        let other = if f.base == "3" { "-3" } else { "3" }.to_string();
        let a = run(&sc, &f.id, &[other.clone()], 6, 5).unwrap();
        let b = run(&sc, &f.id, &[other], 6, 5).unwrap();
        assert_eq!(table(&sc, &a), table(&sc, &b));
        let z = export(&sc, &a);
        assert_eq!(z, export(&sc, &b));
        assert!(z.starts_with(b"PK\x03\x04"));
        // 同一种玩法的几局，人物做的事不会都一样
        let first = |k: usize| format!("{:?}", a.groups[0].runs[k].1.world.agents.moves);
        assert!((1..6).any(|k| first(k) != first(0)));
        assert!(run(&sc, &f.id, &[], 2, 1).is_err(), "只有原样一组不成对比");
    }

    #[test]
    fn replay_matches_the_run() {
        let sc = grad();
        for i in 0..8 {
            let r = play(&sc, Style::Explorer, 3, i);
            let (w, ev) = crate::whatif::replay(&sc, &r.world.history, &r.world);
            assert_eq!(w.ending, r.world.ending);
            assert_eq!(w.agents.moves, r.world.agents.moves);
            let b = backstage(&sc, &w, &ev, true);
            assert!(b.iter().any(|x| x.who != PLAYER));
            assert!(b.windows(2).all(|p| p[0].unit <= p[1].unit));
        }
    }

    #[test]
    fn students_never_see_what_is_never_revealed() {
        let mut sc = grad();
        let r = (0..20).map(|i| play(&sc, Style::Random, 1, i)).find(|r| tells(&r.world).any(|m| !r.world.knows[PLAYER].contains(m.fact.as_deref().unwrap()))).expect("总有玩家不知道的传话");
        let id = tells(&r.world).map(|m| m.fact.clone().unwrap()).find(|f| !r.world.knows[PLAYER].contains(f)).unwrap();
        sc.facts.iter_mut().filter(|f| f.id == id).for_each(|f| f.reveal = Reveal::Never);
        let text = sc.fact(&id).unwrap().text.clone();
        assert!(backstage(&sc, &r.world, &[], false).iter().all(|b| b.fact.as_ref() != Some(&text)));
        assert!(backstage(&sc, &r.world, &[], true).iter().any(|b| b.fact.as_ref() == Some(&text)));
    }

    #[test]
    fn crc_is_standard() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
