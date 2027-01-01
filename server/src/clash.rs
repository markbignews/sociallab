//! 冲突模拟：专门让约定去撞节点，看还收不收得了场。
//!
//! 每一局都和“同样的行动、但没许过约定”的一局逐一对照，差别只可能来自约定。
//! 除了作者写的约定，还随机编一批（任意的人、任意的行动、任意的作废条件），
//! 确认规矩本身站得住，不是因为作者恰好写得小心。

use crate::engine::{self, ActionReq, Event, Step, World};
use crate::promise::{self, Outcome};
use crate::scenario::{Match, PromiseDef, Scenario, TargetKind};
use crate::sim::{candidates, pick, Rng, Style};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Foe {
    /// 能答应就答应，之后随便走
    Careless,
    /// 见谁都答应，然后偏不做、偏要说出去
    Breaker,
    /// 答应了就马上去做
    Keeper,
    /// 专挑会和关键场面撞在同一步的时候
    Collider,
    /// 乱填：不存在的、不在场的、不是时候的
    Fuzzer,
}

impl Foe {
    pub const ALL: [Foe; 5] = [Foe::Careless, Foe::Breaker, Foe::Keeper, Foe::Collider, Foe::Fuzzer];
    pub fn name(self) -> &'static str {
        match self {
            Foe::Careless => "随口答应型",
            Foe::Breaker => "故意失信型",
            Foe::Keeper => "说到做到型",
            Foe::Collider => "专撞节点型",
            Foe::Fuzzer => "乱填型",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Tally {
    pub runs: usize,
    pub made: usize,
    pub outcomes: BTreeMap<Outcome, usize>,
    /// 每一条约定各自的结果
    pub by: BTreeMap<String, BTreeMap<Outcome, usize>>,
    /// 约定的结果给关键场面让过路的次数
    pub yielded: usize,
    pub endings: BTreeMap<String, usize>,
    /// 同样行动、没有约定时的结局
    pub base: BTreeMap<String, usize>,
    /// 因为约定而改变的局数：结局、任一节点的落地状态、任一节点发生在哪节课
    pub ending_flips: usize,
    pub landing_flips: usize,
    pub timing_flips: usize,
    /// 必经体验：有约定时漏掉、没约定时没漏的
    pub musts_lost: usize,
    /// 违反规矩的地方。应当永远为空。
    pub broken_rules: Vec<String>,
}

impl Tally {
    fn add(&mut self, o: Tally) {
        self.runs += o.runs;
        self.made += o.made;
        self.yielded += o.yielded;
        self.ending_flips += o.ending_flips;
        self.landing_flips += o.landing_flips;
        self.timing_flips += o.timing_flips;
        self.musts_lost += o.musts_lost;
        for (k, v) in o.outcomes {
            *self.outcomes.entry(k).or_default() += v;
        }
        for (id, m) in o.by {
            for (k, v) in m {
                *self.by.entry(id.clone()).or_default().entry(k).or_default() += v;
            }
        }
        for (k, v) in o.endings {
            *self.endings.entry(k).or_default() += v;
        }
        for (k, v) in o.base {
            *self.base.entry(k).or_default() += v;
        }
        self.broken_rules.extend(o.broken_rules);
    }
    /// 结局分布被带偏多少：各结局占比变化中最大的一个（百分点）。
    pub fn drift(&self) -> f64 {
        let n = self.runs.max(1) as f64;
        self.endings
            .keys()
            .chain(self.base.keys())
            .map(|k| (*self.endings.get(k).unwrap_or(&0) as f64 - *self.base.get(k).unwrap_or(&0) as f64).abs() * 100.0 / n)
            .fold(0.0, f64::max)
    }
}

fn is_close(e: &Event) -> bool {
    e.storylet.as_deref().is_some_and(|s| s.starts_with("promise:"))
}
fn is_key(e: &Event) -> bool {
    !is_close(e) && (e.kind == "node" || e.kind == "scene")
}

fn start(sc: &Scenario, pro: bool, on: bool) -> World {
    let (mut w, _) = crate::pro::new_world(sc, pro);
    w.promises.on = on;
    w
}

/// 让这个捣乱的玩家走一步。
fn next(sc: &Scenario, w: &World, foe: Foe, rng: &mut Rng) -> Option<ActionReq> {
    // 各局的基本打法也轮着换，不让结果只代表一种玩家
    let mut cs = candidates(sc, w, Style::Random);
    if foe == Foe::Fuzzer {
        let mut a = pick(rng, cs)?;
        let n = sc.promises.len();
        a.promise = Some(match (rng.unit() * (n + 1) as f64) as usize {
            i if i < n => sc.promises[i].id.clone(),
            _ => "没有这件事".into(),
        });
        return Some(a);
    }
    for (a, wt) in cs.iter_mut() {
        if let Some(d) = w.promises.open().filter(|m| m.outcome.is_none()).and_then(|m| promise::def(sc, &m.id)) {
            let hit = |ms: &[Match]| ms.iter().any(|m| m.card == a.card && (m.target.is_none() || m.target == a.target) && (m.to.is_none() || m.to == a.to));
            match foe {
                Foe::Breaker if hit(&d.keep) => *wt = 0.0,
                Foe::Breaker if hit(&d.avoid) => *wt *= 30.0,
                Foe::Keeper if hit(&d.keep) => *wt *= 30.0,
                Foe::Keeper if hit(&d.avoid) => *wt = 0.0,
                _ => {}
            }
            if foe == Foe::Collider {
                let mut t = w.clone();
                if let Ok(ev) = engine::apply_action(sc, &mut t, a) {
                    let decided = t.promises.made.last().is_some_and(|m| m.outcome.is_some());
                    match (ev.iter().any(is_key), decided) {
                        (true, true) => *wt *= 50.0,
                        (false, true) => *wt *= 0.05,
                        _ => {}
                    }
                }
            }
        } else if w.promises.open().is_none() && !promise::offers(sc, w, a).is_empty() {
            *wt *= 6.0;
        }
    }
    let mut a = pick(rng, cs)?;
    let offers = promise::offers(sc, w, &a);
    if !offers.is_empty() {
        a.promise = Some(offers[((rng.unit() * offers.len() as f64) as usize).min(offers.len() - 1)].clone());
    }
    Some(a)
}

/// 一步之内：先后次序、有没有让路、信任变化有没有超出约定的范围。
fn check_step(sc: &Scenario, ev: &[Event], w: &World, rel_before: usize, finish: bool, t: &mut Tally) {
    let close = ev.iter().position(is_close);
    if let Some(c) = close {
        let started = ev.iter().position(|e| e.kind == "system").unwrap_or(ev.len());
        if ev[..started].iter().skip(c).any(is_key) {
            t.broken_rules.push("约定抢在关键场面前面了".into());
        }
        if !finish && ev.iter().any(is_key) {
            t.broken_rules.push("约定和关键场面挤在了同一步".into());
        }
    }
    let log: Vec<_> = w.rel_log[rel_before..].iter().filter(|c| c.cause.starts_with("你答应过")).collect();
    if log.len() > 1 || log.iter().any(|c| c.delta.abs() > 1 || c.field != "trust" || !sc.promises.iter().any(|d| d.to == c.role)) {
        t.broken_rules.push("约定的后果超出了范围".into());
    }
    if ev.iter().any(|e| e.kind == "check") {
        t.broken_rules.push("节点的必需状态没有达成".into());
    }
}

/// 整局结束之后：节点都按时发生，没有没收的线。
fn check_end(sc: &Scenario, w: &World, closes: usize, t: &mut Tally) {
    for n in &sc.nodes {
        match w.nodes.get(&n.id) {
            None => t.broken_rules.push(format!("节点 {} 没有发生", n.id)),
            Some(s) if s.unit < n.window[0] || s.unit > n.window[1] => t.broken_rules.push(format!("节点 {} 不在该发生的课里", n.id)),
            Some(s) if s.landing.is_none() => t.broken_rules.push(format!("节点 {} 没有结果", n.id)),
            _ => {}
        }
    }
    if w.ending.is_none() {
        t.broken_rules.push("没有结局".into());
    }
    let made = &w.promises.made;
    if closes != made.len() {
        t.broken_rules.push(format!("开了 {} 件约定，演出来 {} 次", made.len(), closes));
    }
    for (i, m) in made.iter().enumerate() {
        if !m.closed.is_some_and(|c| c <= m.due && c >= m.unit) || m.outcome.is_none() {
            t.broken_rules.push(format!("约定 {} 没有按时收", m.id));
        }
        if m.unit >= sc.units {
            t.broken_rules.push("最后一节课还在开新的约定".into());
        }
        if made[..i].iter().any(|o| o.unit == m.unit || o.id == m.id || o.closed.is_none_or(|c| c > m.unit)) {
            t.broken_rules.push("约定重复、叠在一起，或同一节课开了两件".into());
        }
    }
}

fn replay(sc: &Scenario, hist: &[Step], pro: bool, promises: bool, picks: &BTreeMap<String, Vec<usize>>) -> World {
    let mut w = start(sc, pro, promises);
    w.generated.picked = picks.clone();
    for s in hist {
        let _ = match s {
            Step::Act(a) => crate::pro::step(sc, &mut w, a).map(|_| ()),
            Step::Finish => crate::pro::end(sc, &mut w).map(|_| ()),
        };
    }
    w
}

pub fn run_once(sc: &Scenario, foe: Foe, rng: &mut Rng, pro: bool) -> Tally {
    let mut t = Tally { runs: 1, ..Default::default() };
    let mut w = start(sc, pro, true);
    w.generated.picked = crate::sim::any_picks(sc, rng);
    let picks = w.generated.picked.clone();
    let mut closes = 0;
    while !w.chapter_done {
        let mut acted = 0;
        while !(acted > 0 && w.ap * 2 <= sc.ap_per_unit && rng.unit() < 0.15) {
            let Some(a) = next(sc, &w, foe, rng) else { break };
            let (rel, waiting) = (w.rel_log.len(), w.promises.open().is_some_and(|m| m.outcome.is_some()));
            let Ok(ev) = crate::pro::step(sc, &mut w, &a) else {
                t.broken_rules.push("合法的行动被拒绝了".into());
                break;
            };
            if !waiting && w.promises.open().is_some_and(|m| m.outcome.is_some()) {
                t.yielded += 1;
            }
            closes += ev.iter().filter(|e| is_close(e)).count();
            check_step(sc, &ev, &w, rel, false, &mut t);
            acted += 1;
        }
        let rel = w.rel_log.len();
        let (_, ev) = crate::pro::end(sc, &mut w).expect("章节未结束时可以收束");
        closes += ev.iter().filter(|e| is_close(e)).count();
        check_step(sc, &ev, &w, rel, true, &mut t);
    }
    check_end(sc, &w, closes, &mut t);
    let again = replay(sc, &w.history, pro, true, &picks);
    if (&again.ending, &again.promises, &again.flags, again.seq) != (&w.ending, &w.promises, &w.flags, w.seq) {
        t.broken_rules.push("重放得不到同一局".into());
    }
    // 同样的行动，只是没许过约定
    let base = replay(sc, &w.history, pro, false, &picks);
    let land = |w: &World| w.nodes.iter().map(|(k, s)| (k.clone(), s.landing.clone())).collect::<Vec<_>>();
    let unit = |w: &World| w.nodes.iter().map(|(k, s)| (k.clone(), s.unit)).collect::<Vec<_>>();
    t.ending_flips = (w.ending != base.ending) as usize;
    t.landing_flips = (land(&w) != land(&base)) as usize;
    t.timing_flips = (unit(&w) != unit(&base)) as usize;
    let met = |w: &World| crate::sim::musts_met(sc, w).len();
    t.musts_lost = (met(&w) < met(&base)) as usize;
    t.made = w.promises.made.len();
    for m in &w.promises.made {
        if let Some(o) = m.outcome {
            *t.outcomes.entry(o).or_default() += 1;
            *t.by.entry(m.id.clone()).or_default().entry(o).or_default() += 1;
        }
    }
    *t.endings.entry(w.ending.clone().unwrap_or_default()).or_default() += 1;
    *t.base.entry(base.ending.clone().unwrap_or_default()).or_default() += 1;
    t
}

pub fn simulate(sc: &Scenario, runs: usize, seed: u64, pro: bool) -> BTreeMap<Foe, Tally> {
    Foe::ALL
        .into_iter()
        .map(|f| {
            let mut rng = Rng::new(seed.wrapping_add(f as u64 * 7919));
            let mut t = Tally::default();
            for _ in 0..runs {
                t.add(run_once(sc, f, &mut rng, pro));
            }
            (f, t)
        })
        .collect()
}

/// 一条约定最多能把结局分布带偏多少（百分点）。
/// 守不守信可以影响结局，但一件约定不能独自决定它。
pub const DRIFT: f64 = 30.0;
const RUNS: usize = 60;

/// 作者要处理的问题：哪一条约定没用、做不到、或者把主线带偏了。生成流程拿它去修，编辑器也显示它。
pub fn faults(sc: &Scenario) -> Vec<String> {
    if sc.promises.is_empty() || sc.nodes.is_empty() {
        return vec![];
    }
    let mut out = Vec::new();
    // 没有约定时就有的毛病，不算在约定头上
    let bare = Scenario { promises: vec![], ..sc.clone() };
    let already: std::collections::BTreeSet<String> = simulate(&bare, 10, 5, false).into_values().flat_map(|t| t.broken_rules).collect();
    for d in &sc.promises {
        // 一条一条单独试：几条放在一起会互相抢名额，看不出是谁的问题
        let mut one = sc.clone();
        one.promises = vec![d.clone()];
        let all = simulate(&one, RUNS, 5, false);
        let of = |f: Foe| {
            let m = all[&f].by.get(&d.id).cloned().unwrap_or_default();
            let n = |o| m.get(&o).copied().unwrap_or(0) as f64;
            (n(Outcome::Kept), n(Outcome::Broken), n(Outcome::Void))
        };
        let at = format!("约定 {}（{}）", d.id, d.text);
        let share = |x: f64, (a, b, c): (f64, f64, f64)| if a + b + c > 0.0 { x * 100.0 / (a + b + c) } else { 0.0 };
        let (keeper, breaker, careless) = (of(Foe::Keeper), of(Foe::Breaker), of(Foe::Careless));
        let made: usize = all.values().map(|t| t.made).sum();
        if made * 50 < all.values().map(|t| t.runs).sum() {
            out.push(format!("{at}几乎没有机会答应（{} 局里 {made} 次）：when 太难成立，或者成立时已经是最后一节课，或者 {} 不在场", all.values().map(|t| t.runs).sum::<usize>(), d.to));
            continue;
        }
        if share(keeper.0, keeper) < 60.0 {
            out.push(format!("{at}想做也常常做不到：一心要做到的玩家只有 {:.0}% 做到，{:.0}% 来不及。{}", share(keeper.0, keeper), share(keeper.2, keeper), if d.keep.is_empty() { "去掉 void：没说出去就是守住了" } else { "放宽 keep 的行动，或让 when 早一点成立" }));
        }
        // 保密的事只要真有可能说漏就行；要去做的事，偏不做就该落空
        if share(breaker.1, breaker) < if d.keep.is_empty() { 5.0 } else { 30.0 } {
            out.push(format!("{at}几乎不会落空：偏不做的玩家只有 {:.0}% 算没做到。{}", share(breaker.1, breaker), if d.keep.is_empty() { "avoid 的行动要真做得出来" } else { "keep 不要写成随手就会碰到的行动；void 不要太早成立" }));
        }
        if !d.keep.is_empty() && share(careless.0, careless) > 85.0 {
            out.push(format!("{at}不用特意去做也会做到（随便玩也有 {:.0}%）：keep 写具体一点，指明对象", share(careless.0, careless)));
        }
        if let Some((f, t)) = all.iter().max_by(|a, b| a.1.drift().total_cmp(&b.1.drift())).filter(|(_, t)| t.drift() >= DRIFT) {
            out.push(format!("{at}把结局带偏了 {:.0} 个百分点（{}）：{} 的信任对结局影响太大，换一个人来答应", t.drift(), f.name(), d.to));
        }
        let lost: usize = all.values().map(|t| t.musts_lost).sum();
        if lost * 100 > all.values().map(|t| t.runs).sum::<usize>() {
            out.push(format!("{at}会让一些玩家漏掉必经体验（{lost} 局）：换一个人来答应"));
        }
        let mut odd: Vec<String> = all.into_values().flat_map(|t| t.broken_rules).collect();
        odd.sort();
        odd.dedup();
        out.extend(odd.into_iter().filter(|b| !already.contains(b)).map(|b| format!("{at}撞坏了规矩：{b}")));
    }
    out
}

/// 随机编的约定：不管作者怎么写，规矩都要站得住。
pub fn scramble(sc: &Scenario, rng: &mut Rng) -> Scenario {
    let mut out = sc.clone();
    let mut roll = |n: usize| ((rng.unit() * n as f64) as usize).min(n.saturating_sub(1));
    let matches = |roll: &mut dyn FnMut(usize) -> usize| {
        let c = &sc.cards[roll(sc.cards.len())];
        let role = sc.roles[roll(sc.roles.len())].id.clone();
        let any = roll(2) == 0;
        Match {
            card: c.id.clone(),
            target: match c.target {
                TargetKind::None => None,
                _ if any => None,
                TargetKind::Role => Some(role.clone()),
                TargetKind::Fact => Some(sc.facts[roll(sc.facts.len())].id.clone()),
            },
            to: (c.to_role && roll(2) == 0).then_some(role),
        }
    };
    out.promises = (0..1 + roll(5))
        .map(|i| {
            let ms: Vec<Match> = (0..1 + roll(2)).map(|_| matches(&mut roll)).collect();
            let secret = roll(3) == 0;
            let void = match roll(3) {
                0 => None,
                1 => Some(format!("node.{}", sc.nodes[roll(sc.nodes.len())].id)),
                _ => Some(format!("rel.{}.trust < {}", sc.roles[roll(sc.roles.len())].id, roll(3) as i32 - 1)),
            };
            PromiseDef {
                id: format!("r{i}"),
                to: sc.roles[roll(sc.roles.len())].id.clone(),
                text: "某件事".into(),
                when: None,
                keep: if secret { vec![] } else { ms.clone() },
                avoid: if secret { ms } else { vec![] },
                void,
                kept: "做到了。".into(),
                broken: "没做到。".into(),
                late: "来不及了。".into(),
            }
        })
        .collect();
    out
}

/// 一批随机情景合在一起的结果。
pub fn stress(sc: &Scenario, sets: usize, runs: usize, seed: u64, pro: bool) -> Tally {
    let mut rng = Rng::new(seed);
    let mut all = Tally::default();
    for k in 0..sets {
        let odd = scramble(sc, &mut rng);
        for t in simulate(&odd, runs, seed + k as u64, pro).into_values() {
            all.add(t);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(n: &str) -> Scenario {
        crate::scenario::load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../scenarios/{n}.yaml"))).unwrap()
    }

    fn grad() -> Scenario {
        crate::promise::with_promises(load("grad_trip"))
    }

    #[test]
    fn useless_promises_are_named() {
        let mut sc = grad();
        assert_eq!(faults(&sc), Vec::<String>::new());
        let set = |sc: &mut Scenario, id: &str, f: &dyn Fn(&mut PromiseDef)| f(sc.promises.iter_mut().find(|p| p.id == id).unwrap());
        set(&mut sc, "ask_list", &|p| p.void = Some("unit >= 1".into()));
        set(&mut sc, "keep_parents", &|p| p.when = Some("unit >= 3".into()));
        set(&mut sc, "see_group", &|p| p.keep = sc_any());
        let e = faults(&sc);
        for id in ["ask_list", "keep_parents", "see_group"] {
            assert!(e.iter().any(|m| m.starts_with(&format!("约定 {id}"))), "{id}：{e:#?}");
        }
        assert!(!e.iter().any(|m| m.starts_with("约定 keep_sea")), "没问题的不牵连：{e:#?}");
    }
    fn sc_any() -> Vec<Match> {
        ["ask_private", "observe"].map(|c| Match { card: c.into(), target: None, to: None }).to_vec()
    }

    #[test]
    fn hostile_players_cannot_break_the_story() {
        let sc = grad();
        for pro in [false, true] {
            for (f, t) in simulate(&sc, 150, 3, pro) {
                assert!(t.broken_rules.is_empty(), "{}：{:?}", f.name(), &t.broken_rules[..t.broken_rules.len().min(5)]);
                assert!(t.made > 0, "{} 一次都没答应过", f.name());
            }
        }
    }

    #[test]
    fn the_rules_hold_for_any_promise() {
        for n in ["grad_trip", "campus_fair"] {
            let t = stress(&load(n), 25, 6, 11, false);
            assert!(t.broken_rules.is_empty(), "{n}：{:?}", &t.broken_rules[..t.broken_rules.len().min(5)]);
        }
    }

    #[test]
    fn nothing_changes_while_switched_off() {
        let sc = grad();
        let mut bare = sc.clone();
        bare.promises.clear();
        for st in Style::ALL {
            let (a, b) = (crate::sim::run_once(&sc, st, &mut Rng::new(5)), crate::sim::run_once(&bare, st, &mut Rng::new(5)));
            assert_eq!(serde_json::to_value(&a.world).unwrap(), serde_json::to_value(&b.world).unwrap());
        }
    }
}
