//! 关键场面一定会来，来了之后发生成什么样，由学生前面的所作所为算出来。
//! 不强求有圆满的结局；写了，就要由前面做过的事带出来（文字合不合理见 earned.rs）。
//!
//! 条件写得再多，如果几乎每一局都演同一场、落到同一个结果，学生就改变不了什么。所以看的是模拟出来的比例。

use crate::scenario::{Mood, Scenario};
use crate::sim::{Finding, Summary};
use serde_json::Value;

/// 同一个节点，最常见的那种场面或结果最多占这么多（百分数）。
const TOP: f64 = 85.0;
/// 一个结局最多占这么多局，再多就是扎堆。
pub const CROWD: f64 = 70.0;

/// 写法上就能看出来的缺口，生成时和格式一起把关。
pub fn gaps(v: &Value) -> Vec<String> {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return vec![] };
    let mut out: Vec<String> = sc
        .nodes
        .iter()
        .filter(|n| n.presentations.len() < 2)
        .map(|n| format!("节点 {}：只写了一种场面，学生前面怎么做都一样。再写至少一种带 when 的呈现方式", n.id))
        .collect();
    let bright: Vec<_> = sc.endings.iter().filter(|e| e.mood == Some(Mood::Bright)).collect();
    out.extend(bright.iter().filter_map(|e| unearned(&sc, e)));
    out
}

/// 圆满的结局凭什么来：要有条件，而且条件里至少有一样是学生自己做出来的。
fn unearned(sc: &Scenario, e: &crate::scenario::Ending) -> Option<String> {
    let Some(w) = e.when.as_deref().filter(|w| !w.trim().is_empty()) else {
        return Some(format!("结局 {}（{}）是圆满的却没有条件：什么都不做也会圆满。写上 when，兜底换成别的结局", e.id, e.label));
    };
    let mine = |t: &str| t.starts_with("rel.") || t.starts_with("knows.player.") || t.starts_with("seen.") || t.starts_with("task.") || t.strip_prefix("flag.").is_some_and(|f| sc.storylets.iter().any(|s| s.effects.iter().any(|x| x.flag.as_deref() == Some(f))));
    let words = |w: &str| w.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')).any(mine);
    (!words(w)).then(|| format!("结局 {}（{}）是圆满的，可条件 {w} 里没有一样是学生做出来的：加上他前面为这件事做过什么", e.id, e.label))
}

pub fn findings(sc: &Scenario, s: &Summary) -> Vec<Finding> {
    let mut out = Vec::new();
    let share = |k: usize, n: usize| k as f64 * 100.0 / n.max(1) as f64;
    for n in &sc.nodes {
        if let Some(m) = s.scenes.get(&n.id).filter(|_| n.presentations.len() > 1) {
            let all: usize = m.values().sum();
            // 备了好几种走法时，没写条件的那种只是兜底，轮不到是好事
            let spare = |i: &usize| n.presentations[*i].when.is_none() && n.presentations.iter().filter(|p| !p.fits.is_empty()).count() >= 3;
            for i in (0..n.presentations.len()).filter(|i| !m.contains_key(i) && !spare(i)) {
                out.push(Finding { warn: true, msg: format!("节点 {} 的第 {} 种场面一次都没演过：when 太难成立，或被排在前面的抢走", n.id, i + 1) });
            }
            if let Some((i, k)) = m.iter().max_by_key(|(_, k)| **k).filter(|(_, k)| share(**k, all) >= TOP) {
                out.push(Finding { warn: true, msg: format!("节点 {} 有 {:.0}% 的局演的都是第 {} 种场面：学生前面做的事几乎改变不了它。让别的场面的 when 用上学生常做的事", n.id, share(*k, all), i + 1) });
            }
        }
        if let Some(m) = s.landings.get(&n.id).filter(|_| n.landings.len() > 1) {
            let all: usize = m.values().sum();
            if let Some((l, k)) = m.iter().max_by_key(|(_, k)| **k).filter(|(_, k)| share(**k, all) >= TOP) {
                out.push(Finding { warn: true, msg: format!("节点 {} 有 {:.0}% 的局结果都是 {l}：学生前面做的事几乎改变不了它。放宽别的落地状态的 when", n.id, share(*k, all)) });
            }
        }
    }
    // 只提醒：早先写好的情景不因此算没过。生成时在 draft 里当成要改的
    if let Some((e, p)) = sc.endings.iter().filter(|_| sc.endings.len() > 1).map(|e| (e, share(s.endings.get(&e.id).copied().unwrap_or(0), s.runs))).find(|(_, p)| *p >= CROWD) {
        out.push(Finding { warn: false, msg: format!("结局 {}（{}）占了 {p:.0}% 的局：怎么做大多走到同一个结局。收紧它的条件，或让别的结局用上学生常做的事", e.id, e.label) });
    }
    if sc.endings.iter().all(|e| e.mood.is_none()) {
        // 早先写的情景没有这一项：提醒就好
        out.push(Finding { warn: false, msg: "结局还没有标基调：检查不了圆满的结局来得合不合理".into() });
        return out;
    }
    let bright: Vec<_> = sc.endings.iter().filter(|e| e.mood == Some(Mood::Bright)).collect();
    out.extend(bright.iter().filter_map(|e| unearned(sc, e)).map(|msg| Finding { warn: true, msg }));
    out
}

