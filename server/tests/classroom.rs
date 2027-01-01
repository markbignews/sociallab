//! 课堂模式从建班到课后题汇总，整段走一遍（真的起服务、走 HTTP，不用模型）。

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use yuyu_server::store::{hash_pw, Account, Store};
use yuyu_server::{api, scenario};

struct Client {
    base: String,
    http: reqwest::Client,
    cookie: String,
}

impl Client {
    fn new(base: &str) -> Self {
        Self { base: base.into(), http: reqwest::Client::builder().no_proxy().build().unwrap(), cookie: String::new() }
    }
    async fn send(&mut self, path: &str, body: Option<Value>) -> (u16, Value) {
        let url = format!("{}{path}", self.base);
        let r = match body {
            Some(b) => self.http.post(url).json(&b),
            None => self.http.get(url),
        };
        let r = r.header("cookie", &self.cookie).send().await.unwrap();
        if let Some(c) = r.headers().get("set-cookie") {
            self.cookie = c.to_str().unwrap().split(';').next().unwrap().into();
        }
        let code = r.status().as_u16();
        (code, r.json().await.unwrap_or(Value::Null))
    }
    async fn get(&mut self, path: &str) -> Value {
        self.send(path, None).await.1
    }
    async fn post(&mut self, path: &str, body: Value) -> Value {
        self.send(path, Some(body)).await.1
    }
    async fn login(base: &str, acc: &str, pw: &str) -> (Self, Value) {
        let mut c = Self::new(base);
        let r = c.post("/api/login", json!({ "account": acc, "password": pw })).await;
        (c, r)
    }
}

async fn serve(classroom: bool) -> (String, String) {
    let db = std::env::temp_dir().join(format!("yuyu-test-{}.db", uuid::Uuid::new_v4().simple()));
    let url = format!("sqlite:{}", db.display());
    let store = Store::open(&url).await.unwrap();
    for t in ["t1", "t2"] {
        store.put_account(&Account { id: t.into(), name: "老师".into(), role: "teacher".into(), class_id: None }, &hash_pw("teacher-pw").unwrap()).await.unwrap();
    }
    let mut scenarios = BTreeMap::new();
    for s in ["grad_trip", "campus_fair"] {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../scenarios/{s}.yaml"));
        scenarios.insert(s.to_string(), Arc::new(scenario::load_file(&p).unwrap()));
    }
    let app = Arc::new(api::Inner { store, scenarios, lock: Default::default(), llm: None, talks: Default::default(), min_group: 5, classroom, topics: vec![], fixed: false });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, api::router(app)).await.unwrap() });
    (base, db.display().to_string())
}

fn answers(qs: &Value) -> Value {
    json!(qs.as_array().unwrap().iter().map(|q| (q["id"].as_str().unwrap().to_string(), q["options"][0]["id"].clone())).collect::<BTreeMap<_, _>>())
}

/// 走完整章；who 决定找谁聊，让几局不完全一样。
async fn play_through(c: &mut Client, who: usize) {
    let units = c.post("/api/play", json!({})).await["intro"]["units"].as_u64().unwrap();
    for u in 0..units {
        for i in 0..6 {
            let target = ["A", "B", "C", "D"][(who + i) % 4];
            c.post("/api/play/actions", json!({ "request_id": format!("{u}-{i}"), "card": "talk", "target": target })).await;
        }
        let r = c.post("/api/play/finish", json!({})).await;
        assert_eq!(r["status"], "ok", "{r}");
    }
}

