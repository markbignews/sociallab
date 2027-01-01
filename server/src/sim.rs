//! 多局模拟：几种风格的模拟玩家各自自动跑很多局，统计结局、落地状态、事件素材和行动卡的分布。
//! 用来回答：每个结局都走得到吗？有没有写了却永远不出现的内容？有没有一套出牌几乎决定结局？
//! 模拟玩家只按卡的性质（私下/公开、花费）挑选，不认识具体的卡，所以对任何情景都通用。

use crate::engine::{self, ActionReq, World, PLAYER};
use crate::scenario::{Scenario, Scope, TargetKind};
use std::collections::BTreeMap;

/// 小而确定的伪随机数（xorshift64*），同一个种子结果可复现。
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Style {
    /// 随便点
    Random,
    /// 偏好私下行动
    Quiet,
    /// 偏好公开行动
    Open,
    /// 偏好花费大的行动（接手、分工、履约）
    Active,
    /// 好奇：每一步先试探哪些行动会引出没见过的内容，优先做那些。
    /// 代表“有目的地追下去”的学生，用来检查深处的内容到底走不走得到。
    Explorer,
}

impl Style {
    pub const ALL: [Style; 5] = [Style::Random, Style::Quiet, Style::Open, Style::Active, Style::Explorer];
    pub fn name(self) -> &'static str {
        match self {
            Style::Random => "随机型",
            Style::Quiet => "私下型",
            Style::Open => "公开型",
            Style::Active => "揽事型",
            Style::Explorer => "探索型",
        }
    }
}

pub fn candidates(sc: &Scenario, w: &World, style: Style) -> Vec<(ActionReq, f64)> {
    let mut out = Vec::new();
    for c in sc.cards.iter().filter(|c| c.cost <= w.ap && engine::holds(w, &c.available)) {
        let mut weight = 1.0;
        match style {
            Style::Random => {}
            Style::Quiet if c.scope == Scope::Private => weight *= 3.0,
            Style::Open if c.scope == Scope::Public => weight *= 3.0,
            Style::Active if c.cost >= 2 => weight *= 3.0,
            _ => {}
        }
        let targets: Vec<Option<String>> = match c.target {
            TargetKind::None => vec![None],
            TargetKind::Role => sc.roles.iter().map(|r| Some(r.id.clone())).collect(),
            TargetKind::Fact => w.knows[PLAYER].iter().map(|f| Some(f.clone())).collect(),
        };
        let tos: Vec<Option<String>> =
            if c.to_role { sc.roles.iter().map(|r| Some(r.id.clone())).collect() } else { vec![None] };
        let n = targets.len() * tos.len();
        if n == 0 {
            continue;
        }
        let each = weight / n as f64;
        for t in &targets {
            for to in &tos {
                out.push((ActionReq { card: c.id.clone(), target: t.clone(), to: to.clone(), promise: None }, each));
            }
        }
    }
    out
}

/// 探索型：试走每个候选行动，引出本局没出现过的、且不是兜底（priority < 0）的事件素材时，权重放大。
fn explore(sc: &Scenario, w: &World, cs: &mut [(ActionReq, f64)], fired: &[String]) {
    for (req, wt) in cs.iter_mut() {
        let mut trial = w.clone();
        let Ok(ev) = engine::apply_action(sc, &mut trial, req) else { continue };
        let fresh = ev.iter().filter_map(|e| e.storylet.as_ref()).any(|id| {
            !fired.contains(id) && sc.storylets.iter().any(|s| &s.id == id && s.priority >= 0)
        });
        if fresh {
            *wt *= 20.0;
        }
    }
}