/// 一个节点的场面和结果分得有多不开：太集中的和演不到的。
fn lopsided(sc: &Scenario, s: &Summary, node: &str) -> f64 {
    let Some(n) = sc.node(node) else { return 0.0 };
    let spare = |i: &usize| n.presentations[*i].when.is_none() && n.presentations.iter().filter(|p| !p.fits.is_empty()).count() >= 3;
    let bad = |ks: Vec<usize>| {
        let all = ks.iter().sum::<usize>().max(1) as f64;
        ks.iter().map(|k| *k as f64 * 100.0 / all).map(|p| (p - 60.0).max(0.0) + (8.0 - p).max(0.0)).sum::<f64>()
    };
    let scene = s.scenes.get(node);
    let land = s.landings.get(node);
    bad((0..n.presentations.len()).filter(|i| !spare(i)).map(|i| scene.and_then(|m| m.get(&i)).copied().unwrap_or(0)).collect())
        + bad(n.landings.iter().map(|l| land.and_then(|m| m.get(&l.id)).copied().unwrap_or(0)).collect())
}

/// 一句条件能怎么改：信任门槛加减一，或去掉“或”里的一项。只动条件，不动文字。
pub(crate) fn variants(c: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, _) in c.match_indices(".trust >= ") {
        let at = i + ".trust >= ".len();
        let end = c[at..].find(|x: char| !(x.is_ascii_digit() || x == '-')).map_or(c.len(), |e| at + e);
        let Ok(n) = c[at..end].parse::<i32>() else { continue };
        out.extend([n + 1, n - 1].into_iter().filter(|n| (1..=3).contains(n)).map(|n| format!("{}{n}{}", &c[..at], &c[end..])));
    }
    let parts: Vec<&str> = c.split(" or ").collect();
    if parts.len() > 1 && !c.contains('(') {
        out.extend((0..parts.len()).map(|k| parts.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, p)| *p).collect::<Vec<_>>().join(" or ")));
    }
    out
}

