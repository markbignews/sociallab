//! 规则引擎：行动结算、关键节点、单元收束、知识视图、报告、换位回放与复盘课。
//! 引擎是情景状态的唯一权威；模型将来只提供候选，经校验后才进入这里。
//!
//! 一周目原则：推演期间学生只得到第一人称的感知，不给因果、不预告后果；
//! 关系变化的原因、信息怎么传开、其他可能，都留到复盘课逐层打开。

use crate::expr::{self, Env};
use crate::scenario::{Effect, FactKind, Reveal, Scenario, Scope, TargetKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub const PLAYER: &str = "player";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Rel {
    pub trust: i32,
    pub coop: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeStatus {
    pub unit: u32,
    pub fallback: bool,
    pub landing: Option<String>,
    /// 演的是第几种局面，以及当时规则允许的有哪几种。
    #[serde(default)]
    pub scene: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<usize>,
}

/// 一次关系变化：复盘课第 3 层“关系为什么变了”用。推演期间不给学生看。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelChange {
    pub unit: u32,
    pub role: String,
    /// trust / coop
    pub field: String,
    pub delta: i32,
    pub cause: String,
}

/// 某人在某个时刻得知某条信息：复盘课第 3 层“信息怎么传开”用。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Learn {
    /// 0 表示一开始就知道。
    pub unit: u32,
    pub who: String,
    pub fact: String,
    pub via: String,
}

/// 复盘课的层数：1 整章重看 / 2 换位回放 / 3 信息与关系 / 4 其他可能 / 5 课后情景题。
pub const REVIEW_LAYERS: u32 = 5;

/// 一个会话的完整世界状态。每次提交都整体存一份快照。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct World {
    pub unit: u32,
    pub ap: u32,
    pub ap_carry: i32,
    pub chapter_done: bool,
    pub flags: BTreeSet<String>,
    /// 角色对玩家的信任与合作意愿。
    pub rel: BTreeMap<String, Rel>,
    pub rel_log: Vec<RelChange>,
    pub learn_log: Vec<Learn>,
    pub knows: BTreeMap<String, BTreeSet<String>>,
    pub tasks: BTreeMap<String, i32>,
    pub nodes: BTreeMap<String, NodeStatus>,
    /// 出现过的事件素材（条件里写 `seen.<id>`；`once` 的素材据此不再出现）。
    pub used: BTreeSet<String>,
    pub ending: Option<String>,
    /// 出现过兜底场面的必经体验。
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub brought: BTreeSet<String>,
    /// 复盘课已打开到第几层；0 表示推演结束、复盘课还没开始。
    pub review_layer: u32,
    /// Lite 每节课一次生成的结果（经校验后才写入）。
    pub generated: Generated,
    /// 玩家的每一步（行动与收束），按顺序。复盘课“如果”推演据此重算。
    pub history: Vec<Step>,
    /// Pro：人物 Agent 之间的亲疏、心里话、每一步行动的记录。
    #[serde(default)]
    pub agents: crate::pro::Agents,
    /// Standard：学生许下的约定。
    #[serde(default, skip_serializing_if = "crate::promise::Promises::is_empty")]
    pub promises: crate::promise::Promises,
    pub seq: u64,
    /// Pro 的“固定”：人物按规则反应，文字用作者原文，同样的做法得到同样的经过。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
    /// 这一局用过的模型名称。
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub models: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    Act(ActionReq),
    Finish,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Generated {
    /// 每节课的报告叙述（单元 → 文字）。
    pub narration: BTreeMap<u32, String>,
    /// 每节课的开场句（单元 → 文字）。
    pub opening: BTreeMap<u32, String>,
    /// Standard / Pro：这一局每个节点挑中的局面（节点 id → 按先后愿意演的）。规则不允许的跳过；没写就按规则取第一种。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub picked: BTreeMap<String, Vec<usize>>,
    /// 节点呈现的变体（“节点ID#呈现序号” → 文字）。
    pub pres: BTreeMap<String, String>,
    /// 生成调用次数（含失败），用于核对“每节课恰好一次”。
    pub calls: u32,
    /// Standard：导演改写成功 / 退回作者原文的次数。
    pub directed: u32,
    pub director_fallback: u32,
    /// Standard：每节课旁边发生的一件小事（单元 → 文字）。
    pub asides: BTreeMap<u32, String>,
    /// Pro：模型按这一局写的结局画面（落点同作者结局）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ending: Option<String>,
}

/// 一次单元生成的产出，已通过校验。
#[derive(Debug, Clone, Default)]
pub struct UnitGen {
    pub narration: Option<String>,
    pub opening: Option<String>,
    pub pres: Vec<(String, String)>,
}

/// 事件日志中的一条。只追加，不修改。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    pub unit: u32,
    /// action / say / narration / node / scene（有人把必经的事带到面前）/ system / check
    pub kind: String,
    pub actor: Option<String>,
    pub text: String,
    pub visible_to: Vec<String>,
    #[serde(default)]
    pub revealed: Vec<String>,
    #[serde(default)]
    pub node: Option<String>,
    /// 结算这次行动的事件素材 id，供作者工具统计。不下发给学生端。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storylet: Option<String>,
}

impl Event {
    pub fn seen_by(&self, who: &str) -> bool {
        self.visible_to.iter().any(|v| v == who)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ActionReq {
    pub card: String,
    pub target: Option<String>,
    /// 需要接收者的卡（例如私下告诉某人）：接收的角色。
    #[serde(default)]
    pub to: Option<String>,
    /// 学生在这一步里答应了什么（约定 id）。不合规矩的会被忽略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promise: Option<String>,
}

#[derive(Debug)]
pub enum ActionError {
    ChapterDone,
    NotInReview,
    ReviewDone,
    UnknownCard(String),
    Unavailable,
    NoAp { need: u32, have: u32 },
    BadTarget(String),
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActionError::ChapterDone => write!(f, "本章已经结束"),
            ActionError::NotInReview => write!(f, "推演还没结束，复盘课还不能开始"),
            ActionError::ReviewDone => write!(f, "复盘课的内容已经全部打开"),
            ActionError::UnknownCard(c) => write!(f, "没有这张行动卡：{c}"),
            ActionError::Unavailable => write!(f, "现在做不了这件事"),
            ActionError::NoAp { need, have } => write!(f, "精力不够：需要 {need}，还剩 {have}"),
            ActionError::BadTarget(m) => write!(f, "{m}"),
        }
    }
}

