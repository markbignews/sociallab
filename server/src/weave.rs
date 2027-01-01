//! Pro 的人物关系要真的牵动故事：改掉两个人的亲疏，关键场面和结局会跟着变。
//!
//! 光看写没写 bond 条件不算数，用实验台那套对照模拟量出来。不够就请模型补能牵动的内容，
//! 一件一件放进去试，格式坏的、把别的版本带坏的不要；补完再量，没有变强就整批退回。

use crate::lab;
use crate::llm::Llm;
use crate::scenario::Scenario;
use crate::sim::{Run, Style};
use crate::tier::Say;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// 改一对人的亲疏，结局、关键场面的结果里变得最多的那一项至少要变这么多（百分点）。
pub const PULL: f64 = 15.0;
/// 补的时候往高处做，留出换一批玩家之后的余地。
const AIM: f64 = 20.0;
const PER: usize = 60;

/// 一个条件的影响：改成什么时最大，结局和关键场面的结果各变多少。
#[derive(Debug, Clone)]
pub struct Pull {
    pub factor: String,
    pub label: String,
    pub to: String,
    pub ending: f64,
    pub node: f64,
}

impl Pull {
    pub fn most(&self) -> f64 {
        self.ending.max(self.node)
    }
    pub fn say(&self) -> String {
        format!("{}改成“{}”：结局变 {:.0} 个百分点，关键场面的结果变 {:.0} 个", self.label, self.to, self.ending, self.node)
    }
}

/// 两组局在某一项上的分布差多少（百分点）。
fn gap(a: &[Run], b: &[Run], f: impl Fn(&Run) -> String) -> f64 {
    let mut n: BTreeMap<String, f64> = BTreeMap::new();
    a.iter().for_each(|r| *n.entry(f(r)).or_default() += 100.0 / a.len().max(1) as f64);
    b.iter().for_each(|r| *n.entry(f(r)).or_default() -= 100.0 / b.len().max(1) as f64);
    n.values().map(|x| x.abs()).sum::<f64>() / 2.0
}

fn play(sc: &Scenario) -> Vec<Run> {
    Style::ALL.into_iter().flat_map(|st| (0..PER as u64).map(move |i| (st, i))).map(|(st, i)| lab::play(sc, st, 11, i)).collect()
}

/// 每对人的亲疏、每件人物会做的事，改掉之后影响多大。从大到小。
pub fn pulls(sc: &Scenario) -> Vec<Pull> {
    let base = play(sc);
    let mut out: Vec<Pull> = Vec::new();
    for f in lab::factors(sc).into_iter().filter(|f| f.id.starts_with("bond:") || f.id.starts_with("act:")) {
        let tries: Vec<&lab::Level> = f.levels.iter().filter(|l| l.value != f.base && ["-3", "3", "0"].contains(&l.value.as_str())).filter(|l| !(f.id.starts_with("bond:") && l.value == "0")).collect();
        let best = tries.into_iter().filter_map(|l| {
            let s = lab::with(sc, &f.id, &l.value).ok()?;
            let now = play(&s);
            let node = sc.nodes.iter().map(|n| gap(&base, &now, |r| r.landings.get(&n.id).map(|x| x.0.clone()).unwrap_or_default())).fold(0.0, f64::max);
            Some(Pull { factor: f.id.clone(), label: f.label.clone(), to: l.label.clone(), ending: gap(&base, &now, |r| r.ending.clone()), node })
        }).max_by(|a, b| a.most().total_cmp(&b.most()));
        out.extend(best);
    }
    out.sort_by(|a, b| b.most().total_cmp(&a.most()));
    out
}

fn bonds(ps: &[Pull]) -> f64 {
    ps.iter().filter(|p| p.factor.starts_with("bond:")).map(Pull::most).fold(0.0, f64::max)
}

/// Pro 里每个结局都还走得到，也没有一个结局占掉几乎所有的局。
fn healthy(sc: &Scenario) -> bool {
    let rs = play(sc);
    let of = |id: &str| rs.iter().filter(|r| r.ending == id).count() as f64 * 100.0 / rs.len().max(1) as f64;
    sc.endings.iter().all(|e| (crate::reach::RARE..90.0).contains(&of(&e.id)))
}

/// 条件里用到、却没有任何地方会设置的标记。
fn unset(sc: &Scenario) -> Vec<String> {
    crate::author::lint(sc).into_iter().map(|l| l.msg).filter(|m| m.contains("没有任何效果会设置它")).collect()
}