/// 一心要找某条素材的玩家：优先做能铺路的行动（倒推得出的前置素材），看走不走得到。返回第几次走到。
pub fn seek(sc: &Scenario, goal: &str, tries: usize) -> Option<usize> {
    // 从目标倒推：条件里用到的、要拖着说的信息，各由哪些素材带来
    let mut need = vec![goal.to_string()];
    let mut i = 0;
    while i < need.len() {
        let Some(st) = sc.storylets.iter().find(|s| s.id == need[i]) else { break };
        let fact = st.target.as_ref().filter(|t| sc.fact(t).is_some()).map(|f| format!("knows.player.{f}"));
        let gate = sc.cards.iter().find(|c| c.id == st.card).and_then(|c| c.available.clone());
        for c in [st.when.clone(), fact, gate].into_iter().flatten() {
            for p in crate::musts::providers(sc, &c) {
                if !need.contains(&p.id) {
                    need.push(p.id.clone());
                }
            }
        }
        i += 1;
    }
    let mut rng = Rng::new(20270101);
    for n in 1..=tries {
        let (mut w, _) = engine::new_world(sc);
        let mut fired: Vec<String> = Vec::new();
        while !w.chapter_done {
            let mut cs = candidates(sc, &w, Style::Random);
            for (req, wt) in cs.iter_mut() {
                let mut trial = w.clone();
                let Ok(ev) = engine::apply_action(sc, &mut trial, req) else { continue };
                let ids: Vec<&String> = ev.iter().filter_map(|e| e.storylet.as_ref()).collect();
                if ids.iter().any(|id| *id == goal) {
                    return Some(n);
                }
                if ids.iter().any(|id| need.contains(id) && !fired.contains(id)) {
                    *wt *= 20.0;
                }
            }
            match pick(&mut rng, cs) {
                Some(req) => match engine::apply_action(sc, &mut w, &req) {
                    Ok(ev) => fired.extend(ev.into_iter().filter_map(|e| e.storylet)),
                    Err(_) => break,
                },
                None => {
                    if engine::finish_unit(sc, &mut w).is_err() {
                        break;
                    }
                }
            }
        }
    }
    None
}

pub fn pick(rng: &mut Rng, cs: Vec<(ActionReq, f64)>) -> Option<ActionReq> {
    let total: f64 = cs.iter().map(|c| c.1).sum();
    if total <= 0.0 {
        return None;
    }
    let mut x = rng.unit() * total;
    let last = cs.len() - 1;
    for (i, (a, wt)) in cs.into_iter().enumerate() {
        if x < wt || i == last {
            return Some(a);
        }
        x -= wt;
    }
    None
}

#[derive(Debug, Clone)]
pub struct Run {
    /// 有节点的必需状态没有达成
    pub unmet: bool,
    pub ending: String,
    /// 节点 id → (落地状态 id，是否保底触发)
    pub landings: BTreeMap<String, (String, bool)>,
    /// 节点 id → 演的是第几种场面
    pub scenes: BTreeMap<String, usize>,
    pub storylets: Vec<String>,
    pub cards: Vec<String>,
    /// 第一个行动，形如 ask_private→B
    pub opening: String,
    /// 这一局里在桌上出现过的东西
    pub props: Vec<String>,
    /// 必经体验 id → 第一次是被什么带出来的（s:素材、n:节点、bring 兜底、start 开局就有、other）
    pub must_src: BTreeMap<String, String>,
    /// 章末的状态，诊断结局条件时用
    pub world: engine::World,
}

pub fn run_once(sc: &Scenario, style: Style, rng: &mut Rng) -> Run {
    run_once_mode(sc, style, rng, false)
}

/// pro 为真时人物 Agent 参与（Pro 档）。
/// 哪些节点写明“发生后必须成立”的状态在试玩里落空过。
pub fn broken_needs(sc: &Scenario) -> std::collections::BTreeSet<(String, String)> {
    let mut out = std::collections::BTreeSet::new();
    for n in sc.nodes.iter().filter(|n| !n.required.is_empty()) {
        for r in &n.required {
            // 把这条要求当成节点唯一的落地条件来看：发生的那一刻不成立就记下
            let mut one = sc.clone();
            for m in &mut one.nodes {
                m.required.retain(|x| m.id == n.id && x == r);
            }
            for (k, style) in Style::ALL.into_iter().enumerate() {
                let mut rng = Rng::new(3 + k as u64 * 7919);
                if (0..40).any(|_| run_once(&one, style, &mut rng).unmet) {
                    out.insert((n.id.clone(), r.clone()));
                    break;
                }
            }
        }
    }
    out
}

