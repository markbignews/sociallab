//! 关键场面来的时候可以是哪几种样子（Standard 和 Pro 用）。
//!
//! 每个节点备好几种局面，各有条件、后果和“适合前面怎么做的学生”。玩的时候规则先排除说不通的，
//! 模型只在剩下的里面挑一种。所以每一种都要先在这里站得住：真演得到，演了也不堵死别的结局，
//! 文字不替学生编他没做过的事。没通过的连原因一起退回去重写。

use crate::llm::Llm;
use crate::scenario::Scenario;
use crate::sim::{run_picked, Rng, Style};
use crate::tier::Say;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// 每个节点至少要有几种能挑的；生成时按 AIM 种写，留出淘汰的余地。
const LEAST: usize = 3;
const AIM: usize = 5;
/// 一种局面最多能把结局分布带偏多少（百分点）：可以影响结局，不能独自决定。
const DRIFT: f64 = 35.0;
const MISFIT: &str = "fits 和这种局面对不上";
pub const SHORT: &str = "关键场面的走法不够";

fn ready(n: &crate::scenario::Node) -> usize {
    n.presentations.iter().filter(|p| !p.fits.is_empty()).count()
}

/// 还不够的节点，写明叫什么。
pub fn thin(sc: &Scenario) -> Vec<String> {
    sc.nodes.iter().filter(|n| ready(n) < LEAST).map(|n| n.purpose.clone()).collect()
}

const FORMAT: &str = "每个关键场面要有几种可能的局面。玩的时候，程序先按 when 排除说不通的，再由导演看学生说过的话、做过的事，从剩下的里面挑最接得上的一种。写法：\n\
- when：这种局面成立的前提，必写，用学生常做的事（seen.素材id、knows.player.信息id、rel.角色.trust >= 1、flag.名字）。text 里提到学生做过什么，when 就必须能保证他做过；保证不了就别提。条件要容易成立，同一个节点的几种 when 尽量能同时成立，才有得挑。\n\
- fits：适合前面怎么做、怎么说的学生，一句话，说态度和做法（例如“一直在替别人着想、没逼任何人表态”），不写编号和数值。几种之间要分得开。\n\
- by：由谁带来（角色 id）；scope：public 或 private；text：场面，人物说的话放在冒号后面的“”里，和现有的场面一样长。\n\
- effects：这种局面自己的后果，1 到 2 项，用情景里已有的标记、信息、进度和信任，不造新的标记。\n\
- landing：这种局面多半落到哪个落地状态就写哪个（已有的 id），同一个节点的几种局面合起来要把各个落地状态都用到；真要看后面怎么做的才不写。\n\
几种局面要真的是不同的事：谁站出来、谁沉默、事情变好还是变僵。至少一种是前面做得好换来的好事，要真的好，不在里面藏一句伤感；也有搞砸之后还能补救的。不说教，不替后面的场面和结局下结论。";

const CHECK: &str = "你是剧本的核对员，不改写，不评价好坏。下面是几种关键场面的局面，各有成立的前提和文字。逐条只看有没有这些硬伤：\n\
assume：文字里说学生做过、说过某件事，而前提保证不了他做过；\n\
secret：有人说出了他不可能知道的事，或者把情景里一直不该揭开的信息说穿了；\n\
clash：和不能改变的设定、和这个场面的作用对不上；\n\
closes：替最后的结局下了结论；\n\
preach：在说教或责备学生；\n\
fit：写的“适合”和前提、文字正好相反，或者说的是另一种局面（例如前提是已经知道了他的秘密，却写适合谁都没聊过的学生）。\n\
拿不准就不报。只输出 json：{\"items\": [{\"n\": 编号, \"problem\": \"assume|secret|clash|closes|preach|fit\", \"reason\": 一句话}]}，没有就给空列表。";

