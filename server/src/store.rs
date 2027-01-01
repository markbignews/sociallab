//! SQLite 存储：只追加的事件日志 + 每次提交的状态快照 + 幂等请求记录；账号、班级与登录令牌。

use crate::engine::{Event, World};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use std::collections::BTreeMap;
use std::str::FromStr;

const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS sessions (
        id TEXT PRIMARY KEY,
        scenario_id TEXT NOT NULL,
        scenario_version INTEGER NOT NULL,
        created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)",
    "CREATE TABLE IF NOT EXISTS events (
        session_id TEXT NOT NULL,
        seq INTEGER NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (session_id, seq))",
    "CREATE TABLE IF NOT EXISTS snapshots (
        session_id TEXT NOT NULL,
        seq INTEGER NOT NULL,
        state TEXT NOT NULL,
        PRIMARY KEY (session_id, seq))",
    "CREATE TABLE IF NOT EXISTS requests (
        session_id TEXT NOT NULL,
        request_id TEXT NOT NULL,
        response TEXT NOT NULL,
        PRIMARY KEY (session_id, request_id))",
    // 账号由学校分配（admin 命令导入），不开放注册。
    "CREATE TABLE IF NOT EXISTS accounts (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        role TEXT NOT NULL,
        class_id TEXT,
        pw TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS classes (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        scenario_id TEXT NOT NULL,
        teacher TEXT NOT NULL,
        review_layer INTEGER NOT NULL DEFAULT 0)",
    // 情景题：谁答过（防止重复）与答案分开存，两张表之间没有可以对上的字段。
    // 答案表用随机主键、无 rowid、无时间，按存储顺序也对不上人。
    "CREATE TABLE IF NOT EXISTS survey_done (
        account TEXT NOT NULL, class_id TEXT NOT NULL, phase TEXT NOT NULL,
        PRIMARY KEY (account, class_id, phase)) WITHOUT ROWID",
    "CREATE TABLE IF NOT EXISTS survey_answers (
        id TEXT PRIMARY KEY, class_id TEXT NOT NULL, scenario_id TEXT NOT NULL,
        phase TEXT NOT NULL, question TEXT NOT NULL, choice TEXT NOT NULL) WITHOUT ROWID",
    // 安全提醒：只记类别，不记学生写了什么。
    "CREATE TABLE IF NOT EXISTS alerts (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        account TEXT NOT NULL,
        class_id TEXT,
        category TEXT NOT NULL,
        handled INTEGER NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)",
    "CREATE TABLE IF NOT EXISTS tokens (
        token TEXT PRIMARY KEY,
        account TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)",
];

/// 旧库升级：给 sessions 加上归属。列已存在时忽略错误。
const MIGRATIONS: &[&str] = &[
    "ALTER TABLE sessions ADD COLUMN account TEXT",
    "ALTER TABLE sessions ADD COLUMN class_id TEXT",
    // 版本：lite（规则为主，每节课生成一次）/ standard（导演模型现写台词）
    "ALTER TABLE classes ADD COLUMN tier TEXT NOT NULL DEFAULT 'lite'",
    // 初始密码由老师发，第一次登录必须改
    "ALTER TABLE accounts ADD COLUMN must_change INTEGER NOT NULL DEFAULT 0",
];