/// 模型可能挑中任何一种规则允许的局面：一半的局随便排个先后，另一半按规则来。没有可挑的情景不动随机数。
pub fn any_picks(sc: &Scenario, rng: &mut Rng) -> BTreeMap<String, Vec<usize>> {
    if !sc.nodes.iter().flat_map(|n| &n.presentations).any(|p| !p.fits.is_empty()) || rng.unit() < 0.5 {
        return BTreeMap::new();
    }
    sc.nodes
        .iter()
        .map(|n| {
            let mut v: Vec<(f64, usize)> = (0..n.presentations.len()).map(|i| (rng.unit(), i)).collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            (n.id.clone(), v.into_iter().map(|(_, i)| i).collect())
        })
        .collect()
}

pub fn run_once_mode(sc: &Scenario, style: Style, rng: &mut Rng, pro: bool) -> Run {
    let picks = any_picks(sc, rng);
    run_picked(sc, style, rng, pro, picks)
}

/// 关键场面按指定的先后挑。
pub fn run_picked(sc: &Scenario, style: Style, rng: &mut Rng, pro: bool, picks: BTreeMap<String, Vec<usize>>) -> Run {
    run_salted(sc, style, rng, pro, picks, 0)
}

/// salt：人物自己的随机数，见 pro::Agents。
pub fn run_salted(sc: &Scenario, style: Style, rng: &mut Rng, pro: bool, picks: BTreeMap<String, Vec<usize>>, salt: u64) -> Run {
    let (mut w, first) = crate::pro::new_world(sc, pro);
    w.agents.salt = salt;
    w.generated.picked = picks;
    let mut must_src = BTreeMap::new();
    crate::musts::note_sources(sc, &w, &first, &mut must_src);
    let mut storylets = Vec::new();
    let mut cards = Vec::new();
    let mut opening = String::new();
    let mut props: Vec<String> = Vec::new();
    let mut look = |w: &engine::World| {
        for p in &sc.props {
            if !props.contains(&p.id) && engine::holds(w, &p.when) {
                props.push(p.id.clone());
            }
        }
    };
    let mut scenes = BTreeMap::new();
    let mut unmet = false;
    let mut note_scenes = |ev: &[engine::Event]| {
        for e in ev {
            unmet |= e.kind == "check" && e.text.contains("必需状态未达成");
            let Some(n) = e.node.as_deref().and_then(|id| sc.node(id)) else { continue };
            if let Some(i) = n.presentations.iter().position(|p| p.text == e.text) {
                scenes.insert(n.id.clone(), i);
            }
        }
    };
    note_scenes(&first);
    look(&w);
    while !w.chapter_done {
        let mut acted = 0;
        loop {
            // 不一定把精力用完：用掉一半之后，每一步有一定概率提前收束。
            if acted > 0 && w.ap * 2 <= sc.ap_per_unit && rng.unit() < 0.15 {
                break;
            }
            let mut cs = candidates(sc, &w, style);
            if style == Style::Explorer {
                explore(sc, &w, &mut cs, &storylets);
            }
            let Some(req) = pick(rng, cs) else { break };
            let label = match (&req.target, &req.to) {
                (Some(t), Some(to)) => format!("{}→{}→{}", req.card, t, to),
                (Some(t), None) => format!("{}→{}", req.card, t),
                _ => req.card.clone(),
            };
            match crate::pro::step(sc, &mut w, &req) {
                Ok(ev) => {
                    if opening.is_empty() {
                        opening = label;
                    }
                    cards.push(req.card.clone());
                    storylets.extend(ev.iter().filter_map(|e| e.storylet.clone()).filter(|id| !id.starts_with("bring:") && !id.starts_with("promise:")));
                    crate::musts::note_sources(sc, &w, &ev, &mut must_src);
                    note_scenes(&ev);
                    acted += 1;
                    look(&w);
                }
                Err(_) => break,
            }
        }
        let (_, ev) = crate::pro::end(sc, &mut w).expect("章节未结束时可以收束");
        crate::musts::note_sources(sc, &w, &ev, &mut must_src);
        note_scenes(&ev);
        look(&w);
    }
    let landings = w
        .nodes
        .iter()
        .map(|(k, s)| (k.clone(), (s.landing.clone().unwrap_or_default(), s.fallback)))
        .collect();
    Run { unmet, ending: w.ending.clone().unwrap_or_default(), landings, scenes, storylets, cards, opening, props, must_src, world: w }
}