/// 把模型写的局面放进去。已有的文字不动，只补“适合谁”。返回（放进去的：节点和文字，不要的和原因）。
pub(crate) fn take(v: &mut Value, add: &Value) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let (mut ok, mut no) = (Vec::new(), Vec::new());
    let ids: Vec<String> = v["nodes"].as_array().into_iter().flatten().filter_map(|n| n["id"].as_str().map(String::from)).collect();
    for (k, id) in ids.iter().enumerate() {
        let a = &add["nodes"][id.as_str()];
        for (i, f) in a["fits"].as_object().into_iter().flatten() {
            let (Ok(i), Some(f)) = (i.parse::<usize>(), f.as_str().map(str::trim).filter(|f| !f.is_empty())) else { continue };
            // 兜底的那种没有前提，不拿去给模型挑
            if let Some(p) = v["nodes"][k]["presentations"].get_mut(i).filter(|p| p["when"].as_str().is_some_and(|w| !w.is_empty()) && p["fits"].as_str().is_none_or(str::is_empty)) {
                p["fits"] = json!(f);
            }
        }
        for p in a["add"].as_array().into_iter().flatten() {
            let mut p = p.clone();
            crate::draft::normalize(&mut p);
            let s = |p: &Value, k: &str| p[k].as_str().unwrap_or("").trim().to_string();
            let text = s(&p, "text");
            let mut refuse = |why: String| no.push((format!("{id}：{text}"), why));
            if s(&p, "when").is_empty() || s(&p, "fits").is_empty() {
                refuse("when 和 fits 都要写".into());
                continue;
            }
            if text.chars().count() < 12 {
                refuse("场面写得太短".into());
                continue;
            }
            if let Some(o) = p.as_object_mut() {
                o.retain(|k, x| matches!(k.as_str(), "when" | "by" | "scope" | "text" | "fits" | "effects" | "landing") && !x.is_null() && x != "");
            }
            let mut c = v.clone();
            let Some(list) = c["nodes"][k]["presentations"].as_array_mut() else { continue };
            if list.iter().any(|x| crate::mind::overlap(&text, x["text"].as_str().unwrap_or("")) >= 0.6) {
                refuse("和已有的局面是同一件事".into());
                continue;
            }
            // 放在兜底前面：没有模型时，原来的先后不变
            let at = list.iter().position(|x| x["when"].as_str().is_none_or(str::is_empty)).unwrap_or(list.len());
            list.insert(at, p.clone());
            crate::draft::mend(&mut c, &mut Vec::new());
            let old = crate::draft::problems(v);
            let new: Vec<String> = crate::draft::problems(&c).into_iter().filter(|e| !old.contains(e)).collect();
            if new.is_empty() {
                *v = c;
                ok.push((id.clone(), text));
            } else {
                refuse(new.join("；"));
            }
        }
    }
    (ok, no)
}

pub(crate) fn find(sc: &Scenario, node: &str, text: &str) -> Option<usize> {
    sc.node(node)?.presentations.iter().position(|p| p.text == text)
}

/// 一种局面站不站得住：轮得到、不把结局带偏、不堵死别的结局、不让人漏掉必经体验。
pub fn fault(sc: &Scenario, node: &str, i: usize) -> Option<String> {
    fault_in(sc, node, i, false)
}

/// 用到人物关系的场面，要在人物会自己行动的局里看。
pub(crate) fn fault_pro(sc: &Scenario, node: &str, i: usize) -> Option<String> {
    fault_in(sc, node, i, true)
}

fn fault_in(sc: &Scenario, node: &str, i: usize, pro: bool) -> Option<String> {
    const RUNS: usize = 60;
    let go = |picks: BTreeMap<String, Vec<usize>>| {
        let (mut ends, mut open, mut musts, mut all) = (BTreeMap::<String, usize>::new(), 0, 0, 0);
        for (k, style) in Style::ALL.into_iter().enumerate() {
            let mut rng = Rng::new(31 + k as u64 * 7919);
            for _ in 0..RUNS {
                let r = run_picked(sc, style, &mut rng, pro, picks.clone());
                open += r.world.nodes.get(node).is_some_and(|s| s.choices.contains(&i)) as usize;
                musts += crate::sim::musts_met(sc, &r.world).len();
                *ends.entry(r.ending).or_default() += 1;
                all += 1;
            }
        }
        (ends, open, musts, all)
    };
    let (base, _, musts, all) = go(BTreeMap::new());
    let (now, open, met, _) = go(BTreeMap::from([(node.to_string(), vec![i])]));
    let pct = |n: usize| n as f64 * 100.0 / all.max(1) as f64;
    if pct(open) < 5.0 {
        return Some(format!("只有 {:.0}% 的局轮得到：when 太难成立，换成学生更常做的事", pct(open)));
    }
    let of = |m: &BTreeMap<String, usize>, k: &str| pct(m.get(k).copied().unwrap_or(0));
    let drift = sc.endings.iter().map(|e| (of(&now, &e.id) - of(&base, &e.id)).abs()).sum::<f64>() / 2.0;
    if drift > DRIFT {
        return Some(format!("一挑中就把结局带偏 {drift:.0} 个百分点：后果太重，effects 减轻，或不写 landing"));
    }
    if let Some(e) = sc.endings.iter().find(|e| of(&base, &e.id) >= 4.0 && of(&now, &e.id) < 1.0) {
        return Some(format!("挑中之后结局“{}”就走不到了：改 effects", e.label));
    }
    (met * 100 < musts * 97).then(|| "挑中之后有些学生会漏掉必经体验：改 effects".into())
}

