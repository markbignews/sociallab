//! Pro：多 Agent 模拟（P1：规则版 Agent）。
//!
//! 每个人物是一个 Agent，从封闭的动作清单里选一件事做：私下告诉某人一件事、靠近或回避某人、
//! 来找玩家、做一件作者允许的事、或者什么都不做。Agent 只负责“选”，引擎负责“算”：
//! - 知识隔离：只能告诉别人自己确实知道的事；
//! - 秘密门槛：对玩家的信任、和对方的亲疏不够时，私密的事不会说；
//! - 作者允许的事要满足作者写的条件，效果由作者定义。
//! 规则版 Agent 按“和谁亲近、知道什么、信不信任玩家”给每个动作打分，按权重随机挑一个。
//! 随机数由局面决定（同样的经过得到同样的选择），所以“如果”推演可以复现。
//! P2 会把“选”换成模型，裁判和动作清单不变。

use crate::engine::{self, ActionError, ActionReq, Event, World, PLAYER};
use crate::scenario::{FactKind, Scenario, Scope};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    /// 这一局是否由人物 Agent 参与（Pro）。
    pub on: bool,
    /// 角色之间的亲疏，键为排好序的 "A|C"。
    pub bonds: BTreeMap<String, i32>,
    /// 心里话，复盘时揭开。
    pub thoughts: Vec<Thought>,
    /// 每一步 Agent 行动的记录。
    pub moves: Vec<MoveLog>,
    /// 等着下节课来找玩家的人。
    pub seeking: Option<String>,
    /// 哪几节课已经有人来找过玩家（每节课最多一次）。
    pub sought: BTreeSet<u32>,
    /// 已经做过的作者行动。
    pub acted: BTreeSet<String>,
    /// 模型 Agent 事先做好的决定（键见 key）。没有时用规则版。重放时照用，所以结果一致。
    pub decided: BTreeMap<String, Decision>,
    /// 这一局人物自己的随机数。0 表示只看经过（正式的局、试玩、检查都是 0）；对比实验里每局不同。
    #[serde(skip_serializing_if = "is_zero")]
    pub salt: u64,
    /// 用了模型决定的次数 / 模型的决定被裁判作废的次数。
    pub by_model: u32,
    pub overruled: u32,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// 一个 Agent 的决定：选了清单里的哪一项，外加（可选的）一句话和心里话。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Decision {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought: Option<String>,
}

impl Decision {
    pub fn of(m: &Move) -> Self {
        let mut d = Decision::default();
        match m {
            Move::Tell { fact, to } => {
                d.kind = "tell".into();
                d.fact = Some(fact.clone());
                d.to = Some(to.clone());
            }
            Move::Approach { to } => {
                d.kind = "approach".into();
                d.to = Some(to.clone());
            }
            Move::Avoid { to } => {
                d.kind = "avoid".into();
                d.to = Some(to.clone());
            }
            Move::Seek => d.kind = "seek".into(),
            Move::Act { id } => {
                d.kind = "act".into();
                d.act = Some(id.clone());
            }
            Move::Idle => d.kind = "idle".into(),
        }
        d
    }
    pub fn to_move(&self) -> Move {
        let s = |o: &Option<String>| o.clone().unwrap_or_default();
        match self.kind.as_str() {
            "tell" => Move::Tell { fact: s(&self.fact), to: s(&self.to) },
            "approach" => Move::Approach { to: s(&self.to) },
            "avoid" => Move::Avoid { to: s(&self.to) },
            "seek" => Move::Seek,
            "act" => Move::Act { id: s(&self.act) },
            _ => Move::Idle,
        }
    }
}