#[derive(Debug, Clone, serde::Serialize)]
pub struct Account {
    pub id: String,
    pub name: String,
    /// student / teacher
    pub role: String,
    pub class_id: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Class {
    pub id: String,
    pub name: String,
    pub scenario_id: String,
    pub teacher: String,
    pub review_layer: u32,
    /// lite / standard
    pub tier: String,
}

/// 班级里的一个学生及其会话的最新状态（还没进入时为 None）。
pub struct Member {
    pub account: String,
    pub name: String,
    pub world: Option<World>,
    /// 会话绑定的情景版本
    pub version: Option<u32>,
}

pub struct Store {
    pool: SqlitePool,
}

pub struct Loaded {
    pub scenario_id: String,
    pub version: u32,
    pub world: World,
    pub events: Vec<Event>,
    /// 会话属于某个班级时，老师已打开的复盘层数。
    pub class_layer: Option<u32>,
}

impl Store {
    pub async fn open(url: &str) -> anyhow::Result<Self> {
        let opts = SqliteConnectOptions::from_str(url)?.create_if_missing(true);
        let pool = SqlitePoolOptions::new().max_connections(4).connect_with(opts).await?;
        for s in SCHEMA {
            sqlx::query(s).execute(&pool).await?;
        }
        for s in MIGRATIONS {
            let _ = sqlx::query(s).execute(&pool).await;
        }
        Ok(Self { pool })
    }

    async fn write(tx: &mut Transaction<'_, Sqlite>, id: &str, w: &World, events: &[Event]) -> anyhow::Result<()> {
        for e in events {
            sqlx::query("INSERT INTO events (session_id, seq, body) VALUES (?, ?, ?)")
                .bind(id)
                .bind(e.seq as i64)
                .bind(serde_json::to_string(e)?)
                .execute(&mut **tx)
                .await?;
        }
        sqlx::query("INSERT OR REPLACE INTO snapshots (session_id, seq, state) VALUES (?, ?, ?)")
            .bind(id)
            .bind(w.seq as i64)
            .bind(serde_json::to_string(w)?)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        &self,
        id: &str,
        scenario_id: &str,
        version: u32,
        owner: Option<(&str, &str)>,
        w: &World,
        events: &[Event],
    ) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("INSERT INTO sessions (id, scenario_id, scenario_version, account, class_id) VALUES (?, ?, ?, ?, ?)")
            .bind(id)
            .bind(scenario_id)
            .bind(version as i64)
            .bind(owner.map(|o| o.0))
            .bind(owner.map(|o| o.1))
            .execute(&mut *tx)
            .await?;
        Self::write(&mut tx, id, w, events).await?;
        tx.commit().await?;
        Ok(())
    }

    /// 事件、状态快照与（可选的）幂等响应在同一事务里提交。
    pub async fn commit(&self, id: &str, w: &World, events: &[Event], request: Option<(&str, &str)>) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        Self::write(&mut tx, id, w, events).await?;
        if let Some((rid, resp)) = request {
            sqlx::query("INSERT INTO requests (session_id, request_id, response) VALUES (?, ?, ?)")
                .bind(id)
                .bind(rid)
                .bind(resp)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn seen(&self, id: &str, request_id: &str) -> anyhow::Result<Option<String>> {
        let row = sqlx::query("SELECT response FROM requests WHERE session_id = ? AND request_id = ?")
            .bind(id)
            .bind(request_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get::<String, _>(0)))
    }

    pub async fn load(&self, id: &str) -> anyhow::Result<Option<Loaded>> {
        let Some(row) = sqlx::query(
            "SELECT s.scenario_id, s.scenario_version, c.review_layer FROM sessions s LEFT JOIN classes c ON c.id = s.class_id WHERE s.id = ?",
        )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
        else {
            return Ok(None);
        };
        let scenario_id: String = row.get(0);
        let version: i64 = row.get(1);
        let class_layer: Option<i64> = row.get(2);
        let state: String = sqlx::query("SELECT state FROM snapshots WHERE session_id = ? ORDER BY seq DESC LIMIT 1")
            .bind(id)
            .fetch_one(&self.pool)
            .await?
            .get(0);
        let rows = sqlx::query("SELECT body FROM events WHERE session_id = ? ORDER BY seq")
            .bind(id)
            .fetch_all(&self.pool)
            .await?;
        let events = rows
            .iter()
            .map(|r| serde_json::from_str::<Event>(&r.get::<String, _>(0)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Loaded {
            scenario_id,
            version: version as u32,
            world: serde_json::from_str(&state)?,
            events,
            class_layer: class_layer.map(|x| x as u32),
        }))
    }

    // ───── 账号与登录 ─────