fn parse(v: &Value) -> Option<Scenario> {
    serde_json::from_value(v.clone()).ok()
}

const FORMAT: &str = "能用的三种写法（可以配合）：\n\
1. acts：人物自己会做的事。when 用 bond.A.B（例如 bond.A.B >= 1 或 bond.A.B <= -1），effects 设一个新标记（flag）或让人得知一件事（inform），写 trace 让主角看得到。同一对人，走近时做一件、闹僵时做相反的另一件，差别才出得来。光写 acts 不够：它设的标记要在下面两项里用上。\n\
2. nodes：给关键场面补一种局面，when 带上 bond 或上面的标记，写 landing 落到对应的结果。\n\
3. hooks：在已有的结果或结局的条件上接一小句，程序会接成“(原来的) and (cond)”或“(原来的) or (cond)”，cond 用 bond 或上面的标记。结果和结局的文字不改，所以接上之后文字仍要说得通：文字里写了两个人和好，才接他们亲近。\n\
数值范围 -3（一见就躲）到 3（最要好），0 是一般；一局里会随着他们走近、回避变化一两点。关系只影响事情怎么发展，不说教；圆满的结局仍然要靠主角做得到，不能只看这两个人本来好不好。";

/// 格式没多出问题就换上，否则说明原因。
fn put(v: &mut Value, c: Value) -> Option<String> {
    let old = crate::draft::problems(v);
    let new: Vec<String> = crate::draft::problems(&c).into_iter().filter(|e| !old.contains(e)).collect();
    if new.is_empty() {
        *v = c;
        return None;
    }
    Some(new.join("；"))
}

/// 把模型写的一件一件放进去试。返回（放进去几件，不要的和原因）。
fn take(v: &mut Value, add: &Value, fresh: bool) -> (usize, Vec<String>) {
    let (mut n, mut no) = (0, Vec::new());
    for a in add["acts"].as_array().into_iter().flatten() {
        let mut a = a.clone();
        crate::draft::normalize(&mut a);
        if let Some(o) = a.as_object_mut() {
            o.retain(|_, x| !x.is_null());
        }
        let id = a["id"].as_str().unwrap_or("").to_string();
        let mut c = v.clone();
        if !c["acts"].is_array() {
            c["acts"] = json!([]);
        }
        let list = c["acts"].as_array_mut().expect("刚放好");
        if id.is_empty() || list.iter().any(|x| x["id"] == id.as_str()) || list.iter().filter(|x| x["by"] == a["by"]).count() >= 4 {
            continue;
        }
        list.push(a);
        match put(v, c) {
            None => n += 1,
            Some(why) => no.push(format!("acts {id}：{why}")),
        }
    }
    let (ok, bad) = crate::scene::take(v, add);
    n += ok.len();
    for h in add["hooks"].as_array().into_iter().flatten().filter(|_| fresh) {
        let s = |k: &str| h[k].as_str().unwrap_or("").trim();
        let (id, cond, join) = (s("id"), s("cond"), s("join"));
        let what = format!("hooks {id}（{join} {cond}）");
        if cond.is_empty() || !matches!(join, "and" | "or") {
            continue;
        }
        let mut c = v.clone();
        let at = if s("node").is_empty() {
            c["endings"].as_array_mut().and_then(|a| a.iter_mut().find(|e| e["id"] == id))
        } else {
            c["nodes"].as_array_mut().and_then(|a| a.iter_mut().find(|x| x["id"] == s("node"))).and_then(|x| x["landings"].as_array_mut()?.iter_mut().find(|l| l["id"] == id))
        };
        let Some(at) = at else { continue };
        // 兜底的那个没有条件，接不上
        let Some(old) = at["when"].as_str().filter(|w| !w.is_empty()).map(String::from) else { continue };
        at["when"] = json!(format!("({old}) {join} ({cond})"));
        if crate::draft::problems(&c).is_empty() && crate::draft::score(&c) > crate::draft::score(v) + 4 {
            no.push(format!("{what}：接上之后别的结局走不到，或结局扎堆"));
            continue;
        }
        match put(v, c) {
            None => n += 1,
            Some(why) => no.push(format!("{what}：{why}")),
        }
    }
    no.extend(bad.into_iter().map(|(t, why)| format!("{t}：{why}")));
    (n, no)
}