struct Ctx<'a> {
    w: &'a World,
}

impl Env for Ctx<'_> {
    fn get(&self, p: &[String]) -> f64 {
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        let s: Vec<&str> = p.iter().map(|x| x.as_str()).collect();
        let w = self.w;
        match s.as_slice() {
            ["flag", f] => b(w.flags.contains(*f)),
            ["rel", r, "trust"] => w.rel.get(*r).map_or(0.0, |x| x.trust as f64),
            ["rel", r, "coop"] => w.rel.get(*r).map_or(0.0, |x| x.coop as f64),
            ["knows", who, f] => b(w.knows.get(*who).is_some_and(|k| k.contains(*f))),
            ["task", t] => w.tasks.get(*t).copied().unwrap_or(0) as f64,
            ["unit"] => w.unit as f64,
            ["ap"] => w.ap as f64,
            ["node", n] => b(w.nodes.contains_key(*n)),
            ["seen", s] => b(w.used.contains(*s)),
            ["landing", n, l] => b(w.nodes.get(*n).and_then(|x| x.landing.as_deref()) == Some(*l)),
            ["bond", a, c] => crate::pro::bond(w, a, c) as f64,
            _ => 0.0,
        }
    }
}

pub fn holds(w: &World, cond: &Option<String>) -> bool {
    match cond {
        None => true,
        Some(s) => expr::parse(s).map(|e| expr::eval(&e, &Ctx { w }) != 0.0).unwrap_or(false),
    }
}

pub(crate) fn everyone(sc: &Scenario) -> Vec<String> {
    let mut v: Vec<String> = sc.roles.iter().map(|r| r.id.clone()).collect();
    v.push(PLAYER.to_string());
    v
}

pub(crate) fn emit(w: &mut World, out: &mut Vec<Event>, kind: &str, actor: Option<&str>, text: String, vis: Vec<String>) -> usize {
    w.seq += 1;
    out.push(Event {
        seq: w.seq,
        unit: w.unit,
        kind: kind.to_string(),
        actor: actor.map(String::from),
        text,
        visible_to: vis,
        revealed: Vec::new(),
        node: None,
        storylet: None,
    });
    out.len() - 1
}

fn expand(sc: &Scenario, to: &[String], present: &[String]) -> Vec<String> {
    let mut v = Vec::new();
    for t in to {
        match t.as_str() {
            "present" => v.extend(present.iter().cloned()),
            "all" => v.extend(everyone(sc)),
            x => v.push(x.to_string()),
        }
    }
    v.sort();
    v.dedup();
    v
}

/// 应用效果，返回玩家因此新得知的事实。
/// 记录“谁得知了什么”。返回是否为新得知。
pub(crate) fn learn(w: &mut World, who: &str, fact: &str, via: &str) -> bool {
    let new = w.knows.entry(who.to_string()).or_default().insert(fact.to_string());
    if new {
        w.learn_log.push(Learn { unit: w.unit, who: who.into(), fact: fact.into(), via: via.into() });
    }
    new
}

pub(crate) fn shift_rel(w: &mut World, role: &str, field: &str, delta: i32, cause: &str) {
    let r = w.rel.entry(role.to_string()).or_default();
    let v = if field == "trust" { &mut r.trust } else { &mut r.coop };
    let before = *v;
    *v = (*v + delta).clamp(-3, 3);
    let real = *v - before;
    if real != 0 {
        w.rel_log.push(RelChange { unit: w.unit, role: role.into(), field: field.into(), delta: real, cause: cause.into() });
    }
}

/// 应用效果，返回玩家因此新得知的事实。cause 是复盘时展示的“因为什么”。
pub(crate) fn apply_effects(sc: &Scenario, w: &mut World, effects: &[Effect], present: &[String], cause: &str) -> Vec<String> {
    let mut learned = Vec::new();
    for e in effects {
        if let Some(d) = &e.trust {
            shift_rel(w, &d.role, "trust", d.delta, cause);
        }
        if let Some(d) = &e.coop {
            shift_rel(w, &d.role, "coop", d.delta, cause);
        }
        if let Some(i) = &e.inform {
            for who in expand(sc, &i.to, present) {
                if learn(w, &who, &i.fact, cause) && who == PLAYER {
                    learned.push(i.fact.clone());
                }
            }
        }
        if let Some(f) = &e.flag {
            w.flags.insert(f.clone());
        }
        if let Some(f) = &e.unflag {
            w.flags.remove(f);
        }
        if let Some(t) = &e.task {
            *w.tasks.entry(t.id.clone()).or_default() += t.delta;
        }
        if let Some(n) = e.ap_next {
            w.ap_carry += n;
        }
    }
    learned
}

pub fn new_world(sc: &Scenario) -> (World, Vec<Event>) {
    let mut w = World { unit: 1, ap: sc.ap_per_unit, ..Default::default() };
    for r in &sc.roles {
        w.rel.insert(r.id.clone(), Rel { trust: r.trust, coop: r.coop });
    }
    for p in everyone(sc) {
        w.knows.insert(p, BTreeSet::new());
    }
    w.unit = 0;
    for f in &sc.facts {
        for p in &f.known_by {
            learn(&mut w, p, &f.id, "一开始就知道");
        }
    }
    w.unit = 1;
    crate::pro::init(sc, &mut w);
    let mut out = Vec::new();
    emit(&mut w, &mut out, "system", None, "第 1 节课开始".into(), vec![PLAYER.into()]);
    check_nodes(sc, &mut w, false, &mut out);
    (w, out)
}

