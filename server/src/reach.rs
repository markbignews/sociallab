//! 结局为什么走不到，以及哪些改法真的有用。
//!
//! 结局只看章末的状态，所以先模拟出一批章末，再在这批结果上倒查：
//! 哪一句不成立、设置它的素材为什么没出现、是不是被排在前面的结局抢走。
//! 只动数字门槛和先后顺序就能解决的，程序直接改；要改内容的，把原因和试过的效果交给作者或模型。

use crate::engine::{self, Step, World};
use crate::expr::{self, Expr};
use crate::scenario::{Scenario, Storylet};
use crate::sim::{run_once, Rng, Style};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// 低于这个比例（百分数）就算难到。
pub const RARE: f64 = 3.0;
/// 程序试改时，希望每个结局至少有这么多。
const ENOUGH: f64 = 8.0;

pub fn worlds(sc: &Scenario, per_style: usize) -> Vec<World> {
    let mut out = Vec::new();
    for (k, style) in Style::ALL.into_iter().enumerate() {
        let mut rng = Rng::new(7 + k as u64 * 7919);
        out.extend((0..per_style).map(|_| run_once(sc, style, &mut rng).world));
    }
    out
}

fn holds(w: &World, c: &str) -> bool {
    engine::holds(w, &Some(c.to_string()))
}

fn share(ws: &[World], f: impl Fn(&World) -> bool) -> f64 {
    ws.iter().filter(|w| f(w)).count() as f64 * 100.0 / ws.len().max(1) as f64
}

/// 给定一组结局条件（按顺序取第一个成立的），各结局的比例。
fn shares(ws: &[World], conds: &[Option<String>]) -> Vec<f64> {
    let mut n = vec![0usize; conds.len()];
    for w in ws {
        if let Some(i) = conds.iter().position(|c| engine::holds(w, c)) {
            n[i] += 1;
        }
    }
    n.into_iter().map(|k| k as f64 * 100.0 / ws.len().max(1) as f64).collect()
}

/// 结局分布有多不理想：太少见的和一家独大的。
fn badness(s: &[f64]) -> f64 {
    s.iter().map(|x| (ENOUGH - x).max(0.0) + (x - 70.0).max(0.0) / 2.0).sum()
}

/// 计入问题分：每个结局低于 5% 的部分，走不到的算 10 分。
pub fn penalty(shares: impl Iterator<Item = f64>) -> usize {
    shares.map(|x| (5.0 - x).max(0.0) * 2.0).sum::<f64>().round() as usize
}

fn conds(sc: &Scenario) -> Vec<Option<String>> {
    sc.endings.iter().map(|e| e.when.clone()).collect()
}

/// 素材争同一个动作的情况。
#[derive(Default)]
struct Contest {
    /// 条件成立、动作也对上了的局数
    eligible: usize,
    fired: usize,
    lost_to: BTreeMap<String, usize>,
}

/// 重放每一局，看每条素材轮到过没有、输给了谁。
fn contests(sc: &Scenario, ws: &[World]) -> BTreeMap<String, Contest> {
    let mut all: BTreeMap<String, Contest> = BTreeMap::new();
    for done in ws {
        let (mut w, _) = engine::new_world(sc);
        let (mut eligible, mut fired, mut lost) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for step in &done.history {
            let Step::Act(req) = step else {
                let _ = engine::finish_unit(sc, &mut w);
                continue;
            };
            let fits: Vec<&str> = sc
                .storylets
                .iter()
                .filter(|s| s.card == req.card && (s.target.is_none() || s.target == req.target) && (s.to.is_none() || s.to == req.to) && !(s.once && w.used.contains(&s.id)) && engine::holds(&w, &s.when))
                .map(|s| s.id.as_str())
                .collect();
            let Ok(ev) = engine::apply_action(sc, &mut w, req) else { break };
            let won = ev.iter().find_map(|e| e.storylet.clone()).unwrap_or_default();
            for id in fits {
                eligible.insert(id);
                if id == won { fired.insert(id); } else { lost.insert((id, won.clone())); }
            }
        }
        for id in eligible {
            all.entry(id.into()).or_default().eligible += 1;
        }
        for id in fired {
            all.entry(id.into()).or_default().fired += 1;
        }
        for (id, by) in lost {
            *all.entry(id.into()).or_default().lost_to.entry(by).or_default() += 1;
        }
    }
    all
}