/// 请人读一遍文字。没跑成返回 None。
pub(crate) async fn read(llm: &Llm, sc: &Scenario, new: &[(String, String)]) -> Option<Vec<(usize, String)>> {
    let story = |id: &str| sc.storylets.iter().find(|s| s.id == id).map(|s| format!("{}{}", s.narrate.clone().unwrap_or_default(), s.say.iter().map(|l| format!("{}“{}”", sc.role(&l.role).map_or("", |r| r.name.as_str()), l.text)).collect::<String>()));
    let item = |k: usize, node: &str, text: &str| {
        let p = &sc.node(node)?.presentations[find(sc, node, text)?];
        let w = p.when.clone().unwrap_or_default();
        // 前提里提到的素材和标记，写出它们是什么，核对员才看得懂
        let mut notes: Vec<String> = Vec::new();
        for id in w.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')) {
            if let Some(x) = id.strip_prefix("seen.").and_then(story) {
                notes.push(format!("{id} 是学生经历过：{x}"));
            } else if let Some(f) = id.strip_prefix("flag.") {
                let by: Vec<String> = sc.storylets.iter().filter(|s| s.effects.iter().any(|e| e.flag.as_deref() == Some(f))).take(3).filter_map(|s| story(&s.id)).collect();
                notes.push(format!("{id} 是发生过：{}", by.join(" 或 ")));
            }
        }
        Some(format!("{}. 场面的作用：{}\n   前提：{w}{}\n   适合：{}\n   文字（{}）：{text}", k + 1, sc.node(node)?.purpose, if notes.is_empty() { String::new() } else { format!("（{}）", notes.join("；")) }, p.fits, sc.role(&p.by).map_or("", |r| r.name.as_str())))
    };
    let facts: Vec<String> = sc.facts.iter().map(|f| format!("- {}（知道的人：{}）", f.text, f.known_by.iter().map(|k| sc.role(k).map_or(k.clone(), |r| r.name.clone())).collect::<Vec<_>>().join("、"))).collect();
    let q = format!(
        "背景：{}\n不能改变的设定：{}\n信息：\n{}\n结局：{}\n\n{}\n\n请输出 json。",
        sc.conflict,
        sc.anchors.join("；"),
        facts.join("\n"),
        sc.endings.iter().map(|e| e.label.as_str()).collect::<Vec<_>>().join(" / "),
        new.iter().enumerate().filter_map(|(k, (n, t))| item(k, n, t)).collect::<Vec<_>>().join("\n")
    );
    let v = llm.json_again(CHECK, &q, 3000, Duration::from_secs(120)).await.ok()?;
    let kind = |k: &str| match k {
        "assume" => Some("说学生做过前提保证不了的事"),
        "secret" => Some("说穿了不该知道的事"),
        "clash" => Some("和设定对不上"),
        "closes" => Some("替结局下了结论"),
        "preach" => Some("在说教"),
        "fit" => Some(MISFIT),
        _ => None,
    };
    Some(v["items"].as_array().into_iter().flatten().filter_map(|x| Some(((x["n"].as_u64()? as usize).checked_sub(1)?, format!("{}：{}", kind(x["problem"].as_str()?)?, x["reason"].as_str().unwrap_or(""))))).collect())
}

pub(crate) fn pull(v: &mut Value, node: &str, text: &str) {
    for n in v["nodes"].as_array_mut().into_iter().flatten().filter(|n| n["id"] == node) {
        if let Some(a) = n["presentations"].as_array_mut() {
            a.retain(|p| p["text"] != text);
        }
    }
}

