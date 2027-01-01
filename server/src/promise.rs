//! 约定：学生答应过谁什么事，后来做没做到，当事人会记得。
//!
//! 为了收得了场，规矩全在这里，不交给模型：
//! - 同时最多悬着一件，每节课最多新开一件，最后一节课不开新的，一件事一局只约一次；
//! - 开的时候就定好最晚哪节课收，到期必收；
//! - 结果要当事人在场才演：他不在眼前就等下次见面，最晚等到这节课结束；
//! - 节点优先：同一步里有关键场面或兜底场面时，约定的结果留到下一步再说；
//! - 有过机会的才算失信：本来做得了、却把精力花在别处（或提前下课）攒满一整节课的量，节点再赶到前面也算没做到；
//!   没有这样的机会，节点就让它失去意义（void），或者到期了始终做不了，收成“来不及了”，不怪学生；
//! - 后果只有一种：当事人对学生的信任加一或减一。标记、知情、进度、节点一概碰不到；
//! - 不合规矩的约定当作没说，行动照常结算。

use crate::engine::{self, ActionReq, Event, World, PLAYER};
use crate::scenario::{Match, PromiseDef, Scenario, TargetKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Kept,
    Broken,
    /// 事情被别的变化赶过去了，做不做都没有意义。
    Void,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub id: String,
    pub unit: u32,
    /// 最晚在这节课结束时收。
    pub due: u32,
    /// 做得了却没去做的时候，花掉的精力。攒满一节课的量就算有过机会。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub passed: u32,
    /// 结果已定、还没演出来时也有值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// 演出来是在哪节课。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<u32>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// 一局里的约定。on 为假时（Lite）什么都不发生。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Promises {
    pub on: bool,
    pub made: Vec<Made>,
}

impl Promises {
    pub fn open(&self) -> Option<&Made> {
        self.made.last().filter(|m| m.closed.is_none())
    }
    pub fn is_empty(&self) -> bool {
        !self.on && self.made.is_empty()
    }
}

pub fn def<'a>(sc: &'a Scenario, id: &str) -> Option<&'a PromiseDef> {
    sc.promises.iter().find(|p| p.id == id)
}

/// 这个行动算不算违背。把事情说给托付的人自己听，不算说出去。
fn breaks(d: &PromiseDef, a: &ActionReq) -> bool {
    a.to.as_ref() != Some(&d.to) && hits(&d.avoid, a)
}

fn hits(ms: &[Match], a: &ActionReq) -> bool {
    ms.iter().any(|m| m.card == a.card && (m.target.is_none() || m.target == a.target) && (m.to.is_none() || m.to == a.to))
}

/// 现在能不能答应这件事。present 是这一步在场的人。
fn allowed(sc: &Scenario, w: &World, d: &PromiseDef, present: &[String], a: &ActionReq) -> bool {
    w.promises.on
        && !w.chapter_done
        && w.unit < sc.units
        && w.promises.open().is_none()
        && !w.promises.made.iter().any(|m| m.unit == w.unit || m.id == d.id)
        && present.contains(&d.to)
        && engine::holds(w, &d.when)
        && !(d.void.is_some() && engine::holds(w, &d.void))
        && !hits(&d.keep, a)
        && !breaks(d, a)
}

/// 学生这会儿开口就可能答应的事：已经听到过由头，也还没有别的约定悬着。给识别原话用。
pub fn speakable<'a>(sc: &'a Scenario, w: &World) -> Vec<&'a PromiseDef> {
    sc.promises.iter().filter(|d| allowed(sc, w, d, std::slice::from_ref(&d.to), &ActionReq { card: String::new(), target: None, to: None, promise: None })).collect()
}

/// 刚刚这一步里答应下来的事。
pub fn just_made<'a>(sc: &'a Scenario, w: &World) -> Option<&'a PromiseDef> {
    let engine::Step::Act(a) = w.history.last()? else { return None };
    let m = w.promises.open().filter(|m| m.unit == w.unit && a.promise.as_deref() == Some(m.id.as_str()))?;
    def(sc, &m.id)
}

