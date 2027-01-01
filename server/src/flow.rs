//! 复盘课的分支流程图：每节课的关键节点各有几种走向，最后是结局。
//!
//! 每个格子标出“我走过”“全班有人走过”；连线分三种：我的路、全班走过的路、按模拟走得通但没人走的路。
//! 全班部分沿用老师端的规则：走完全章的人数达到最小人数才显示，而且只说“有人走过”，不给人数和比例。

use crate::engine::World;
use crate::scenario::Scenario;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

/// 一局走过的格子：每个关键节点的走向，最后是结局。没发生的节点跳过。
pub fn route(sc: &Scenario, w: &World) -> Vec<String> {
    let mut out: Vec<String> = sc
        .nodes
        .iter()
        .filter_map(|n| w.nodes.get(&n.id).and_then(|s| s.landing.as_ref()).map(|l| key_l(&n.id, l)))
        .collect();
    if let Some(e) = &w.ending {
        out.push(key_e(e));
    }
    out
}

fn key_l(node: &str, landing: &str) -> String {
    format!("n:{node}:{landing}")
}
fn key_e(ending: &str) -> String {
    format!("e:{ending}")
}

fn edges(route: &[String]) -> impl Iterator<Item = (String, String)> + '_ {
    route.windows(2).map(|p| (p[0].clone(), p[1].clone()))
}

/// 按模拟走得通的连线。同一份情景内容只算一次（试玩时内容会变，所以按内容而不是按 id 缓存）。
pub fn possible(sc: &Scenario) -> Arc<BTreeSet<(String, String)>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<BTreeSet<(String, String)>>>>> = OnceLock::new();
    let h = {
        use std::hash::{Hash, Hasher};
        let mut s = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(sc).unwrap_or_default().hash(&mut s);
        s.finish()
    };
    let cache = CACHE.get_or_init(Default::default);
    if let Some(x) = cache.lock().unwrap().get(&h) {
        return x.clone();
    }
    let mut set = BTreeSet::new();
    for (k, style) in crate::sim::Style::ALL.into_iter().enumerate() {
        let mut rng = crate::sim::Rng::new(97 + k as u64 * 7919);
        for _ in 0..150 {
            let r = crate::sim::run_once(sc, style, &mut rng);
            let mut route: Vec<String> = sc.nodes.iter().filter_map(|n| r.landings.get(&n.id).map(|(l, _)| key_l(&n.id, l))).collect();
            route.push(key_e(&r.ending));
            set.extend(edges(&route));
        }
    }
    let x = Arc::new(set);
    cache.lock().unwrap().insert(h, x.clone());
    x
}

/// mine：这位学生自己的一局（老师端为 None）；class：全班走完全章的局，人数不够时为 None。
pub fn build(sc: &Scenario, mine: Option<&World>, class: Option<&[&World]>) -> Value {
    let my_route = mine.map(|w| route(sc, w)).unwrap_or_default();
    let my_cells: BTreeSet<&String> = my_route.iter().collect();
    let my_edges: BTreeSet<(String, String)> = edges(&my_route).collect();
    let mut class_cells = BTreeSet::new();
    let mut class_edges = BTreeSet::new();
    for w in class.unwrap_or(&[]) {
        let r = route(sc, w);
        class_edges.extend(edges(&r));
        class_cells.extend(r);
    }
    let poss = possible(sc);

    let mut columns: Vec<Value> = sc
        .nodes
        .iter()
        .map(|n| {
            let mine_unit = mine.and_then(|w| w.nodes.get(&n.id)).map(|s| s.unit);
            json!({
                "title": format!("第 {} 节课", mine_unit.unwrap_or(n.window.first().copied().unwrap_or(1))),
                "items": n.landings.iter().map(|l| {
                    let k = key_l(&n.id, &l.id);
                    let me = my_cells.contains(&k);
                    json!({
                        "key": k, "label": l.label, "mine": me, "class": class_cells.contains(&k),
                        // 自己走到的那一格附上给学生看的叙事句
                        "recap": if me { l.recap.clone() } else { None },
                    })
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    columns.push(json!({
        "title": "结局",
        "items": sc.endings.iter().map(|e| {
            let k = key_e(&e.id);
            json!({ "key": k, "label": e.label, "mine": my_cells.contains(&k), "class": class_cells.contains(&k), "recap": Value::Null })
        }).collect::<Vec<_>>(),
    }));

    let all: BTreeSet<&(String, String)> = poss.iter().chain(class_edges.iter()).chain(my_edges.iter()).collect();
    let edges: Vec<Value> = all
        .into_iter()
        .map(|e| json!({ "from": e.0, "to": e.1, "mine": my_edges.contains(e), "class": class_edges.contains(e) }))
        .collect();
    json!({ "columns": columns, "edges": edges, "class_shown": class.is_some() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{apply_action, finish_unit, new_world, ActionReq};

    #[test]
    fn my_route_is_marked_and_connected() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let sc = crate::scenario::load_file(&p).unwrap();
        let (mut w, _) = new_world(&sc);
        let _ = apply_action(&sc, &mut w, &ActionReq { card: "ask_private".into(), target: Some("B".into()), to: None, promise: None });
        while !w.chapter_done {
            finish_unit(&sc, &mut w).unwrap();
        }
        let r = route(&sc, &w);
        assert_eq!(r.len(), sc.nodes.len() + 1, "每个节点都会发生（保底），最后是结局");
        let v = build(&sc, Some(&w), None);
        let mine: Vec<&str> = v["columns"].as_array().unwrap().iter().flat_map(|c| c["items"].as_array().unwrap()).filter(|i| i["mine"] == true).map(|i| i["key"].as_str().unwrap()).collect();
        assert_eq!(mine, r.iter().map(String::as_str).collect::<Vec<_>>());
        let my_edges = v["edges"].as_array().unwrap().iter().filter(|e| e["mine"] == true).count();
        assert_eq!(my_edges, r.len() - 1);
        assert!(v["edges"].as_array().unwrap().iter().all(|e| e["class"] == false), "没有全班数据时不标全班");
        assert_eq!(v["class_shown"], false);
        // 自己没走到的格子不给叙事句
        assert!(v["columns"][0]["items"].as_array().unwrap().iter().all(|i| i["mine"] == true || i["recap"].is_null()));
    }
}