pub fn apply_action(sc: &Scenario, w: &mut World, req: &ActionReq) -> Result<Vec<Event>, ActionError> {
    if w.chapter_done {
        return Err(ActionError::ChapterDone);
    }
    let card = sc.card(&req.card).ok_or_else(|| ActionError::UnknownCard(req.card.clone()))?;
    if !holds(w, &card.available) {
        return Err(ActionError::Unavailable);
    }
    if w.ap < card.cost {
        return Err(ActionError::NoAp { need: card.cost, have: w.ap });
    }
    let (target, label) = match card.target {
        TargetKind::None => (None, None),
        TargetKind::Role => match req.target.as_deref().and_then(|t| sc.role(t)) {
            Some(r) => (Some(r.id.clone()), Some(r.name.clone())),
            None => return Err(ActionError::BadTarget("请选择一个角色".into())),
        },
        TargetKind::Fact => {
            let known = req.target.as_deref().filter(|t| w.knows.get(PLAYER).is_some_and(|k| k.contains(*t)));
            match known.and_then(|t| sc.fact(t)) {
                Some(f) => (Some(f.id.clone()), Some(format!("“{}”", f.text))),
                None => return Err(ActionError::BadTarget("只能说你已经知道的事".into())),
            }
        }
    };
    let to = if card.to_role {
        match req.to.as_deref().and_then(|t| sc.role(t)) {
            Some(r) => Some(r.clone()),
            None => return Err(ActionError::BadTarget("要告诉谁？".into())),
        }
    } else {
        None
    };
    crate::promise::pass(sc, w, card.cost as i64);
    w.ap -= card.cost;

    let present: Vec<String> = match card.scope {
        Scope::Public => everyone(sc),
        Scope::Private => {
            let mut v = vec![PLAYER.to_string()];
            if card.target == TargetKind::Role {
                v.extend(target.clone());
            }
            if let Some(r) = &to {
                v.push(r.id.clone());
            }
            v
        }
    };
    let mut out = Vec::new();
    let text = match (&label, &to) {
        (Some(l), Some(r)) => format!("{}：把{}告诉{}", card.name, l, r.name),
        (Some(l), None) => format!("{}：{}", card.name, l),
        _ => card.name.clone(),
    };
    let i = emit(w, &mut out, "action", Some(PLAYER), text.clone(), present.clone());
    if card.reveals_target {
        if let Some(f) = &target {
            for p in &present {
                learn(w, p, f, &text);
            }
        }
    }

    // 同优先级时按文件顺序取第一条。
    let pick = sc
        .storylets
        .iter()
        .filter(|s| s.card == card.id)
        .filter(|s| s.target.is_none() || s.target == target)
        .filter(|s| s.to.is_none() || s.to.as_deref() == to.as_ref().map(|r| r.id.as_str()))
        .filter(|s| !(s.once && w.used.contains(&s.id)))
        .filter(|s| holds(w, &s.when))
        .rev()
        .max_by_key(|s| s.priority);

    match pick {
        Some(s) => {
            w.used.insert(s.id.clone());
            out[i].storylet = Some(s.id.clone());
            let cause = format!("你{}", text);
            let learned = apply_effects(sc, w, &s.effects, &present, &cause);
            out[i].revealed.extend(learned);
            if let Some(n) = &s.narrate {
                emit(w, &mut out, "narration", None, n.clone(), vec![PLAYER.into()]);
            }
            for line in &s.say {
                if holds(w, &line.when) {
                    let mut vis = present.clone();
                    if !vis.contains(&line.role) {
                        vis.push(line.role.clone());
                    }
                    emit(w, &mut out, "say", Some(&line.role), line.text.clone(), vis);
                }
            }
        }
        None => {
            emit(w, &mut out, "narration", None, "没有明显的反应。".into(), vec![PLAYER.into()]);
        }
    }
    crate::promise::on_action(sc, w, req);
    check_nodes(sc, w, false, &mut out);
    check_musts(sc, w, false, &mut out);
    crate::promise::overtaken(sc, w);
    crate::promise::deliver(sc, w, false, &present, &mut out);
    crate::promise::make(sc, w, req, &present);
    w.history.push(Step::Act(req.clone()));
    Ok(out)
}

/// 检查关键节点。force_end 为 true 时，窗口在本单元结束的节点保底触发。
fn check_nodes(sc: &Scenario, w: &mut World, force_end: bool, out: &mut Vec<Event>) {
    for node in &sc.nodes {
        if w.nodes.contains_key(&node.id) {
            continue;
        }
        let (a, b) = (node.window[0], node.window[1]);
        if w.unit < a || w.unit > b {
            continue;
        }
        let fallback = force_end && w.unit == b && !holds(w, &node.when);
        if !(holds(w, &node.when) || fallback) {
            continue;
        }
        let choices: Vec<usize> = (0..node.presentations.len()).filter(|i| holds(w, &node.presentations[*i].when)).collect();
        let Some(&first) = choices.first() else { continue };
        // 没写“适合谁”的局面是兜底或旧写法，只有规则轮到它时才演，不拿去给模型挑
        let choices: Vec<usize> = choices.into_iter().filter(|i| *i == first || !node.presentations[*i].fits.is_empty()).collect();
        let pi = w.generated.picked.get(&node.id).and_then(|v| v.iter().find(|i| choices.contains(i))).copied().unwrap_or(first);
        let p = &node.presentations[pi];
        let text = w.generated.pres.get(&format!("{}#{pi}", node.id)).cloned().unwrap_or_else(|| p.text.clone());
        let vis = match p.scope {
            Scope::Public => everyone(sc),
            Scope::Private => vec![PLAYER.to_string(), p.by.clone()],
        };
        let mut learned = apply_effects(sc, w, &node.effects, &vis, &p.text);
        learned.extend(apply_effects(sc, w, &p.effects, &vis, &p.text));
        w.nodes.insert(node.id.clone(), NodeStatus { unit: w.unit, fallback, landing: None, scene: pi, choices });
        let i = emit(w, out, "node", Some(&p.by), text, vis);
        out[i].revealed = learned;
        out[i].node = Some(node.id.clone());
        for r in &node.required {
            if !holds(w, &Some(r.clone())) {
                emit(w, out, "check", None, format!("节点 {} 的必需状态未达成：{r}", node.id), vec![]);
            }
        }
    }
}