#[derive(Debug, Default)]
pub struct Summary {
    pub runs: usize,
    pub by_style: BTreeMap<Style, BTreeMap<String, usize>>,
    pub endings: BTreeMap<String, usize>,
    pub landings: BTreeMap<String, BTreeMap<String, usize>>,
    pub fallbacks: BTreeMap<String, usize>,
    /// 节点 id → 演的是第几种场面 → 局数
    pub scenes: BTreeMap<String, BTreeMap<usize, usize>>,
    /// 某个事件素材在多少局里出现过（每局最多算一次）
    pub storylets: BTreeMap<String, usize>,
    pub cards: BTreeMap<String, usize>,
    pub card_total: usize,
    pub openings: BTreeMap<String, BTreeMap<String, usize>>,
    /// 某件桌上的东西在多少局里出现过
    pub props: BTreeMap<String, usize>,
    /// 必经体验 id → 每种风格里有多少局经历到了
    pub musts: BTreeMap<String, BTreeMap<Style, usize>>,
    /// 必经体验 id → 被什么带出来 → 局数
    pub routes: BTreeMap<String, BTreeMap<String, usize>>,
}

impl Summary {
    /// 某种风格的玩家里，没经历到这一项的比例（百分数）。
    pub fn missed(&self, must: &str, style: Style) -> f64 {
        let total: usize = self.by_style.get(&style).map_or(0, |m| m.values().sum());
        let got = self.musts.get(must).and_then(|m| m.get(&style)).copied().unwrap_or(0);
        pct(total - got, total)
    }
}

/// 这一局章末经历到了哪些必经体验。
pub fn musts_met<'a>(sc: &'a Scenario, w: &World) -> Vec<&'a str> {
    sc.musts.iter().filter(|m| engine::holds(w, &Some(m.when.clone()))).map(|m| m.id.as_str()).collect()
}

pub fn simulate(sc: &Scenario, runs_per_style: usize, seed: u64) -> Summary {
    simulate_mode(sc, runs_per_style, seed, false)
}

pub fn simulate_mode(sc: &Scenario, runs_per_style: usize, seed: u64, pro: bool) -> Summary {
    let mut s = Summary::default();
    for (k, style) in Style::ALL.into_iter().enumerate() {
        let mut rng = Rng::new(seed.wrapping_add(k as u64 * 7919));
        for _ in 0..runs_per_style {
            let r = run_once_mode(sc, style, &mut rng, pro);
            s.runs += 1;
            *s.by_style.entry(style).or_default().entry(r.ending.clone()).or_default() += 1;
            *s.endings.entry(r.ending.clone()).or_default() += 1;
            for (n, (l, fb)) in &r.landings {
                *s.landings.entry(n.clone()).or_default().entry(l.clone()).or_default() += 1;
                if *fb {
                    *s.fallbacks.entry(n.clone()).or_default() += 1;
                }
            }
            for (n, i) in &r.scenes {
                *s.scenes.entry(n.clone()).or_default().entry(*i).or_default() += 1;
            }
            let mut seen: Vec<&String> = r.storylets.iter().collect();
            seen.sort();
            seen.dedup();
            for id in seen {
                *s.storylets.entry(id.clone()).or_default() += 1;
            }
            for c in &r.cards {
                *s.cards.entry(c.clone()).or_default() += 1;
                s.card_total += 1;
            }
            *s.openings.entry(r.opening.clone()).or_default().entry(r.ending.clone()).or_default() += 1;
            for p in &r.props {
                *s.props.entry(p.clone()).or_default() += 1;
            }
            for (m, src) in &r.must_src {
                *s.routes.entry(m.clone()).or_default().entry(src.clone()).or_default() += 1;
            }
            for m in musts_met(sc, &r.world) {
                *s.musts.entry(m.to_string()).or_default().entry(style).or_default() += 1;
            }
        }
    }
    s
}