/// 关键节点每局都会发生，它设置的标记章末一定在。
fn node_sets<'a>(sc: &'a Scenario, flag: &str) -> Option<&'a str> {
    let sets = |ef: &[crate::scenario::Effect]| ef.iter().any(|e| e.flag.as_deref() == Some(flag));
    let undone = sc.storylets.iter().any(|s| s.effects.iter().any(|e| e.unflag.as_deref() == Some(flag)));
    sc.nodes.iter().find(|n| !undone && sets(&n.effects)).map(|n| n.id.as_str())
}

fn setters<'a>(sc: &'a Scenario, flag: &str) -> Vec<&'a Storylet> {
    sc.storylets.iter().filter(|s| s.effects.iter().any(|e| e.flag.as_deref() == Some(flag))).collect()
}

/// 写法上就注定有问题的结局，不用模拟。
pub fn flaws(sc: &Scenario) -> Vec<String> {
    let mut out = Vec::new();
    let mut picks: Vec<(&str, String, BTreeSet<(String, Option<String>)>)> = Vec::new();
    for e in &sc.endings {
        for c in e.when.as_deref().map(crate::agent::clauses).unwrap_or_default() {
            match expr::parse(&c) {
                Ok(Expr::Not(x)) => {
                    if let Expr::Path(p) = *x {
                        if let Some(n) = (p.len() == 2 && p[0] == "flag").then(|| node_sets(sc, &p[1])).flatten() {
                            out.push(format!("结局 {} 要求 {c}，可关键节点 {n} 每一局都会设置 {}，所以它永远到不了。节点只该带来处境：把这个标记从节点的 effects 里去掉，改由玩家的行动来设；或者结局换一个标记来判断", e.id, p[1]));
                        }
                    }
                }
                Ok(Expr::Path(p)) if p.len() == 2 && p[0] == "flag" && node_sets(sc, &p[1]).is_none() => {
                    let slots: BTreeSet<_> = setters(sc, &p[1]).iter().map(|s| (s.card.clone(), s.target.clone())).collect();
                    if !slots.is_empty() {
                        picks.push((&e.id, p[1].clone(), slots));
                    }
                }
                _ => {}
            }
        }
    }
    for (i, (a, fa, sa)) in picks.iter().enumerate() {
        for (b, fb, sb) in &picks[i + 1..] {
            if a != b && fa != fb && sa.len() == 1 && sa == sb {
                let (card, target) = sa.iter().next().unwrap();
                let name = sc.card(card).map_or(card.as_str(), |c| c.name.as_str());
                out.push(format!("结局 {a} 靠 {fa}、结局 {b} 靠 {fb}，可这两个标记都只能用同一个动作（{name} {card}{}）设置，由程序按先后挑一个，玩家没得选。给它们各配一个不同的动作：在 cards 里为每种选择各加一张卡（id, name 写成玩家要做的事, cost, target: none, scope, available 可选），再把对应素材的 card 改过去", target.as_ref().map(|t| format!(" → {t}")).unwrap_or_default()));
            }
        }
    }
    out
}

