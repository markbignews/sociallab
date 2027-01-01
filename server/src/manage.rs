//! 老师管理自己的班级：建班、加学生、重设密码、让学生重新开始、移出。
//! 老师账号由命令行 admin 建立。初始密码只在生成时返回一次，学生第一次登录必须改掉。

use crate::api::{fail, internal, owned_class, rejected, App, User};
use crate::store::{self, Class};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_STUDENTS: usize = 100;
pub const MIN_PW: usize = 6;

/// 去掉容易看错的 l、o、0、1，正好 32 个字符，取余没有偏差。
const ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

fn random_code(len: usize) -> String {
    // UUID 第 7、9 字节含固定位，只用前 6 个
    let mut out = String::new();
    while out.len() < len {
        for b in &uuid::Uuid::new_v4().as_bytes()[..6] {
            out.push(ALPHABET[(*b % 32) as usize] as char);
        }
    }
    out.truncate(len);
    out
}

fn clean(s: &str, max: usize) -> Option<String> {
    let s = s.trim();
    (!s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)).then(|| s.to_string())
}

#[derive(Deserialize)]
pub struct ClassReq {
    name: String,
    scenario: String,
    tier: String,
}

#[allow(clippy::result_large_err)]
fn check_class(app: &App, req: &ClassReq) -> Result<String, Response> {
    let name = clean(&req.name, 30).ok_or_else(|| rejected("班级名称要填，最多 30 个字"))?;
    if !app.scenarios.get(&req.scenario).is_some_and(|s| app.allows(s)) {
        return Err(rejected("没有这个情景"));
    }
    match req.tier.as_str() {
        "lite" | "pro" => Ok(name),
        "standard" if app.llm.is_some() => Ok(name),
        "standard" => Err(rejected("没有配置模型密钥，Standard 用不了")),
        _ => Err(rejected("没有这个版本")),
    }
}

/// 建班和改班级时可选的情景与版本。
pub async fn options(State(app): State<App>, User(a): User) -> Response {
    if a.role != "teacher" {
        return fail(StatusCode::FORBIDDEN, "只有老师账号可以管理班级");
    }
    let scenarios: Vec<Value> = app.scenarios.values().filter(|s| app.allows(s)).map(|s| json!({ "id": s.id, "title": s.title })).collect();
    Json(json!({ "scenarios": scenarios, "llm": app.llm.is_some() })).into_response()
}

pub async fn create_class(State(app): State<App>, User(a): User, Json(req): Json<ClassReq>) -> Response {
    if a.role != "teacher" {
        return fail(StatusCode::FORBIDDEN, "只有老师账号可以管理班级");
    }
    let name = match check_class(&app, &req) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let _guard = app.lock.lock().await;
    let id = loop {
        let id = random_code(5);
        match app.store.class(&id).await {
            Ok(None) => break id,
            Ok(Some(_)) => continue,
            Err(e) => return internal(e),
        }
    };
    let c = Class { id: id.clone(), name, scenario_id: req.scenario, teacher: a.id, review_layer: 0, tier: req.tier };
    match app.store.put_class(&c).await {
        Ok(()) => Json(json!({ "status": "ok", "id": id })).into_response(),
        Err(e) => internal(e),
    }
}

/// 改名随时可以；有人开始后不能再换情景和版本。
pub async fn update_class(State(app): State<App>, User(a): User, Path(id): Path<String>, Json(req): Json<ClassReq>) -> Response {
    let _guard = app.lock.lock().await;
    let mut class = match owned_class(&app, &a, &id).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let changed = class.scenario_id != req.scenario || class.tier != req.tier;
    if changed {
        match app.store.class_started(&id).await {
            Ok(true) => return rejected("已经有同学开始了，不能再换情景或版本。可以新建一个班级。"),
            Ok(false) => {}
            Err(e) => return internal(e),
        }
        if let Err(r) = check_class(&app, &req) {
            return r;
        }
    }
    let Some(name) = clean(&req.name, 30) else { return rejected("班级名称要填，最多 30 个字") };
    class.name = name;
    class.scenario_id = req.scenario;
    class.tier = req.tier;
    match app.store.put_class(&class).await {
        Ok(()) => Json(json!({ "status": "ok" })).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Deserialize)]
pub struct AddReq {
    names: Vec<String>,
}

