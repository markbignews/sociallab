//! 作者工具的静态检查：在格式校验（Scenario::validate）之外，找出“写得出来但玩不到”或违背设计原则的地方。
//! 动态的可达性（结局、落地状态、事件素材是否真的会出现）由 sim 模块多局模拟给出。

use crate::expr;
use crate::scenario::{Effect, Reveal, Scenario};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// 一定有问题：比如条件永远不成立。
    Warn,
    /// 可能有意为之，提醒作者看一眼。
    Note,
}

#[derive(Debug, Clone)]
pub struct Lint {
    pub level: Level,
    pub msg: String,
}

/// 一周目不剧透：卡面和旁白里不该出现预告后果、暴露数值的说法。
pub const SPOILER_WORDS: &[&str] = &[
    "会导致", "导致", "将会", "因此", "所以", "好感", "信任度", "合作度", "数值", "下节课", "下一单元", "+1", "-1",
];

struct Refs {
    flags_read: BTreeSet<String>,
    flags_set: BTreeSet<String>,
    tasks_read: BTreeSet<String>,
    tasks_set: BTreeSet<String>,
    player_learnable: BTreeSet<String>,
}

fn read_cond(cond: &Option<String>, r: &mut Refs) {
    let Some(s) = cond else { return };
    let Ok(e) = expr::parse(s) else { return };
    let mut ps = Vec::new();
    expr::paths(&e, &mut ps);
    for p in ps {
        match p.as_slice() {
            [a, b] if a == "flag" => {
                r.flags_read.insert(b.clone());
            }
            [a, b] if a == "task" => {
                r.tasks_read.insert(b.clone());
            }
            _ => {}
        }
    }
}

fn read_effects(effects: &[Effect], to_player_possible: bool, r: &mut Refs) {
    for e in effects {
        if let Some(f) = &e.flag {
            r.flags_set.insert(f.clone());
        }
        if let Some(t) = &e.task {
            r.tasks_set.insert(t.id.clone());
        }
        if let Some(i) = &e.inform {
            let reaches = i.to.iter().any(|t| t == "player" || t == "all" || (t == "present" && to_player_possible));
            if reaches {
                r.player_learnable.insert(i.fact.clone());
            }
        }
    }
}

/// 对人用的卡，兜底素材不限定对象、却把说话人写死成某个角色：对别人用这张卡时，回话的还是他。
/// 私下的卡一定是错的（他根本不在场）；当众的卡可能是有意让旁人插话，只提醒。
/// 其他每个人都有自己的、无条件的素材时，这条兜底对他们不会出现，不报。
pub fn wrong_speaker(sc: &Scenario) -> Vec<Lint> {
    use crate::scenario::{Scope, TargetKind};
    let name = |id: &str| sc.role(id).map(|r| r.name.clone()).unwrap_or_else(|| id.to_string());
    let mut out = Vec::new();
    for s in sc.storylets.iter().filter(|s| s.target.is_none()) {
        let Some(card) = sc.card(&s.card).filter(|c| c.target == TargetKind::Role) else { continue };
        let speakers: BTreeSet<&str> = s.say.iter().map(|l| l.role.as_str()).filter(|r| sc.role(r).is_some()).collect();
        for sp in speakers {
            // 对哪些人用这张卡时，可能落到这条兜底上
            let exposed: Vec<String> = sc
                .roles
                .iter()
                .filter(|r| r.id != sp)
                .filter(|r| !sc.storylets.iter().any(|t| t.card == s.card && t.target.as_deref() == Some(r.id.as_str()) && t.when.is_none() && !t.once))
                .map(|r| r.name.clone())
                .collect();
            if exposed.is_empty() {
                continue;
            }
            let (level, why) = match card.scope {
                Scope::Private => (Level::Warn, format!("这是私下的事，{}根本不在场", name(sp))),
                Scope::Public => (Level::Note, "如果不是有意让旁人插话，被找的人自己却一句话没有".to_string()),
            };
            out.push(Lint {
                level,
                msg: format!(
                    "事件素材 {}：对{}用“{}”时，回话的都是{}（{why}）。给这条素材限定对象，或者给其他人各写一条自己的反应",
                    s.id,
                    exposed.join("、"),
                    card.name,
                    name(sp)
                ),
            });
        }
    }
    out
}