/// 一句条件为什么很少成立。
fn cause(sc: &Scenario, ws: &[World], cs: &BTreeMap<String, Contest>, c: &str) -> String {
    let n = ws.len().max(1) as f64;
    let seen = |s: &Storylet| cs.get(&s.id).map_or(0.0, |x| x.fired as f64 * 100.0 / n);
    let e = expr::parse(c);
    if let Ok(Expr::Not(x)) = &e {
        if let Expr::Path(p) = x.as_ref() {
            if p.len() == 2 && p[0] == "flag" {
                if let Some(node) = node_sets(sc, &p[1]) {
                    return format!("节点 {node} 每局都会设置它");
                }
                let mut by: Vec<_> = setters(sc, &p[1]).into_iter().map(|s| (seen(s), s.id.as_str())).collect();
                by.sort_by(|a, b| b.0.total_cmp(&a.0));
                let brought: Vec<String> = sc.musts.iter().filter(|m| m.bring.as_ref().is_some_and(|b| b.effects.iter().any(|e| e.flag.as_deref() == Some(&p[1])))).map(|m| format!("必经体验 {} 的兜底场面", m.id)).collect();
                let top: Vec<String> = by.iter().take(4).map(|(k, id)| format!("{id} {k:.0}%")).chain(brought).collect();
                return format!("这个标记太容易被设上，共 {} 条素材会设它，最常见的是 {}。只留真正代表这个选择的那一两条", by.len(), top.join("、"));
            }
        }
    }
    if let Ok(Expr::Cmp(l, _, _)) = &e {
        if let Expr::Path(p) = l.as_ref() {
            if p[0] == "rel" {
                let name = p.join(".");
                let at: Vec<String> = (1..=3).map(|k| format!("≥{k} 有 {:.0}%", share(ws, |w| holds(w, &format!("{name} >= {k}"))))).collect();
                return format!("章末 {name} {}", at.join("，"));
            }
        }
    }
    let from = crate::musts::providers(sc, c);
    if from.is_empty() {
        return "没有任何素材会设置它".into();
    }
    let mut each: Vec<(f64, String)> = from
        .iter()
        .map(|s| {
            let x = cs.get(&s.id);
            let (ok, won) = x.map_or((0, 0), |x| (x.eligible, x.fired));
            let why = match x.and_then(|x| x.lost_to.iter().max_by_key(|(_, k)| **k)) {
                Some((by, _)) if won * 3 < ok => format!("条件成立过 {:.0}% 的局，可同一个动作总先轮到 {by}", ok as f64 * 100.0 / n),
                _ if ok == 0 => match &s.when {
                    Some(w) => {
                        let late = sc.nodes.iter().find(|n| n.when.is_some() && n.effects.iter().any(|e| e.flag.as_ref().is_some_and(|f| w.contains(&format!("flag.{f}")))));
                        format!("它的条件从没在对的时候成立：{w}{}", late.map(|n| format!("；其中有标记要等节点 {} 发生才有，这个节点多半到收束时才来，之后玩家已经不能行动：把节点的 when 放宽到课中（例如 ap <= 3）", n.id)).unwrap_or_default())
                    }
                    None => "没人做过这个动作".into(),
                },
                _ => format!("只在 {:.0}% 的局里出现", won as f64 * 100.0 / n),
            };
            // 素材没问题，是卡本身很少在手上
            let gate = sc.card(&s.card).and_then(|c| c.available.as_ref().map(|a| (c, a))).map(|(c, a)| (c, a, share(ws, |w| holds(w, a)))).filter(|x| x.2 < 40.0);
            let why = match gate {
                Some((c, a, k)) => format!("{why}；它的卡“{}”（{}）很少在手上：available 是 {a}，章末也只有 {k:.0}% 的局成立，放宽它，或让更多路通向它", c.name, c.id),
                None => why,
            };
            (ok as f64, format!("{}（{why}）", s.id))
        })
        .collect();
    each.sort_by(|a, b| b.0.total_cmp(&a.0));
    format!("能设置它的素材：{}", each.into_iter().take(3).map(|x| x.1).collect::<Vec<_>>().join("；"))
}

/// 一个改法：改后的结局条件（按新的顺序），以及说明。safe 表示只动了门槛或顺序，意思没变。
struct Trial {
    order: Vec<usize>,
    conds: Vec<Option<String>>,
    say: String,
    safe: bool,
}

/// 把条件里的数字门槛放松一档：>= 2 变 >= 1，< 0 变 < 1。不越过“有没有”的界线。
fn eased(cond: &str) -> Vec<(String, String)> {
    let t: Vec<&str> = cond.split_whitespace().collect();
    let mut out = Vec::new();
    for i in 1..t.len().saturating_sub(1) {
        let close = t[i + 1].trim_start_matches(|c: char| c.is_ascii_digit() || c == '-');
        let Ok(k) = t[i + 1][..t[i + 1].len() - close.len()].parse::<i32>() else { continue };
        let to = match t[i] {
            ">=" if k >= 2 => k - 1,
            ">" if k >= 1 => k - 1,
            "<=" | "<" if k < 0 => k + 1,
            _ => continue,
        };
        let mut x: Vec<String> = t.iter().map(|s| s.to_string()).collect();
        x[i + 1] = format!("{to}{close}");
        out.push((x.join(" "), format!("{} {} {k} 改成 {to}", t[i - 1].trim_start_matches('('), t[i])));
    }
    out
}