/// 必经体验的兜底：到了指定的课、精力用掉一半还没经历到，就有人把事情带到玩家面前。
/// 一步最多来一件；课结束时（force）把欠着的都带出来。
fn check_musts(sc: &Scenario, w: &mut World, force: bool, out: &mut Vec<Event>) {
    for m in &sc.musts {
        let Some(b) = &m.bring else { continue };
        if w.unit < b.unit || w.brought.contains(&m.id) || holds(w, &Some(m.when.clone())) || !(force || w.ap * 2 <= sc.ap_per_unit) {
            continue;
        }
        let vis = match b.scope {
            Scope::Public => everyone(sc),
            Scope::Private => vec![PLAYER.to_string(), b.by.clone()],
        };
        w.brought.insert(m.id.clone());
        let learned = apply_effects(sc, w, &b.effects, &vis, &b.text);
        let i = emit(w, out, "scene", Some(&b.by), b.text.clone(), vis);
        out[i].revealed = learned;
        out[i].storylet = Some(format!("bring:{}", m.id));
        if !force {
            break;
        }
    }
}

/// 收束当前单元：保底触发节点、确定落地状态，然后进入下一单元或结束章节。
pub fn finish_unit(sc: &Scenario, w: &mut World) -> Result<(u32, Vec<Event>), ActionError> {
    finish_unit_with(sc, w, None)
}

/// 同上，并带入本节课的生成结果：报告叙述、下一节课的开场与节点呈现变体。
pub fn finish_unit_with(sc: &Scenario, w: &mut World, gen: Option<&UnitGen>) -> Result<(u32, Vec<Event>), ActionError> {
    if w.chapter_done {
        return Err(ActionError::ChapterDone);
    }
    let mut out = Vec::new();
    w.history.push(Step::Finish);
    crate::promise::pass(sc, w, w.ap as i64);
    check_nodes(sc, w, true, &mut out);
    check_musts(sc, w, true, &mut out);
    crate::promise::overtaken(sc, w);
    crate::promise::deliver(sc, w, true, &[], &mut out);
    let u = w.unit;
    let pending: Vec<String> = w
        .nodes
        .iter()
        .filter(|(_, s)| s.unit == u && s.landing.is_none())
        .map(|(k, _)| k.clone())
        .collect();
    for id in pending {
        let node = sc.node(&id).expect("节点已校验");
        let set = w.nodes.get(&id).and_then(|s| node.presentations.get(s.scene)).and_then(|p| p.landing.clone());
        let landing = set.or_else(|| node.landings.iter().find(|l| holds(w, &l.when)).map(|l| l.id.clone()));
        if let Some(s) = w.nodes.get_mut(&id) {
            s.landing = landing;
        }
    }
    if let Some(g) = gen {
        if let Some(n) = &g.narration {
            w.generated.narration.insert(u, n.clone());
        }
        for (k, v) in &g.pres {
            w.generated.pres.insert(k.clone(), v.clone());
        }
    }
    if u >= sc.units {
        w.chapter_done = true;
        let ending = sc.endings.iter().find(|e| holds(w, &e.when));
        w.ending = ending.map(|e| e.id.clone());
        let label = ending.map_or("—", |e| e.label.as_str());
        emit(w, &mut out, "system", None, format!("章节结束：{label}"), vec![PLAYER.into()]);
    } else {
        w.unit += 1;
        let carry = w.ap_carry;
        w.ap = (sc.ap_per_unit as i32 + carry).max(1) as u32;
        w.ap_carry = 0;
        emit(w, &mut out, "system", None, format!("第 {} 节课开始", w.unit), vec![PLAYER.into()]);
        if let Some(o) = gen.and_then(|g| g.opening.clone()) {
            w.generated.opening.insert(w.unit, o.clone());
            emit(w, &mut out, "narration", None, o, vec![PLAYER.into()]);
        }
        // 只描述感受，不解释机制。
        if carry < 0 {
            emit(w, &mut out, "narration", None, "你还在忙之前接下的事，今天的精力少了一些。".into(), vec![PLAYER.into()]);
        } else if carry > 0 {
            emit(w, &mut out, "narration", None, "今天手头比较空，精力比平时多一些。".into(), vec![PLAYER.into()]);
        }
        check_nodes(sc, w, false, &mut out);
    }
    Ok((u, out))
}

// ───────────── 视图 ─────────────

#[derive(Debug, Serialize)]
pub struct FactView {
    pub id: String,
    pub text: String,
    pub kind: FactKind,
}