/// 卡、对象、接收者、条件都相同的事件素材里，只有优先级最高（相同时排在后面）的会被选中；
/// 被选中的那条如果不是“只出现一次”，其余几条永远出现不了。返回（被挡住的 id，挡住它的 id）。
pub fn shadowed(sc: &Scenario) -> Vec<(String, String)> {
    let key = |s: &crate::scenario::Storylet| (s.card.clone(), s.target.clone(), s.to.clone(), s.when.as_deref().map(|w| w.split_whitespace().collect::<Vec<_>>().join(" ")));
    let mut out = Vec::new();
    for (i, s) in sc.storylets.iter().enumerate() {
        let winner = sc.storylets.iter().enumerate().filter(|(_, t)| key(t) == key(s)).max_by_key(|(_, t)| t.priority).map(|(j, t)| (j, t));
        if let Some((j, w)) = winner {
            if j != i && !w.once {
                out.push((s.id.clone(), w.id.clone()));
            }
        }
    }
    out
}

pub fn lint(sc: &Scenario) -> Vec<Lint> {
    let mut out = Vec::new();
    let mut r = Refs {
        flags_read: BTreeSet::new(),
        flags_set: BTreeSet::new(),
        tasks_read: BTreeSet::new(),
        tasks_set: BTreeSet::new(),
        player_learnable: BTreeSet::new(),
    };
    for f in &sc.facts {
        if f.known_by.iter().any(|p| p == "player") {
            r.player_learnable.insert(f.id.clone());
        }
    }
    // 公开转告类的卡能把玩家已知的事实告诉别人，但不会让玩家新得知；这里只看 inform。
    for s in &sc.storylets {
        read_cond(&s.when, &mut r);
        for l in &s.say {
            read_cond(&l.when, &mut r);
        }
        // 玩家总在场：present 一定包含玩家。
        read_effects(&s.effects, true, &mut r);
    }
    for n in &sc.nodes {
        read_cond(&n.when, &mut r);
        for q in &n.required {
            read_cond(&Some(q.clone()), &mut r);
        }
        for p in &n.presentations {
            read_effects(&p.effects, true, &mut r);
            read_cond(&p.when, &mut r);
        }
        for l in &n.landings {
            read_cond(&l.when, &mut r);
        }
        read_effects(&n.effects, true, &mut r);
    }
    for e in &sc.endings {
        read_cond(&e.when, &mut r);
    }
    for m in &sc.musts {
        if let Some(b) = &m.bring {
            read_effects(&b.effects, true, &mut r);
        }
    }
    for c in &sc.cards {
        read_cond(&c.available, &mut r);
    }
    for o in &sc.open_items {
        read_cond(&o.when, &mut r);
    }
    for p in &sc.promises {
        read_cond(&p.when, &mut r);
        read_cond(&p.void, &mut r);
    }
    for n in sc.nodes.iter().filter(|n| n.landings.len() < 2) {
        out.push(Lint { level: Level::Warn, msg: format!("节点“{}”只有一种结果：学生怎么做都一样。至少再写一种", n.purpose) });
    }
    for m in &sc.musts {
        read_cond(&Some(m.when.clone()), &mut r);
    }
    if sc.musts.is_empty() {
        out.push(Lint { level: Level::Note, msg: "还没有写必经体验：程序没法检查某种玩法会不会漏掉这一章想让学生经历的事".into() });
    }

    for f in r.flags_read.difference(&r.flags_set) {
        out.push(Lint { level: Level::Warn, msg: format!("标记 flag.{f} 在条件里被用到，但没有任何效果会设置它：相关条件永远不成立") });
    }
    for f in r.flags_set.difference(&r.flags_read) {
        out.push(Lint { level: Level::Note, msg: format!("标记 flag.{f} 被设置了，但没有条件用到它") });
    }
    for t in r.tasks_read.difference(&r.tasks_set) {
        out.push(Lint { level: Level::Warn, msg: format!("进度 task.{t} 在条件里被用到，但没有效果会改变它") });
    }

    for c in &sc.cards {
        if !sc.storylets.iter().any(|s| s.card == c.id) {
            out.push(Lint { level: Level::Warn, msg: format!("行动卡 {}（{}）没有任何事件素材：打出去永远是“没有明显的反应”", c.id, c.name) });
        }
    }

    for f in &sc.facts {
        let aware = f.aware_by.iter().any(|p| p == "player");
        if aware && f.reveal != Reveal::Never && !r.player_learnable.contains(&f.id) {
            out.push(Lint {
                level: Level::Note,
                msg: format!("事实 {}：玩家知道“有这么回事”，但没有任何途径得知内容，只能等复盘课揭示", f.id),
            });
        }
    }

    for n in &sc.nodes {
        for l in &n.landings {
            if l.recap.is_none() {
                out.push(Lint {
                    level: Level::Warn,
                    msg: format!("节点 {} 的落地状态 {} 没有 recap：学生端单元报告会直接显示结构标签“{}”", n.id, l.id, l.label),
                });
            }
        }
    }

    // 一周目不剧透
    let mut texts: Vec<(String, &str)> = Vec::new();
    for c in &sc.cards {
        texts.push((format!("行动卡 {}", c.id), &c.name));
    }
    for s in &sc.storylets {
        if let Some(n) = &s.narrate {
            texts.push((format!("事件素材 {} 的旁白", s.id), n));
        }
    }
    for n in &sc.nodes {
        for p in &n.presentations {
            texts.push((format!("节点 {} 的呈现", n.id), &p.text));
        }
        for l in &n.landings {
            if let Some(t) = &l.recap {
                texts.push((format!("节点 {} 落地 {} 的 recap", n.id, l.id), t));
            }
        }
    }
    for (ctx, t) in texts {
        if let Some(w) = SPOILER_WORDS.iter().find(|w| t.contains(*w)) {
            out.push(Lint {
                level: Level::Warn,
                msg: format!("{ctx}：“{t}”含有“{w}”，可能在一周目预告后果或暴露数值"),
            });
        }
        if t.contains("节点") {
            out.push(Lint { level: Level::Warn, msg: format!("{ctx}：学生能看到的文字里出现了结构词“节点”") });
        }
    }

    for l in wrong_speaker(sc) {
        out.push(l);
    }
    out.extend(crate::canon::facts_told(sc).into_iter().map(|msg| Lint { level: Level::Warn, msg }));
    for st in &sc.storylets {
        if st.say.is_empty() && st.effects.is_empty() && st.narrate.as_deref().unwrap_or("").trim().is_empty() {
            out.push(Lint { level: Level::Warn, msg: format!("事件素材 {}：没有台词、旁白，也没有效果。命中它时玩家做了动作却什么都没发生", st.id) });
        }
    }
    for (hidden, by) in shadowed(sc) {
        out.push(Lint { level: Level::Warn, msg: format!("事件素材 {hidden} 和 {by} 的卡、对象、条件完全相同，{by} 总是被选中，{hidden} 永远轮不到") });
    }
    out.sort_by(|a, b| a.level.cmp(&b.level));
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
    fn catches_empty_storylets() {
        let mut sc = grad();
        let mut st = sc.storylets[0].clone();
        st.id = "hollow".into();
        st.say.clear();
        st.effects.clear();
        st.narrate = None;
        sc.storylets.push(st);
        assert!(lint(&sc).iter().any(|l| l.msg.starts_with("事件素材 hollow：没有台词")));
    }

    #[test]
    fn catches_fallbacks_answered_by_the_wrong_person() {
        // 做一份“修之前”的样子：邀请和道歉只有江禾有专属素材，兜底都由苏晴回话
        let mut sc = grad();
        sc.storylets.retain(|s| !(s.card == "invite" && s.target.as_deref() != Some("B")) && !(s.card == "apologize" && s.target.is_some() && s.target.as_deref() != Some("B")));
        sc.storylets.retain(|s| s.id != "invite_other" && s.id != "apologize_default");
        let mk = |id: &str, card: &str, pri: i32, text: &str| {
            let mut st = grad().storylets.into_iter().find(|s| s.id == "invite_b_again").unwrap();
            st.id = id.into();
            st.card = card.into();
            st.target = None;
            st.when = None;
            st.priority = pri;
            st.say[0].role = "A".into();
            st.say[0].text = text.into();
            st
        };
        sc.storylets.push(mk("invite_other", "invite", -3, "我们不是本来就一起吗？"));
        sc.storylets.push(mk("apologize_default", "apologize", -3, "道什么歉，没人怪你。"));
        let l = wrong_speaker(&sc);
        let find = |id: &str| l.iter().find(|x| x.msg.starts_with(&format!("事件素材 {id}："))).cloned();
        // 邀请同住是私下的：对许子航用，苏晴回答——一定是错的
        let inv = find("invite_other").expect("invite_other 应该被查出来");
        assert_eq!(inv.level, Level::Warn);
        assert!(inv.msg.contains("许子航") && inv.msg.contains("回话的都是苏晴"), "{}", inv.msg);
        // 道歉是当众的：只提醒
        assert_eq!(find("apologize_default").expect("apologize_default 应该被查出来").level, Level::Note);
        // 限定了对象的素材不报
        assert!(find("ask_b_first").is_none());
        // 改好以后（限定对象）就不报了
        let mut fixed = sc.clone();
        fixed.storylets.iter_mut().find(|s| s.id == "invite_other").unwrap().target = Some("A".into());
        assert!(wrong_speaker(&fixed).iter().all(|x| !x.msg.starts_with("事件素材 invite_other：")));
    }
}