    pub async fn put_account(&self, a: &Account, pw_hash: &str) -> anyhow::Result<()> {
        sqlx::query("INSERT OR REPLACE INTO accounts (id, name, role, class_id, pw) VALUES (?, ?, ?, ?, ?)")
            .bind(&a.id)
            .bind(&a.name)
            .bind(&a.role)
            .bind(&a.class_id)
            .bind(pw_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn put_class(&self, c: &Class) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO classes (id, name, scenario_id, teacher, tier) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, scenario_id = excluded.scenario_id, teacher = excluded.teacher, tier = excluded.tier",
        )
        .bind(&c.id)
        .bind(&c.name)
        .bind(&c.scenario_id)
        .bind(&c.teacher)
        .bind(&c.tier)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 账号与密码哈希。
    pub async fn account_with_pw(&self, id: &str) -> anyhow::Result<Option<(Account, String)>> {
        let row = sqlx::query("SELECT id, name, role, class_id, pw FROM accounts WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| (Account { id: r.get(0), name: r.get(1), role: r.get(2), class_id: r.get(3) }, r.get(4))))
    }

    pub async fn new_token(&self, account: &str) -> anyhow::Result<String> {
        let t = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        sqlx::query("INSERT INTO tokens (token, account) VALUES (?, ?)").bind(&t).bind(account).execute(&self.pool).await?;
        Ok(t)
    }

    pub async fn drop_token(&self, token: &str) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM tokens WHERE token = ?").bind(token).execute(&self.pool).await?;
        Ok(())
    }

    /// 令牌对应的账号；令牌 30 天后失效。
    pub async fn token_account(&self, token: &str) -> anyhow::Result<Option<Account>> {
        let row = sqlx::query(
            "SELECT a.id, a.name, a.role, a.class_id FROM tokens t JOIN accounts a ON a.id = t.account
             WHERE t.token = ? AND t.created_at > datetime('now', '-30 days')",
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| Account { id: r.get(0), name: r.get(1), role: r.get(2), class_id: r.get(3) }))
    }

    // ───── 班级 ─────

    pub async fn class(&self, id: &str) -> anyhow::Result<Option<Class>> {
        let row = sqlx::query("SELECT id, name, scenario_id, teacher, review_layer, tier FROM classes WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(class_row))
    }

    pub async fn classes_of(&self, teacher: &str) -> anyhow::Result<Vec<Class>> {
        let rows = sqlx::query("SELECT id, name, scenario_id, teacher, review_layer, tier FROM classes WHERE teacher = ? ORDER BY id")
            .bind(teacher)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(class_row).collect())
    }

    pub async fn set_class_layer(&self, id: &str, layer: u32) -> anyhow::Result<()> {
        sqlx::query("UPDATE classes SET review_layer = ? WHERE id = ?").bind(layer as i64).bind(id).execute(&self.pool).await?;
        Ok(())
    }

    /// 学生在某个班级里的会话（每人每班一个）。
    pub async fn session_of(&self, account: &str, class_id: &str) -> anyhow::Result<Option<String>> {
        let row = sqlx::query("SELECT id FROM sessions WHERE account = ? AND class_id = ? ORDER BY created_at DESC LIMIT 1")
            .bind(account)
            .bind(class_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get(0)))
    }

    /// 班级里所有学生，以及各自会话的最新状态。
    pub async fn members(&self, class_id: &str) -> anyhow::Result<Vec<Member>> {
        let rows = sqlx::query(
            "SELECT a.id, a.name,
               (SELECT sn.state FROM sessions s JOIN snapshots sn ON sn.session_id = s.id
                 WHERE s.account = a.id AND s.class_id = a.class_id ORDER BY s.created_at DESC, sn.seq DESC LIMIT 1),
               (SELECT s.scenario_version FROM sessions s WHERE s.account = a.id AND s.class_id = a.class_id ORDER BY s.created_at DESC LIMIT 1)
             FROM accounts a WHERE a.class_id = ? AND a.role = 'student' ORDER BY a.id",
        )
        .bind(class_id)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                let state: Option<String> = r.get(2);
                Ok(Member { account: r.get(0), name: r.get(1), world: state.map(|s| serde_json::from_str(&s)).transpose()?, version: r.get::<Option<i64>, _>(3).map(|v| v as u32) })
            })
            .collect()
    }
}