/// 机械的毛病程序直接改：节点没写什么时候来，就等学生做过几件事再来；场面和结果太集中，就在现有条件上试着挪一挪。
pub fn tune(v: &mut Value) -> Vec<String> {
    let read = |v: &Value| serde_json::from_value::<Scenario>(v.clone()).ok();
    let mut said = Vec::new();
    let half = v["ap_per_unit"].as_u64().unwrap_or(6) / 2;
    for n in v.get_mut("nodes").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
        if n.get("when").is_none_or(Value::is_null) {
            n.insert("when".into(), format!("ap <= {half}").into());
            said.push(format!("节点 {} 改成学生做过几件事之后再来", n["id"].as_str().unwrap_or("")));
        }
    }
    // 节点要求的状态，试玩里会落空的，就是写错了（多半要求学生先看过什么）：节点照常来，这条要求去掉
    if let Some(sc) = read(v).filter(|s| s.nodes.iter().any(|n| !n.required.is_empty())) {
        let s = crate::sim::broken_needs(&sc);
        for n in v.get_mut("nodes").and_then(Value::as_array_mut).into_iter().flatten() {
            let id = n["id"].as_str().unwrap_or("").to_string();
            if let Some(a) = n.get_mut("required").and_then(Value::as_array_mut) {
                let had = a.len();
                a.retain(|r| !r.as_str().is_some_and(|r| s.contains(&(id.clone(), r.to_string()))));
                if a.len() < had {
                    said.push(format!("节点 {id} 去掉 {} 条做不到的要求", had - a.len()));
                }
            }
        }
    }
    let Some(sc) = read(v) else { return said };
    let text = v.to_string();
    for (i, n) in sc.nodes.iter().enumerate() {
        let sum = |v: &Value| read(v).map(|sc| (lopsided(&sc, &crate::sim::simulate(&sc, 60, 7), &n.id), sc));
        let Some((first, _)) = sum(v) else { continue };
        let mut best = first;
        for _ in 0..4 {
            if best < 5.0 {
                break;
            }
            let mut tries = Vec::new();
            // 别处的条件看着这个节点的结果时，结果的条件就不动：会牵连结局
            let linked = text.contains(&format!("landing.{}.", n.id));
            for key in ["presentations", "landings"].into_iter().filter(|k| *k == "presentations" || !linked) {
                let list = v["nodes"][i][key].as_array().cloned().unwrap_or_default();
                for (j, x) in list.iter().enumerate() {
                    let Some(c) = x["when"].as_str() else { continue };
                    for new in variants(c) {
                        let mut t = v.clone();
                        t["nodes"][i][key][j]["when"] = new.into();
                        tries.push(t);
                    }
                    if list.get(j + 1).is_some_and(|y| y["when"].is_string()) {
                        let mut t = v.clone();
                        t["nodes"][i][key].as_array_mut().unwrap().swap(j, j + 1);
                        tries.push(t);
                    }
                }
            }
            let Some((b, t)) = tries.into_iter().filter(|t| crate::draft::problems(t).is_empty()).filter_map(|t| sum(&t).map(|(b, _)| (b, t))).min_by(|a, b| a.0.total_cmp(&b.0)) else { break };
            if b + 1.0 >= best {
                break;
            }
            best = b;
            *v = t;
        }
        if best < first {
            said.push(format!("节点 {} 的几种场面和结果分得更开了", n.id));
        }
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn grad() -> Value {
        serde_json::to_value(crate::scenario::load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml")).unwrap()).unwrap()
    }
    fn look(v: &Value) -> Vec<Finding> {
        let sc: Scenario = serde_json::from_value(v.clone()).unwrap();
        findings(&sc, &crate::sim::simulate(&sc, 100, 7))
    }

    #[test]
    fn a_node_that_always_plays_the_same_is_reported() {
        let mut v = grad();
        for p in v["nodes"][0]["presentations"].as_array_mut().unwrap().iter_mut().take(2) {
            p["when"] = json!("flag.never_set");
        }
        let f = look(&v);
        assert!(f.iter().any(|f| f.warn && f.msg.contains("n1_forms 有 100% 的局演的都是第 3 种场面")), "{:?}", f.iter().map(|f| &f.msg).collect::<Vec<_>>());
    }

    #[test]
    fn a_node_waits_for_the_student_and_spreads_out() {
        let mut v = grad();
        v["nodes"][0].as_object_mut().unwrap().remove("when");
        assert!(look(&v).iter().any(|f| f.warn && f.msg.contains("n1_forms 有 100%")));
        let texts = |v: &Value| {
            let mut t: Vec<String> = v["nodes"].as_array().unwrap().iter().flat_map(|n| n["presentations"].as_array().unwrap().iter().map(|p| p["text"].to_string())).collect();
            t.sort();
            t
        };
        let before = texts(&v);
        assert!(!tune(&mut v).is_empty());
        assert_eq!(v["nodes"][0]["when"], "ap <= 3");
        assert_eq!(before, texts(&v), "只动条件，不动文字");
        assert!(!look(&v).iter().any(|f| f.msg.contains("n1_forms 有 100%")));
    }

    #[test]
    fn conditions_are_nudged_not_rewritten() {
        assert_eq!(variants("rel.B.trust >= 1"), vec!["rel.B.trust >= 2"]);
        assert_eq!(variants("flag.a or knows.player.x"), vec!["knows.player.x", "flag.a"]);
        assert!(variants("flag.a and (flag.b or flag.c)").is_empty());
    }

    #[test]
    fn a_happy_ending_is_optional_but_must_be_earned() {
        let mut v = grad();
        for e in v["endings"].as_array_mut().unwrap() {
            e["mood"] = json!("mixed");
        }
        assert!(!gaps(&v).iter().any(|m| m.contains("圆满")), "没有圆满的结局也可以");
        let n = v["endings"].as_array().unwrap().len();
        v["endings"][n - 1]["mood"] = json!("bright");
        assert!(gaps(&v).iter().any(|m| m.contains("没有条件")));
        v["endings"][n - 1]["mood"] = json!("heavy");
        v["endings"][0]["mood"] = json!("bright");
        v["endings"][0]["when"] = json!("bond.A.B >= 1");
        assert!(gaps(&v).iter().any(|m| m.contains("没有一样是学生做出来的")));
        v["endings"][0]["when"] = json!("bond.A.B >= 1 and rel.A.trust >= 1");
        assert!(gaps(&v).is_empty());
    }
}
