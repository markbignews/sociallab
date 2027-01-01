//! Lite 每节课一次生成（PRD 5.2、TDD“Lite 单元生成”）。
//!
//! 一节课收束时调用一次模型，产出：本节课的报告叙述、下一节课的开场一句、下一节课关键节点呈现的变体。
//! 输入只取玩家自己经历的事件与已知信息，模型拿不到玩家不知道的事；节点呈现只给原文改写。
//! 每一项单独校验，不合格的丢弃、用作者预写内容，课堂不受影响。复盘课不调用生成。

use crate::author::SPOILER_WORDS;
use crate::engine::{self, Event, UnitGen, World, PLAYER};
use crate::llm::Llm;
use crate::scenario::Scenario;
use serde_json::Value;
use std::time::Duration;

/// 一次生成的输入：提示文字，以及允许改写的节点呈现（键、原文）。
pub struct GenInput {
    pub prompt: String,
    pub pres: Vec<(String, String)>,
    pub last_unit: bool,
    pub system: String,
}

/// `after` 是在副本上试运行收束之后的世界状态，`events` 含试运行产生的事件。
pub fn build_input(sc: &Scenario, after: &World, events: &[Event], unit: u32) -> GenInput {
    let name = |id: &str| sc.role(id).map_or(id.to_string(), |r| r.name.clone());
    let seen: Vec<String> = engine::student_events(events, PLAYER)
        .into_iter()
        .filter(|e| e.unit == unit && e.kind != "system" && e.kind != "check")
        // 开场句是上一次生成写的，不再喂回去，免得叙述照抄
        .filter(|e| after.generated.opening.get(&unit) != Some(&e.text))
        .map(|e| match (e.kind.as_str(), &e.actor) {
            ("say", Some(a)) => format!("{}说：{}", name(a), e.text),
            ("action", _) => format!("你做了：{}", e.text),
            ("narration", _) => format!("（你感觉到）{}", e.text),
            (_, Some(a)) => format!("{}：{}", name(a), e.text),
            _ => e.text.clone(),
        })
        .collect();
    let recaps: Vec<String> = sc
        .nodes
        .iter()
        .filter_map(|n| {
            let st = after.nodes.get(&n.id).filter(|s| s.unit == unit)?;
            let l = n.landings.iter().find(|l| st.landing.as_ref() == Some(&l.id))?;
            Some(l.recap.clone().unwrap_or_else(|| l.label.clone()))
        })
        .collect();
    let last_unit = after.chapter_done;
    let next = unit + 1;
    let mut pres = Vec::new();
    if !last_unit && !after.promises.on {
        for n in &sc.nodes {
            let in_window = n.window[0] <= next && next <= n.window[1];
            let pending = after.nodes.get(&n.id).is_none_or(|s| s.unit == next);
            if in_window && pending {
                for (i, p) in n.presentations.iter().enumerate() {
                    pres.push((format!("{}#{i}", n.id), p.text.clone()));
                }
            }
        }
    }
    let styles: Vec<String> = sc.roles.iter().map(|r| format!("{}（{}）：{}", r.name, r.title, r.style)).collect();
    let mut prompt = format!(
        "故事：{}\n学生扮演：{}\n人物与说话习惯：\n{}\n\n这节课（第 {unit} 节）学生经历的事：\n{}\n\n这节课结束时的局面：\n{}\n",
        sc.title,
        sc.player.desc,
        styles.join("\n"),
        if seen.is_empty() { "（几乎没做什么）".into() } else { seen.join("\n") },
        if recaps.is_empty() { "（没有特别的变化）".into() } else { recaps.join("\n") },
    );
    let props = things(sc, after);
    if !props.is_empty() {
        prompt.push_str(&format!("\n学生手边能看到的东西（提到时以这些描述为准）：\n{}\n", props.join("\n")));
    }
    if last_unit {
        prompt.push_str("\n这是最后一节课，不需要 opening 和 pres。\n");
    } else {
        prompt.push_str(&if pres.is_empty() { format!("\n下一节课是第 {next} 节，不需要 pres。\n") } else { format!(
            "\n下一节课（第 {next} 节）可能出现的场面原文，请分别改写（意思、说话人、涉及的事实都不变，只换说法，长度相近）：\n{}\n",
            pres.iter().map(|(k, t)| format!("{k}：{t}")).collect::<Vec<_>>().join("\n")
        ) });
    }
    prompt.push_str("\n请输出 json。");
    GenInput { prompt, pres, last_unit, system: sc.voice(system_prompt()) }
}