/// 这一步之后可以答应的事。试走一遍行动来判断，不改动原状态。
pub fn offers(sc: &Scenario, w: &World, a: &ActionReq) -> Vec<String> {
    if !w.promises.on || w.promises.made.iter().any(|m| m.unit == w.unit) {
        return vec![];
    }
    sc.promises
        .iter()
        .filter(|d| {
            let mut t = w.clone();
            let req = ActionReq { promise: Some(d.id.clone()), ..a.clone() };
            engine::apply_action(sc, &mut t, &req).is_ok() && t.promises.made.len() > w.promises.made.len()
        })
        .map(|d| d.id.clone())
        .collect()
}

fn decide(w: &mut World, o: Outcome) {
    if let Some(m) = w.promises.made.last_mut().filter(|m| m.closed.is_none() && m.outcome.is_none()) {
        m.outcome = Some(o);
    }
}

/// 答应要做的事，此刻做不做得了。
fn doable(sc: &Scenario, w: &World, d: &PromiseDef) -> bool {
    d.keep.iter().any(|m| {
        sc.card(&m.card).is_some_and(|c| {
            let known = &w.knows[PLAYER];
            c.cost <= w.ap && engine::holds(w, &c.available) && (c.target != TargetKind::Fact || m.target.as_ref().map_or(!known.is_empty(), |t| known.contains(t)))
        })
    })
}

/// 花掉一份精力之前：答应的事做得了，就记一笔。真去做了的话，随后会记成做到，这一笔不起作用。
pub(crate) fn pass(sc: &Scenario, w: &mut World, cost: i64) {
    let Some(d) = w.promises.open().filter(|m| m.outcome.is_none()).and_then(|m| def(sc, &m.id)) else { return };
    if cost > 0 && doable(sc, w, d) {
        if let Some(m) = w.promises.made.last_mut() {
            m.passed += cost as u32;
        }
    }
}

/// 学生自己的行动先算：做到了，或者说漏了。在节点之前调用。
pub(crate) fn on_action(sc: &Scenario, w: &mut World, a: &ActionReq) {
    let Some(d) = w.promises.open().and_then(|m| def(sc, &m.id)) else { return };
    if hits(&d.keep, a) {
        decide(w, Outcome::Kept);
    } else if breaks(d, a) {
        decide(w, Outcome::Broken);
    }
}

/// 节点或别人的行动让约定失去意义。在节点之后调用。
pub(crate) fn overtaken(sc: &Scenario, w: &mut World) {
    let Some((d, passed)) = w.promises.open().and_then(|m| Some((def(sc, &m.id)?, m.passed))) else { return };
    if d.void.is_some() && engine::holds(w, &d.void) {
        let had_chance = !d.keep.is_empty() && passed as i64 >= sc.ap_per_unit as i64;
        decide(w, if had_chance { Outcome::Broken } else { Outcome::Void });
    }
}