fn trials(sc: &Scenario, i: usize) -> Vec<Trial> {
    let base = conds(sc);
    let same: Vec<usize> = (0..base.len()).collect();
    let id = &sc.endings[i].id;
    let mut out = Vec::new();
    let with = |j: usize, c: String| {
        let mut v = base.clone();
        v[j] = Some(c);
        v
    };
    if let Some(c) = &base[i] {
        for (x, say) in eased(c) {
            out.push(Trial { order: same.clone(), conds: with(i, x), say: format!("{id} 的 {say}"), safe: true });
        }
        let parts = crate::agent::clauses(c);
        for k in (0..parts.len()).filter(|_| parts.len() > 1) {
            let rest: Vec<&str> = parts.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, s)| s.as_str()).collect();
            out.push(Trial { order: same.clone(), conds: with(i, rest.join(" and ")), say: format!("{id} 去掉 {}", parts[k]), safe: false });
        }
        for to in 0..i {
            let mut order = same.clone();
            order.remove(i);
            order.insert(to, i);
            out.push(Trial { conds: order.iter().map(|&j| base[j].clone()).collect(), order, say: format!("把 {id} 挪到 {} 前面", sc.endings[to].id), safe: true });
        }
    }
    out
}

/// 难到的结局：比例、原因、试过有用的改法。
pub fn explain(sc: &Scenario) -> BTreeMap<String, String> {
    let ws = worlds(sc, 120);
    let now = shares(&ws, &conds(sc));
    let mut out = BTreeMap::new();
    if now.iter().all(|x| *x >= RARE) {
        return out;
    }
    let cs = contests(sc, &ws);
    for (i, e) in sc.endings.iter().enumerate().filter(|(i, _)| now[*i] < RARE) {
        let mut why = Vec::new();
        match &e.when {
            None => {
                let mut by: Vec<_> = sc.endings.iter().zip(&now).filter(|(x, _)| x.id != e.id).collect();
                by.sort_by(|a, b| b.1.total_cmp(a.1));
                why.push(format!("它是兜底，可前面的结局几乎总是成立：{}。收紧它们的条件，让“什么都没选”也留得下来", by.iter().map(|(x, k)| format!("{} {k:.0}%（{}）", x.id, x.when.as_deref().unwrap_or(""))).collect::<Vec<_>>().join("、")));
            }
            Some(c) => {
                let parts = crate::agent::clauses(c);
                let ok = share(&ws, |w| holds(w, c));
                let low: Vec<&String> = parts.iter().filter(|p| share(&ws, |w| holds(w, p)) < 15.0).collect();
                for p in &low {
                    why.push(format!("{p} 只在 {:.0}% 的局成立：{}", share(&ws, |w| holds(w, p)), cause(sc, &ws, &cs, p)));
                }
                if low.is_empty() && ok < RARE {
                    let pair = parts.iter().enumerate().flat_map(|(a, x)| parts[a + 1..].iter().map(move |y| (x, y))).min_by(|a, b| share(&ws, |w| holds(w, a.0) && holds(w, a.1)).total_cmp(&share(&ws, |w| holds(w, b.0) && holds(w, b.1))));
                    if let Some((x, y)) = pair {
                        let odd = |p: &String| if p.starts_with("not ") { format!("（{p}：{}）", cause(sc, &ws, &cs, p)) } else { String::new() };
                        why.push(format!("每一句单独都成立过，可 {x} 和 {y} 几乎不同时成立{}{}", odd(x), odd(y)));
                    }
                }
                if ok >= RARE {
                    let mut by: Vec<(f64, &str)> = sc.endings[..i].iter().map(|p| (share(&ws, |w| holds(w, c) && engine::holds(w, &p.when)), p.id.as_str())).collect();
                    by.sort_by(|a, b| b.0.total_cmp(&a.0));
                    if let Some((k, id)) = by.first() {
                        why.push(format!("条件在 {ok:.0}% 的局成立，可排在前面的 {id} 同时成立（{k:.0}%），先被它拿走"));
                    }
                }
            }
        }
        let mut good: Vec<(f64, f64, String)> = trials(sc, i)
            .into_iter()
            .filter_map(|t| {
                let s = shares(&ws, &t.conds);
                let at = t.order.iter().position(|&j| j == i)?;
                (s[at] >= 5.0 && badness(&s) < badness(&now)).then(|| (badness(&s), s[at], t.say))
            })
            .collect();
        good.sort_by(|a, b| a.0.total_cmp(&b.0));
        let tried = if good.is_empty() { "只改结局条件没有用，要补或改事件素材".to_string() } else { format!("试过有用：{}", good.iter().take(3).map(|(_, k, s)| format!("{s} → {k:.0}%")).collect::<Vec<_>>().join("；")) };
        out.insert(e.id.clone(), format!("{}。{tried}", why.join("；")));
    }
    out
}