fn fact_views(sc: &Scenario, ids: &BTreeSet<String>) -> Vec<FactView> {
    sc.facts
        .iter()
        .filter(|f| ids.contains(&f.id))
        .map(|f| FactView { id: f.id.clone(), text: f.text.clone(), kind: f.kind })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct RoleView {
    pub id: String,
    pub name: String,
    pub title: String,
    pub style: String,
    /// 合作意愿：靠近 / 原位 / 疏远
    pub distance: &'static str,
    /// 信任：正对你 / 侧身 / 背对你
    pub facing: &'static str,
}

#[derive(Debug, Serialize)]
pub struct CardView {
    pub id: String,
    pub name: String,
    pub cost: u32,
    pub target: TargetKind,
    pub scope: Scope,
    pub to_role: bool,
}

#[derive(Debug, Serialize)]
pub struct EndingView {
    pub label: String,
    pub summary: String,
}

#[derive(Debug, Serialize)]
pub struct PlayerView {
    pub title: String,
    pub conflict: String,
    pub me: crate::scenario::Player,
    pub unit: u32,
    pub units: u32,
    pub ap: u32,
    pub ap_per_unit: u32,
    pub chapter_done: bool,
    /// play：推演中；review：推演结束，进入复盘课。
    pub phase: &'static str,
    pub review_layer: u32,
    pub roles: Vec<RoleView>,
    pub facts: Vec<FactView>,
    pub fog: Vec<String>,
    pub cards: Vec<CardView>,
    pub log: Vec<Event>,
    pub ending: Option<EndingView>,
    pub props: Vec<PropView>,
    /// Pro 局为真：人物会自己行动。
    pub pro: bool,
    /// Pro：桌上看得到的人物动静（上节课后谁和谁说了悄悄话、走近、疏远，这节课谁来找你）。
    pub marks: Vec<crate::pro::Mark>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PropView {
    pub id: String,
    pub name: String,
    pub text: String,
}

fn fog(sc: &Scenario, w: &World) -> Vec<String> {
    let mine = &w.knows[PLAYER];
    sc.facts
        .iter()
        .filter(|f| f.aware_by.iter().any(|p| p == PLAYER) && !mine.contains(&f.id))
        .map(|f| f.fog_label.clone().unwrap_or_else(|| "有件事你还不知道".into()))
        .collect()
}

pub fn ending_view(sc: &Scenario, w: &World) -> Option<EndingView> {
    let id = w.ending.as_ref()?;
    sc.endings
        .iter()
        .find(|e| &e.id == id)
        .map(|e| EndingView { label: e.label.clone(), summary: w.generated.ending.clone().unwrap_or_else(|| e.summary.clone()) })
}

pub fn player_view(sc: &Scenario, w: &World, events: &[Event]) -> PlayerView {
    let roles = sc
        .roles
        .iter()
        .map(|r| {
            let rel = w.rel.get(&r.id).cloned().unwrap_or_default();
            RoleView {
                id: r.id.clone(),
                name: r.name.clone(),
                title: r.title.clone(),
                style: r.style.clone(),
                // 远近看信任与合作意愿的总和，朝向只看信任
                distance: match rel.coop + rel.trust {
                    c if c >= 3 => "靠近",
                    c if c >= 0 => "原位",
                    _ => "疏远",
                },
                facing: match rel.trust {
                    t if t >= 2 => "正对你",
                    t if t >= 0 => "侧身",
                    _ => "背对你",
                },
            }
        })
        .collect();
    PlayerView {
        title: sc.title.clone(),
        conflict: sc.conflict.clone(),
        me: sc.player.clone(),
        unit: w.unit,
        units: sc.units,
        ap: w.ap,
        ap_per_unit: sc.ap_per_unit,
        chapter_done: w.chapter_done,
        phase: if w.chapter_done { "review" } else { "play" },
        review_layer: w.review_layer,
        roles,
        facts: fact_views(sc, &w.knows[PLAYER]),
        fog: fog(sc, w),
        cards: sc
            .cards
            .iter()
            .filter(|c| !w.chapter_done && holds(w, &c.available))
            .map(|c| CardView {
                id: c.id.clone(),
                name: c.name.clone(),
                cost: c.cost,
                target: c.target,
                scope: c.scope,
                to_role: c.to_role,
            })
            .collect(),
        log: student_events(events, PLAYER),
        ending: ending_view(sc, w),
        props: sc
            .props
            .iter()
            .filter(|p| holds(w, &p.when))
            .map(|p| PropView { id: p.id.clone(), name: p.name.clone(), text: p.text.clone() })
            .collect(),
        pro: w.agents.on,
        marks: crate::pro::marks(w),
    }
}

/// 某个人物的知识视图。将来给模型的上下文只能从这里取（接入模型时启用）。
/// 某人看得到的事件；去掉作者统计用的字段。
pub fn student_events(events: &[Event], who: &str) -> Vec<Event> {
    events
        .iter()
        .filter(|e| e.seen_by(who) && e.kind != "check")
        .map(|e| Event { storylet: None, ..e.clone() })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct KnowledgeView {
    pub who: String,
    pub facts: Vec<FactView>,
    pub events: Vec<Event>,
}

pub fn knowledge_view(sc: &Scenario, w: &World, events: &[Event], who: &str) -> KnowledgeView {
    let empty = BTreeSet::new();
    KnowledgeView {
        who: who.to_string(),
        facts: fact_views(sc, w.knows.get(who).unwrap_or(&empty)),
        events: events.iter().filter(|e| e.seen_by(who)).cloned().collect(),
    }
}

// ───────────── 报告与回放 ─────────────

#[derive(Debug, Serialize)]
pub struct Voice {
    pub role: String,
    pub name: String,
    pub lines: Vec<String>,
}

/// 学生端的单元报告：只有叙事，没有结构词。节点结构只出现在复盘课和老师端。
#[derive(Debug, Serialize)]
pub struct Report {
    pub unit: u32,
    pub timeline: Vec<Event>,
    pub learned: Vec<FactView>,
    pub voices: Vec<Voice>,
    /// 这个单元里局面落定成了什么样，叙事句。
    pub story: Vec<String>,
    /// 本节课的生成叙述；没有时前端用 story。
    pub narration: Option<String>,
    pub open: Vec<String>,
    pub ending: Option<EndingView>,
    pub boundary: &'static str,
}

pub fn report(sc: &Scenario, w: &World, events: &[Event], unit: u32) -> Report {
    let timeline: Vec<Event> = student_events(events, PLAYER).into_iter().filter(|e| e.unit == unit).collect();
    let learned_ids: BTreeSet<String> = timeline.iter().flat_map(|e| e.revealed.iter().cloned()).collect();
    let mut voices: Vec<Voice> = Vec::new();
    for e in timeline.iter().filter(|e| e.kind == "say") {
        let Some(role) = &e.actor else { continue };
        match voices.iter_mut().find(|v| &v.role == role) {
            Some(v) => v.lines.push(e.text.clone()),
            None => voices.push(Voice {
                role: role.clone(),
                name: sc.role(role).map_or(role.clone(), |r| r.name.clone()),
                lines: vec![e.text.clone()],
            }),
        }
    }
    let story = sc
        .nodes
        .iter()
        .filter_map(|n| {
            let s = w.nodes.get(&n.id).filter(|s| s.unit == unit)?;
            let l = n.landings.iter().find(|x| s.landing.as_ref() == Some(&x.id))?;
            Some(l.recap.clone().unwrap_or_else(|| l.label.clone()))
        })
        .collect();
    let mut open = fog(sc, w);
    for f in &sc.facts {
        if f.kind == FactKind::Rumor && w.knows[PLAYER].contains(&f.id) {
            open.push(format!("未核实：{}", f.text));
        }
    }
    for o in &sc.open_items {
        if holds(w, &o.when) {
            open.push(o.text.clone());
        }
    }
    open.extend(crate::promise::pending(sc, w));
    Report {
        unit,
        timeline,
        learned: fact_views(sc, &learned_ids),
        voices,
        story,
        narration: w.generated.narration.get(&unit).cloned(),
        open,
        ending: if w.chapter_done && unit == sc.units { ending_view(sc, w) } else { None },
        boundary: "以上内容来自虚构情景，只描述这次推演中发生的事，不评价你本人。",
    }
}

#[derive(Debug, Serialize)]
pub struct Replay {
    pub role: String,
    pub name: String,
    /// 复盘课打开第 2 层后为完整回放；之前只含玩家自己也知道的内容。
    pub full: bool,
    pub facts: Vec<FactView>,
    pub events: Vec<Event>,
}

pub fn replay(sc: &Scenario, w: &World, events: &[Event], role: &str) -> Result<Replay, String> {
    let r = sc.role(role).ok_or_else(|| format!("没有这个角色：{role}"))?;
    let full = w.review_layer >= 2;
    let theirs = w.knows.get(role).cloned().unwrap_or_default();
    let mine = &w.knows[PLAYER];
    let facts: BTreeSet<String> = theirs
        .into_iter()
        .filter(|id| {
            let f = sc.fact(id).expect("事实已校验");
            if full {
                f.reveal != Reveal::Never || mine.contains(id)
            } else {
                mine.contains(id)
            }
        })
        .collect();
    let events = student_events(events, role).into_iter().filter(|e| full || e.seen_by(PLAYER)).collect();
    Ok(Replay { role: role.to_string(), name: r.name.clone(), full, facts: fact_views(sc, &facts), events })
}

// ───────────── 复盘课 ─────────────

/// 复盘课由老师逐层打开。
pub fn advance_review(w: &mut World) -> Result<u32, ActionError> {
    if !w.chapter_done {
        return Err(ActionError::NotInReview);
    }
    if w.review_layer >= REVIEW_LAYERS {
        return Err(ActionError::ReviewDone);
    }
    w.review_layer += 1;
    Ok(w.review_layer)
}

#[derive(Debug, Serialize)]
pub struct LayerInfo {
    pub n: u32,
    pub title: &'static str,
    pub open: bool,
}

#[derive(Debug, Serialize)]
pub struct FlowStep {
    pub unit: u32,
    pub who: String,
    pub name: String,
    pub via: String,
}

#[derive(Debug, Serialize)]
pub struct FactFlow {
    pub id: String,
    pub text: String,
    pub kind: FactKind,
    pub steps: Vec<FlowStep>,
    /// 到章末仍然不知道的人。
    pub never_knew: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct RelStory {
    pub role: String,
    pub name: String,
    pub changes: Vec<RelChange>,
    pub end_trust: i32,
    pub end_coop: i32,
}

#[derive(Debug, Serialize)]
pub struct Alt {
    pub label: String,
    pub happened: bool,
}

#[derive(Debug, Serialize)]
pub struct NodePath {
    pub purpose: String,
    pub unit: Option<u32>,
    /// 是否在时间窗末尾由保底触发（即这件事“自己发生了”）。
    pub fallback: bool,
    pub landings: Vec<Alt>,
}

#[derive(Debug, Serialize)]
pub struct Review {
    pub layer: u32,
    pub layers: Vec<LayerInfo>,
    pub ending: Option<EndingView>,
    /// 第 1 层：整章重看（玩家自己经历的全部）。
    pub timeline: Option<Vec<Event>>,
    /// 第 2 层：每个角色的完整视角。
    pub perspectives: Option<Vec<Replay>>,
    /// 第 3 层：信息怎么传开、关系为什么变了。
    pub flows: Option<Vec<FactFlow>>,
    pub relations: Option<Vec<RelStory>>,
    /// 第 4 层：本局走过的路和没走的路。全班路径图接入后并入这一层。
    pub paths: Option<Vec<NodePath>>,
    pub endings: Option<Vec<Alt>>,
    /// 第 4 层：可以回去换一种做法的时刻。
    pub moments: Option<Vec<crate::whatif::Moment>>,
    /// Pro，第 2 层起：每个时刻每个人心里在想什么。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thoughts: Option<Vec<crate::pro::Thought>>,
    /// Pro，第 2 层起：幕后，谁在什么时候对谁做了什么。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backstage: Option<Vec<crate::lab::Beat>>,
}

pub const LAYER_TITLES: [&str; REVIEW_LAYERS as usize] =
    ["整章重看", "换位回放", "信息怎么传开、关系为什么变了", "其他可能", "课后情景题"];

pub fn review(sc: &Scenario, w: &World, events: &[Event]) -> Result<Review, ActionError> {
    if !w.chapter_done {
        return Err(ActionError::NotInReview);
    }
    let l = w.review_layer;
    let name = |id: &str| if id == PLAYER { "你".to_string() } else { sc.role(id).map_or(id.to_string(), |r| r.name.clone()) };
    let mine = &w.knows[PLAYER];
    // “永不揭示”的信息，除非玩家在推演中自己得知，否则复盘也不出现。
    let shown = |id: &str| sc.fact(id).is_some_and(|f| f.reveal != Reveal::Never || mine.contains(id));

    let flows = (l >= 3).then(|| {
        sc.facts
            .iter()
            .filter(|f| shown(&f.id))
            .map(|f| {
                let steps: Vec<FlowStep> = w
                    .learn_log
                    .iter()
                    .filter(|x| x.fact == f.id)
                    .map(|x| FlowStep { unit: x.unit, who: x.who.clone(), name: name(&x.who), via: x.via.clone() })
                    .collect();
                let never_knew = everyone(sc)
                    .into_iter()
                    .filter(|p| !w.knows.get(p).is_some_and(|k| k.contains(&f.id)))
                    .map(|p| name(&p))
                    .collect();
                FactFlow { id: f.id.clone(), text: f.text.clone(), kind: f.kind, steps, never_knew }
            })
            .collect()
    });
    let relations = (l >= 3).then(|| {
        sc.roles
            .iter()
            .map(|r| {
                let rel = w.rel.get(&r.id).cloned().unwrap_or_default();
                RelStory {
                    role: r.id.clone(),
                    name: r.name.clone(),
                    changes: w.rel_log.iter().filter(|c| c.role == r.id).cloned().collect(),
                    end_trust: rel.trust,
                    end_coop: rel.coop,
                }
            })
            .collect()
    });
    let paths = (l >= 4).then(|| {
        sc.nodes
            .iter()
            .map(|n| {
                let s = w.nodes.get(&n.id);
                NodePath {
                    purpose: n.purpose.clone(),
                    unit: s.map(|s| s.unit),
                    fallback: s.is_some_and(|s| s.fallback),
                    landings: n
                        .landings
                        .iter()
                        .map(|x| Alt { label: x.label.clone(), happened: s.and_then(|s| s.landing.as_ref()) == Some(&x.id) })
                        .collect(),
                }
            })
            .collect()
    });
    Ok(Review {
        layer: l,
        layers: (1..=REVIEW_LAYERS)
            .map(|n| LayerInfo { n, title: LAYER_TITLES[n as usize - 1], open: l >= n })
            .collect(),
        ending: ending_view(sc, w),
        timeline: (l >= 1).then(|| student_events(events, PLAYER)),
        perspectives: (l >= 2).then(|| sc.roles.iter().filter_map(|r| replay(sc, w, events, &r.id).ok()).collect()),
        flows,
        relations,
        paths,
        endings: (l >= 4).then(|| {
            sc.endings.iter().map(|e| Alt { label: e.label.clone(), happened: w.ending.as_ref() == Some(&e.id) }).collect()
        }),
        moments: (l >= 4).then(|| crate::whatif::moments(sc, w)),
        thoughts: (l >= 2 && !w.agents.thoughts.is_empty()).then(|| w.agents.thoughts.clone()),
        backstage: (l >= 2 && w.agents.on).then(|| crate::lab::backstage(sc, w, events, false)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::load_file;

    fn sc() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        load_file(&p).expect("情景可以载入")
    }

    fn act(sc: &Scenario, w: &mut World, log: &mut Vec<Event>, card: &str, target: Option<&str>) {
        let ev = apply_action(sc, w, &ActionReq { card: card.into(), target: target.map(String::from), to: None, promise: None }).unwrap();
        log.extend(ev);
    }

    fn knows(w: &World, who: &str, fact: &str) -> bool {
        w.knows[who].contains(fact)
    }

    #[test]
    fn scenario_is_valid() {
        let s = sc();
        let errs = s.validate();
        assert!(errs.is_empty(), "{errs:#?}");
    }

    #[test]
    fn private_talk_stays_private() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        act(&s, &mut w, &mut log, "ask_private", Some("B"));
        act(&s, &mut w, &mut log, "ask_private", Some("B"));
        assert!(knows(&w, PLAYER, "b_partial"));
        assert!(!knows(&w, "C", "b_partial"));
        let c = knowledge_view(&s, &w, &log, "C");
        assert!(c.facts.iter().all(|f| f.id != "b_partial"));
        assert!(c.events.iter().all(|e| e.actor.as_deref() != Some("B")));
    }

    #[test]
    fn relaying_makes_it_public() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        act(&s, &mut w, &mut log, "ask_private", Some("B"));
        act(&s, &mut w, &mut log, "ask_private", Some("B"));
        act(&s, &mut w, &mut log, "relay_public", Some("b_partial"));
        assert!(knows(&w, "C", "b_partial") && knows(&w, "A", "b_partial"));
    }

    #[test]
    fn telling_privately_reaches_only_that_person() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        w.knows.get_mut(PLAYER).unwrap().insert("rumor_quit".into());
        let r = apply_action(&s, &mut w, &ActionReq { card: "tell_private".into(), target: Some("rumor_quit".into()), to: Some("B".into()), promise: None });
        let ev = r.expect("能私下告诉");
        log.extend(ev);
        assert!(w.knows["B"].contains("rumor_quit"));
        assert!(!w.knows["A"].contains("rumor_quit"), "别人不该听到");
        assert!(log.iter().any(|e| e.text.contains("我没说要退出")), "应该触发写给周屿的反应");
        let none = apply_action(&s, &mut w, &ActionReq { card: "tell_private".into(), target: Some("b_partial".into()), to: None, promise: None });
        assert!(none.is_err(), "没有接收者应当被拒绝");
    }

    #[test]
    fn unavailable_cards_are_hidden_and_refused() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        let ids = |w: &World| player_view(&s, w, &[]).cards.into_iter().map(|c| c.id).collect::<Vec<_>>();
        assert!(!ids(&w).contains(&"deliver".to_string()), "没接活时不该看到履行承诺");
        assert!(apply_action(&s, &mut w, &ActionReq { card: "deliver".into(), target: None, to: None, promise: None }).is_err());
        act(&s, &mut w, &mut log, "take_over", None);
        let now = ids(&w);
        assert!(now.contains(&"deliver".to_string()) && !now.contains(&"take_over".to_string()));
    }

    #[test]
    fn seen_tracks_storylets_that_happened() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        let ctx = |w: &World, c: &str| holds(w, &Some(c.to_string()));
        assert!(!ctx(&w, "seen.ask_b_first"));
        act(&s, &mut w, &mut log, "ask_private", Some("B"));
        assert!(ctx(&w, "seen.ask_b_first") && ctx(&w, "not seen.ask_b_open"));
    }

    #[test]
    fn cannot_relay_unknown_fact() {
        let s = sc();
        let (mut w, _) = new_world(&s);
        let r = apply_action(&s, &mut w, &ActionReq { card: "relay_public".into(), target: Some("b_family".into()), to: None, promise: None });
        assert!(matches!(r, Err(ActionError::BadTarget(_))));
        assert_eq!(w.ap, s.ap_per_unit, "被拒绝的行动不扣行动点");
    }

    #[test]
    fn public_accusation_is_seen_by_all_and_has_cost() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        act(&s, &mut w, &mut log, "accuse_public", Some("B"));
        let ev = log.iter().find(|e| e.kind == "action").unwrap();
        for p in ["A", "B", "C", "D", PLAYER] {
            assert!(ev.seen_by(p));
        }
        assert!(w.rel["B"].trust < 0);
        assert_eq!(w.tasks["list"], 1, "公开施压也带来进度");
    }

    #[test]
    fn node_fires_once_when_triggered() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        for _ in 0..3 {
            act(&s, &mut w, &mut log, "observe", None);
        }
        assert!(w.nodes.contains_key("n1_deadline"));
        assert!(!w.nodes["n1_deadline"].fallback);
        let (_, ev) = finish_unit(&s, &mut w).unwrap();
        log.extend(ev);
        assert_eq!(log.iter().filter(|e| e.node.as_deref() == Some("n1_deadline")).count(), 1);
    }

    #[test]
    fn node_fallback_fires_at_window_end() {
        let s = sc();
        let (mut w, _) = new_world(&s);
        finish_unit(&s, &mut w).unwrap();
        assert!(w.nodes["n1_deadline"].fallback);
        assert!(knows(&w, PLAYER, "deadline_thu"));
        finish_unit(&s, &mut w).unwrap();
        assert!(w.nodes["n2_venue"].fallback, "没讨论分工，场地变更也要在第二单元末发生");
        assert!(knows(&w, PLAYER, "venue_small"));
        assert!(w.nodes["n2_venue"].landing.is_some());
    }

    #[test]
    fn action_points_run_out() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        for _ in 0..s.ap_per_unit {
            act(&s, &mut w, &mut log, "observe", None);
        }
        let r = apply_action(&s, &mut w, &ActionReq { card: "observe".into(), target: None, to: None, promise: None });
        assert!(matches!(r, Err(ActionError::NoAp { .. })));
    }

    #[test]
    fn taking_over_costs_next_unit_time() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        act(&s, &mut w, &mut log, "take_over", None);
        finish_unit(&s, &mut w).unwrap();
        assert_eq!(w.ap, s.ap_per_unit - 2);
    }

    #[test]
    fn replay_respects_reveal_levels() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        let r = replay(&s, &w, &log, "C").unwrap();
        assert!(!r.full);
        assert!(r.facts.iter().all(|f| f.id != "c_overload"), "章末之前不暴露玩家不知道的事");
        for _ in 0..s.units {
            let (_, ev) = finish_unit(&s, &mut w).unwrap();
            log.extend(ev);
        }
        assert!(w.chapter_done);
        assert!(!replay(&s, &w, &log, "B").unwrap().full, "复盘课打开第 2 层之前仍是受限版");
        advance_review(&mut w).unwrap();
        advance_review(&mut w).unwrap();
        let b = replay(&s, &w, &log, "B").unwrap();
        assert!(b.full);
        assert!(b.facts.iter().any(|f| f.id == "b_partial"), "章末可揭示");
        assert!(b.facts.iter().all(|f| f.id != "b_family"), "永不揭示");
    }

    #[test]
    fn chapter_reaches_an_ending() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        for _ in 0..s.units {
            let (_, ev) = finish_unit(&s, &mut w).unwrap();
            log.extend(ev);
        }
        assert!(w.ending.is_some());
        assert!(report(&s, &w, &log, s.units).ending.is_some());
        assert!(matches!(finish_unit(&s, &mut w), Err(ActionError::ChapterDone)));
    }

    fn play_to_end(s: &Scenario) -> (World, Vec<Event>) {
        let (mut w, mut log) = new_world(s);
        act(s, &mut w, &mut log, "ask_private", Some("B"));
        act(s, &mut w, &mut log, "ask_private", Some("B"));
        act(s, &mut w, &mut log, "relay_public", Some("b_partial"));
        for _ in 0..s.units {
            let (_, ev) = finish_unit(s, &mut w).unwrap();
            log.extend(ev);
        }
        (w, log)
    }

    #[test]
    fn first_playthrough_gives_no_causes() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        act(&s, &mut w, &mut log, "accuse_public", Some("B"));
        let v = serde_json::to_value(player_view(&s, &w, &log)).unwrap();
        assert!(v["roles"][1].get("why").is_none(), "推演期间不给关系变化的原因");
        assert!(v["log"].as_array().unwrap().iter().all(|e| e.get("storylet").is_none()));
        assert!(!w.rel_log.is_empty(), "原因记下来留给复盘");
    }

    #[test]
    fn unit_report_is_narrative() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        let (_, ev) = finish_unit(&s, &mut w).unwrap();
        log.extend(ev);
        let r = report(&s, &w, &log, 1);
        let v = serde_json::to_value(&r).unwrap();
        assert!(v.get("nodes").is_none());
        assert_eq!(r.story.len(), 1);
        assert!(!r.story[0].contains("节点"));
    }

    #[test]
    fn review_opens_layer_by_layer() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        assert!(matches!(advance_review(&mut w), Err(ActionError::NotInReview)));
        assert!(review(&s, &w, &log).is_err());
        let (w2, log2) = play_to_end(&s);
        w = w2;
        log = log2;
        let r = review(&s, &w, &log).unwrap();
        assert!(r.timeline.is_none() && r.flows.is_none());
        for n in 1..=REVIEW_LAYERS {
            assert_eq!(advance_review(&mut w).unwrap(), n);
        }
        assert!(matches!(advance_review(&mut w), Err(ActionError::ReviewDone)));
        let r = review(&s, &w, &log).unwrap();
        assert!(r.timeline.is_some() && r.perspectives.is_some() && r.paths.is_some() && r.moments.is_some());
        let flows = r.flows.unwrap();
        assert!(flows.iter().all(|f| f.id != "b_family"), "永不揭示的信息复盘也不出现");
        let partial = flows.iter().find(|f| f.id == "b_partial").unwrap();
        assert_eq!(partial.steps[0].via, "一开始就知道");
        assert!(partial.steps.iter().any(|x| x.who == "C" && x.via.contains("公开说出")));
        let b = r.relations.unwrap().into_iter().find(|x| x.role == "B").unwrap();
        assert!(b.changes.iter().any(|c| c.cause.contains("私下询问")));
        assert_eq!(r.endings.unwrap().iter().filter(|e| e.happened).count(), 1);
    }

    #[test]
    fn taking_over_is_felt_next_unit() {
        let s = sc();
        let (mut w, mut log) = new_world(&s);
        act(&s, &mut w, &mut log, "take_over", None);
        let (_, ev) = finish_unit(&s, &mut w).unwrap();
        assert!(ev.iter().any(|e| e.kind == "narration" && e.text.contains("精力少了")));
    }
}