/// 结果已定就演出来。同一步里有关键场面时先让路，课结束时（force）必须收。
pub(crate) fn deliver(sc: &Scenario, w: &mut World, force: bool, present: &[String], out: &mut Vec<Event>) {
    let Some(m) = w.promises.open().cloned() else { return };
    let Some(d) = def(sc, &m.id) else { return };
    if force && m.outcome.is_none() && w.unit >= m.due {
        // 到期了还没动静：答应不说的算守住了；答应去做的，做得了却没做算没做到，始终做不了算来不及
        decide(w, match () {
            _ if d.keep.is_empty() => Outcome::Kept,
            _ if m.passed > 0 => Outcome::Broken,
            _ => Outcome::Void,
        });
    }
    let Some(o) = w.promises.open().and_then(|m| m.outcome) else { return };
    if !force && (!present.contains(&d.to) || out.iter().any(|e| e.kind == "node" || e.kind == "scene")) {
        return;
    }
    let name = sc.role(&d.to).map_or("", |r| r.name.as_str());
    let (text, delta, how) = match o {
        Outcome::Kept => (&d.kept, 1, "做到了"),
        Outcome::Broken => (&d.broken, -1, "没有做到"),
        Outcome::Void => (&d.late, 0, "没赶上"),
    };
    if delta != 0 {
        engine::shift_rel(w, &d.to, "trust", delta, &format!("你答应过{name}：{}，{how}", d.text));
    }
    let i = engine::emit(w, out, "scene", Some(&d.to), text.clone(), vec![PLAYER.into(), d.to.clone()]);
    out[i].storylet = Some(format!("promise:{}", d.id));
    let u = w.unit;
    if let Some(m) = w.promises.made.last_mut() {
        m.closed = Some(u);
    }
}

/// 学生在这一步答应了什么。不合规矩就当没说。
pub(crate) fn make(sc: &Scenario, w: &mut World, a: &ActionReq, present: &[String]) {
    let Some(d) = a.promise.as_deref().and_then(|id| def(sc, id)) else { return };
    if allowed(sc, w, d, present, a) {
        let due = (w.unit + 1).min(sc.units);
        w.promises.made.push(Made { id: d.id.clone(), unit: w.unit, due, passed: 0, outcome: None, closed: None });
    }
}

/// 还悬着的约定，用在单元报告的“还悬着的事”里。
pub fn pending(sc: &Scenario, w: &World) -> Option<String> {
    let d = def(sc, &w.promises.open()?.id)?;
    Some(format!("你答应过{}：{}", sc.role(&d.to).map_or("", |r| r.name.as_str()), d.text))
}

/// 各个节点和结局看哪些人的信任：约定唯一能碰到主线的地方，给作者核对。
pub fn touches(sc: &Scenario) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut note = |what: String, cond: &Option<String>| {
        let Some(e) = cond.as_ref().and_then(|c| crate::expr::parse(c).ok()) else { return };
        let mut ps = vec![];
        crate::expr::paths(&e, &mut ps);
        for p in ps {
            if let [a, r, k] = p.as_slice() {
                if a == "rel" && k == "trust" && sc.promises.iter().any(|d| &d.to == r) {
                    let v = out.entry(r.clone()).or_default();
                    if !v.contains(&what) {
                        v.push(what.clone());
                    }
                }
            }
        }
    };
    for n in &sc.nodes {
        note(n.purpose.clone(), &n.when);
        for l in &n.landings {
            note(format!("{}：{}", n.purpose, l.label), &l.when);
        }
    }
    for e in &sc.endings {
        note(format!("结局：{}", e.label), &e.when);
    }
    out
}

