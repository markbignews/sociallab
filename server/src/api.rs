//! HTTP 接口。账号由学校分配；学生只能操作自己的会话，老师只能看自己班级的进度与匿名汇总。
//! 同一时间只处理一个写请求（首版串行，够用再优化）。

use crate::classify::{self, Classified};
use crate::engine::{self, ActionReq, Event, World, LAYER_TITLES, PLAYER, REVIEW_LAYERS};
use crate::director;
use crate::gen;
use crate::whatif;
use crate::llm::Llm;
use crate::scenario::Scenario;
use crate::store::{self, Account, Class, Store};
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::{header, request::Parts, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct Inner {
    pub store: Store,
    pub scenarios: BTreeMap<String, Arc<Scenario>>,
    pub lock: Mutex<()>,
    /// 模型；没有配置密钥时为 None：自由输入关闭，单元生成用作者预写内容。
    pub llm: Option<Arc<Llm>>,
    /// 导演和人物各自的连续对话，只为省钱，丢了不影响存档。
    pub talks: crate::ctx::Talks,
    /// 全班推演图的最小人数：走完全章的人数不到这个数时不显示。
    pub min_group: usize,
    /// 课堂功能（学校账号登录、班级、老师端、安全提醒看板、课前课后题）。
    /// 默认关闭：打开页面选情景就能玩，复盘课由玩家自己逐层打开。代码保留，设 YUYU_CLASSROOM=1 恢复。
    pub classroom: bool,
    /// 学校允许出现的敏感题材（恋爱、性教育）。默认都不允许：带这些题材的故事不列出，也进不去。
    pub topics: Vec<crate::scenario::Topic>,
    /// 新开的 Pro 局人物是否固定（按规则反应、文字用作者原文）。做实验要条件一致时打开。
    pub fixed: bool,
}

impl Inner {
    pub fn allows(&self, sc: &Scenario) -> bool {
        sc.topics.iter().all(|t| self.topics.contains(t))
    }
}

/// 读学校的题材设置，例如 `romance,sex_ed`。写错的项报出来，不悄悄忽略。
pub fn read_topics(s: &str) -> Result<Vec<crate::scenario::Topic>, String> {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(|x| crate::scenario::Topic::parse(x).ok_or_else(|| format!("不认识的题材“{x}”：可以写 romance（恋爱）、sex_ed（性教育）"))).collect()
}

/// 单人模式下复盘课能打开到第几层（第 5 层是课后情景题，属于课堂功能）。
pub const SOLO_LAYERS: u32 = 4;

pub type App = Arc<Inner>;

pub fn router(app: App) -> Router {
    let r = Router::new()
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/play", post(enter))
        .route("/api/play/actions", post(act))
        .route("/api/play/finish", post(finish))
        .route("/api/play/report", get(get_report))
        .route("/api/play/replay", get(get_replay))
        .route("/api/play/review", get(get_review))
        .route("/api/play/whatif", get(whatif_options).post(whatif_run));
    // 课堂功能：关闭时这些接口不注册（代码保留）
    let r = if app.classroom {
        use crate::manage;
        r.route("/api/login", post(login))
            .route("/api/password", post(change_password))
            .route("/api/teacher/options", get(manage::options))
            .route("/api/teacher/classes/{id}/settings", post(manage::update_class))
            .route("/api/teacher/classes/{id}/students", post(manage::add_students))
            .route("/api/teacher/classes/{id}/students/{acc}/password", post(manage::reset_password))
            .route("/api/teacher/classes/{id}/students/{acc}/restart", post(manage::restart_student))
            .route("/api/teacher/classes/{id}/students/{acc}/remove", post(manage::remove_student))
            .route("/api/play/survey", post(submit_survey))
            .route("/api/teacher/classes", get(my_classes).post(crate::manage::create_class))
            .route("/api/teacher/classes/{id}", get(class_board))
            .route("/api/teacher/classes/{id}/review/next", post(class_next_layer))
            .route("/api/teacher/classes/{id}/alerts/{aid}/done", post(alert_done))
    } else {
        r.route("/api/solo", get(solo_info).post(solo_start)).route("/api/play/review/next", post(solo_next_layer))
    };
    r.with_state(app)
}

// ───────── 单人模式 ─────────
// 不用账号密码：浏览器第一次选情景时得到一个匿名身份（只存在本机数据库里）。
// 每个“身份 × 情景 × 版本”是一个只有自己的班级，复用课堂模式的会话与复盘机制。

fn solo_class_prefix(acc: &str, scenario: &str, tier: &str) -> String {
    format!("solo-{acc}-{scenario}-{tier}")
}

async fn cookie_account(app: &Inner, headers: &axum::http::HeaderMap) -> Option<Account> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    let t = raw.split(';').map(str::trim).find_map(|kv| kv.strip_prefix(&format!("{COOKIE}=")))?;
    app.store.token_account(t).await.ok().flatten()
}

async fn solo_info(State(app): State<App>, headers: axum::http::HeaderMap) -> Response {
    let me = cookie_account(&app, &headers).await;
    let current = match me.as_ref().and_then(|a| a.class_id.clone()) {
        Some(c) => app.store.class(&c).await.ok().flatten().map(|c| json!({ "scenario": c.scenario_id, "tier": c.tier })),
        None => None,
    };
    let scenarios: Vec<Value> = app
        .scenarios
        .values()
        .filter(|s| app.allows(s))
        .map(|s| json!({ "id": s.id, "title": s.title, "stage": s.stage, "conflict": s.conflict, "units": s.units, "roles": s.roles.len() }))
        .collect();
    Json(json!({ "scenarios": scenarios, "current": current, "llm": app.llm.is_some() })).into_response()
}

