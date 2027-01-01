//! 复盘课第 4 层：“如果”推演（PRD：Lite 用规则推演，不调用模型）。
//!
//! 引擎是确定的：同样的步骤得到同样的结果。回到玩家的某一步，换一种做法，
//! 之后的步骤能照做的照做（做不了的跳过，并告诉学生），一直推到章节结束，再和真实的一局比较。
//! 比较先说人：谁当场怎么反应、谁和你的关系不一样了、你会多知道什么，再说局面和结局。
//! 只读，不写入存档。

use crate::engine::{self, ActionReq, Event, Step, World, PLAYER};
use crate::scenario::{Reveal, Scenario, TargetKind};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Moment {
    /// 在 history 里的位置。
    pub step: usize,
    pub unit: u32,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct CardOpt {
    pub id: String,
    pub name: String,
    pub target: TargetKind,
    pub to_role: bool,
}

#[derive(Debug, Serialize)]
pub struct Opt {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Options {
    pub moment: String,
    pub cards: Vec<CardOpt>,
    pub roles: Vec<Opt>,
    pub facts: Vec<Opt>,
}

#[derive(Debug, Serialize)]
pub struct Line {
    pub who: Option<String>,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct Change {
    pub purpose: String,
    pub was: String,
    pub now: String,
    /// 这条线上的叙事句。
    pub recap: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WhatIf {
    pub moment: String,
    pub instead: String,
    /// 当时真实发生的反应。
    pub then_real: Vec<Line>,
    /// 换一种做法，当场的反应。
    pub then_alt: Vec<Line>,
    /// 关系上的不同，用一句话说。
    pub people: Vec<String>,
    /// 这条线上你会多知道的事。
    pub learned: Vec<String>,
    pub changes: Vec<Change>,
    pub ending_real: Option<engine::EndingView>,
    pub ending_alt: Option<engine::EndingView>,
    /// 之后有几步在这条线上做不了。
    pub skipped: usize,
}

/// 从头重放前 n 步。
pub(crate) fn replay(sc: &Scenario, hist: &[Step], like: &World) -> (World, Vec<Event>) {
    let (mut w, mut ev) = crate::pro::new_world_like(sc, like);
    for s in hist {
        let r = match s {
            Step::Act(a) => crate::pro::step(sc, &mut w, a),
            Step::Finish => crate::pro::end(sc, &mut w).map(|(_, e)| e),
        };
        if let Ok(e) = r {
            ev.extend(e);
        }
    }
    (w, ev)
}

fn lines(sc: &Scenario, evs: &[Event]) -> Vec<Line> {
    evs.iter()
        .filter(|e| e.seen_by(PLAYER) && matches!(e.kind.as_str(), "say" | "narration" | "node" | "scene"))
        .map(|e| Line { who: e.actor.as_deref().and_then(|a| sc.role(a)).map(|r| r.name.clone()), text: e.text.clone() })
        .collect()
}

fn action_text(evs: &[Event]) -> String {
    evs.iter().find(|e| e.kind == "action").map(|e| e.text.clone()).unwrap_or_default()
}

pub fn moments(sc: &Scenario, w: &World) -> Vec<Moment> {
    let (mut sim, _) = crate::pro::new_world_like(sc, w);
    let mut out = Vec::new();
    for (i, s) in w.history.iter().enumerate() {
        match s {
            Step::Act(a) => {
                let unit = sim.unit;
                if let Ok(e) = crate::pro::step(sc, &mut sim, a) {
                    out.push(Moment { step: i, unit, text: action_text(&e) });
                }
            }
            Step::Finish => {
                let _ = crate::pro::end(sc, &mut sim);
            }
        }
    }
    out
}

fn check_step(w: &World, step: usize) -> Result<(), String> {
    match w.history.get(step) {
        Some(Step::Act(_)) => Ok(()),
        _ => Err("没有这一步".into()),
    }
}

/// 那一刻可以换成什么：当时能用的卡、角色、当时已经知道的信息。
pub fn options(sc: &Scenario, w: &World, step: usize) -> Result<Options, String> {
    check_step(w, step)?;
    let (before, _) = replay(sc, &w.history[..step], w);
    let mut once = before.clone();
    let moment = crate::pro::step(sc, &mut once, match &w.history[step] {
        Step::Act(a) => a,
        Step::Finish => unreachable!(),
    })
    .map(|e| action_text(&e))
    .unwrap_or_default();
    // before 是这一步之前的状态，精力里还包含这一步本身的花费
    let cards = sc
        .cards
        .iter()
        .filter(|c| engine::holds(&before, &c.available) && c.cost <= before.ap)
        .map(|c| CardOpt { id: c.id.clone(), name: c.name.clone(), target: c.target, to_role: c.to_role })
        .collect();
    let roles = sc.roles.iter().map(|r| Opt { id: r.id.clone(), name: r.name.clone() }).collect();
    let facts = sc
        .facts
        .iter()
        .filter(|f| before.knows[PLAYER].contains(&f.id))
        .map(|f| Opt { id: f.id.clone(), name: f.text.clone() })
        .collect();
    Ok(Options { moment, cards, roles, facts })
}

pub fn run(sc: &Scenario, w: &World, step: usize, alt: &ActionReq) -> Result<WhatIf, String> {
    check_step(w, step)?;
    let real_req = match &w.history[step] {
        Step::Act(a) => a.clone(),
        Step::Finish => unreachable!(),
    };
    let (before, _) = replay(sc, &w.history[..step], w);

    let mut real_w = before.clone();
    let real_now = crate::pro::step(sc, &mut real_w, &real_req).map_err(|e| e.to_string())?;
    let mut alt_w = before.clone();
    let alt_now = crate::pro::step(sc, &mut alt_w, alt).map_err(|e| e.to_string())?;

    // 之后的步骤照做
    let mut skipped = 0;
    for s in &w.history[step + 1..] {
        match s {
            Step::Act(a) => {
                if crate::pro::step(sc, &mut alt_w, a).is_err() {
                    skipped += 1;
                }
            }
            Step::Finish => {
                let _ = crate::pro::end(sc, &mut alt_w);
            }
        }
    }
    while !alt_w.chapter_done {
        if crate::pro::end(sc, &mut alt_w).is_err() {
            break;
        }
    }
    let real_end = w; // 真实的一局就是存档本身

    let mut people = Vec::new();
    for r in &sc.roles {
        let a = alt_w.rel.get(&r.id).cloned().unwrap_or_default();
        let b = real_end.rel.get(&r.id).cloned().unwrap_or_default();
        let mut bits = Vec::new();
        if a.trust > b.trust {
            bits.push("会更信任你");
        } else if a.trust < b.trust {
            bits.push("没那么信任你");
        }
        if a.coop > b.coop {
            bits.push("更愿意跟你一起做");
        } else if a.coop < b.coop {
            bits.push("没那么愿意配合");
        }
        if !bits.is_empty() {
            people.push(format!("{}{}", r.name, bits.join("，也")));
        }
    }

    let mut learned = Vec::new();
    for f in &sc.facts {
        let now = alt_w.knows[PLAYER].contains(&f.id);
        let was = real_end.knows[PLAYER].contains(&f.id);
        if now && !was {
            if f.reveal == Reveal::Never {
                // 私密的事：只说会知道，不说内容
                let who = sc.roles.iter().find(|r| f.known_by.contains(&r.id)).map_or("有人".to_string(), |r| r.name.clone());
                learned.push(format!("{who}会跟你说一件他没跟别人说过的事"));
            } else {
                learned.push(f.text.clone());
            }
        }
    }

    let label = |n: &crate::scenario::Node, w: &World| {
        w.nodes.get(&n.id).and_then(|s| s.landing.clone()).and_then(|l| n.landings.iter().find(|x| x.id == l).cloned())
    };
    let changes = sc
        .nodes
        .iter()
        .filter_map(|n| {
            let a = label(n, &alt_w);
            let b = label(n, real_end);
            (a.as_ref().map(|x| &x.id) != b.as_ref().map(|x| &x.id)).then(|| Change {
                purpose: n.purpose.clone(),
                was: b.map_or("—".into(), |x| x.label),
                now: a.as_ref().map_or("—".into(), |x| x.label.clone()),
                recap: a.and_then(|x| x.recap),
            })
        })
        .collect();

    Ok(WhatIf {
        moment: action_text(&real_now),
        instead: action_text(&alt_now),
        then_real: lines(sc, &real_now),
        then_alt: lines(sc, &alt_now),
        people,
        learned,
        changes,
        ending_real: engine::ending_view(sc, real_end),
        ending_alt: engine::ending_view(sc, &alt_w),
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sc() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        crate::scenario::load_file(&p).unwrap()
    }
    fn req(card: &str, target: Option<&str>) -> ActionReq {
        ActionReq { card: card.into(), target: target.map(String::from), to: None, promise: None }
    }

    #[test]
    fn replaying_history_reproduces_the_real_game() {
        let s = sc();
        let (mut w, _) = engine::new_world(&s);
        let plan: Vec<Option<ActionReq>> = vec![
            Some(req("accuse_public", Some("B"))), Some(req("observe", None)), None,
            Some(req("take_over", None)), None, Some(req("propose_split", None)), None,
        ];
        for p in &plan {
            match p {
                Some(a) => { engine::apply_action(&s, &mut w, a).unwrap(); }
                None => { engine::finish_unit(&s, &mut w).unwrap(); }
            }
        }
        assert!(w.chapter_done);
        let (again, _) = replay(&s, &w.history, &w);
        assert_eq!(again.ending, w.ending);
        assert_eq!(again.nodes.len(), w.nodes.len());

        let m = moments(&s, &w);
        assert_eq!(m.len(), 4);
        assert_eq!(m[0].unit, 1);
        // 换成先私下问：当场反应不同，之后的步骤照做
        let r = run(&s, &w, m[0].step, &req("ask_private", Some("B"))).unwrap();
        assert_ne!(r.moment, r.instead);
        assert!(!r.then_alt.is_empty());
        assert!(r.ending_alt.is_some());
        let o = options(&s, &w, m[0].step).unwrap();
        assert!(o.cards.iter().any(|c| c.id == "ask_private"));
        assert!(run(&s, &w, 2, &req("observe", None)).is_err(), "收束那一步不能换");
    }
}

#[cfg(test)]
mod grad_trip {
    use crate::engine::{self, ActionReq, PLAYER};

    fn a(card: &str, target: Option<&str>, to: Option<&str>) -> ActionReq {
        ActionReq { card: card.into(), target: target.map(String::from), to: to.map(String::from), promise: None }
    }

    /// 用心的一局：问江禾两次（看到速写本）→ 邀请她 → 她说出那一分钟 → 告诉苏晴 → 结局是她来了。
    #[test]
    fn the_deepest_secret_is_reachable_and_leads_to_the_bus() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let s = crate::scenario::load_file(&p).unwrap();
        let (mut w, _) = engine::new_world(&s);
        let mut said = Vec::new();
        for step in [
            Some(a("ask_private", Some("B"), None)),
            Some(a("ask_private", Some("B"), None)),
            Some(a("invite", Some("B"), None)),
            None,
            Some(a("ask_private", Some("B"), None)),
            Some(a("tell_private", Some("jiang_saw"), Some("A"))),
            None,
            Some(a("observe", None, None)),
            None,
        ] {
            match step {
                Some(r) => said.extend(engine::apply_action(&s, &mut w, &r).unwrap()),
                None => said.extend(engine::finish_unit(&s, &mut w).unwrap().1),
            }
        }
        assert!(w.knows[PLAYER].contains("jiang_saw"), "江禾应该说出那一分钟");
        assert!(said.iter().any(|e| e.text.contains("就一分钟")));
        assert_eq!(w.ending.as_deref(), Some("back_row"));
        // 桌上：速写本还在，没画完的大巴换成了画完的
        let props: Vec<String> = engine::player_view(&s, &w, &said).props.into_iter().map(|p| p.id).collect();
        assert!(props.contains(&"sketchbook".to_string()) && props.contains(&"bus_done".to_string()), "{props:?}");
        assert!(!props.contains(&"bus".to_string()));
    }
}
