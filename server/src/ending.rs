//! 结局画面：章节结束时，按这一局实际发生的事，由模型重写作者的结局。
//!
//! 落点（作者写的结局：谁来了、谁没来、名单怎样）不能变；模型只决定用这一局的哪些细节、
//! 落在哪个画面上。人物没说出口的心里话可以作为材料，但只能通过动作、物件流露，不能写出来。
//! 写出来的东西过裁判：太长、透露了主角始终不知道的事，或者出现规则用语，就用作者原文。

use crate::engine::{Event, World, PLAYER};
use crate::llm::Llm;
use crate::scenario::{FactKind, Scenario};
use std::time::Duration;

pub const SYSTEM: &str = "你是一个校园故事的作者，要为学生刚玩完的这一局写结局画面。\
结局的落点已经定了（作者写的结局），你不能改变它：谁来了、谁没来、事情最后怎样，都照作者写的。\
你要做的，是用这一局里真实发生过的细节，把这个结局写成只属于这一局的画面。\n\
要求：\n\
- 第二人称“你”，2 到 4 句，不超过 120 个字。\n\
- 用上这一局里主角做过的一两件具体的事，和至少一个贯穿始终的物件（作者结局里的、或这一局反复出现的）。\n\
- 落在一个画面上（一个动作、一样东西、一个位置），不总结，不点评，不说道理，不写“你明白了”“你终于懂得”这类话。\n\
- 你写的这段后面会原样接上作者结局的最后一句（落点）。你只写它前面的部分：不要重复那一句，最后要能自然接上它。先在 fact 里写清最后一句说的是什么局面（缺了谁、少了什么、哪样东西是什么样），再写 scene：scene 里每一件事都要能和它同时成立，例如最后一句说少一个签名，前面就不能写名字都签齐了。\n\
- 物件只能出现在这一局里它真实所在的地方：人物自己的东西一直在他自己身上；没来的人，他和他的东西都不会出现在现场；主角从没拿到过的东西，主角手里就没有（可以写主角“想起”它）。没发生过的事（谁送了什么、谁说了什么）不能写成发生过。\n\
- 人物没说出口的心里话可以让你知道他们在想什么，但不能把心里话写出来，只能通过一个动作、一个眼神、一样东西流露。\n\
- 只写主角看得到、听得到的；主角始终不知道的事不能写出来。不新增人物、秘密、家里的情况。\n\
- 最多一句人物的台词，不超过 15 个字，按他的说话习惯。不出现数值、规则、“节点”“结局”这类词。语气温和克制；作者写的是高兴的结局，就让它高兴，不添遗憾或伤感的暗示。\n\
只输出 json：{\"fact\": 最后一句说的局面，一句话, \"scene\": 字符串}";

/// 作者结局的最后一句（落点），原样接在模型写的画面后面。
pub fn coda(summary: &str) -> String {
    // 按句号切句；句号后面紧跟的后引号算在这一句里（“玩得开心。”）
    let cs: Vec<char> = summary.trim().chars().collect();
    let mut parts = vec![String::new()];
    for (i, c) in cs.iter().enumerate() {
        parts.last_mut().unwrap().push(*c);
        let closing = |c: char| "”」』\"'".contains(c);
        if (*c == '。' || *c == '！' || *c == '？' || closing(*c)) && !cs.get(i + 1).is_some_and(|n| closing(*n) || *n == '。') {
            if *c == '。' || closing(*c) && i > 0 && "。！？".contains(cs[i - 1]) {
                parts.push(String::new());
            }
        }
    }
    parts.into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).last().unwrap_or_default()
}

/// 写结局用的提示。章节没结束或没有结局时返回 None。
pub fn prompt(sc: &Scenario, w: &World, events: &[Event]) -> Option<String> {
    let id = w.ending.as_ref()?;
    let e = sc.endings.iter().find(|e| &e.id == id)?;
    let name = |a: &str| sc.role(a).map(|r| r.name.clone()).unwrap_or_else(|| a.to_string());
    let mut p = format!("故事：{}。{}\n设定（不能违背）：{}\n主角：{}\n人物：\n", sc.title, sc.conflict, sc.anchors.join("；"), sc.player.desc);
    for r in &sc.roles {
        p.push_str(&format!("- {}（{}，{}）说话习惯：{}\n", r.name, r.title, r.pronoun.as_deref().unwrap_or(""), r.style));
    }
    // 主角经历的（只取看得到的、有内容的）
    let seen: Vec<String> = events
        .iter()
        .filter(|e| e.seen_by(PLAYER) && matches!(e.kind.as_str(), "action" | "say" | "narration" | "node" | "scene"))
        .map(|e| match (e.kind.as_str(), e.actor.as_deref()) {
            ("action", _) => format!("【你】{}", e.text),
            ("say", Some(a)) => format!("{}：{}", name(a), e.text),
            _ => format!("（{}）", e.text),
        })
        .collect();
    let seen = if seen.len() > 40 { seen[seen.len() - 40..].to_vec() } else { seen };
    p.push_str(&format!("\n这一局里主角经历的（按顺序）：\n{}\n", seen.join("\n")));
    let things = crate::gen::things(sc, w);
    if !things.is_empty() {
        p.push_str(&format!("\n桌上、主角手边真实出现过的东西：{}\n", things.join("；")));
    }
    let known: Vec<&str> = sc.facts.iter().filter(|f| w.knows[PLAYER].contains(&f.id)).map(|f| f.text.as_str()).collect();
    p.push_str(&format!("\n主角最后知道的事：{}\n", known.join("；")));
    // 没说出口的：每人最后两句模型写的心里话
    let mut inner = Vec::new();
    for r in &sc.roles {
        let mine: Vec<&str> = w.agents.thoughts.iter().filter(|t| t.who == r.id).map(|t| t.text.as_str()).collect();
        if !mine.is_empty() {
            inner.push(format!("{}：{}", r.name, mine[mine.len().saturating_sub(2)..].join(" / ")));
        }
    }
    if !inner.is_empty() {
        p.push_str(&format!("\n他们没说出口的（不能写出来，只能流露）：\n{}\n", inner.join("\n")));
    }
    p.push_str(&format!("\n作者写的结局（落点不能变）：{}——{}\n会原样接在你这段后面的最后一句：{}\n\n请输出 json。", e.label, e.summary, coda(&e.summary)));
    Some(p)
}