// ───── 老师管理班级 ─────

/// 重新开始后，旧的一局留在库里，只是不再算这个班的。
const RETIRED: &str = "#old";

impl Store {
    /// 班里有没有人开始过（包括后来重新开始的）。
    pub async fn class_started(&self, id: &str) -> anyhow::Result<bool> {
        let r = sqlx::query("SELECT 1 FROM sessions WHERE class_id = ? OR class_id = ? LIMIT 1")
            .bind(id)
            .bind(format!("{id}{RETIRED}"))
            .fetch_optional(&self.pool)
            .await?;
        Ok(r.is_some())
    }

    /// 加一批学生（姓名, 密码哈希），账号是班级代码加序号；返回账号，顺序相同。要么全加上，要么都不加。
    pub async fn add_students(&self, class_id: &str, rows: &[(String, String)]) -> anyhow::Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let (mut n, mut out) = (0, vec![]);
        for (name, hash) in rows {
            loop {
                n += 1;
                let id = format!("{class_id}{n:02}");
                // 移出的学生还占着原来的序号，跳过
                let r = sqlx::query("INSERT OR IGNORE INTO accounts (id, name, role, class_id, pw, must_change) VALUES (?, ?, 'student', ?, ?, 1)")
                    .bind(&id)
                    .bind(name)
                    .bind(class_id)
                    .bind(hash)
                    .execute(&mut *tx)
                    .await?;
                if r.rows_affected() > 0 {
                    out.push(id);
                    break;
                }
            }
        }
        tx.commit().await?;
        Ok(out)
    }

    pub async fn must_change(&self, account: &str) -> anyhow::Result<bool> {
        let r = sqlx::query("SELECT must_change FROM accounts WHERE id = ?").bind(account).fetch_optional(&self.pool).await?;
        Ok(r.is_some_and(|r| r.get::<i64, _>(0) != 0))
    }

    /// 换密码，同时让这个账号在别处的登录失效（keep 是要保留的令牌）。
    pub async fn set_pw(&self, account: &str, hash: &str, must_change: bool, keep: Option<&str>) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE accounts SET pw = ?, must_change = ? WHERE id = ?").bind(hash).bind(must_change as i64).bind(account).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM tokens WHERE account = ? AND token <> ?").bind(account).bind(keep.unwrap_or("")).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn retire_session(&self, account: &str, class_id: &str) -> anyhow::Result<bool> {
        let r = sqlx::query("UPDATE sessions SET class_id = ? WHERE account = ? AND class_id = ?")
            .bind(format!("{class_id}{RETIRED}"))
            .bind(account)
            .bind(class_id)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// 移出班级：账号和记录留着，但不能再进入。
    pub async fn leave_class(&self, account: &str) -> anyhow::Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE accounts SET class_id = NULL WHERE id = ?").bind(account).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM tokens WHERE account = ?").bind(account).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// 一个阶段的汇总：答题人数与每个（题, 选项）的次数。
#[derive(Default)]
pub struct Tally {
    pub n: usize,
    pub counts: BTreeMap<(String, String), usize>,
}

impl Store {
    pub async fn survey_done(&self, account: &str, class_id: &str, phase: &str) -> anyhow::Result<bool> {
        let r = sqlx::query("SELECT 1 FROM survey_done WHERE account = ? AND class_id = ? AND phase = ?")
            .bind(account)
            .bind(class_id)
            .bind(phase)
            .fetch_optional(&self.pool)
            .await?;
        Ok(r.is_some())
    }