/// 补到改一对人的亲疏真能改变故事为止。fresh：刚生成的稿子，可以动结局和结果的条件；作者自己的情景只加不改。
pub async fn weave(llm: &Llm, v: &mut Value, fresh: bool, log: &mut Vec<String>, say: Say<'_>, paper: &mut crate::ctx::Base) {
    let Some(sc) = parse(v) else { return };
    let mut ps = pulls(&sc);
    let first = bonds(&ps);
    let mut back: Vec<String> = Vec::new();
    for round in 1..=5 {
        let now = bonds(&ps);
        if now >= AIM || (now >= PULL && round > 4) {
            break;
        }
        say(&format!("让人物之间的关系牵动故事{}", if round > 1 { format!("（第 {round} 次）") } else { String::new() }));
        let seen: Vec<String> = ps.iter().take(8).map(|p| format!("- {}", p.say())).collect();
        let q = format!(
            "{}\n{}\n\n上面是写好的情景。程序用几百局对照模拟量过，只改一个条件时故事变多少：\n{}\n改两个人的亲疏对故事的影响还不够（至少要有一对人达到 {AIM:.0} 个百分点）。挑一对最有戏的人，让他们处得好不好真的影响某个关键场面的结果，最好也影响结局。\n{FORMAT}{}\n\n输出 {{\"acts\": [...], \"nodes\": {{节点id: {{\"add\": [{{\"when\", \"by\", \"scope\", \"text\", \"fits\", \"effects\", \"landing\"}}]}}}}, \"hooks\": [{{\"node\": 节点id（接结局时不写）, \"id\": 落地状态或结局的 id, \"join\": \"and 或 or\", \"cond\": 条件}}]}}，用不上的留空。{}",
            paper.show(v),
            crate::draft::PRO_FORMAT,
            seen.join("\n"),
            if back.is_empty() { String::new() } else { format!("\n\n上一次的结果：\n{}", back.join("\n")) },
            if fresh { "" } else { "这是作者自己的情景，hooks 留空。" },
        );
        let add = match llm.json_again(&crate::draft::system(&crate::draft::Kind::of(v)), &q, 5000, Duration::from_secs(180)).await {
            Ok(a) => a,
            Err(e) => {
                log.push(format!("人物关系这一步没跑成：{e}"));
                break;
            }
        };
        let was: Vec<(String, String)> = texts(v);
        let mut c = v.clone();
        let (n, mut no) = take(&mut c, &add, fresh);
        // 新写的场面照样要轮得到、不独自决定结局，文字也要读一遍
        let new: Vec<(String, String)> = texts(&c).into_iter().filter(|x| !was.contains(x)).collect();
        let mut keep = Vec::new();
        for (node, text) in new {
            match parse(&c).and_then(|s| crate::scene::fault_pro(&s, &node, crate::scene::find(&s, &node, &text)?)) {
                Some(why) => {
                    crate::scene::pull(&mut c, &node, &text);
                    no.push(format!("{node}：{text}：{why}"));
                }
                None => keep.push((node, text)),
            }
        }
        if let (Some(s), false) = (parse(&c), keep.is_empty()) {
            for (k, why) in crate::scene::read(llm, &s, &keep).await.unwrap_or_default() {
                if let Some((node, text)) = keep.get(k) {
                    crate::scene::pull(&mut c, node, text);
                    no.push(format!("{node}：{text}：{why}"));
                }
            }
        }
        // 牵动得大的改法常常一时让结局失衡：程序先分一分，再看行不行
        if fresh && n > 0 && parse(&c).is_some_and(|s| !healthy(&s)) {
            crate::draft::spread(&mut c, true, log);
        }
        let Some(s) = parse(&c).filter(|_| n > 0) else {
            back = no;
            continue;
        };
        let loose: Vec<String> = unset(&s).into_iter().filter(|m| !parse(v).is_some_and(|o| unset(&o).contains(m))).collect();
        if !loose.is_empty() {
            log.push(format!("人物关系第 {round} 次：有标记没人设置，整批退回"));
            back = loose.into_iter().chain(no.into_iter().take(6)).collect();
            continue;
        }
        let after = pulls(&s);
        let good = bonds(&after) >= now + 3.0;
        let well = healthy(&s) && crate::draft::score(&c) <= crate::draft::score(v) + 6;
        back = vec![format!("放进去 {n} 件，影响最大的一对：{}", after.iter().find(|p| p.factor.starts_with("bond:")).map(Pull::say).unwrap_or_default())];
        if good && well {
            *v = c;
            ps = after;
        } else {
            back.push(if good { "可是有结局走不到或扎堆了，整批退回".into() } else { "没有变强，整批退回，换一种写法".into() });
        }
        log.push(format!("人物关系第 {round} 次：{}", back.join("；")));
        back.extend(no.into_iter().take(8));
    }
    let now = bonds(&ps);
    let top = ps.iter().find(|p| p.factor.starts_with("bond:")).map(Pull::say).unwrap_or_default();
    log.push(if now >= PULL { format!("人物关系牵动得了故事：{top}") } else { format!("人物关系对故事的影响还小（{first:.0} → {now:.0}）：{top}") });
}