/// 裁判：长度、规则用语、主角始终不知道的事。通过返回 Some。
pub fn accept(sc: &Scenario, w: &World, text: &str) -> Option<String> {
    let t = text.trim().to_string();
    let n = t.chars().count();
    if !(30..=220).contains(&n) {
        return None;
    }
    if ["节点", "结局", "数值", "信任度", "规则"].iter().any(|x| t.contains(x)) {
        return None;
    }
    let leak = sc.facts.iter().filter(|f| f.kind != FactKind::Fact && !w.knows[PLAYER].contains(&f.id)).any(|f| crate::mind::overlap(&t, &f.text) >= 0.5);
    (!leak).then_some(t)
}

/// 写结局画面；失败或没通过裁判返回 None（用作者原文）。
pub async fn write(llm: &Llm, sc: &Scenario, w: &World, prompt: &str) -> Option<String> {
    for _ in 0..2 {
        if let Ok(v) = llm.json_retry(&sc.voice(SYSTEM), prompt, 400, Duration::from_secs(30)).await {
            let last = w.ending.as_ref().and_then(|id| sc.endings.iter().find(|e| &e.id == id)).map(|e| coda(&e.summary)).unwrap_or_default();
            if let Some(t) = v["scene"].as_str().map(|s| s.trim().replace(&last, "")).and_then(|s| accept(sc, w, &format!("{}{last}", s.trim_end()))) {
                return Some(t);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{self, ActionReq};

    fn grad() -> Scenario {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        crate::scenario::load_file(&p).unwrap()
    }

    #[test]
    fn coda_is_the_last_sentence() {
        assert_eq!(coda("出发那天早上。她一路画个不停。回来以后你才知道，其中有一页画的是你。"), "回来以后你才知道，其中有一页画的是你。");
        assert_eq!(coda("只有一句。"), "只有一句。");
        assert_eq!(coda("周晚给你看消息，只有四个字：“玩得开心。”三天很快就过去了，后来谁也没再提起那份名单。"), "三天很快就过去了，后来谁也没再提起那份名单。");
        assert_eq!(coda("苏晴说了一句“江禾的位置留着”，大家往两边挪了挪。"), "苏晴说了一句“江禾的位置留着”，大家往两边挪了挪。");
    }

    #[test]
    fn prompt_and_judge() {
        let sc = grad();
        let (mut w, mut ev) = crate::pro::new_world(&sc, true);
        assert!(prompt(&sc, &w, &ev).is_none(), "没结束不写");
        ev.extend(crate::pro::step(&sc, &mut w, &ActionReq { card: "ask_private".into(), target: Some("B".into()), to: None, promise: None }).unwrap());
        while !w.chapter_done {
            ev.extend(crate::pro::end(&sc, &mut w).unwrap().1);
        }
        let p = prompt(&sc, &w, &ev).unwrap();
        assert!(p.contains(&engine::ending_view(&sc, &w).unwrap().summary));
        // 主角不知道是许子航拉的人：写出来就不用
        if !w.knows[PLAYER].contains("c_removed") {
            assert!(accept(&sc, &w, "出发那天早上，你才听说，是许子航把江禾拉进小群、又马上移了出去，他说是拉错人了。车开了。").is_none());
        }
        assert!(accept(&sc, &w, "太短").is_none());
        assert!(accept(&sc, &w, "车站的早上很冷。你把那张报名表折好放进口袋，大巴最后一排靠窗的位置一直空着，像是谁还要来。").is_some());
        // 有了模型写的结局，结局显示它
        w.generated.ending = Some("车站的早上很冷。".into());
        assert_eq!(engine::ending_view(&sc, &w).unwrap().summary, "车站的早上很冷。");
    }
}