#[tokio::test]
async fn a_whole_class_from_setup_to_summary() {
    let (base, db) = serve(true).await;
    let (mut t, r) = Client::login(&base, "t1", "teacher-pw").await;
    assert_eq!((r["role"].as_str(), r["must_change"].as_bool()), (Some("teacher"), Some(false)));

    // 建班、加学生
    let bad = t.post("/api/teacher/classes", json!({ "name": "一班", "scenario": "grad_trip", "tier": "standard" })).await;
    assert_eq!(bad["status"], "rejected", "没有模型时不能选 Standard");
    let cid = t.post("/api/teacher/classes", json!({ "name": "一班", "scenario": "campus_fair", "tier": "lite" })).await["id"].as_str().unwrap().to_string();
    let p = format!("/api/teacher/classes/{cid}");
    assert_eq!(t.post(&format!("{p}/settings"), json!({ "name": "高一一班", "scenario": "grad_trip", "tier": "lite" })).await["status"], "ok");
    let made = t.post(&format!("{p}/students"), json!({ "names": ["甲", "乙", " ", "丙", "丁", "戊", "己", "庚"] })).await;
    let list = made["students"].as_array().unwrap().clone();
    assert_eq!(list.len(), 7, "空行不算");

    // 别的老师、学生都碰不到这个班
    let (mut t2, _) = Client::login(&base, "t2", "teacher-pw").await;
    assert_eq!(t2.send(&p, None).await.0, 404);
    for (path, body) in [("settings", json!({ "name": "x", "scenario": "grad_trip", "tier": "lite" })), ("students", json!({ "names": ["x"] })), (&format!("students/{}/password", list[0]["account"].as_str().unwrap()), json!({}))] {
        assert_eq!(t2.send(&format!("{p}/{path}"), Some(body)).await.0, 404, "{path}");
    }
    assert_eq!(t2.get("/api/teacher/classes").await.as_array().unwrap().len(), 0);

    // 学生：初始密码只能用来改密码
    let mut kids = vec![];
    for s in &list[..6] {
        let (acc, pw) = (s["account"].as_str().unwrap(), s["password"].as_str().unwrap());
        let (mut c, r) = Client::login(&base, acc, pw).await;
        assert_eq!(r["must_change"], true);
        assert_eq!(c.send("/api/play", Some(json!({}))).await.0, 403);
        assert_eq!(c.post("/api/password", json!({ "old": "wrong", "new": "my-own-pw" })).await["status"], "rejected");
        assert_eq!(c.post("/api/password", json!({ "old": pw, "new": pw })).await["status"], "rejected");
        assert_eq!(c.post("/api/password", json!({ "old": pw, "new": "my-own-pw" })).await["status"], "ok");
        assert_eq!(Client::login(&base, acc, pw).await.1["status"], "error", "初始密码作废");
        assert_eq!(c.send("/api/teacher/options", None).await.0, 403);
        assert_eq!(c.send(&p, None).await.0, 403);
        kids.push(c);
    }

    // 课前题
    for c in &mut kids {
        let qs = c.post("/api/play", json!({})).await["survey"]["questions"].clone();
        assert_eq!(c.post("/api/play/survey", json!({ "phase": "pre", "answers": answers(&qs) })).await["status"], "ok");
        assert_eq!(c.post("/api/play/survey", json!({ "phase": "pre", "answers": answers(&qs) })).await["status"], "rejected", "只能答一次");
        assert_eq!(c.post("/api/play/survey", json!({ "phase": "post", "answers": answers(&qs) })).await["status"], "rejected", "还没到课后");
    }

    // 有人开始后：能改名，不能换情景；没走完的能重新开始
    assert_eq!(t.post(&format!("{p}/settings"), json!({ "name": "高一一班", "scenario": "campus_fair", "tier": "lite" })).await["status"], "rejected");
    assert_eq!(t.post(&format!("{p}/settings"), json!({ "name": "一班", "scenario": "grad_trip", "tier": "lite" })).await["status"], "ok");
    let acc = |i: usize| list[i]["account"].as_str().unwrap().to_string();
    kids[0].post("/api/play/actions", json!({ "request_id": "x", "card": "observe" })).await;
    let before = kids[0].post("/api/play", json!({})).await["view"]["ap"].clone();
    assert_eq!(t.post(&format!("{p}/students/{}/restart", acc(0)), json!({})).await["status"], "ok");
    let again = kids[0].post("/api/play", json!({})).await;
    assert_ne!(again["view"]["ap"], before, "从头开始");
    assert!(again["survey"].is_null(), "课前题不再问第二次");

    // 五个人走完之前不显示全班图
    for (i, c) in kids.iter_mut().enumerate() {
        if i == 4 {
            let b = t.get(&p).await;
            assert_eq!(b["done"], 4);
            assert!(b["paths"].is_null() && b["flow"].is_null());
        }
        play_through(c, i).await;
    }
    let b = t.get(&p).await;
    assert_eq!(b["done"], 6);
    assert!(b["flow"].is_object() && b["paths"].is_object());
    assert_eq!(b["students"][6]["state"], "not_started");
    // 老师看到的每个学生只有这几样
    for s in b["students"].as_array().unwrap() {
        assert!(s.as_object().unwrap().keys().all(|k| ["account", "name", "state", "unit"].contains(&k.as_str())), "{s}");
    }
    // 走完的不能重开或移出，不然对比前后两张图能认出人
    for act in ["restart", "remove"] {
        assert_eq!(t.post(&format!("{p}/students/{}/{act}", acc(0)), json!({})).await["status"], "rejected");
    }

    // 复盘：老师开到哪层，学生看到哪层；学生自己开不了
    assert_eq!(kids[0].send("/api/play/review/next", Some(json!({}))).await.0, 404);
    let layers = b["layers"].as_array().unwrap().len() as u64;
    for l in 1..=layers {
        assert_eq!(t.post(&format!("{p}/review/next"), json!({})).await["review_layer"], l);
        for c in &mut kids {
            assert_eq!(c.get("/api/play/review").await["layer"], l);
        }
    }
    assert_eq!(t.post(&format!("{p}/review/next"), json!({})).await["status"], "rejected");

    // 课后题与汇总
    for (i, c) in kids.iter_mut().enumerate() {
        if i == 4 {
            assert!(t.get(&p).await["survey"]["questions"][0]["options"][0]["post"].is_null(), "不到五人不给比例");
        }
        let s = c.get("/api/play/review").await["survey"].clone();
        assert_eq!(s["done"], false);
        assert_eq!(c.post("/api/play/survey", json!({ "phase": "post", "answers": answers(&s["questions"]) })).await["status"], "ok");
    }
    let s = t.get(&p).await["survey"].clone();
    assert_eq!((s["pre_n"].as_u64(), s["post_n"].as_u64()), (Some(6), Some(6)));
    for q in s["questions"].as_array().unwrap() {
        assert_eq!((q["options"][0]["pre"].as_u64(), q["options"][0]["post"].as_u64()), (Some(100), Some(100)));
    }

    // 重设密码：旧登录马上失效，进度还在
    let r = t.post(&format!("{p}/students/{}/password", acc(1)), json!({})).await;
    assert_eq!(kids[1].send("/api/me", None).await.0, 401);
    let (mut c, _) = Client::login(&base, &acc(1), r["password"].as_str().unwrap()).await;
    c.post("/api/password", json!({ "old": r["password"], "new": "another-pw" })).await;
    assert_eq!(c.get("/api/play/review").await["layer"], layers);

    // 没开始的可以移出；再加人不会撞账号
    assert_eq!(t.post(&format!("{p}/students/{}/remove", acc(6)), json!({})).await["status"], "ok");
    let more = t.post(&format!("{p}/students"), json!({ "names": ["辛"] })).await;
    assert_ne!(more["students"][0]["account"], list[6]["account"]);
    assert_eq!(t.get(&p).await["students"].as_array().unwrap().len(), 7);
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{db}{ext}"));
    }
}

#[tokio::test]
async fn classroom_is_absent_when_switched_off() {
    let (base, db) = serve(false).await;
    let mut c = Client::new(&base);
    for p in ["/api/teacher/classes", "/api/teacher/options"] {
        assert_eq!(c.send(p, None).await.0, 404, "{p}");
    }
    for p in ["/api/login", "/api/password", "/api/teacher/classes", "/api/play/survey"] {
        assert_eq!(c.send(p, Some(json!({}))).await.0, 404, "{p}");
    }
    assert_eq!(c.send("/api/solo", None).await.0, 200);
    let _ = std::fs::remove_file(db);
}