fn texts(v: &Value) -> Vec<(String, String)> {
    parse(v).iter().flat_map(|s| s.nodes.iter().flat_map(|n| n.presentations.iter().map(|p| (n.id.clone(), p.text.clone())).collect::<Vec<_>>()).collect::<Vec<_>>()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_nobody_sets_are_dropped_from_conditions() {
        let mut v = lights();
        v["endings"][1]["when"] = json!("rel.A.trust >= 1 and not flag.ghost or flag.ghost and rel.C.trust >= 1 or rel.B.trust >= 1");
        v["endings"][0]["when"] = json!("flag.ghost");
        crate::draft::unhang(&mut v, &mut Vec::new());
        assert_eq!(v["endings"][1]["when"], "rel.A.trust >= 1 or rel.B.trust >= 1");
        assert_eq!(v["endings"][0]["when"], "flag.ghost", "整句都靠它的留给作者");
        let mut n = json!({ "bring": { "effects": null, "text": "x" } });
        crate::draft::normalize(&mut n);
        assert_eq!(n, json!({ "bring": { "text": "x" } }));
    }

    #[test]
    fn english_quotes_become_chinese_ones() {
        let mut v = json!({ "a": "他说：'别慌。'", "when": "rel.A.trust >= 1", "b": "it's" });
        crate::draft::quotes(&mut v);
        assert_eq!(v, json!({ "a": "他说：“别慌。”", "when": "rel.A.trust >= 1", "b": "it's" }));
    }

    #[test]
    fn storylets_nobody_can_reach_are_pruned() {
        let mut v = lights();
        let n = v["storylets"].as_array().unwrap().len();
        let mut dead = v["storylets"][0].clone();
        dead["id"] = json!("never_here");
        dead["when"] = json!("rel.A.trust >= 1 and rel.A.trust <= 0");
        v["storylets"].as_array_mut().unwrap().push(dead);
        crate::draft::prune(&mut v, &mut Vec::new());
        let left = v["storylets"].as_array().unwrap();
        assert!(!left.iter().any(|x| x["id"] == "never_here"));
        assert!(left.len() >= n - 2, "碰得到的都留着");
    }

    fn lights() -> Value {
        serde_json::to_value(crate::scenario::load_file(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/lights_out.yaml")).unwrap()).unwrap()
    }

    #[test]
    fn a_bond_that_matters_is_measured() {
        let mut v = lights();
        let before = bonds(&pulls(&parse(&v).unwrap()));
        let id = v["endings"][1]["id"].clone();
        let (n, no) = take(&mut v, &json!({ "hooks": [{ "id": id, "join": "and", "cond": "bond.A.B >= 0" }] }), false);
        assert_eq!((n, no.len()), (0, 0), "作者的情景不改条件");
        let w = v["endings"][1]["when"].as_str().unwrap().to_string();
        v["endings"][1]["when"] = json!(format!("({w}) and bond.A.B >= 1"));
        let ps = pulls(&parse(&v).unwrap());
        assert!(bonds(&ps) > before + 5.0, "{before} → {:?}", ps.first());
    }

    #[test]
    fn broken_pieces_are_refused_one_by_one() {
        let mut v = lights();
        let (n, no) = take(&mut v, &json!({ "acts": [
            { "id": "w_ok", "by": "A", "label": "把耳机放到桌边", "when": "bond.A.B >= 1", "effects": [{ "flag": "w_near" }] },
            { "id": "w_bad", "by": "A", "label": "x", "when": "bond.A.ZZ >= 1", "effects": [] }
        ] }), true);
        assert_eq!(n, 1, "{no:?}");
        assert!(no.iter().any(|m| m.contains("w_bad")));
    }
}