/// 只动数字门槛和结局先后，试到不能更好为止。意思不变，所以不用问模型。返回改了什么。
pub fn tune(v: &mut Value) -> Vec<String> {
    let mut said = Vec::new();
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return said };
    let mut ws = worlds(&sc, 120);
    // 节点几乎总拖到收束才来，可玩家的行动要等它：让它最晚课中就发生
    let mut moved = false;
    for (i, n) in sc.nodes.iter().enumerate() {
        let Some(w) = &n.when else { continue };
        let late = share(&ws, |x| x.nodes.get(&n.id).is_some_and(|s| s.fallback)) >= 90.0;
        let waits = |c: &Option<String>| c.as_ref().is_some_and(|c| n.effects.iter().filter_map(|e| e.flag.as_ref()).any(|f| c.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).any(|t| t == format!("flag.{f}"))));
        if late && (sc.storylets.iter().any(|s| waits(&s.when)) || sc.cards.iter().any(|c| waits(&c.available))) {
            v["nodes"][i]["when"] = json!(format!("({w}) or ap <= {}", sc.ap_per_unit / 2));
            said.push(format!("节点 {} 最晚课中就发生", n.id));
            moved = true;
        }
    }
    if moved {
        if let Ok(s) = serde_json::from_value::<Scenario>(v.clone()) {
            ws = worlds(&s, 120);
        }
    }
    for _ in 0..4 {
        let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { break };
        let now = shares(&ws, &conds(&sc));
        let best = (0..sc.endings.len())
            .filter(|&i| now[i] < RARE)
            .flat_map(|i| trials(&sc, i))
            .filter(|t| t.safe)
            .map(|t| (badness(&shares(&ws, &t.conds)), t))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((b, t)) = best.filter(|(b, _)| *b + 2.0 <= badness(&now)) else { break };
        let _ = b;
        let Some(old) = v["endings"].as_array().cloned() else { break };
        v["endings"] = t.order.iter().zip(&t.conds).map(|(&j, c)| {
            let mut e = old[j].clone();
            if let Some(c) = c {
                e["when"] = json!(c);
            }
            e
        }).collect();
        said.push(t.say);
    }
    said
}

/// 结局扎堆得多厉害：一家独大、走不到、遗憾的太多。
fn crowded(sc: &Scenario, s: &[f64]) -> f64 {
    use crate::scenario::Mood;
    let of = |m: Mood| sc.endings.iter().zip(s).filter(|(e, _)| e.mood == Some(m)).map(|(_, x)| *x).sum::<f64>();
    s.iter().map(|x| (x - 60.0).max(0.0) + (ENOUGH - x).max(0.0) * 2.0).sum::<f64>() + (of(Mood::Heavy) - 45.0).max(0.0)
}