/// 桌上已经出现的东西及其描述：生成和导演都以此为准，不另编。
pub fn things(sc: &Scenario, w: &World) -> Vec<String> {
    sc.props.iter().filter(|p| engine::holds(w, &p.when)).map(|p| format!("{}：{}", p.name, p.text)).collect()
}

fn system_prompt() -> &'static str {
    "你为一个校园社交情景练习写短文字。学生在故事里扮演一名团队成员。只输出一个 json 对象，字段：\
narration：用第二人称“你”回顾这节课，2 到 4 句，只写学生亲身经历和感觉到的事，像小说里的一段，不评价对错，不解释为什么，不预告以后会怎样，不提数值、规则或“节点”这类词；\
opening：下一节课开头的一句场景描写（时间、地点、气氛），不涉及新的事实；\
pres：对象，键是给出的场面编号，值是改写后的文字。\
不要编造原文里没有的人物、事件或秘密；不要编造画里、纸上、照片或屏幕上的具体内容（画的是什么、写着什么），原文和给出的描述里没有的，只写“画着什么”“写着什么”。语气温和、克制，适合中学生。"
}

fn clean(s: &str) -> String {
    s.trim().trim_matches(|c| c == '"' || c == '“' || c == '”').trim().to_string()
}

/// 单条文字的校验：长度、剧透用语与结构词。
pub fn acceptable(text: &str, min: usize, max: usize) -> bool {
    let n = text.chars().count();
    n >= min && n <= max && !SPOILER_WORDS.iter().any(|w| text.contains(w)) && !text.contains("节点") && !text.contains("json")
}

/// 把模型输出收成通过校验的部分。可离线测试。
pub fn accept(v: &Value, input: &GenInput) -> UnitGen {
    let narration = v["narration"].as_str().map(clean).filter(|t| acceptable(t, 20, 240));
    let opening = if input.last_unit { None } else { v["opening"].as_str().map(clean).filter(|t| acceptable(t, 6, 80)) };
    let pres = input
        .pres
        .iter()
        .filter_map(|(k, orig)| {
            let t = clean(v["pres"][k].as_str()?);
            let n = orig.chars().count();
            (acceptable(&t, (n / 2).max(4), n * 2 + 10) && t != *orig).then(|| (k.clone(), t))
        })
        .collect();
    UnitGen { narration, opening, pres }
}

pub async fn generate(llm: &Llm, input: &GenInput) -> anyhow::Result<UnitGen> {
    let v = llm.json_retry(&input.system, &input.prompt, 900, Duration::from_secs(25)).await?;
    Ok(accept(&v, input))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bad_fields_fall_back_individually() {
        let input = GenInput { prompt: String::new(), pres: vec![("n2#0".into(), "场地缩小了一半，只能保留一半摊位。".into())], last_unit: false, system: String::new() };
        let v = json!({
            "narration": "你找周屿聊了聊，他说这周有点乱。屋里的气氛有点僵，大家都没多说话。",
            "opening": "周三放学后，活动室里有点闷。",
            "pres": { "n2#0": "这导致场地只剩一半" }
        });
        let g = accept(&v, &input);
        assert!(g.narration.is_some() && g.opening.is_some());
        assert!(g.pres.is_empty(), "含剧透用语的改写应被丢弃");
        let g2 = accept(&json!({ "narration": "短", "opening": "下节课他们会更信任你。" }), &input);
        assert!(g2.narration.is_none() && g2.opening.is_none());
    }
}