/// 给每个关键场面备齐几种局面：模型写，程序一种一种强行演几百局，再请人读一遍。
pub async fn arrange(llm: &Llm, v: &mut Value, log: &mut Vec<String>, say: Say<'_>, paper: &mut crate::ctx::Base) {
    let parse = |v: &Value| serde_json::from_value::<Scenario>(v.clone()).ok();
    let mut back: Vec<(String, String)> = vec![];
    let (mut added, mut sent_back) = (0usize, 0usize);
    for round in 1..=4 {
        let Some(sc) = parse(v) else { return };
        // 前两轮尽量写满，之后够用就行
        let need: Vec<String> = sc.nodes.iter().filter(|n| ready(n) < if round <= 2 { AIM - 1 } else { LEAST } || (round <= 3 && n.presentations.iter().any(|p| p.when.is_some() && p.fits.is_empty()))).map(|n| {
            let blank: Vec<String> = n.presentations.iter().enumerate().filter(|(_, p)| p.when.is_some() && p.fits.is_empty()).map(|(i, p)| format!("{i}（{}…）", p.text.chars().take(18).collect::<String>())).collect();
            format!("- {}（{}）：再写 {} 种{}", n.id, n.purpose, AIM.saturating_sub(ready(n) + blank.len()).max(1), if blank.is_empty() { String::new() } else { format!("；现有的这几种补上 fits，键写前面的序号：{}", blank.join("、")) })
        }).collect();
        if need.is_empty() {
            break;
        }
        say(&format!("给关键场面写不同的走法，逐个试演{}", if round > 1 { format!("（第 {round} 次）") } else { String::new() }));
        let redo = if back.is_empty() { String::new() } else { format!("\n\n上一次写的这几种没有通过，已经拿掉。按原因改好再写，改不好就换一件事：\n{}", back.iter().map(|(t, why)| format!("{t}\n  原因：{why}")).collect::<Vec<_>>().join("\n")) };
        let q = format!(
            "{}\n{FORMAT}\n\n上面是写好的情景。现在只给关键场面补局面，已有的文字不改，也不要把已有的换个说法再写一遍：\n{}{redo}\n\n输出 {{\"nodes\": {{节点id: {{\"fits\": {{\"序号\": 一句话}}, \"add\": [{{\"when\", \"by\", \"scope\", \"text\", \"fits\", \"effects\", \"landing\" 可省}}]}}}}}}。",
            paper.show(v),
            need.join("\n")
        );
        let add = match llm.json_again(&crate::draft::system(&crate::draft::Kind::of(v)), &q, 7000, Duration::from_secs(240)).await {
            Ok(a) => a,
            Err(e) => {
                log.push(format!("写关键场面的走法没跑成：{e}"));
                break;
            }
        };
        let blank = |v: &Value| -> Vec<(String, String)> { parse(v).iter().flat_map(|s| s.nodes.iter().flat_map(|n| n.presentations.iter().filter(|p| p.fits.is_empty()).map(|p| (n.id.clone(), p.text.clone())).collect::<Vec<_>>()).collect::<Vec<_>>()).collect() };
        let was = blank(v);
        let (new, no) = take(v, &add);
        let still = blank(v);
        // 原有的局面刚补上“适合谁”的，也一起核对；不对就清掉重写，文字不动
        let filled: Vec<_> = was.into_iter().filter(|x| !still.contains(x)).collect();
        back = no;
        let mut keep = Vec::new();
        for (n, t) in new {
            let why = parse(v).and_then(|sc| fault(&sc, &n, find(&sc, &n, &t)?));
            match why {
                Some(why) => {
                    pull(v, &n, &t);
                    back.push((format!("{n}：{t}"), why));
                }
                None => keep.push((n, t)),
            }
        }
        let all: Vec<_> = keep.iter().chain(&filled).cloned().collect();
        if let (Some(sc), false) = (parse(v), all.is_empty()) {
            match read(llm, &sc, &all).await {
                Some(bad) => {
                    for (i, (n, t)) in filled.iter().enumerate() {
                        if bad.iter().any(|(k, w)| *k == keep.len() + i && w.starts_with(MISFIT)) {
                            for p in v["nodes"].as_array_mut().into_iter().flatten().filter(|x| x["id"] == n.as_str()).filter_map(|x| x["presentations"].as_array_mut()).flatten().filter(|p| p["text"] == t.as_str()) {
                                p.as_object_mut().map(|o| o.remove("fits"));
                            }
                            log.push(format!("“{}…”标的“适合谁”对不上，清掉重写", t.chars().take(20).collect::<String>()));
                        }
                    }
                    for (i, (n, t)) in keep.iter().enumerate() {
                        let why: Vec<&str> = bad.iter().filter(|(k, _)| *k == i).map(|(_, w)| w.as_str()).collect();
                        if !why.is_empty() {
                            pull(v, n, t);
                            back.push((format!("{n}：{t}"), why.join("；")));
                        }
                    }
                }
                None if keep.is_empty() => {}
                None => log.push("关键场面的文字没能核对，可以稍后再核一次".into()),
            }
            added += keep.iter().filter(|(n, t)| parse(v).is_some_and(|s| find(&s, n, t).is_some())).count();
        }
        sent_back += back.len();
        for (t, why) in &back {
            log.push(format!("退回场面“{}”：{why}", t.chars().take(40).collect::<String>()));
        }
    }
    // 场面带来的后果会把落地结果挤到一边去：条件再调一次，文字不动
    if added > 0 {
        log.extend(crate::outcome::tune(v));
    }
    log.push(format!("给关键场面备好 {added} 种新走法，都试演过{}", if sent_back > 0 { format!("；中途退回 {sent_back} 次") } else { String::new() }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{self, ActionReq};

    fn grad() -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap()
    }
    fn add(when: &str, text: &str) -> Value {
        let n = grad()["nodes"][0]["id"].as_str().unwrap().to_string();
        let by = grad()["roles"][0]["id"].clone();
        json!({ "nodes": { n: { "add": [{ "when": when, "by": by, "scope": "public", "text": text, "fits": "先去找人谈过的学生", "effects": [{ "trust": { "role": by, "delta": 1 } }] }] } } })
    }

    #[test]
    fn only_sound_scenes_get_in_and_the_author_text_stays() {
        let mut v = grad();
        let before = v["nodes"][0]["presentations"].as_array().unwrap().clone();
        let (ok, no) = take(&mut v, &add("ap <= 5", "门口有人把一盒没拆的饼干放在桌上，说：“先吃点东西再聊吧。”"));
        assert_eq!((ok.len(), no.len()), (1, 0), "{no:?}");
        let after = v["nodes"][0]["presentations"].as_array().unwrap();
        assert!(before.iter().all(|p| after.contains(p)) && after.last() == before.last(), "原有的不变，兜底还在最后");
        let (_, no) = take(&mut v, &add("flag.nobody_sets_this.x", "窗外忽然下起雨来，大家都停下了手里的事，谁也没说话。"));
        assert_eq!(no.len(), 1, "条件写坏的退回");
        let (_, no) = take(&mut v, &add("", "窗外忽然下起雨来，大家都停下了手里的事，谁也没说话。"));
        assert!(no[0].1.contains("when"), "没写前提的退回");
    }

    #[test]
    fn a_scene_nobody_reaches_is_a_fault() {
        let mut v = grad();
        let text = "门口有人把一盒没拆的饼干放在桌上，说：“先吃点东西再聊吧。”";
        take(&mut v, &add("ap <= 5 and ap >= 6", text));
        let sc: Scenario = serde_json::from_value(v.clone()).unwrap();
        let id = sc.nodes[0].id.clone();
        assert!(fault(&sc, &id, find(&sc, &id, text).unwrap()).unwrap().contains("轮得到"));
    }

    /// 挑中的局面连后果一起生效；规则不允许的挑了也不算；换一种做法推演时照样认。
    #[test]
    fn the_engine_plays_the_picked_scene_only_when_allowed() {
        let text = "门口有人把一盒没拆的饼干放在桌上，说：“先吃点东西再聊吧。”";
        let play = |when: &str| {
            let mut v = grad();
            v["nodes"][0]["when"] = json!("ap <= 5");
            take(&mut v, &add(when, text));
            let sc: Scenario = serde_json::from_value(v).unwrap();
            let id = sc.nodes[0].id.clone();
            let i = find(&sc, &id, text).unwrap();
            let (mut w, _) = engine::new_world(&sc);
            w.generated.picked.insert(id.clone(), vec![i]);
            let req = ActionReq { card: "observe".into(), target: None, to: None, promise: None };
            let ev = engine::apply_action(&sc, &mut w, &req).unwrap();
            let (like, _) = crate::pro::new_world_like(&sc, &w);
            (ev.iter().any(|e| e.text == text), w.nodes[&id].scene == i, like.generated.picked == w.generated.picked)
        };
        assert_eq!(play("ap <= 5"), (true, true, true));
        assert_eq!(play("ap >= 6"), (false, false, true));
    }
}