/// 一个结局占了大多数局时，在现有条件上挪门槛、去掉一项或把“或”收成“且”，让几个结局分得开。文字不动。
/// pro 为真时两种玩法都看，取更糟的那个。
pub fn spread(v: &mut Value, pro: bool) -> Vec<String> {
    let mut said = Vec::new();
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return said };
    let mut sets = vec![worlds(&sc, 120)];
    if pro {
        sets.push(Style::ALL.into_iter().flat_map(|st| (0..120).map(move |i| (st, i))).map(|(st, i)| crate::lab::play(&sc, st, 7, i).world).collect());
    }
    let bad = |cs: &[Option<String>]| sets.iter().map(|ws| crowded(&sc, &shares(ws, cs))).fold(0.0, f64::max);
    let mut cs = conds(&sc);
    if !sets.iter().any(|ws| shares(ws, &cs).iter().any(|x| *x >= crate::outcome::CROWD || *x < RARE)) {
        return said;
    }
    for _ in 0..4 {
        let now = bad(&cs);
        let mut best: Option<(f64, usize, String)> = None;
        for (i, c) in cs.iter().enumerate() {
            let Some(c) = c else { continue };
            let mut xs = crate::outcome::variants(c);
            if c.contains(" or ") && !c.contains('(') && !c.contains(" and ") {
                xs.push(c.replace(" or ", " and "));
            }
            for x in xs {
                let mut t = cs.clone();
                t[i] = Some(x.clone());
                let b = bad(&t);
                if best.as_ref().is_none_or(|(k, _, _)| b < *k) {
                    best = Some((b, i, x));
                }
            }
        }
        let Some((_, i, x)) = best.filter(|(b, _, _)| b + 3.0 <= now) else { break };
        v["endings"][i]["when"] = json!(x);
        said.push(format!("{} 的条件改成 {x}", sc.endings[i].id));
        cs[i] = Some(x);
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fair() -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap()
    }
    fn sc(v: &Value) -> Scenario {
        serde_json::from_value(v.clone()).unwrap()
    }

    #[test]
    fn one_ending_taking_most_runs_is_spread_out() {
        let mut v = serde_json::to_value(crate::scenario::load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/lights_out.yaml")).unwrap()).unwrap();
        // 有得有失的那个放到几乎总是成立
        v["endings"][0]["when"] = json!("rel.A.trust >= 3");
        v["endings"][1]["when"] = json!("rel.A.trust >= -3");
        v["endings"][1]["when"] = json!("rel.A.trust >= 1 or rel.B.trust >= 1 or rel.C.trust >= 1 or rel.D.trust >= 0");
        let top = |v: &Value| { let s = sc(v); shares(&worlds(&s, 120), &conds(&s)).into_iter().fold(0.0, f64::max) };
        let before = top(&v);
        assert!(before >= crate::outcome::CROWD, "{before}");
        assert!(!spread(&mut v, false).is_empty());
        assert!(top(&v) < before - 5.0, "{before} → {}", top(&v));
    }
    fn ending(id: &str, when: Option<&str>) -> Value {
        let mut e = json!({ "id": id, "label": id, "summary": "……" });
        if let Some(w) = when {
            e["when"] = json!(w);
        }
        e
    }

    #[test]
    fn a_flag_every_game_sets_cannot_be_forbidden() {
        let mut v = fair();
        let node = v["nodes"][0]["id"].as_str().unwrap().to_string();
        v["nodes"][0]["effects"].as_array_mut().unwrap().push(json!({ "flag": "always_on" }));
        v["endings"] = json!([ending("x", Some("not flag.always_on")), ending("y", None)]);
        let f = flaws(&sc(&v));
        assert!(f.len() == 1 && f[0].contains(&node) && f[0].contains("永远到不了"), "{f:?}");
    }

    #[test]
    fn choices_on_one_action_are_reported_and_the_winner_is_named() {
        let mut v = fair();
        for (id, flag, pr) in [("pick_a", "chose_a", 9), ("pick_b", "chose_b", 8)] {
            v["storylets"].as_array_mut().unwrap().push(json!({ "id": id, "card": "observe", "priority": pr, "narrate": "……", "effects": [{ "flag": flag }] }));
        }
        v["endings"] = json!([ending("a", Some("flag.chose_a")), ending("b", Some("flag.chose_b")), ending("c", None)]);
        let s = sc(&v);
        assert!(flaws(&s).iter().any(|m| m.contains("玩家没得选")), "{:?}", flaws(&s));
        let why = explain(&s);
        assert!(why["b"].contains("总先轮到 pick_a"), "{why:?}");
    }

    #[test]
    fn order_and_thresholds_are_tuned_by_the_program() {
        let mut v = fair();
        v["endings"] = json!([ending("wide", Some("rel.B.trust >= 1")), ending("deep", Some("rel.B.trust >= 2")), ending("rest", None)]);
        let said = tune(&mut v);
        assert!(!said.is_empty());
        assert_eq!(v["endings"][0]["id"], "deep", "更严的排到前面：{said:?}");
        assert!(explain(&sc(&v)).is_empty());
        assert_eq!(eased("(rel.B.trust >= 2) and rel.A.trust >= 1").len(), 1, ">= 1 是“有没有”的界线，不再放松");
    }

    #[test]
    fn a_node_the_player_waits_for_comes_before_the_bell() {
        let mut v = fair();
        let last = v["nodes"].as_array().unwrap().len() - 1;
        v["nodes"][last]["when"] = json!("flag.nobody_sets_this");
        v["nodes"][last]["effects"].as_array_mut().unwrap().push(json!({ "flag": "due" }));
        v["storylets"].as_array_mut().unwrap().push(json!({ "id": "hand_in", "card": "observe", "priority": 20, "when": "flag.due", "narrate": "……", "effects": [{ "flag": "handed_in" }] }));
        v["endings"] = json!([ending("in", Some("flag.handed_in")), ending("out", None)]);
        assert!(explain(&sc(&v))["in"].contains("收束时才来"));
        assert!(!tune(&mut v).is_empty());
        assert!(explain(&sc(&v)).get("in").is_none(), "{:?}", explain(&sc(&v)));
    }

    #[test]
    fn real_scenarios_have_no_flaws() {
        for f in ["campus_fair", "grad_trip"] {
            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../scenarios/{f}.yaml"));
            assert_eq!(flaws(&crate::scenario::load_file(&p).unwrap()), Vec::<String>::new());
        }
    }
}