pub async fn add_students(State(app): State<App>, User(a): User, Path(id): Path<String>, Json(req): Json<AddReq>) -> Response {
    if let Err(r) = owned_class(&app, &a, &id).await {
        return r;
    }
    let mut names = Vec::new();
    for n in req.names.iter().filter(|n| !n.trim().is_empty()) {
        match clean(n, 20) {
            Some(n) => names.push(n),
            None => return rejected(format!("“{}…”太长了，每行写一个名字，最多 20 个字", n.trim().chars().take(12).collect::<String>())),
        }
    }
    if names.is_empty() {
        return rejected("每行写一个名字");
    }
    if names.len() > MAX_STUDENTS {
        return rejected(format!("一个班最多 {MAX_STUDENTS} 人"));
    }
    // 哈希很慢，放到别的线程，也不占着写锁
    let made = tokio::task::spawn_blocking(move || {
        names
            .into_iter()
            .map(|n| {
                let pw = random_code(8);
                store::hash_pw(&pw).map(|h| (n, pw, h))
            })
            .collect::<anyhow::Result<Vec<_>>>()
    })
    .await;
    let made = match made {
        Ok(Ok(m)) => m,
        Ok(Err(e)) => return internal(e),
        Err(e) => return internal(e),
    };
    let _guard = app.lock.lock().await;
    match app.store.members(&id).await {
        Ok(m) if m.len() + made.len() > MAX_STUDENTS => return rejected(format!("一个班最多 {MAX_STUDENTS} 人")),
        Ok(_) => {}
        Err(e) => return internal(e),
    }
    let rows: Vec<(String, String)> = made.iter().map(|(n, _, h)| (n.clone(), h.clone())).collect();
    match app.store.add_students(&id, &rows).await {
        Ok(ids) => {
            let out: Vec<Value> = ids.iter().zip(&made).map(|(id, (n, pw, _))| json!({ "account": id, "name": n, "password": pw })).collect();
            Json(json!({ "status": "ok", "students": out })).into_response()
        }
        Err(e) => internal(e),
    }
}

/// 老师名下某个班里的学生：返回（是否走完，情景是否已更新）。
async fn member(app: &App, a: &crate::store::Account, id: &str, acc: &str) -> Result<(bool, bool), Response> {
    let class = owned_class(app, a, id).await?;
    let m = app.store.members(id).await.map_err(internal)?.into_iter().find(|m| m.account == acc);
    let Some(m) = m else { return Err(fail(StatusCode::NOT_FOUND, "班里没有这个学生")) };
    let stale = m.version.is_some_and(|v| app.scenarios.get(&class.scenario_id).is_some_and(|s| s.version != v));
    Ok((m.world.is_some_and(|w| w.chapter_done), stale))
}

pub async fn reset_password(State(app): State<App>, User(a): User, Path((id, acc)): Path<(String, String)>) -> Response {
    if let Err(r) = member(&app, &a, &id, &acc).await {
        return r;
    }
    let pw = random_code(8);
    let p = pw.clone();
    let hash = match tokio::task::spawn_blocking(move || store::hash_pw(&p)).await {
        Ok(Ok(h)) => h,
        Ok(Err(e)) => return internal(e),
        Err(e) => return internal(e),
    };
    match app.store.set_pw(&acc, &hash, true, None).await {
        Ok(()) => Json(json!({ "status": "ok", "account": acc, "password": pw })).into_response(),
        Err(e) => internal(e),
    }
}

// 走完的同学不能重开或移出：人数一减，前后两张全班图对比就能看出他走了哪条路。

pub async fn restart_student(State(app): State<App>, User(a): User, Path((id, acc)): Path<(String, String)>) -> Response {
    let _guard = app.lock.lock().await;
    match member(&app, &a, &id, &acc).await {
        Ok((true, false)) => return rejected("这位同学已经走完，不能重新开始"),
        Ok(_) => {}
        Err(r) => return r,
    }
    match app.store.retire_session(&acc, &id).await {
        Ok(true) => Json(json!({ "status": "ok" })).into_response(),
        Ok(false) => rejected("这位同学还没有开始"),
        Err(e) => internal(e),
    }
}

pub async fn remove_student(State(app): State<App>, User(a): User, Path((id, acc)): Path<(String, String)>) -> Response {
    let _guard = app.lock.lock().await;
    match member(&app, &a, &id, &acc).await {
        Ok((true, _)) => return rejected("这位同学已经走完，不能移出"),
        Ok(_) => {}
        Err(r) => return r,
    }
    match app.store.leave_class(&acc).await {
        Ok(()) => Json(json!({ "status": "ok" })).into_response(),
        Err(e) => internal(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_readable_and_differ() {
        let (a, b) = (random_code(8), random_code(8));
        assert_eq!(a.len(), 8);
        assert_ne!(a, b);
        assert!(a.bytes().all(|c| ALPHABET.contains(&c)));
        assert!(clean("  林一 ", 20).as_deref() == Some("林一") && clean(" ", 20).is_none() && clean("a\tb", 20).is_none());
    }
}