    /// 记一份答卷。已经答过返回 false。
    pub async fn submit_survey(&self, account: &str, class_id: &str, scenario_id: &str, phase: &str, answers: &[(String, String)]) -> anyhow::Result<bool> {
        let mut tx = self.pool.begin().await?;
        let r = sqlx::query("INSERT OR IGNORE INTO survey_done (account, class_id, phase) VALUES (?, ?, ?)")
            .bind(account)
            .bind(class_id)
            .bind(phase)
            .execute(&mut *tx)
            .await?;
        if r.rows_affected() == 0 {
            return Ok(false);
        }
        for (q, c) in answers {
            sqlx::query("INSERT INTO survey_answers (id, class_id, scenario_id, phase, question, choice) VALUES (?, ?, ?, ?, ?, ?)")
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(class_id)
                .bind(scenario_id)
                .bind(phase)
                .bind(q)
                .bind(c)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    pub async fn survey_tally(&self, class_id: &str, scenario_id: &str, phase: &str) -> anyhow::Result<Tally> {
        let n: i64 = sqlx::query("SELECT COUNT(*) FROM survey_done WHERE class_id = ? AND phase = ?")
            .bind(class_id)
            .bind(phase)
            .fetch_one(&self.pool)
            .await?
            .get(0);
        let rows = sqlx::query(
            "SELECT question, choice, COUNT(*) FROM survey_answers WHERE class_id = ? AND scenario_id = ? AND phase = ? GROUP BY question, choice",
        )
        .bind(class_id)
        .bind(scenario_id)
        .bind(phase)
        .fetch_all(&self.pool)
        .await?;
        let counts = rows.into_iter().map(|r| ((r.get::<String, _>(0), r.get::<String, _>(1)), r.get::<i64, _>(2) as usize)).collect();
        Ok(Tally { n: n as usize, counts })
    }
}

pub struct Alert {
    pub id: i64,
    pub account: String,
    pub name: String,
    pub category: String,
    pub at: String,
}

impl Store {
    pub async fn add_alert(&self, account: &str, class_id: Option<&str>, category: &str) -> anyhow::Result<()> {
        sqlx::query("INSERT INTO alerts (account, class_id, category, created_at) VALUES (?, ?, ?, datetime('now', 'localtime'))")
            .bind(account)
            .bind(class_id)
            .bind(category)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 班级里还没处理的安全提醒。
    pub async fn alerts(&self, class_id: &str) -> anyhow::Result<Vec<Alert>> {
        let rows = sqlx::query(
            "SELECT al.id, al.account, COALESCE(a.name, al.account), al.category, al.created_at FROM alerts al
             LEFT JOIN accounts a ON a.id = al.account WHERE al.class_id = ? AND al.handled = 0 ORDER BY al.id",
        )
        .bind(class_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|r| Alert { id: r.get(0), account: r.get(1), name: r.get(2), category: r.get(3), at: r.get(4) }).collect())
    }

    pub async fn handle_alert(&self, id: i64, class_id: &str) -> anyhow::Result<bool> {
        let r = sqlx::query("UPDATE alerts SET handled = 1 WHERE id = ? AND class_id = ?").bind(id).bind(class_id).execute(&self.pool).await?;
        Ok(r.rows_affected() > 0)
    }
}

fn class_row(r: sqlx::sqlite::SqliteRow) -> Class {
    let layer: i64 = r.get(4);
    Class { id: r.get(0), name: r.get(1), scenario_id: r.get(2), teacher: r.get(3), review_layer: layer as u32, tier: r.get(5) }
}

/// 密码哈希（Argon2）。
pub fn hash_pw(pw: &str) -> anyhow::Result<String> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    let salt = SaltString::encode_b64(uuid::Uuid::new_v4().as_bytes()).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(argon2::Argon2::default().hash_password(pw.as_bytes(), &salt).map_err(|e| anyhow::anyhow!("{e}"))?.to_string())
}

pub fn check_pw(pw: &str, hash: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    PasswordHash::new(hash).is_ok_and(|h| argon2::Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
}