/// 决定的键：阶段 + 玩家走到第几步 + 第几节课 + 谁。
pub fn key(phase: &str, w: &World, who: &str) -> String {
    format!("{phase}:{}:{}:{who}", w.history.len(), w.unit)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Thought {
    pub unit: u32,
    pub seq: u64,
    pub who: String,
    pub name: String,
    /// 当时在做什么（第三人称）
    pub doing: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MoveLog {
    pub unit: u32,
    pub who: String,
    /// tell / approach / avoid / seek / act / idle / visit
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<String>,
    /// reaction（对玩家行动的反应）/ offscreen（课后幕后）/ visit（来找玩家）
    pub phase: String,
    /// 这一步是模型 Agent 决定的
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model: bool,
    /// 玩家当时看得到（两个人在说悄悄话、明显走近或疏远、来找你）
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shown: bool,
    /// 发生在第几个事件之后，幕后视图据此排先后
    #[serde(default)]
    pub seq: u64,
    /// 说的原话（模型写的）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    /// 这之后和对方的亲疏
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bond: Option<i32>,
}

/// 桌上画出来的人物动静。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Mark {
    /// whisper（说悄悄话）/ close（走近了）/ apart（疏远了）/ visit（来找你）
    pub kind: String,
    pub a: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
}

/// 刚过去的课后和这节课开始时，玩家看得到的人物动静。
pub fn marks(w: &World) -> Vec<Mark> {
    if !w.agents.on || w.chapter_done {
        return vec![];
    }
    let mut out = Vec::new();
    for m in w.agents.moves.iter().filter(|m| m.shown && (m.unit + 1 == w.unit && m.phase == "offscreen" || m.unit == w.unit && m.phase == "visit")) {
        let kind = match (m.phase.as_str(), m.kind.as_str()) {
            ("visit", _) => "visit",
            (_, "tell") => "whisper",
            (_, "approach") => "close",
            (_, "avoid") => "apart",
            _ => continue,
        };
        let mk = Mark { kind: kind.into(), a: m.who.clone(), b: if kind == "visit" { None } else { m.to.clone() } };
        if !out.contains(&mk) {
            out.push(mk);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Move {
    Tell { fact: String, to: String },
    Approach { to: String },
    Avoid { to: String },
    Seek,
    Act { id: String },
    Idle,
}

fn pair(a: &str, b: &str) -> String {
    if a < b { format!("{a}|{b}") } else { format!("{b}|{a}") }
}

pub fn bond(w: &World, a: &str, b: &str) -> i32 {
    w.agents.bonds.get(&pair(a, b)).copied().unwrap_or(0)
}

fn shift_bond(w: &mut World, a: &str, b: &str, d: i32) {
    let v = w.agents.bonds.entry(pair(a, b)).or_insert(0);
    *v = (*v + d).clamp(-3, 3);
}

/// 开局：从角色卡写入初始亲疏。
pub fn init(sc: &Scenario, w: &mut World) {
    for r in &sc.roles {
        for (o, v) in &r.bonds {
            w.agents.bonds.insert(pair(&r.id, o), *v);
        }
    }
}

fn name<'a>(sc: &'a Scenario, id: &'a str) -> &'a str {
    sc.role(id).map(|r| r.name.as_str()).unwrap_or(id)
}

fn knows(w: &World, who: &str, fact: &str) -> bool {
    w.knows.get(who).is_some_and(|k| k.contains(fact))
}

/// 一章里同一对人之间最多说几次悄悄话（不分谁对谁）。
pub const PAIR_WHISPERS: usize = 2;

/// 两个人之间课后说过几次悄悄话（不分方向）。
fn whispers(w: &World, a: &str, b: &str) -> usize {
    w.agents.moves.iter().filter(|m| m.phase == "offscreen" && m.kind == "tell" && m.to.as_deref().is_some_and(|t| (m.who == a && t == b) || (m.who == b && t == a))).count()
}

/// 某人课后一共听过几次悄悄话；only_now 为真时只算这节课。
fn heard(w: &World, who: &str, only_now: bool) -> usize {
    w.agents.moves.iter().filter(|m| m.phase == "offscreen" && m.kind == "tell" && m.to.as_deref() == Some(who) && (!only_now || m.unit == w.unit)).count()
}

/// 课后能不能去跟 o 说悄悄话：同一对人一章最多两次；一个人一节课后只听一个人说。
fn may_whisper(w: &World, who: &str, o: &str) -> bool {
    whispers(w, who, o) < PAIR_WHISPERS && heard(w, o, true) == 0
}

/// 局面决定的随机数：同样的经过得到同样的选择。
fn rng_for(w: &World, who: &str, salt: u64) -> crate::sim::Rng {
    let mut h: u64 = 1469598103934665603;
    for b in who.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    // 只取玩家的经过和 Agent 的经过：Lite / Standard 多写几条旁白不会改变人物的选择，重放时结果一致
    let n = (w.history.len() as u64) << 20 | w.agents.moves.len() as u64;
    crate::sim::Rng::new(h ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (w.unit as u64) << 48 ^ salt ^ w.agents.salt.rotate_left(17))
}

/// 这个人此刻能做的事和各自的倾向。only_player：玩家刚找过他，只在“跟玩家说”与“不说”之间选。
pub fn options(sc: &Scenario, w: &World, who: &str, phase: &str) -> Vec<(Move, f64)> {
    let mut out = vec![(Move::Idle, if phase == "reaction" { 2.0 } else { 0.8 })];
    let trust = w.rel.get(who).map_or(0, |r| r.trust);
    let others: Vec<&str> = sc.roles.iter().map(|r| r.id.as_str()).filter(|r| *r != who).collect();
    for f in &sc.facts {
        if !knows(w, who, &f.id) {
            continue;
        }
        let base = match f.kind {
            FactKind::Rumor => 1.3,
            FactKind::Private => 0.7,
            FactKind::Opinion => 0.5,
            FactKind::Fact => 0.15,
        };
        // 告诉玩家：只在玩家找过他（反应）或他来找玩家（来访）时
        if phase == "reaction" && !knows(w, PLAYER, &f.id) && trust >= f.trust_needed() {
            out.push((Move::Tell { fact: f.id.clone(), to: PLAYER.into() }, base * (1.0 + trust.max(0) as f64 * 0.3)));
        }
        if phase == "offscreen" {
            for o in &others {
                let b = bond(w, who, o);
                if !knows(w, o, &f.id) && b >= f.bond_needed() && may_whisper(w, who, o) {
                    // 已经说过的一对、听得多的人，倾向低一些：消息往不同的人那里走
                    let spread = 1.0 / (1.0 + whispers(w, who, o) as f64) / (1.0 + 0.5 * heard(w, o, false) as f64);
                    out.push((Move::Tell { fact: f.id.clone(), to: o.to_string() }, base * (1.0 + b.max(0) as f64 * 0.35) * spread));
                }
            }
        }
    }
    if phase == "offscreen" {
        for o in &others {
            let b = bond(w, who, o);
            if (0..=1).contains(&b) {
                // 去找还不够亲近的人才算一件事；跟最好的朋友待着不算
                out.push((Move::Approach { to: o.to_string() }, 0.35 + 0.15 * b as f64));
            } else if b < 0 {
                out.push((Move::Avoid { to: o.to_string() }, 0.3 + 0.2 * (-b) as f64));
            }
        }
        // 来找玩家：每节课最多一个人；要么有话可以说，要么信任已经很高
        if !w.agents.sought.contains(&w.unit) && w.agents.seeking.is_none() && w.unit < sc.units {
            let has_words = sc.facts.iter().any(|f| knows(w, who, &f.id) && !knows(w, PLAYER, &f.id) && trust >= f.trust_needed());
            if has_words || trust >= 2 {
                out.push((Move::Seek, 0.6 + 0.3 * trust.max(0) as f64));
            }
        }
        for a in sc.acts.iter().filter(|a| a.by == who && !w.agents.acted.contains(&a.id) && engine::holds(w, &a.when)) {
            out.push((Move::Act { id: a.id.clone() }, a.weight.unwrap_or(1.0)));
        }
    }
    out
}

fn pick(rng: &mut crate::sim::Rng, opts: &[(Move, f64)]) -> Move {
    let total: f64 = opts.iter().map(|(_, w)| w).sum();
    let mut x = rng.unit() * total;
    for (m, wt) in opts {
        if x < *wt {
            return m.clone();
        }
        x -= wt;
    }
    Move::Idle
}

/// 规则版的“心里话”。P2 由模型写。
fn thought_for(sc: &Scenario, w: &World, who: &str, m: &Move) -> String {
    let n = |id: &str| if id == PLAYER { "你".to_string() } else { name(sc, id).to_string() };
    let trust = w.rel.get(who).map_or(0, |r| r.trust);
    match m {
        Move::Tell { fact, to } => {
            let b = if to == PLAYER { trust } else { bond(w, who, to) };
            match (sc.fact(fact).map(|f| f.kind), b) {
                (Some(FactKind::Rumor), _) => format!("也不知道是不是真的，可{}应该听听。", n(to)),
                (Some(FactKind::Private), b) if b >= 3 => format!("这种事，也只敢跟{}说。", n(to)),
                (Some(FactKind::Private), _) => "说出来会不会后悔？……算了。".to_string(),
                _ => format!("{}好像还不知道。", n(to)),
            }
        }
        Move::Approach { to } => match bond(w, who, to) {
            b if b >= 2 => format!("这种时候，还是{}靠得住。", n(to)),
            b if b <= 0 => format!("跟{}其实不熟，但总比一个人好。", n(to)),
            _ => format!("想听听{}怎么看。", n(to)),
        },
        Move::Avoid { to } => match bond(w, who, to) {
            b if b <= -2 => format!("看见{}就想起那件事。", n(to)),
            _ => format!("现在不想跟{}扯上关系。", n(to)),
        },
        Move::Seek => "有些话，也许可以跟你说。".into(),
        Move::Act { id } => sc.acts.iter().find(|a| &a.id == id).map(|a| if a.thought.is_empty() { a.label.clone() } else { a.thought.clone() }).unwrap_or_default(),
        Move::Idle => {
            let r = sc.role(who);
            r.map(|r| if !r.knot.is_empty() { r.knot.clone() } else if !r.fears.is_empty() { format!("别让人觉得我{}。", r.fears.trim_start_matches("被")) } else { "先看看再说。".into() })
                .unwrap_or_default()
        }
    }
}

fn doing_for(sc: &Scenario, who: &str, m: &Move) -> String {
    let me = name(sc, who);
    let n = |id: &str| if id == PLAYER { "你".to_string() } else { name(sc, id).to_string() };
    match m {
        Move::Tell { to, .. } => format!("{me}私下跟{}说了一件事", n(to)),
        Move::Approach { to } => format!("{me}去找{}", n(to)),
        Move::Avoid { to } => format!("{me}避开了{}", n(to)),
        Move::Seek => format!("{me}打算去找你"),
        Move::Act { id } => sc.acts.iter().find(|a| &a.id == id).map(|a| a.label.clone()).unwrap_or_default(),
        Move::Idle => format!("{me}什么也没做"),
    }
}

/// 裁判：检查动作合法后生效，写事件、心里话和记录。不合法的动作当作“什么都不做”。
fn apply(sc: &Scenario, w: &mut World, who: &str, m: Move, phase: &str, out: &mut Vec<Event>, d: Option<&Decision>) {
    let legal = match &m {
        Move::Tell { fact, to } => {
            let f = sc.fact(fact);
            knows(w, who, fact)
                && f.is_some_and(|f| if to == PLAYER { w.rel.get(who).map_or(0, |r| r.trust) >= f.trust_needed() } else { bond(w, who, to) >= f.bond_needed() })
                && (to == PLAYER || sc.role(to).is_some())
                && to != who
                && (to == PLAYER || phase != "offscreen" || may_whisper(w, who, to))
        }
        Move::Act { id } => sc.acts.iter().any(|a| &a.id == id && a.by == who && !w.agents.acted.contains(id) && engine::holds(w, &a.when)),
        Move::Approach { to } | Move::Avoid { to } => sc.role(to).is_some() && to != who,
        // 每节课最多一个人来找玩家：同时决定的第二个人作废
        Move::Seek => w.agents.seeking.is_none() && !w.agents.sought.contains(&w.unit),
        Move::Idle => true,
    };
    if d.is_some() {
        if legal { w.agents.by_model += 1 } else { w.agents.overruled += 1 }
    }
    // 不合法的决定整个作废（台词、心里话一起），换成“什么都不做”
    let d = d.filter(|_| legal);
    let line = d.and_then(|d| d.line.clone()).filter(|l| !l.trim().is_empty());
    let m = if legal { m } else { Move::Idle };
    let me = name(sc, who).to_string();
    let mut log = MoveLog { unit: w.unit, who: who.into(), kind: String::new(), to: None, fact: None, act: None, phase: phase.into(), model: d.is_some(), shown: phase == "visit", seq: w.seq, line: line.clone(), bond: None };
    match &m {
        Move::Tell { fact, to } => {
            let text = sc.fact(fact).map(|f| f.text.clone()).unwrap_or_default();
            let via = format!("{me}私下说的");
            engine::learn(w, to, fact, &via);
            if to == PLAYER {
                match &line {
                    Some(l) => {
                        engine::emit(w, out, "say", Some(who), l.clone(), vec![who.into(), PLAYER.into()]);
                        // 话里几乎没提到这件事：补一句旁白把意思交代清楚
                        if crate::mind::overlap(l, &text) < 0.25 {
                            let pr = sc.role(who).and_then(|r| r.pronoun.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| "她".into());
                            engine::emit(w, out, "narration", Some(who), format!("你听出了{pr}没说完的话：{text}"), vec![who.into(), PLAYER.into()]);
                        }
                    }
                    None => {
                        engine::emit(w, out, "narration", Some(who), format!("{me}压低声音告诉你：{text}"), vec![who.into(), PLAYER.into()]);
                    }
                }
                if let Some(e) = out.last_mut() {
                    e.revealed.push(fact.clone());
                }
            } else {
                shift_bond(w, who, to, 1);
                let t = match &line {
                    Some(l) => format!("{me}私下对{}说：“{l}”", name(sc, to)),
                    None => format!("{me}私下告诉{}：{text}", name(sc, to)),
                };
                engine::emit(w, out, "narration", Some(who), t, vec![who.into(), to.clone()]);
                // 玩家看得到两个人在说悄悄话，听不到内容
                engine::emit(w, out, "narration", Some(who), format!("课间，你看见{me}凑到{}耳边说了句什么。", name(sc, to)), vec![PLAYER.into()]);
            }
            log.kind = "tell".into();
            log.shown = log.shown || to != PLAYER;
            log.to = Some(to.clone());
            log.fact = Some(fact.clone());
        }
        Move::Approach { to } => {
            let before = bond(w, who, to);
            shift_bond(w, who, to, 1);
            let mut vis = vec![who.to_string(), to.clone()];
            if before < 2 && bond(w, who, to) >= 2 {
                vis.push(PLAYER.into());
                log.shown = true;
            }
            engine::emit(w, out, "narration", Some(who), format!("下课后，你看见{me}和{}凑在一起说了很久。", name(sc, to)), vis);
            log.kind = "approach".into();
            log.to = Some(to.clone());
        }
        Move::Avoid { to } => {
            let before = bond(w, who, to);
            shift_bond(w, who, to, -1);
            let mut vis = vec![who.to_string(), to.clone()];
            if before > -2 && bond(w, who, to) <= -2 {
                vis.push(PLAYER.into());
                log.shown = true;
            }
            engine::emit(w, out, "narration", Some(who), format!("{me}换了个位置，离{}远了一点。", name(sc, to)), vis);
            log.kind = "avoid".into();
            log.to = Some(to.clone());
        }
        Move::Seek => {
            w.agents.seeking = Some(who.into());
            log.kind = "seek".into();
        }
        Move::Act { id } => {
            let a = sc.acts.iter().find(|a| &a.id == id).expect("已检查").clone();
            w.agents.acted.insert(id.clone());
            engine::apply_effects(sc, w, &a.effects, &[who.to_string()], &a.label);
            let mut vis: Vec<String> = sc.roles.iter().map(|r| r.id.clone()).collect();
            if a.trace.is_some() {
                vis.push(PLAYER.into());
            }
            engine::emit(w, out, "narration", Some(who), a.trace.clone().unwrap_or_else(|| a.label.clone()), vis);
            log.kind = "act".into();
            log.act = Some(id.clone());
        }
        Move::Idle => {
            // 当着玩家的面（反应 / 来访）多说的一句
            if let (Some(l), true) = (&line, phase != "offscreen") {
                engine::emit(w, out, "say", Some(who), l.clone(), vec![who.into(), PLAYER.into()]);
            }
            log.kind = "idle".into()
        }
    }
    let text = d.and_then(|d| d.thought.clone()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| thought_for(sc, w, who, &m));
    let doing = if m == Move::Idle && phase != "offscreen" { format!("{me}没再多说") } else { doing_for(sc, who, &m) };
    let t = Thought { unit: w.unit, seq: w.seq, who: who.into(), name: me, doing, text };
    // 同一个人同一句心里话只记一次（比如心结）
    let repeat = w.agents.thoughts.iter().any(|x| x.who == t.who && x.text == t.text);
    if !t.text.is_empty() && !repeat {
        w.agents.thoughts.push(t);
    }
    log.bond = log.to.as_deref().filter(|t| *t != PLAYER).map(|t| bond(w, who, t));
    // 没说出口的（课后没有说话对象）不算原话
    if log.kind != "tell" && phase == "offscreen" {
        log.line = None;
    }
    w.agents.moves.push(log);
}

/// 新开一局；on 为真时人物 Agent 参与。
pub fn new_world(sc: &Scenario, on: bool) -> (World, Vec<Event>) {
    let (mut w, ev) = engine::new_world(sc);
    w.agents.on = on;
    (w, ev)
}

/// 照着一局重新开始（重放、“如果”推演用）：带上 Pro 开关和模型做过的决定。
pub fn new_world_like(sc: &Scenario, like: &World) -> (World, Vec<Event>) {
    let (mut w, ev) = new_world(sc, like.agents.on);
    w.agents.decided = like.agents.decided.clone();
    w.agents.salt = like.agents.salt;
    w.fixed = like.fixed;
    w.promises.on = like.promises.on;
    w.generated.picked = like.generated.picked.clone();
    (w, ev)
}

/// 有模型的决定就用，没有就用规则版。
fn choose(sc: &Scenario, w: &World, who: &str, phase: &str, salt: u64) -> (Move, Option<Decision>) {
    if let Some(d) = w.agents.decided.get(&key(phase, w, who)) {
        return (d.to_move(), Some(d.clone()));
    }
    let opts = options(sc, w, who, phase);
    (pick(&mut rng_for(w, who, salt), &opts), None)
}

/// 玩家这一步之后谁来反应（out 是 Lite 规则结算出的事件）。作者素材已经透露了信息时，人物不再多说。
pub fn reactor(sc: &Scenario, w: &World, req: &ActionReq, out: &[Event]) -> Option<String> {
    if w.chapter_done || out.iter().any(|e| !e.revealed.is_empty()) {
        return None;
    }
    let card = sc.card(&req.card)?;
    match (card.scope, req.target.as_deref().filter(|t| sc.role(t).is_some())) {
        (Scope::Private | Scope::Public, Some(t)) => Some(t.to_string()),
        _ => None,
    }
}

/// 玩家行动的统一入口：Pro 局让人物参与，其他局照 Lite 规则。
pub fn step(sc: &Scenario, w: &mut World, req: &ActionReq) -> Result<Vec<Event>, ActionError> {
    if w.agents.on { act(sc, w, req) } else { engine::apply_action(sc, w, req) }
}

/// 收束一节课的统一入口。
pub fn end(sc: &Scenario, w: &mut World) -> Result<(u32, Vec<Event>), ActionError> {
    end_with(sc, w, None)
}

pub fn end_with(sc: &Scenario, w: &mut World, gen: Option<&engine::UnitGen>) -> Result<(u32, Vec<Event>), ActionError> {
    if w.agents.on { finish(sc, w, gen) } else { engine::finish_unit_with(sc, w, gen) }
}

/// 玩家行动：先按 Lite 规则结算，再让被找的那个人（或当众时在场最受影响的人）有机会多说一句。
pub fn act(sc: &Scenario, w: &mut World, req: &ActionReq) -> Result<Vec<Event>, ActionError> {
    let mut out = engine::apply_action(sc, w, req)?;
    let more = react(sc, w, req, &out);
    out.extend(more);
    Ok(out)
}

/// 玩家这一步按 Lite 规则结算之后（lite 是结算出的事件），被找的那个人的反应。
/// Standard 导演改写作者台词时，先改写 lite，再接上这里的事件。
pub fn react(sc: &Scenario, w: &mut World, req: &ActionReq, lite: &[Event]) -> Vec<Event> {
    let mut out = Vec::new();
    if let Some(who) = reactor(sc, w, req, lite) {
        let (m, d) = choose(sc, w, &who, "reaction", 1);
        apply(sc, w, &who, m, "reaction", &mut out, d.as_ref());
    }
    out
}

/// 一节课结束：先是课后幕后（每人一件事），再按 Lite 规则收束；下节课开始时，想来找玩家的人来了。
pub fn finish(sc: &Scenario, w: &mut World, gen: Option<&engine::UnitGen>) -> Result<(u32, Vec<Event>), ActionError> {
    if w.chapter_done {
        return Err(ActionError::ChapterDone);
    }
    let mut out = offscreen(sc, w);
    let (u, ev) = engine::finish_unit_with(sc, w, gen)?;
    out.extend(ev);
    if !w.chapter_done {
        out.extend(visit(sc, w));
    }
    Ok((u, out))
}

/// 课后幕后：每个人做一件事。顺序由局面决定。
pub fn offscreen(sc: &Scenario, w: &mut World) -> Vec<Event> {
    let mut out = Vec::new();
    let mut order: Vec<String> = sc.roles.iter().map(|r| r.id.clone()).collect();
    let mut rng = rng_for(w, "order", 2);
    for i in (1..order.len()).rev() {
        let j = (rng.unit() * (i + 1) as f64) as usize;
        order.swap(i, j.min(i));
    }
    for who in order {
        let (mut m, mut d) = choose(sc, w, &who, "offscreen", 3);
        // 模型同时做的决定：对方这节课已经听别人说过、或这一对说够了次数。不是模型的错，改用规则版从现在能做的事里选
        if let (Some(_), Move::Tell { to, .. }) = (&d, &m) {
            if to != PLAYER && !may_whisper(w, &who, to) {
                m = pick(&mut rng_for(w, &who, 3), &options(sc, w, &who, "offscreen"));
                d = None;
            }
        }
        apply(sc, w, &who, m, "offscreen", &mut out, d.as_ref());
    }
    out
}

/// 来找玩家的人会说哪件事（私密的优先）；没有可说的返回 None。
pub fn visit_fact(sc: &Scenario, w: &World, who: &str) -> Option<String> {
    let trust = w.rel.get(who).map_or(0, |r| r.trust);
    let mut cands: Vec<&crate::scenario::Fact> = sc.facts.iter().filter(|f| knows(w, who, &f.id) && !knows(w, PLAYER, &f.id) && trust >= f.trust_needed()).collect();
    cands.sort_by_key(|f| match f.kind {
        FactKind::Private => 0,
        FactKind::Rumor => 1,
        FactKind::Opinion => 2,
        FactKind::Fact => 3,
    });
    cands.first().map(|f| f.id.clone())
}

/// 下节课开始：上节课决定来找玩家的人来了，说一件信任允许他说的事。
fn visit(sc: &Scenario, w: &mut World) -> Vec<Event> {
    let mut out = Vec::new();
    let Some(who) = w.agents.seeking.take() else { return out };
    w.agents.sought.insert(w.unit);
    let me = name(sc, &who).to_string();
    let trust = w.rel.get(&who).map_or(0, |r| r.trust);
    engine::emit(w, &mut out, "narration", Some(&who), format!("课间，{me}来找你。"), vec![who.clone(), PLAYER.into()]);
    // 挑一件他知道、你不知道、信任允许说的事；私密的优先
    let mut cands: Vec<&crate::scenario::Fact> = sc.facts.iter().filter(|f| knows(w, &who, &f.id) && !knows(w, PLAYER, &f.id) && trust >= f.trust_needed()).collect();
    cands.sort_by_key(|f| match f.kind {
        FactKind::Private => 0,
        FactKind::Rumor => 1,
        FactKind::Opinion => 2,
        FactKind::Fact => 3,
    });
    let m = match cands.first() {
        Some(f) => Move::Tell { fact: f.id.clone(), to: PLAYER.into() },
        None => Move::Idle,
    };
    // 模型只写他开口说的话和心里话；说哪件事由规则定
    let d = w.agents.decided.get(&key("visit", w, &who)).cloned().filter(|d| d.to_move() == m);
    if m == Move::Idle && d.as_ref().and_then(|d| d.line.as_ref()).is_none() {
        engine::emit(w, &mut out, "narration", Some(&who), format!("{me}在你旁边站了一会儿，最后只说了句“没事”。"), vec![who.clone(), PLAYER.into()]);
    }
    apply(sc, w, &who, m, "visit", &mut out, d.as_ref());
    out
}

/// 有没有 Pro 的内容（人物行动、亲疏、心结、心里话口吻）。
pub fn has_pro_content(sc: &Scenario) -> bool {
    !sc.acts.is_empty() || sc.roles.iter().any(|r| !r.bonds.is_empty() || !r.knot.is_empty() || !r.inner.is_empty())
}

/// 规则版 Pro 跑多局：结局分布、每件人物行动发生的比例、人物之间平均传几次话、有人来找主角的局占多少。
/// 给作者工具和 MCP 用。
/// 多局里一次都没发生过的人物行动。
pub fn idle_acts(sc: &Scenario) -> Vec<String> {
    use crate::sim::{Rng, Style};
    let mut rng = Rng::new(7);
    let mut done = BTreeSet::new();
    for style in Style::ALL {
        for _ in 0..40 {
            done.extend(crate::sim::run_once_mode(sc, style, &mut rng, true).world.agents.acted.iter().cloned());
        }
    }
    sc.acts.iter().filter(|a| !done.contains(&a.id)).map(|a| a.id.clone()).collect()
}

pub fn stats(sc: &Scenario, runs_per_style: usize, seed: u64) -> serde_json::Value {
    use crate::sim::{Rng, Style};
    let mut rng = Rng::new(seed);
    let (mut n, mut gossip, mut visit_runs) = (0usize, 0usize, 0usize);
    let mut endings = BTreeMap::<String, usize>::new();
    let mut acts = BTreeMap::<String, usize>::new();
    let mut told = BTreeMap::<String, usize>::new();
    let mut musts = BTreeMap::<String, usize>::new();
    for style in Style::ALL {
        for _ in 0..runs_per_style {
            let r = crate::sim::run_once_mode(sc, style, &mut rng, true);
            let w = &r.world;
            n += 1;
            *endings.entry(r.ending.clone()).or_default() += 1;
            for m in crate::sim::musts_met(sc, w) {
                *musts.entry(m.to_string()).or_default() += 1;
            }
            for a in &w.agents.acted {
                *acts.entry(a.clone()).or_default() += 1;
            }
            let mut seen = BTreeSet::new();
            for m in w.agents.moves.iter().filter(|m| m.kind == "tell") {
                if m.to.as_deref() != Some(PLAYER) {
                    gossip += 1;
                }
                if let Some(f) = &m.fact {
                    if seen.insert(f.clone()) {
                        *told.entry(f.clone()).or_default() += 1;
                    }
                }
            }
            if w.agents.moves.iter().any(|m| m.phase == "visit") {
                visit_runs += 1;
            }
        }
    }
    let pct = |k: usize| format!("{:.0}%", k as f64 * 100.0 / n.max(1) as f64);
    let mut warn = Vec::new();
    for a in &sc.acts {
        let k = acts.get(&a.id).copied().unwrap_or(0);
        if k == 0 {
            warn.push(format!("人物行动 {}（{}）在 {n} 局里一次都没发生：检查它的条件", a.id, a.label));
        }
    }
    for m in &sc.musts {
        let miss = n - musts.get(&m.id).copied().unwrap_or(0);
        if miss * 20 >= n {
            warn.push(format!("必经体验 {}（{}）有 {} 的局没经历到", m.id, m.text, pct(miss)));
        }
    }
    for e in &sc.endings {
        if endings.get(&e.id).copied().unwrap_or(0) == 0 {
            warn.push(format!("Pro 下结局 {}（{}）一次都没达到", e.id, e.label));
        }
    }
    serde_json::json!({
        "runs": n,
        "endings": sc.endings.iter().map(|e| format!("{} {}：{}", e.id, e.label, pct(endings.get(&e.id).copied().unwrap_or(0)))).collect::<Vec<_>>(),
        "acts": sc.acts.iter().map(|a| format!("{}（{}）：{}", a.id, a.label, pct(acts.get(&a.id).copied().unwrap_or(0)))).collect::<Vec<_>>(),
        "facts_passed_on": sc.facts.iter().filter(|f| f.kind != FactKind::Fact).map(|f| format!("{}：{} 的局里有人私下传过", f.id, pct(told.get(&f.id).copied().unwrap_or(0)))).collect::<Vec<_>>(),
        "musts": sc.musts.iter().map(|m| format!("{}（{}）：{} 的局经历到", m.id, m.text, pct(musts.get(&m.id).copied().unwrap_or(0)))).collect::<Vec<_>>(),
        "gossip_per_run": format!("{:.1}", gossip as f64 / n.max(1) as f64),
        "someone_comes_to_player": pct(visit_runs),
        "warnings": warn,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Rng, Style};

    fn grad() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        crate::scenario::load_file(&p).unwrap()
    }

    #[test]
    fn knowledge_isolation_and_secret_thresholds_hold_over_many_runs() {
        let sc = grad();
        let mut tells = 0;
        for (k, style) in Style::ALL.into_iter().enumerate() {
            let mut rng = Rng::new(31 + k as u64);
            for _ in 0..60 {
                let r = crate::sim::run_once_mode(&sc, style, &mut rng, true);
                let w = &r.world;
                for (i, l) in w.learn_log.iter().enumerate() {
                    if let Some(teller) = l.via.strip_suffix("私下说的") {
                        let id = sc.roles.iter().find(|x| x.name == teller).map(|x| x.id.clone()).unwrap();
                        let first = w.learn_log.iter().position(|x| x.who == id && x.fact == l.fact);
                        let initially = sc.fact(&l.fact).unwrap().known_by.contains(&id);
                        assert!(initially || first.is_some_and(|p| p < i), "{teller} 说出了自己当时还不知道的 {}", l.fact);
                        tells += 1;
                    }
                }
                // 作者行动只做一次，且都记录在案
                assert_eq!(w.agents.acted.len(), w.agents.moves.iter().filter(|m| m.kind == "act").count());
                // 每节课最多一个人来找玩家
                assert!(w.agents.moves.iter().filter(|m| m.phase == "visit").count() <= sc.units as usize);
            }
        }
        assert!(tells > 50, "Agent 之间应该经常传话，实际 {tells}");
    }

    #[test]
    fn private_fact_needs_trust_before_telling_player() {
        let sc = grad();
        let (mut w, _) = engine::new_world(&sc);
        w.rel.get_mut("B").unwrap().trust = 0;
        // 江禾知道 parents_ok（私密，门槛 2）：信任 0 时“告诉玩家”不在选项里，硬塞也会被裁判作废
        assert!(!options(&sc, &w, "B", "reaction").iter().any(|(m, _)| matches!(m, Move::Tell { to, .. } if to == PLAYER)));
        let mut out = vec![];
        apply(&sc, &mut w, "B", Move::Tell { fact: "parents_ok".into(), to: PLAYER.into() }, "reaction", &mut out, None);
        assert!(!knows(&w, PLAYER, "parents_ok"));
        assert_eq!(w.agents.moves.last().unwrap().kind, "idle");
        // 不知道的事不能说
        apply(&sc, &mut w, "A", Move::Tell { fact: "jiang_saw".into(), to: "C".into() }, "offscreen", &mut out, None);
        assert!(!knows(&w, "C", "jiang_saw"));
        // 信任够了就可以
        w.rel.get_mut("B").unwrap().trust = 2;
        apply(&sc, &mut w, "B", Move::Tell { fact: "parents_ok".into(), to: PLAYER.into() }, "reaction", &mut out, None);
        assert!(knows(&w, PLAYER, "parents_ok"));
    }

    #[test]
    fn runs_differ_and_every_ending_is_reachable() {
        let sc = grad();
        let mut rng = Rng::new(7);
        let mut paths = BTreeSet::new();
        let mut endings = BTreeMap::<String, usize>::new();
        let (mut acts, mut visits, mut gossip) = (0, 0, 0);
        for i in 0..200 {
            let r = crate::sim::run_once_mode(&sc, Style::ALL[i % Style::ALL.len()], &mut rng, true);
            let w = &r.world;
            let path: Vec<String> = w.agents.moves.iter().filter(|m| m.kind != "idle").map(|m| format!("{}{}{:?}{:?}{:?}", m.who, m.kind, m.to, m.fact, m.act)).collect();
            paths.insert(path);
            *endings.entry(w.ending.clone().unwrap_or_default()).or_default() += 1;
            acts += w.agents.acted.len();
            visits += w.agents.moves.iter().filter(|m| m.phase == "visit").count();
            gossip += w.agents.moves.iter().filter(|m| m.kind == "tell" && m.to.as_deref() != Some(PLAYER)).count();
        }
        eprintln!("不同的人物经过 {} / 200；结局 {endings:?}；作者行动 {acts}，来找玩家 {visits}，人物之间传话 {gossip}", paths.len());
        assert!(paths.len() >= 150, "200 局里人物的经过应该大多不同，实际 {}", paths.len());
        for e in &sc.endings {
            assert!(endings.get(&e.id).copied().unwrap_or(0) > 0, "结局 {} 一次都没达到", e.id);
        }
        assert!(acts > 0 && visits > 0 && gossip > 0);
    }

    #[test]
    fn replay_reproduces_a_pro_run() {
        let sc = grad();
        let mut rng = Rng::new(99);
        for _ in 0..20 {
            let r = crate::sim::run_once_mode(&sc, Style::Explorer, &mut rng, true);
            let (mut w, _) = new_world_like(&sc, &r.world);
            for s in &r.world.history {
                match s {
                    engine::Step::Act(a) => { step(&sc, &mut w, a).unwrap(); }
                    engine::Step::Finish => { end(&sc, &mut w).unwrap(); }
                }
            }
            assert_eq!(w.agents.moves, r.world.agents.moves);
            assert_eq!(w.ending, r.world.ending);
        }
    }

    #[test]
    fn marks_show_what_the_player_could_see() {
        let sc = grad();
        let (mut w, _) = new_world(&sc, true);
        let mut out = vec![];
        apply(&sc, &mut w, "C", Move::Tell { fact: "rumor_snob".into(), to: "D".into() }, "offscreen", &mut out, None);
        apply(&sc, &mut w, "A", Move::Approach { to: "D".into() }, "offscreen", &mut out, None); // 1 → 2：看得到
        apply(&sc, &mut w, "B", Move::Avoid { to: "A".into() }, "offscreen", &mut out, None); // 0 → -1：看不到
        assert!(marks(&w).is_empty(), "还在同一节课里，下节课才显示");
        w.unit += 1;
        let m = marks(&w);
        assert_eq!(m.iter().map(|m| m.kind.as_str()).collect::<Vec<_>>(), vec!["whisper", "close"]);
    }

    #[test]
    fn stats_report_acts_and_endings() {
        let sc = grad();
        let v = stats(&sc, 20, 3);
        assert_eq!(v["runs"], 100);
        assert_eq!(v["acts"].as_array().unwrap().len(), sc.acts.len());
        assert!(has_pro_content(&sc));
    }

    #[test]
    fn same_history_same_moves() {
        let sc = grad();
        let play = || {
            let (mut w, _) = engine::new_world(&sc);
            act(&sc, &mut w, &ActionReq { card: "ask_private".into(), target: Some("B".into()), to: None, promise: None }).unwrap();
            while !w.chapter_done {
                finish(&sc, &mut w, None).unwrap();
            }
            (w.agents.moves.clone(), w.ending.clone())
        };
        assert_eq!(play(), play());
    }
}

#[cfg(test)]
mod spread_tests {
    use super::*;

    fn grad() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        crate::scenario::load_file(&p).unwrap()
    }

    fn told(w: &mut World, unit: u32, who: &str, to: &str) {
        w.agents.moves.push(MoveLog { unit, who: who.into(), kind: "tell".into(), to: Some(to.into()), fact: None, act: None, phase: "offscreen".into(), model: false, shown: true, seq: 0, line: None, bond: None });
    }

    #[test]
    fn whispers_do_not_pile_on_one_pair_or_listener() {
        let sc = grad();
        let (mut w, _) = new_world(&sc, true);
        // 让江禾知道一件周晚和苏晴都不知道、又足够亲近能说的事
        w.knows.entry("B".into()).or_default().insert("sketch_sea".into());
        w.agents.bonds.insert(pair("B", "D"), 3);
        w.agents.bonds.insert(pair("A", "B"), 3);
        let tells_to = |w: &World, to: &str| options(&sc, w, "B", "offscreen").iter().any(|(m, _)| matches!(m, Move::Tell { to: t, .. } if t == to));
        assert!(tells_to(&w, "D"));
        // 这节课周晚已经听苏晴说过：江禾这节课不能再去找她，但可以找别人
        let u = w.unit;
        told(&mut w, u, "A", "D");
        assert!(!tells_to(&w, "D"));
        // 两个人之间已经说过两次：这一章不再说
        let (mut w2, _) = new_world(&sc, true);
        w2.knows = w.knows.clone();
        w2.agents.bonds = w.agents.bonds.clone();
        w2.unit = 3;
        told(&mut w2, 1, "B", "D");
        told(&mut w2, 2, "D", "B");
        assert!(!tells_to(&w2, "D"));
        assert!(tells_to(&w2, "A"));
    }

    #[test]
    fn no_pair_whispers_more_than_twice_in_a_chapter() {
        let sc = grad();
        let mut rng = crate::sim::Rng::new(11);
        for i in 0..300 {
            let st = crate::sim::Style::ALL[i % crate::sim::Style::ALL.len()];
            let w = crate::sim::run_once_mode(&sc, st, &mut rng, true).world;
            let mut per_unit = BTreeMap::<(u32, String), usize>::new();
            for m in w.agents.moves.iter().filter(|m| m.phase == "offscreen" && m.kind == "tell") {
                let to = m.to.clone().unwrap();
                assert!(whispers(&w, &m.who, &to) <= PAIR_WHISPERS);
                *per_unit.entry((m.unit, to)).or_default() += 1;
            }
            assert!(per_unit.values().all(|n| *n <= 1), "一个人一节课后听了不止一次悄悄话");
        }
    }
}

#[cfg(test)]
mod decided_tests {
    use super::*;

    fn grad() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        crate::scenario::load_file(&p).unwrap()
    }

    #[test]
    fn model_decisions_are_used_judged_and_replayed() {
        let sc = grad();
        let (mut w, _) = new_world(&sc, true);
        // 课后：江禾（模型）选了一件她不知道的事去说——裁判作废；周晚选了靠近江禾，带心里话
        w.agents.decided.insert(key("offscreen", &w, "B"), Decision { kind: "tell".into(), fact: Some("c_removed".into()), to: Some("D".into()), line: Some("其实是许子航".into()), thought: Some("x".into()), ..Default::default() });
        w.agents.decided.insert(key("offscreen", &w, "D"), Decision { kind: "approach".into(), to: Some("B".into()), thought: Some("她今天又没吃午饭。".into()), ..Default::default() });
        let before = w.clone();
        end(&sc, &mut w).unwrap();
        assert!(!knows(&w, "D", "c_removed"));
        assert_eq!(w.agents.overruled, 1);
        assert!(w.agents.thoughts.iter().any(|t| t.who == "D" && t.text == "她今天又没吃午饭。"));
        assert!(!w.agents.thoughts.iter().any(|t| t.who == "B" && t.text == "x"));
        // 重放：带上决定，结果一致
        let (mut again, _) = new_world_like(&sc, &before);
        end(&sc, &mut again).unwrap();
        assert_eq!(again.agents.moves, w.agents.moves);
    }
}