#[derive(Debug)]
pub struct Finding {
    pub warn: bool,
    pub msg: String,
}

fn pct(n: usize, d: usize) -> f64 {
    if d == 0 { 0.0 } else { n as f64 * 100.0 / d as f64 }
}

/// 从模拟结果里找出需要作者关注的问题。
pub fn findings(sc: &Scenario, s: &Summary) -> Vec<Finding> {
    let mut out = Vec::new();
    out.extend(crate::musts::findings(sc, s).into_iter().map(|msg| Finding { warn: true, msg }));
    out.extend(crate::outcome::findings(sc, s));
    out.extend(crate::clash::faults(sc).into_iter().map(|msg| Finding { warn: true, msg }));
    out.extend(crate::reach::flaws(sc).into_iter().map(|msg| Finding { warn: true, msg }));
    let rare = |e: &crate::scenario::Ending| pct(s.endings.get(&e.id).copied().unwrap_or(0), s.runs) < crate::reach::RARE;
    let why = if sc.endings.iter().any(rare) { crate::reach::explain(sc) } else { BTreeMap::new() };
    for e in &sc.endings {
        let n = s.endings.get(&e.id).copied().unwrap_or(0);
        let reason = why.get(&e.id).map(|w| format!("。{w}")).unwrap_or_default();
        if n == 0 {
            out.push(Finding { warn: true, msg: format!("结局 {}（{}）在 {} 局里一次都没出现{reason}", e.id, e.label, s.runs) });
        } else if rare(e) {
            out.push(Finding { warn: true, msg: format!("结局 {}（{}）很少出现：{:.1}%{reason}", e.id, e.label, pct(n, s.runs)) });
        }
        for (style, m) in &s.by_style {
            let k = m.get(&e.id).copied().unwrap_or(0);
            let total: usize = m.values().sum();
            // 扣掉两倍抽样误差再比，免得刚好在线上的时报时不报
            let p = pct(k, total);
            if p - 200.0 * (p / 100.0 * (1.0 - p / 100.0) / total.max(1) as f64).sqrt() >= 85.0 {
                out.push(Finding {
                    warn: true,
                    msg: format!("{}玩家有 {:.0}% 走到“{}”：这种玩法几乎只有一个结局", style.name(), pct(k, total), e.label),
                });
            }
        }
    }
    for n in &sc.nodes {
        let m = s.landings.get(&n.id);
        let fired: usize = m.map_or(0, |m| m.values().sum());
        if fired == 0 {
            out.push(Finding { warn: true, msg: format!("节点 {} 一次都没触发", n.id) });
            continue;
        }
        for l in &n.landings {
            let k = m.and_then(|m| m.get(&l.id)).copied().unwrap_or(0);
            if k == 0 {
                out.push(Finding { warn: true, msg: format!("节点 {} 的落地状态 {}（{}）一次都没出现", n.id, l.id, l.label) });
            }
        }
        let distinct = m.map_or(0, |m| m.values().filter(|&&v| v > 0).count());
        if distinct < 2 {
            out.push(Finding { warn: true, msg: format!("节点 {} 只出现过一种落地状态", n.id) });
        }
        let fb = s.fallbacks.get(&n.id).copied().unwrap_or(0);
        if pct(fb, fired) >= 90.0 {
            out.push(Finding {
                warn: false,
                msg: format!("节点 {} 有 {:.0}% 是保底触发：触发条件可能太难满足", n.id, pct(fb, fired)),
            });
        }
    }
    for st in &sc.storylets {
        if !s.storylets.contains_key(&st.id) {
            let at = seek(sc, &st.id, 300);
            out.push(match at {
                Some(n) => Finding { warn: false, msg: format!("事件素材 {} 藏得很深：{} 局里没人碰到，一心要找它的玩家走得到（第 {n} 次试到）", st.id, s.runs) },
                None => Finding { warn: true, msg: format!("事件素材 {} 在 {} 局里一次都没出现", st.id, s.runs) },
            });
        } else if pct(s.storylets[&st.id], s.runs) < 1.0 {
            out.push(Finding {
                warn: false,
                msg: format!("事件素材 {} 很少出现：{:.1}% 的局", st.id, pct(s.storylets[&st.id], s.runs)),
            });
        }
    }
    // 某个开局几乎决定结局
    for (op, m) in &s.openings {
        let total: usize = m.values().sum();
        if total < 30 {
            continue;
        }
        if let Some((e, k)) = m.iter().max_by_key(|(_, k)| **k) {
            if pct(*k, total) >= 95.0 && sc.endings.len() > 1 {
                out.push(Finding {
                    warn: true,
                    msg: format!("开局 {op} 之后 {:.0}% 走到 {e}：第一步几乎决定了结局", pct(*k, total)),
                });
            }
        }
    }
    out.sort_by_key(|f| !f.warn);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::load_file;

    #[test]
    fn every_prop_shows_up_in_some_run() {
        for f in ["campus_fair", "grad_trip"] {
            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../scenarios/{f}.yaml"));
            let sc = load_file(&p).unwrap();
            let s = simulate(&sc, 200, 11);
            for pr in &sc.props {
                assert!(s.props.get(&pr.id).copied().unwrap_or(0) > 0, "{f}：{} 从没出现在桌上", pr.id);
            }
        }
    }

    #[test]
    fn missed_musts_are_counted_and_reported() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        let mut sc = load_file(&p).unwrap();
        let must = |id: &str, when: &str| crate::scenario::Must { id: id.into(), text: id.into(), when: when.into(), bring: None };
        sc.musts = vec![must("always", "flag.eve"), must("never", "flag.no_such_flag"), must("bad", "knows.player.no_such_fact")];
        assert!(sc.validate().iter().any(|e| e.contains("必经体验 bad")), "写错的条件要报");
        sc.musts.pop();
        let s = simulate(&sc, 40, 3);
        for st in Style::ALL {
            assert_eq!(s.missed("always", st), 0.0);
            assert_eq!(s.missed("never", st), 100.0);
        }
        let f = findings(&sc, &s);
        assert!(f.iter().any(|x| x.warn && x.msg.starts_with("必经体验 never")));
        assert!(!f.iter().any(|x| x.msg.starts_with("必经体验 always") && x.msg.contains("漏掉")));
    }

    #[test]
    fn simulation_is_reproducible_and_finishes() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        let sc = load_file(&p).unwrap();
        let a = simulate(&sc, 50, 7);
        let b = simulate(&sc, 50, 7);
        assert_eq!(a.runs, 250);
        assert_eq!(a.endings, b.endings, "同一个种子结果相同");
        assert_eq!(a.endings.values().sum::<usize>(), 250);
    }

    #[test]
    fn deep_but_reachable_is_not_dead() {
        let mut sc = load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml")).unwrap();
        assert!(seek(&sc, "tell_saw_c", 300).is_some(), "要先让江禾说出那一分钟，再告诉许子航");
        sc.storylets.iter_mut().find(|s| s.id == "ask_b_truth").unwrap().when = Some("flag.never_set".into());
        assert!(seek(&sc, "tell_saw_c", 50).is_none());
    }

    #[test]
    fn grad_trip_has_nothing_left_to_handle() {
        let sc = load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml")).unwrap();
        let bad: Vec<String> = crate::musts::findings(&sc, &simulate(&sc, 200, 7));
        assert!(bad.is_empty(), "{bad:?}");
        assert!(crate::author::lint(&sc).iter().all(|l| l.level != crate::author::Level::Warn));
    }
}