#[derive(Deserialize)]
struct SoloReq {
    scenario: String,
    tier: String,
    #[serde(default)]
    restart: bool,
}

async fn solo_start(State(app): State<App>, headers: axum::http::HeaderMap, Json(req): Json<SoloReq>) -> Response {
    let Some(sc) = app.scenarios.get(&req.scenario).filter(|s| app.allows(s)) else { return fail(StatusCode::NOT_FOUND, "没有这个情景") };
    let tier = match req.tier.as_str() {
        "standard" => "standard",
        "pro" => "pro",
        _ => "lite",
    };
    let _guard = app.lock.lock().await;
    let existing = cookie_account(&app, &headers).await.filter(|a| a.id.starts_with("p-"));
    let fresh_token = existing.is_none();
    let acc = existing.map(|a| a.id).unwrap_or_else(|| format!("p-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
    let prefix = solo_class_prefix(&acc, &sc.id, tier);
    // 同一情景和版本接着上次玩；restart 时换一个新的班级（旧的局保留在数据库里）
    let mut class_id = prefix.clone();
    let mut restart = req.restart;
    if !restart {
        if let Ok(Some((a, _))) = app.store.account_with_pw(&acc).await {
            if let Some(c) = a.class_id.filter(|c| c.starts_with(&prefix)) {
                // 情景改过版本，旧的一局接不上了：开新的一局，旧的留在数据库里
                if let Ok(Some(id)) = app.store.session_of(&acc, &c).await {
                    restart = app.store.load(&id).await.ok().flatten().is_some_and(|l| l.version != sc.version);
                }
            }
        }
    }
    if restart {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        class_id = format!("{prefix}-{ms}");
    } else if let Ok(Some((a, _))) = app.store.account_with_pw(&acc).await {
        if let Some(c) = a.class_id.filter(|c| c.starts_with(&prefix)) {
            class_id = c;
        }
    }
    if app.store.class(&class_id).await.ok().flatten().is_none() {
        let c = Class { id: class_id.clone(), name: sc.title.clone(), scenario_id: sc.id.clone(), teacher: String::new(), review_layer: 0, tier: tier.into() };
        if let Err(e) = app.store.put_class(&c).await {
            return internal(e);
        }
    }
    // 密码字段放一个不可能匹配的值：匿名身份只能靠浏览器里的令牌进入
    let a = Account { id: acc.clone(), name: "你".into(), role: "student".into(), class_id: Some(class_id) };
    if let Err(e) = app.store.put_account(&a, "!").await {
        return internal(e);
    }
    if !fresh_token {
        return Json(json!({ "status": "ok" })).into_response();
    }
    let token = match app.store.new_token(&acc).await {
        Ok(t) => t,
        Err(e) => return internal(e),
    };
    let cookie = format!("{COOKIE}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=31536000");
    ([(header::SET_COOKIE, cookie)], Json(json!({ "status": "ok" }))).into_response()
}

/// 单人模式：章末由玩家自己打开复盘课的下一层。
async fn solo_next_layer(State(app): State<App>, User(a): User) -> Response {
    let _guard = app.lock.lock().await;
    let Some(cid) = a.class_id.clone().filter(|c| c.starts_with("solo-")) else { return rejected("只有单人模式可以自己打开") };
    let id = match my_session(&app, &a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (_, w, _) = match load(&app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !w.chapter_done {
        return rejected("这一章还没有结束");
    }
    if w.review_layer >= SOLO_LAYERS {
        return rejected("复盘的各层都已经打开");
    }
    if let Err(e) = app.store.set_class_layer(&cid, w.review_layer + 1).await {
        return internal(e);
    }
    Json(json!({ "status": "ok", "review_layer": w.review_layer + 1 })).into_response()
}

pub(crate) fn fail(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(json!({ "status": "error", "message": msg.into() }))).into_response()
}

pub(crate) fn internal(e: impl std::fmt::Display) -> Response {
    fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

pub(crate) fn rejected(msg: impl ToString) -> Response {
    Json(json!({ "status": "rejected", "message": msg.to_string() })).into_response()
}

// ───────── 登录 ─────────

const COOKIE: &str = "yuyu_token";
static DUMMY_HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn token_of(parts: &Parts) -> Option<String> {
    token_in(parts.headers.get(header::COOKIE)?.to_str().ok()?)
}

fn token_in(raw: &str) -> Option<String> {
    raw.split(';').map(str::trim).find_map(|kv| kv.strip_prefix(&format!("{COOKIE}=")).map(String::from))
}

/// 已登录的账号。
pub struct User(pub Account);

impl FromRequestParts<App> for User {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Response> {
        let Some(t) = token_of(parts) else { return Err(fail(StatusCode::UNAUTHORIZED, "请先登录")) };
        match app.store.token_account(&t).await {
            Ok(Some(a)) => Ok(User(a)),
            Ok(None) => Err(fail(StatusCode::UNAUTHORIZED, "登录已过期，请重新登录")),
            Err(e) => Err(internal(e)),
        }
    }
}

#[derive(Deserialize)]
struct LoginReq {
    account: String,
    password: String,
}

async fn login(State(app): State<App>, Json(req): Json<LoginReq>) -> Response {
    let found = match app.store.account_with_pw(req.account.trim()).await {
        Ok(x) => x,
        Err(e) => return internal(e),
    };
    // 账号不存在时也做一次哈希校验，避免从响应时间判断账号是否存在。
    let ok = match &found {
        Some((_, h)) => store::check_pw(&req.password, h),
        None => {
            store::check_pw(&req.password, DUMMY_HASH.get_or_init(|| store::hash_pw("x").unwrap_or_default()));
            false
        }
    };
    let Some((a, _)) = found.filter(|_| ok) else {
        return fail(StatusCode::UNAUTHORIZED, "账号或密码不对");
    };
    let must_change = match app.store.must_change(&a.id).await {
        Ok(m) => m,
        Err(e) => return internal(e),
    };
    let token = match app.store.new_token(&a.id).await {
        Ok(t) => t,
        Err(e) => return internal(e),
    };
    let cookie = format!("{COOKIE}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000");
    ([(header::SET_COOKIE, cookie)], Json(json!({ "status": "ok", "role": a.role, "name": a.name, "must_change": must_change }))).into_response()
}

#[derive(Deserialize)]
struct PasswordReq {
    old: String,
    new: String,
}

/// 改自己的密码。别处的登录随之失效，当前这个保留。
async fn change_password(State(app): State<App>, headers: axum::http::HeaderMap, Json(req): Json<PasswordReq>) -> Response {
    let Some(a) = cookie_account(&app, &headers).await else { return fail(StatusCode::UNAUTHORIZED, "请先登录") };
    let hash = match app.store.account_with_pw(&a.id).await {
        Ok(Some((_, h))) => h,
        Ok(None) => return fail(StatusCode::UNAUTHORIZED, "请先登录"),
        Err(e) => return internal(e),
    };
    if !store::check_pw(&req.old, &hash) {
        return rejected("原来的密码不对");
    }
    if req.new.chars().count() < crate::manage::MIN_PW {
        return rejected(format!("新密码至少 {} 位", crate::manage::MIN_PW));
    }
    if req.new == req.old {
        return rejected("新密码不能和原来的一样");
    }
    let hash = match store::hash_pw(&req.new) {
        Ok(h) => h,
        Err(e) => return internal(e),
    };
    let token = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()).and_then(token_in);
    match app.store.set_pw(&a.id, &hash, false, token.as_deref()).await {
        Ok(()) => Json(json!({ "status": "ok" })).into_response(),
        Err(e) => internal(e),
    }
}

async fn logout(State(app): State<App>, parts: Parts) -> Response {
    if let Some(t) = token_of(&parts) {
        let _ = app.store.drop_token(&t).await;
    }
    let cookie = format!("{COOKIE}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    ([(header::SET_COOKIE, cookie)], Json(json!({ "status": "ok" }))).into_response()
}

async fn me(State(app): State<App>, User(a): User) -> Response {
    let class = match &a.class_id {
        Some(c) => app.store.class(c).await.ok().flatten().map(|c| json!({ "id": c.id, "name": c.name, "tier": c.tier })),
        None => None,
    };
    let must_change = app.store.must_change(&a.id).await.unwrap_or(false);
    Json(json!({ "account": a.id, "name": a.name, "role": a.role, "class": class, "must_change": must_change })).into_response()
}

// ───────── 学生：自己的会话 ─────────

async fn load(app: &Inner, id: &str) -> Result<(Arc<Scenario>, World, Vec<Event>), Response> {
    let Some(l) = app.store.load(id).await.map_err(internal)? else {
        return Err(fail(StatusCode::NOT_FOUND, "会话不存在"));
    };
    let sc = app.scenarios.get(&l.scenario_id).cloned().ok_or_else(|| internal(format!("情景 {} 未载入", l.scenario_id)))?;
    if sc.version != l.version {
        return Err(fail(
            StatusCode::CONFLICT,
            format!("这个会话绑定的是情景第 {} 版，当前载入的是第 {} 版", l.version, sc.version),
        ));
    }
    let mut w = l.world;
    // 复盘课由老师按班级逐层打开。
    if let (true, Some(layer)) = (w.chapter_done, l.class_layer) {
        w.review_layer = layer.min(REVIEW_LAYERS);
    }
    Ok((sc, w, l.events))
}

/// 学生在自己班级里的会话；`create` 为真时第一次进入会自动建立。
async fn my_session(app: &Inner, a: &Account, create: bool) -> Result<String, Response> {
    if a.role != "student" {
        return Err(fail(StatusCode::FORBIDDEN, "只有学生账号可以进入推演"));
    }
    let Some(cid) = &a.class_id else { return Err(fail(StatusCode::FORBIDDEN, "这个账号还没有分到班级")) };
    if app.classroom && app.store.must_change(&a.id).await.map_err(internal)? {
        return Err(fail(StatusCode::FORBIDDEN, "请先改掉初始密码"));
    }
    let class = app.store.class(cid).await.map_err(internal)?.ok_or_else(|| fail(StatusCode::NOT_FOUND, "班级不存在"))?;
    if app.scenarios.get(&class.scenario_id).is_some_and(|s| !app.allows(s)) {
        return Err(fail(StatusCode::FORBIDDEN, "学校没有开放这个故事"));
    }
    if let Some(id) = app.store.session_of(&a.id, cid).await.map_err(internal)? {
        return Ok(id);
    }
    if !create {
        return Err(fail(StatusCode::NOT_FOUND, "还没有开始推演"));
    }
    let sc = app.scenarios.get(&class.scenario_id).cloned().ok_or_else(|| internal(format!("情景 {} 未载入", class.scenario_id)))?;
    let id = uuid::Uuid::new_v4().to_string();
    let (mut w, events) = crate::pro::new_world(&sc, class.tier == "pro");
    // Lite 不认约定：一次也不调用模型去听
    w.promises.on = matches!(class.tier.as_str(), "standard" | "pro");
    w.fixed = app.fixed && class.tier == "pro";
    app.store.create(&id, &sc.id, sc.version, Some((&a.id, cid)), &w, &events).await.map_err(internal)?;
    Ok(id)
}

/// 进入推演：没有会话就新建；返回当前视图和上一节课的简短回顾。
async fn enter(State(app): State<App>, User(a): User) -> Response {
    let _guard = app.lock.lock().await;
    let id = match my_session(&app, &a, true).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (sc, w, events) = match load(&app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let recap = (w.unit > 1 && !w.chapter_done).then(|| {
        let r = engine::report(&sc, &w, &events, w.unit - 1);
        json!({ "unit": r.unit, "story": r.story, "narration": r.narration, "open": r.open })
    });
    let roles: Vec<Value> = sc.roles.iter().map(|r| json!({ "id": r.id, "name": r.name, "title": r.title })).collect();
    // 课前题：还没开始推演、也没答过时才给
    let fresh = w.unit == 1 && !w.chapter_done && !w.history.iter().any(|s| matches!(s, engine::Step::Act(_)));
    let survey = match (&a.class_id, app.classroom && fresh && !sc.survey.is_empty()) {
        (Some(c), true) => match app.store.survey_done(&a.id, c, "pre").await {
            Ok(false) => Some(json!({ "phase": "pre", "questions": sc.survey })),
            Ok(true) => None,
            Err(e) => return internal(e),
        },
        _ => None,
    };
    Json(json!({
        "view": engine::player_view(&sc, &w, &events),
        "recap": recap,
        "survey": survey,
        "scenario_id": sc.id,
        "free_input": app.llm.is_some() && !is_lite(&app, &a).await,
        "intro": { "title": sc.title, "conflict": sc.conflict, "me": sc.player.desc, "roles": roles, "units": sc.units },
    }))
    .into_response()
}

/// 玩家看得到的事件。结算用的事件素材 id 只给作者工具，不下发给学生端。
fn player_events(events: &[Event]) -> Vec<Event> {
    events.iter().filter(|e| e.seen_by(PLAYER)).cloned().map(|mut e| { e.storylet = None; e }).collect()
}

#[derive(Deserialize)]
struct ActReq {
    request_id: Option<String>,
    card: Option<String>,
    target: Option<String>,
    to: Option<String>,
    text: Option<String>,
    /// 自由输入确认后执行时，学生的原话（导演据此回应，也记在行动里）。
    said: Option<String>,
    /// 识别出学生在原话里答应了一件事，确认时原样带回。没有原话时不算。
    promise: Option<String>,
}

/// Lite 只用卡片：不接收打字，也就不为听懂一句话花钱。
async fn is_lite(app: &Inner, a: &Account) -> bool {
    let Some(c) = a.class_id.as_deref() else { return true };
    !matches!(app.store.class(c).await, Ok(Some(c)) if c.tier != "lite")
}

async fn act(State(app): State<App>, User(a): User, Json(req): Json<ActReq>) -> Response {
    if (req.text.is_some() || req.said.is_some() || req.promise.is_some()) && is_lite(&app, &a).await {
        return Json(json!({ "status": "cards_only", "message": "这个版本用卡片行动。" })).into_response();
    }
    // 自由输入先识别：把握大时直接执行，答应了什么或拿不准时返回待确认的行动。
    if req.card.is_none() {
        return match req.text {
            Some(text) if !text.trim().is_empty() => understand(&app, &a, &text).await,
            _ => fail(StatusCode::BAD_REQUEST, "需要行动卡或文字输入"),
        };
    }
    let said = req.said.map(|t| t.trim().chars().take(200).collect::<String>()).filter(|t| !t.is_empty());
    let action = ActionReq { card: req.card.unwrap_or_default(), target: req.target, to: req.to, promise: req.promise.filter(|_| said.is_some()) };
    perform(&app, &a, action, said, req.request_id).await
}

async fn is_pro(app: &Inner, a: &Account) -> bool {
    let Some(c) = a.class_id.as_deref() else { return false };
    app.llm.is_some() && matches!(app.store.class(c).await, Ok(Some(c)) if c.tier == "pro") && !is_fixed(app, a).await
}

/// 这一局人物是固定的：除了听懂学生打的字，都不用模型。
async fn is_fixed(app: &Inner, a: &Account) -> bool {
    let Ok(id) = my_session(app, a, false).await else { return app.fixed };
    load(app, &id).await.is_ok_and(|(_, w, _)| w.fixed)
}

/// Pro：放开锁请人物 Agent 先做决定（模型）。没有模型时返回空，人物用规则版。
async fn pro_decide(app: &Inner, id: &str, action: Option<(&ActionReq, Option<&str>)>) -> Vec<(String, crate::pro::Decision)> {
    let Some(llm) = &app.llm else { return vec![] };
    let loaded = {
        let _guard = app.lock.lock().await;
        load(app, id).await.ok()
    };
    let Some((sc, w, events)) = loaded else { return vec![] };
    let mut stats = crate::mind::Stats::default();
    match action {
        Some((req, said)) => crate::mind::prepare_act(llm, &app.talks, id, &sc, &w, &events, req, said, &mut stats).await,
        None if !w.chapter_done => crate::mind::prepare_finish(llm, &app.talks, id, &sc, &w, &events, &mut stats).await,
        None => vec![],
    }
}

async fn is_standard(app: &Inner, a: &Account) -> bool {
    let Some(c) = a.class_id.as_deref() else { return false };
    app.llm.is_some() && matches!(app.store.class(c).await, Ok(Some(c)) if c.tier == "standard")
}

/// 执行一步。Standard：先在副本上结算，放开锁请导演写台词，再重新载入、结算、换上导演的台词后提交。
async fn perform(app: &Inner, a: &Account, action: ActionReq, said: Option<String>, request_id: Option<String>) -> Response {
    let pro = is_pro(app, a).await;
    // Pro 局作者写的台词也由导演改写；人物 Agent 的反应是模型写的，不再改
    let standard = is_standard(app, a).await || pro;
    let id = match my_session(app, a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let decided = if pro { pro_decide(app, &id, Some((&action, said.as_deref()))).await } else { vec![] };
    let mut plan = None;
    if standard {
        let _guard = app.lock.lock().await;
        let (sc, w, events) = match load(app, &id).await {
            Ok(x) => x,
            Err(r) => return r,
        };
        let mut trial = w.clone();
        let new = match engine::apply_action(&sc, &mut trial, &action) {
            Ok(new) => new,
            Err(e) => return rejected(e),
        };
        let seen: Vec<Event> = events.iter().filter(|e| e.seen_by(PLAYER)).cloned().collect();
        plan = director::build(&sc, &trial, &seen, &new, said.as_deref()).map(|b| (b, sc, w.history.len()));
    }
    let directed = match (&plan, &app.llm) {
        (Some((beat, sc, _)), Some(llm)) => Some(director::direct(llm, &app.talks, &id, sc, beat).await.ok()),
        _ => None,
    };

    let _guard = app.lock.lock().await;
    if let Some(rid) = &request_id {
        match app.store.seen(&id, rid).await {
            Ok(Some(resp)) => return ([(header::CONTENT_TYPE, "application/json")], resp).into_response(),
            Ok(None) => {}
            Err(e) => return internal(e),
        }
    }
    let (sc, mut w, mut events) = match load(app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if let Some((_, _, n)) = &plan {
        if w.history.len() != *n {
            return rejected("上一步还没处理完，请再试一次");
        }
    }
    w.agents.decided.extend(decided);
    // 关键场面挑中哪种局面，先记下来再结算：后果和文字才是同一种
    if let Some((node, i)) = directed.as_ref().and_then(|d| d.as_ref()?.pick.clone()) {
        w.generated.picked.insert(node, vec![i]);
    }
    if let (Some(llm), true) = (&app.llm, standard || said.is_some()) {
        w.models.insert(llm.model.clone());
    }
    let mut new = match engine::apply_action(&sc, &mut w, &action) {
        Ok(new) => new,
        Err(e) => return rejected(e),
    };
    let lite = new.clone();
    match directed {
        Some(Some(d)) if d.lines.is_some() || d.scene.is_some() || d.pick.is_some() || d.aside.is_some() => {
            w.generated.directed += 1;
            new = director::apply(&mut w, new, &d);
        }
        Some(_) => w.generated.director_fallback += 1,
        None => {}
    }
    if w.agents.on {
        let more = crate::pro::react(&sc, &mut w, &action, &lite);
        new.extend(more);
    }
    if let (Some(t), Some(first)) = (&said, new.first_mut()) {
        first.text = format!("{}（“{}”）", first.text, t);
    }
    events.extend(new.iter().cloned());
    let body = json!({ "status": "ok", "events": player_events(&new), "view": engine::player_view(&sc, &w, &events) });
    let text = body.to_string();
    let request = request_id.as_deref().map(|rid| (rid, text.as_str()));
    if let Err(e) = app.store.commit(&id, &w, &new, request).await {
        return internal(e);
    }
    ([(header::CONTENT_TYPE, "application/json")], text).into_response()
}

/// 识别一句自由输入。
async fn understand(app: &Inner, a: &Account, text: &str) -> Response {
    let Some(llm) = app.llm.clone() else {
        return Json(json!({ "status": "cards_only", "message": "自由输入暂时不可用，请用卡片行动。" })).into_response();
    };
    let id = match my_session(app, a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (sc, w, events) = match load(app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if w.chapter_done {
        return rejected("这一章已经结束了");
    }
    let name = |r: &str| sc.role(r).map_or(r.to_string(), |x| x.name.clone());
    match classify::classify(&llm, &sc, &w, &events, text).await {
        Err(_) => Json(json!({ "status": "cards_only", "message": "现在没能理解这句话，先用卡片行动吧。" })).into_response(),
        Ok(Classified::Unsafe { category }) => {
            let _ = app.store.add_alert(&a.id, a.class_id.as_deref(), category.code()).await;
            Json(json!({ "status": "safety", "category": category.code(), "message": category.message() })).into_response()
        }
        Ok(Classified::Irrelevant) => Json(json!({ "status": "clarify", "message": "这件事在这个故事里做不了。可以换一种做法，或者直接用卡片。" })).into_response(),
        Ok(Classified::Unclear) => Json(json!({ "status": "clarify", "message": "没太明白你想做什么，可以换个说法，或者直接用卡片。" })).into_response(),
        Ok(Classified::Action { card, target, to, confident, promise, .. }) => {
            // 答应了什么要让学生自己点头：后面会有人记得，不能是程序听错的
            if confident && promise.is_none() && !is_lite(app, a).await {
                return perform(app, a, ActionReq { card, target, to, promise: None }, Some(text.chars().take(200).collect()), None).await;
            }
            let c = sc.card(&card).expect("识别结果已校验");
            let what = match (&target, &to, c.target) {
                (Some(f), Some(r), _) => format!("{}：把“{}”告诉{}", c.name, sc.fact(f).map_or(f.as_str(), |x| x.text.as_str()), name(r)),
                (Some(t), None, crate::scenario::TargetKind::Role) => format!("{}：{}", c.name, name(t)),
                (Some(f), None, _) => format!("{}：“{}”", c.name, sc.fact(f).map_or(f.as_str(), |x| x.text.as_str())),
                _ => c.name.clone(),
            };
            Json(json!({ "status": "confirm", "question": format!("你是想 —— {what}{}？", promise.as_deref().and_then(|p| crate::promise::def(&sc, p)).map(|d| format!("，并且答应{}：{}", name(&d.to), d.text)).unwrap_or_default()), "proposal": { "card": card, "target": target, "to": to, "promise": promise } }))
                .into_response()
        }
    }
}

/// 下课时才来的关键场面：规则允许好几种局面时，请模型按学生的言行挑一种。
async fn pick_scenes(app: &Inner, id: &str, decided: &[(String, crate::pro::Decision)]) -> Vec<(String, usize)> {
    let Some(llm) = &app.llm else { return vec![] };
    let (sc, opts, events) = {
        let _guard = app.lock.lock().await;
        let Ok((sc, w, events)) = load(app, id).await else { return vec![] };
        if !w.promises.on || w.chapter_done || w.fixed {
            return vec![];
        }
        let mut t = w.clone();
        t.agents.decided.extend(decided.iter().cloned());
        if crate::pro::end(&sc, &mut t).is_err() {
            return vec![];
        }
        let opts: Vec<_> = t.nodes.keys().filter(|n| !w.nodes.contains_key(*n)).filter_map(|n| director::options(&sc, &t, n)).collect();
        (sc, opts, events)
    };
    if opts.is_empty() { vec![] } else { director::choose(llm, &sc, &events, &opts).await }
}

/// 收束一节课。Lite 在这里调用一次生成：先在副本上试运行收束拿到本节课的局面，
/// 放开锁去调用模型（不让全班排队等），再重新载入、带着通过校验的生成结果正式收束。
async fn finish(State(app): State<App>, User(a): User) -> Response {
    let id = match my_session(&app, &a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let decided = if is_pro(&app, &a).await { pro_decide(&app, &id, None).await } else { vec![] };
    let picks = pick_scenes(&app, &id, &decided).await;
    let (unit, input) = {
        let _guard = app.lock.lock().await;
        let (sc, w, mut events) = match load(&app, &id).await {
            Ok(x) => x,
            Err(r) => return r,
        };
        let mut trial = w.clone();
        trial.agents.decided.extend(decided.iter().cloned());
        trial.generated.picked.extend(picks.iter().map(|(n, i)| (n.clone(), vec![*i])));
        let unit = w.unit;
        match crate::pro::end(&sc, &mut trial) {
            Ok((_, new)) => events.extend(new),
            Err(e) => return rejected(e),
        }
        let ending = match (&app.llm, trial.promises.on && trial.chapter_done && !trial.fixed) {
            (Some(_), true) => crate::ending::prompt(&sc, &trial, &events).map(|p| (p, sc.clone(), trial.clone())),
            _ => None,
        };
        (unit, (app.llm.as_ref().filter(|_| !trial.fixed).map(|_| gen::build_input(&sc, &trial, &events, unit)), ending))
    };
    let (input, ending) = input;
    let (generated, scene) = match &app.llm {
        Some(llm) => {
            let g = async {
                match &input {
                    Some(inp) => Some(gen::generate(llm, inp).await.ok()),
                    None => None,
                }
            };
            let e = async {
                match &ending {
                    Some((p, sc, tw)) => crate::ending::write(llm, sc, tw, p).await.map(|t| (t, tw.ending.clone())),
                    None => None,
                }
            };
            tokio::join!(g, e)
        }
        None => (None, None),
    };

    let _guard = app.lock.lock().await;
    let (sc, mut w, mut events) = match load(&app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if w.unit != unit || w.chapter_done {
        return rejected("这节课已经收束了");
    }
    if generated.is_some() {
        w.generated.calls += 1;
        w.models.extend(app.llm.as_ref().map(|l| l.model.clone()));
    }
    w.agents.decided.extend(decided);
    w.generated.picked.extend(picks.into_iter().map(|(n, i)| (n, vec![i])));
    let (unit, new) = match crate::pro::end_with(&sc, &mut w, generated.flatten().as_ref()) {
        Ok(x) => x,
        Err(e) => return rejected(e),
    };
    // 结局画面：只有真实的一局落在同一个结局时才用
    if let Some((text, id)) = scene {
        if w.chapter_done && w.ending == id {
            w.generated.ending = Some(text);
        }
    }
    events.extend(new.iter().cloned());
    if let Err(e) = app.store.commit(&id, &w, &new, None).await {
        return internal(e);
    }
    Json(json!({ "status": "ok", "report": engine::report(&sc, &w, &events, unit), "view": engine::player_view(&sc, &w, &events) }))
        .into_response()
}

#[derive(Deserialize)]
struct ReportQuery {
    unit: Option<u32>,
}

async fn get_report(State(app): State<App>, User(a): User, Query(q): Query<ReportQuery>) -> Response {
    let id = match my_session(&app, &a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (sc, w, events) = match load(&app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let last_done = if w.chapter_done { w.unit } else { w.unit.saturating_sub(1) };
    let unit = q.unit.unwrap_or(last_done);
    if unit == 0 || unit > last_done {
        return fail(StatusCode::BAD_REQUEST, "这个单元还没有收束");
    }
    Json(json!(engine::report(&sc, &w, &events, unit))).into_response()
}

#[derive(Deserialize)]
struct ReplayQuery {
    role: String,
}

async fn get_replay(State(app): State<App>, User(a): User, Query(q): Query<ReplayQuery>) -> Response {
    let id = match my_session(&app, &a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (sc, w, events) = match load(&app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    match engine::replay(&sc, &w, &events, &q.role) {
        Ok(r) => Json(json!(r)).into_response(),
        Err(m) => fail(StatusCode::BAD_REQUEST, m),
    }
}

/// 复盘课：返回老师已经打开的各层内容。
async fn get_review(State(app): State<App>, User(a): User) -> Response {
    let id = match my_session(&app, &a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (sc, w, events) = match load(&app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let r = match engine::review(&sc, &w, &events) {
        Ok(r) => r,
        Err(e) => return rejected(e),
    };
    let mut body = json!(r);
    if app.classroom && r.layer >= 5 && !sc.survey.is_empty() {
        let done = match &a.class_id {
            Some(c) => match app.store.survey_done(&a.id, c, "post").await {
                Ok(d) => d,
                Err(e) => return internal(e),
            },
            None => true,
        };
        body["survey"] = json!({ "phase": "post", "questions": sc.survey, "done": done });
    }
    if r.layer >= 4 {
        // 分支流程图：自己的一局 + 全班（人数够了才显示，只标“有人走过”）
        let class = match &a.class_id {
            Some(c) => match app.store.members(c).await {
                Ok(m) => m.into_iter().filter_map(|m| m.world).filter(|w| w.chapter_done).collect::<Vec<_>>(),
                Err(e) => return internal(e),
            },
            None => vec![],
        };
        let sc2 = sc.clone();
        let min_group = app.min_group;
        body["flow"] = tokio::task::spawn_blocking(move || {
            let refs: Vec<&World> = class.iter().collect();
            crate::flow::build(&sc2, Some(&w), (refs.len() >= min_group).then_some(&refs[..]))
        })
        .await
        .unwrap_or(Value::Null);
    }
    body["scenario_id"] = json!(sc.id);
    body["solo"] = json!(!app.classroom);
    if !app.classroom {
        // 单人模式只有前 4 层
        if let Some(l) = body["layers"].as_array_mut() {
            l.truncate(SOLO_LAYERS as usize);
        }
    }
    Json(body).into_response()
}

#[derive(Deserialize)]
struct SurveyReq {
    phase: String,
    answers: BTreeMap<String, String>,
}

/// 交一份匿名答卷。只记“这个账号答过”和答案本身，两者对不上。
async fn submit_survey(State(app): State<App>, User(a): User, Json(req): Json<SurveyReq>) -> Response {
    let id = match my_session(&app, &a, false).await {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (sc, w, _) = match load(&app, &id).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let allowed = match req.phase.as_str() {
        "pre" => w.unit == 1 && !w.chapter_done && !w.history.iter().any(|s| matches!(s, engine::Step::Act(_))),
        "post" => w.chapter_done && w.review_layer >= 5,
        _ => false,
    };
    if !allowed {
        return rejected("现在不是答这组题的时候");
    }
    let mut answers = Vec::new();
    for q in &sc.survey {
        match req.answers.get(&q.id) {
            Some(c) if q.options.iter().any(|o| &o.id == c) => answers.push((q.id.clone(), c.clone())),
            _ => return fail(StatusCode::BAD_REQUEST, "每道题选一个"),
        }
    }
    let Some(class_id) = a.class_id.as_deref() else { return rejected("没有班级") };
    match app.store.submit_survey(&a.id, class_id, &sc.id, &req.phase, &answers).await {
        Ok(true) => Json(json!({ "status": "ok" })).into_response(),
        Ok(false) => rejected("已经答过了"),
        Err(e) => internal(e),
    }
}

async fn review_world(app: &Inner, a: &Account) -> Result<(Arc<Scenario>, World), Response> {
    let id = my_session(app, a, false).await?;
    let (sc, w, _) = load(app, &id).await?;
    if !w.chapter_done || w.review_layer < 4 {
        return Err(rejected("老师打开第 4 层之后才能用"));
    }
    Ok((sc, w))
}

#[derive(Deserialize)]
struct StepQuery {
    step: usize,
}

async fn whatif_options(State(app): State<App>, User(a): User, Query(q): Query<StepQuery>) -> Response {
    let (sc, w) = match review_world(&app, &a).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    match whatif::options(&sc, &w, q.step) {
        Ok(o) => Json(json!(o)).into_response(),
        Err(e) => rejected(e),
    }
}

#[derive(Deserialize)]
struct WhatIfReq {
    step: usize,
    card: String,
    target: Option<String>,
    to: Option<String>,
}

async fn whatif_run(State(app): State<App>, User(a): User, Json(req): Json<WhatIfReq>) -> Response {
    let (sc, w) = match review_world(&app, &a).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let alt = ActionReq { card: req.card, target: req.target, to: req.to, promise: None };
    match whatif::run(&sc, &w, req.step, &alt) {
        Ok(r) => Json(json!({ "status": "ok", "result": r })).into_response(),
        Err(e) => rejected(e),
    }
}

// ───────── 老师：自己的班级 ─────────

pub(crate) async fn owned_class(app: &Inner, a: &Account, id: &str) -> Result<Class, Response> {
    if a.role != "teacher" {
        return Err(fail(StatusCode::FORBIDDEN, "只有老师账号可以查看班级"));
    }
    match app.store.class(id).await.map_err(internal)? {
        Some(c) if c.teacher == a.id => Ok(c),
        _ => Err(fail(StatusCode::NOT_FOUND, "没有这个班级")),
    }
}

async fn my_classes(State(app): State<App>, User(a): User) -> Response {
    if a.role != "teacher" {
        return fail(StatusCode::FORBIDDEN, "只有老师账号可以查看班级");
    }
    match app.store.classes_of(&a.id).await {
        Ok(cs) => Json(json!(cs
            .iter()
            .map(|c| json!({ "id": c.id, "name": c.name, "scenario": app.scenarios.get(&c.scenario_id).map(|s| s.title.clone()) }))
            .collect::<Vec<_>>()))
        .into_response(),
        Err(e) => internal(e),
    }
}

/// 班级看板：每个学生只给进度（第几节、是否走完），不给推演内容；
/// 全班推演图只列出出现过哪些落地状态与结局，不给人数比例，且走完的人数不到阈值时不显示。
async fn class_board(State(app): State<App>, User(a): User, Path(id): Path<String>) -> Response {
    let class = match owned_class(&app, &a, &id).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let Some(sc) = app.scenarios.get(&class.scenario_id).cloned() else {
        return internal(format!("情景 {} 未载入", class.scenario_id));
    };
    let members = match app.store.members(&id).await {
        Ok(m) => m,
        Err(e) => return internal(e),
    };
    let started = match app.store.class_started(&id).await {
        Ok(s) => s,
        Err(e) => return internal(e),
    };
    let students: Vec<Value> = members
        .iter()
        .map(|m| match &m.world {
            // 情景改过版本，旧的一局接不上了，要老师点“重新开始”
            Some(w) if m.version.is_some_and(|v| v != sc.version) => json!({ "account": m.account, "name": m.name, "state": "stale", "unit": w.unit }),
            None => json!({ "account": m.account, "name": m.name, "state": "not_started" }),
            Some(w) if w.chapter_done => json!({ "account": m.account, "name": m.name, "state": "done", "unit": w.unit }),
            Some(w) => json!({ "account": m.account, "name": m.name, "state": "playing", "unit": w.unit }),
        })
        .collect();
    let done: Vec<&World> = members.iter().filter_map(|m| m.world.as_ref()).filter(|w| w.chapter_done).collect();
    let paths = (done.len() >= app.min_group).then(|| {
        let landed: BTreeSet<(String, String)> =
            done.iter().flat_map(|w| w.nodes.iter().filter_map(|(n, s)| s.landing.clone().map(|l| (n.clone(), l)))).collect();
        let ended: BTreeSet<String> = done.iter().filter_map(|w| w.ending.clone()).collect();
        json!({
            "nodes": sc.nodes.iter().map(|n| json!({
                "purpose": n.purpose,
                "landings": n.landings.iter().map(|l| json!({ "label": l.label, "taken": landed.contains(&(n.id.clone(), l.id.clone())) })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "endings": sc.endings.iter().map(|e| json!({ "label": e.label, "taken": ended.contains(&e.id) })).collect::<Vec<_>>(),
        })
    });
    let alerts: Vec<Value> = match app.store.alerts(&id).await {
        Ok(list) => list
            .iter()
            .map(|x| json!({ "id": x.id, "account": x.account, "name": x.name, "category": x.category, "at": x.at }))
            .collect(),
        Err(e) => return internal(e),
    };
    // 课前 / 课后题：每个阶段答题人数达到最小人数才给比例
    let mut survey = Value::Null;
    if !sc.survey.is_empty() {
        let (pre, post) = match (
            app.store.survey_tally(&id, &sc.id, "pre").await,
            app.store.survey_tally(&id, &sc.id, "post").await,
        ) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => return internal(e),
        };
        let pct = |t: &store::Tally, q: &str, c: &str| {
            (t.n >= app.min_group).then(|| (t.counts.get(&(q.to_string(), c.to_string())).copied().unwrap_or(0) * 100 + t.n / 2) / t.n.max(1))
        };
        survey = json!({
            "pre_n": pre.n,
            "post_n": post.n,
            "questions": sc.survey.iter().map(|q| json!({
                "text": q.text,
                "options": q.options.iter().map(|o| json!({ "text": o.text, "pre": pct(&pre, &q.id, &o.id), "post": pct(&post, &q.id, &o.id) })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        });
    }
    Json(json!({
        "class": { "id": class.id, "name": class.name, "tier": class.tier, "scenario_id": class.scenario_id, "started": started },
        "survey": survey,
        "alerts": alerts,
        "scenario": { "title": sc.title, "units": sc.units },
        "review_layer": class.review_layer,
        "layers": LAYER_TITLES,
        "min_group": app.min_group,
        "done": done.len(),
        "students": students,
        "paths": paths,
        "flow": (done.len() >= app.min_group).then(|| crate::flow::build(&sc, None, Some(&done[..]))),
    }))
    .into_response()
}

async fn class_next_layer(State(app): State<App>, User(a): User, Path(id): Path<String>) -> Response {
    let _guard = app.lock.lock().await;
    let class = match owned_class(&app, &a, &id).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if class.review_layer >= REVIEW_LAYERS {
        return rejected("复盘课的各层都已经打开");
    }
    let layer = class.review_layer + 1;
    if let Err(e) = app.store.set_class_layer(&id, layer).await {
        return internal(e);
    }
    Json(json!({ "status": "ok", "review_layer": layer })).into_response()
}

async fn alert_done(State(app): State<App>, User(a): User, Path((id, aid)): Path<(String, i64)>) -> Response {
    if let Err(r) = owned_class(&app, &a, &id).await {
        return r;
    }
    match app.store.handle_alert(aid, &id).await {
        Ok(true) => Json(json!({ "status": "ok" })).into_response(),
        Ok(false) => fail(StatusCode::NOT_FOUND, "没有这条提醒"),
        Err(e) => internal(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_events_hide_storylet_ids() {
        let e = Event { seq: 1, unit: 1, kind: "say".into(), actor: Some("B".into()), text: "……".into(), visible_to: vec![PLAYER.into()], revealed: vec![], node: None, storylet: Some("ask_b_truth".into()) };
        let hidden = Event { visible_to: vec!["C".into()], ..e.clone() };
        let out = player_events(&[e, hidden]);
        assert_eq!(out.len(), 1);
        assert!(out[0].storylet.is_none());
        assert!(!serde_json::to_string(&out).unwrap().contains("ask_b_truth"));
    }
}