/// 测试用：换上固定的一组约定，不随样例情景变化。
#[cfg(test)]
pub(crate) fn with_promises(mut sc: Scenario) -> Scenario {
    #[derive(Deserialize)]
    struct File {
        promises: Vec<PromiseDef>,
    }
    sc.promises = serde_yaml::from_str::<File>(include_str!("testdata/promises.yaml")).unwrap().promises;
    assert_eq!(sc.validate(), Vec::<String>::new());
    sc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::load_file;

    fn sc() -> Scenario {
        with_promises(load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml")).unwrap())
    }
    fn start(sc: &Scenario) -> World {
        let (mut w, _) = engine::new_world(sc);
        w.promises.on = true;
        w
    }
    fn act(sc: &Scenario, w: &mut World, card: &str, t: Option<&str>, to: Option<&str>, p: Option<&str>) -> Vec<Event> {
        let s = |x: Option<&str>| x.map(String::from);
        engine::apply_action(sc, w, &ActionReq { card: card.into(), target: s(t), to: s(to), promise: s(p) }).unwrap()
    }
    /// 约定带来的信任变化
    fn blame(w: &World) -> Vec<i32> {
        w.rel_log.iter().filter(|c| c.cause.starts_with("你答应过")).map(|c| c.delta).collect()
    }
    fn settled(ev: &[Event]) -> Option<usize> {
        ev.iter().position(|e| e.storylet.as_deref().is_some_and(|s| s.starts_with("promise:")))
    }

    #[test]
    fn keeping_it_is_remembered() {
        let sc = sc();
        let mut w = start(&sc);
        act(&sc, &mut w, "ask_private", Some("B"), None, Some("ask_list"));
        assert!(pending(&sc, &w).unwrap().contains("江禾"));
        let before = w.rel["B"].trust;
        let ev = act(&sc, &mut w, "ask_private", Some("A"), None, None);
        assert!(settled(&ev).is_none(), "江禾不在场，不能当场有反应");
        assert_eq!(w.rel["B"].trust, before);
        // 下一步正好收报名表，再让一步
        act(&sc, &mut w, "ask_private", Some("B"), None, None);
        let ev = act(&sc, &mut w, "ask_private", Some("B"), None, None);
        assert!(settled(&ev).is_some(), "再见到她才说");
        assert_eq!(blame(&w), vec![1]);
        assert_eq!(w.promises.made[0].outcome, Some(Outcome::Kept));
        assert!(w.promises.open().is_none());
    }

    #[test]
    fn forgetting_it_closes_on_the_due_lesson() {
        let sc = sc();
        let mut w = start(&sc);
        act(&sc, &mut w, "ask_private", Some("B"), None, Some("ask_list"));
        let (_, ev) = engine::finish_unit(&sc, &mut w).unwrap();
        assert!(settled(&ev).is_none(), "还没到期");
        let before = w.rel["B"].trust;
        let (_, ev) = engine::finish_unit(&sc, &mut w).unwrap();
        assert!(settled(&ev).is_some());
        assert_eq!((w.promises.made[0].outcome, w.rel["B"].trust), (Some(Outcome::Broken), before - 1));
    }

    #[test]
    fn a_node_goes_first_and_the_promise_waits() {
        let sc = sc();
        let mut w = start(&sc);
        act(&sc, &mut w, "ask_private", Some("B"), None, Some("ask_list"));
        act(&sc, &mut w, "observe", None, None, None);
        // 第三步精力降到 3，报名表收齐；同一步也做到了约定
        let ev = act(&sc, &mut w, "ask_private", Some("A"), None, None);
        assert!(ev.iter().any(|e| e.kind == "node") && settled(&ev).is_none());
        let ev = act(&sc, &mut w, "ask_private", Some("B"), None, None);
        assert!(settled(&ev).is_some(), "下一步补上");
    }

    #[test]
    fn a_secret_kept_or_spilled() {
        let sc = sc();
        for spill in [false, true] {
            let mut w = start(&sc);
            act(&sc, &mut w, "ask_private", Some("D"), None, None);
            act(&sc, &mut w, "ask_private", Some("D"), None, Some("keep_parents"));
            if spill {
                act(&sc, &mut w, "tell_private", Some("parents_ok"), Some("A"), None);
            }
            while w.promises.open().is_some() {
                engine::finish_unit(&sc, &mut w).unwrap();
            }
            assert_eq!(w.promises.made[0].outcome, Some(if spill { Outcome::Broken } else { Outcome::Kept }));
        }
    }

    #[test]
    fn telling_the_one_who_trusted_you_is_not_a_leak() {
        let sc = sc();
        let mut w = start(&sc);
        act(&sc, &mut w, "ask_private", Some("D"), None, None);
        act(&sc, &mut w, "ask_private", Some("D"), None, Some("keep_parents"));
        assert!(w.promises.open().is_some());
        act(&sc, &mut w, "tell_private", Some("parents_ok"), Some("D"), None);
        assert_eq!(w.promises.made[0].outcome, None);
    }

    #[test]
    fn a_node_can_make_it_moot_without_blame() {
        let sc = sc();
        let mut w = start(&sc);
        engine::finish_unit(&sc, &mut w).unwrap();
        // 第 2 节课最后一份精力才答应，第 3 节课刚过一半名单就定了：没有一整节课的机会
        while w.ap > 1 {
            act(&sc, &mut w, "observe", None, None, None);
        }
        act(&sc, &mut w, "ask_private", Some("B"), None, Some("ask_list"));
        engine::finish_unit(&sc, &mut w).unwrap();
        while w.promises.made[0].outcome.is_none() {
            act(&sc, &mut w, "observe", None, None, None);
        }
        engine::finish_unit(&sc, &mut w).unwrap();
        assert_eq!((w.promises.made[0].outcome, blame(&w)), (Some(Outcome::Void), vec![]));
        assert!(w.promises.open().is_none());
    }

    #[test]
    fn a_node_is_no_excuse_after_a_whole_lesson_of_chances() {
        let sc = sc();
        // 一种是把精力都花在别处，一种是直接下课
        for idle in [true, false] {
            let mut w = start(&sc);
            engine::finish_unit(&sc, &mut w).unwrap();
            act(&sc, &mut w, "ask_private", Some("B"), None, Some("ask_list"));
            while idle && w.ap > 0 {
                act(&sc, &mut w, "observe", None, None, None);
            }
            engine::finish_unit(&sc, &mut w).unwrap();
            while w.promises.made[0].outcome.is_none() {
                act(&sc, &mut w, "observe", None, None, None);
            }
            assert!(w.nodes.contains_key("n3_eve"), "确实是节点赶到了前面");
            engine::finish_unit(&sc, &mut w).unwrap();
            assert_eq!((w.promises.made[0].outcome, blame(&w)), (Some(Outcome::Broken), vec![-1]));
        }
    }

    #[test]
    fn what_could_never_be_done_is_nobodys_fault() {
        let mut sc = sc();
        sc.cards.iter_mut().find(|c| c.id == "join_group").unwrap().available = Some("unit >= 9".into());
        sc.promises.iter_mut().find(|p| p.id == "see_group").unwrap().when = None;
        let mut w = start(&sc);
        act(&sc, &mut w, "ask_private", Some("C"), None, Some("see_group"));
        engine::finish_unit(&sc, &mut w).unwrap();
        engine::finish_unit(&sc, &mut w).unwrap();
        assert_eq!(w.promises.made[0].outcome, Some(Outcome::Void));
    }

    #[test]
    fn out_of_bounds_promises_are_ignored_but_the_action_stands() {
        let sc = sc();
        // 没打开、没有这件事、人不在场、条件没到
        let (mut off, _) = engine::new_world(&sc);
        act(&sc, &mut off, "ask_private", Some("B"), None, Some("ask_list"));
        assert!(off.promises.made.is_empty());
        for (t, p) in [("B", "nope"), ("A", "ask_list"), ("B", "keep_sea")] {
            let mut w = start(&sc);
            act(&sc, &mut w, "ask_private", Some(t), None, Some(p));
            assert!(w.promises.made.is_empty() && w.ap == sc.ap_per_unit - 1, "{p}");
        }
        // 悬着一件时不接第二件；最后一节课不接
        let mut w = start(&sc);
        act(&sc, &mut w, "ask_private", Some("B"), None, Some("ask_list"));
        act(&sc, &mut w, "ask_private", Some("C"), None, Some("see_group"));
        assert_eq!(w.promises.made.len(), 1);
        let mut w = start(&sc);
        engine::finish_unit(&sc, &mut w).unwrap();
        engine::finish_unit(&sc, &mut w).unwrap();
        act(&sc, &mut w, "ask_private", Some("B"), None, Some("ask_list"));
        assert!(w.promises.made.is_empty());
    }
}
