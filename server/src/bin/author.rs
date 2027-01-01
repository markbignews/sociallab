//! 作者工具（命令行版）。
//!
//!   cargo run --bin author -- check ../scenarios/campus_fair.yaml
//!   cargo run --bin author -- sim   ../scenarios/campus_fair.yaml --runs 2000 --seed 1
//!   cargo run --release --bin author -- serve      # 图形化编辑界面 http://127.0.0.1:8788
//!
//! check：格式校验 + 静态检查 + 一轮快速模拟，只列出问题。
//! clash：冲突模拟，专门让约定去撞节点，看收不收得了场（规则，不调用模型）。
//! sim：完整的多局模拟报告（结局分布、落地状态、事件素材覆盖、卡牌使用率）。
//! equip：把情景补成 standard 或 pro，写到另一个文件（会调用模型；和界面上的“生成”是同一套流程）。
//! serve：本机的图形化编辑界面（表单编辑 + 故事线预览）。只监听 127.0.0.1，与学生端服务分开。
//! 有“必须修”的问题时退出码为 1。

use std::path::PathBuf;
use std::process::ExitCode;
use yuyu_server::author::{lint, Level};
use yuyu_server::scenario::load_file;
use yuyu_server::sim::{findings, simulate, Style, Summary};

fn usage() -> ExitCode {
    eprintln!("用法：author check <情景.yaml>\n      author sim <情景.yaml> [--runs 每种风格局数] [--seed 种子]\n      author clash <情景.yaml> [--runs 每种玩家局数] [--seed 种子]   # 约定与节点的冲突模拟\n      author equip <情景.yaml> --tier standard|pro --out <新文件.yaml>\n      author tidy <情景.yaml> --out <新文件.yaml> [--endings]   # 整理：引号、碰不到的素材、结局分布；--endings 请模型核对圆满结局\n      author pull <情景.yaml>   # 每对人的亲疏、每件人物会做的事，改掉之后故事变多少\n      author serve\n      author ping     # 发一次模型请求，检查密钥、地址、模型名\n      author mcp      # MCP 服务（标准输入输出），供 Codex、Claude Code 等接入\n      author pro <情景.yaml> [--runs 局数] [--seed 种子] [--out 目录]   # 用模型人物完整跑几局（会调用模型）");
    ExitCode::from(2)
}

/// 向配置的模型发一次请求，看密钥、地址、模型名对不对。
fn ping() -> ExitCode {
    let Some(llm) = yuyu_server::llm::Llm::from_env() else {
        println!("✗ 没有找到 YUYU_LLM_KEY（环境变量或 ~/.config/yuyu/llm.env）");
        return ExitCode::from(1);
    };
    let t = std::time::Instant::now();
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    match rt.block_on(llm.json("只输出一个 json 对象。", "输出 json：{\"ok\": true}", 200, std::time::Duration::from_secs(30))) {
        Ok(_) => {
            println!("✓ 模型可用：{}（{:.1} 秒）", llm.model, t.elapsed().as_secs_f32());
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("✗ {}：{e}", llm.model);
            ExitCode::from(1)
        }
    }
}

/// 生成流程最后的整理，单独跑一遍；--endings 另请模型核对圆满的结局来得合不合理。不覆盖原文件。
fn tidy(args: &[String]) -> ExitCode {
    let Some(out) = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)) else { return usage() };
    if std::path::Path::new(out).exists() {
        println!("✗ {out} 已经存在，换一个文件名");
        return ExitCode::from(1);
    }
    let r = load_file(&PathBuf::from(&args[0])).map_err(|e| e.to_string()).and_then(|sc| {
        let (pro, mut log) = (yuyu_server::tier::missing(&sc, yuyu_server::tier::Tier::Pro).is_empty(), Vec::new());
        let mut v = serde_json::to_value(&sc).map_err(|e| e.to_string())?;
        yuyu_server::draft::tidy(&mut v, pro, &mut log);
        if args.iter().any(|a| a == "--endings") {
            let llm = yuyu_server::llm::Llm::from_env().ok_or("没有模型密钥")?;
            let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            rt.block_on(yuyu_server::earned::mend(&llm, &mut v, &mut log, &mut Default::default()));
        }
        log.iter().for_each(|l| println!("{l}"));
        let s = serde_json::from_value(v).map_err(|e| e.to_string())?;
        std::fs::write(out, yuyu_server::scenario::to_yaml(&s)?).map_err(|e| e.to_string())
    });
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("✗ {e}");
            ExitCode::from(1)
        }
    }
}

/// 补成指定版本。不覆盖原文件。
fn equip(args: &[String]) -> ExitCode {
    use yuyu_server::tier::{equip, Tier};
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1));
    let (Some(file), Some(tier), Some(out)) = (args.first(), opt("--tier").and_then(|t| Tier::parse(t)), opt("--out")) else { return usage() };
    if std::path::Path::new(out).exists() {
        println!("✗ {out} 已经存在，换一个文件名");
        return ExitCode::from(1);
    }
    let sc = match load_file(&PathBuf::from(file)) {
        Ok(s) => s,
        Err(e) => {
            println!("✗ {e}");
            return ExitCode::from(1);
        }
    };
    let Some(llm) = yuyu_server::llm::Llm::from_env() else {
        println!("✗ 没有模型密钥");
        return ExitCode::from(1);
    };
    let mut v = serde_json::to_value(&sc).expect("情景可以转成 JSON");
    let (before, mut log) = (yuyu_server::llm::used(), Vec::new());
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    let left = rt.block_on(equip(&llm, &mut v, tier, &mut log, &|m| println!("… {m}"), &mut Default::default()));
    for l in log.iter().chain(&yuyu_server::llm::used_since(&before)) {
        println!("{l}");
    }
    let done = serde_json::from_value(v).map_err(|e| e.to_string()).and_then(|s| yuyu_server::scenario::to_yaml(&s)).and_then(|y| std::fs::write(out, y).map_err(|e| e.to_string()));
    match done {
        Ok(()) if left.is_empty() => ExitCode::SUCCESS,
        Ok(()) => ExitCode::from(1),
        Err(e) => {
            println!("✗ 没有保存：{e}");
            ExitCode::from(1)
        }
    }
}

fn pct(n: usize, d: usize) -> String {
    format!("{:5.1}%", if d == 0 { 0.0 } else { n as f64 * 100.0 / d as f64 })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("serve") {
        return serve::run();
    }
    if args.first().map(String::as_str) == Some("ping") {
        return ping();
    }
    if args.first().map(String::as_str) == Some("tidy") && args.len() > 1 {
        return tidy(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("equip") {
        return equip(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("mcp") {
        return mcp::run();
    }
    if args.first().map(String::as_str) == Some("pro") {
        return prorun::main(&args[1..]);
    }
    let (Some(cmd), Some(file)) = (args.first(), args.get(1)) else { return usage() };
    let mut runs = 500usize;
    let mut seed = 1u64;
    let mut pro = false;
    let mut it = args.iter().skip(2);
    while let Some(a) = it.next() {
        if a == "--pro" {
            pro = true;
            continue;
        }
        match (a.as_str(), it.next()) {
            ("--runs", Some(v)) => runs = v.parse().unwrap_or(runs),
            ("--seed", Some(v)) => seed = v.parse().unwrap_or(seed),
            _ => return usage(),
        }
    }

    let sc = match load_file(&PathBuf::from(file)) {
        Ok(s) => s,
        Err(e) => {
            println!("✗ 读不了这个文件：{e}");
            return ExitCode::from(1);
        }
    };
    println!("情景：{}（{}，第 {} 版）  推演 {} 单元 + 复盘 1 节\n", sc.title, sc.id, sc.version, sc.units);

    let errs = sc.validate();
    if !errs.is_empty() {
        println!("✗ 格式校验没通过（{} 处），先修这些：", errs.len());
        for e in &errs {
            println!("  - {e}");
        }
        return ExitCode::from(1);
    }
    println!("✓ 格式校验通过");

    match cmd.as_str() {
        "check" => {
            let lints = lint(&sc);
            let sum = simulate(&sc, runs.min(500), seed);
            let fs = findings(&sc, &sum);
            let must = lints.iter().filter(|l| l.level == Level::Warn).count() + fs.iter().filter(|f| f.warn).count();
            let notes = lints.len() + fs.len() - must;
            println!("\n静态检查");
            if lints.is_empty() {
                println!("  ✓ 没有问题");
            }
            for l in &lints {
                println!("  {} {}", if l.level == Level::Warn { "⚠" } else { "·" }, l.msg);
            }
            println!("\n快速模拟（{} 局）", sum.runs);
            if fs.is_empty() {
                println!("  ✓ 没有问题");
            }
            for f in &fs {
                println!("  {} {}", if f.warn { "⚠" } else { "·" }, f.msg);
            }
            println!("\n合计：⚠ 需要处理 {must} 项，· 提醒 {notes} 项");
            if must > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
        }
        "sim" => {
            let sum = yuyu_server::sim::simulate_mode(&sc, runs, seed, pro);
            if pro {
                println!("（Pro：人物 Agent 参与，规则版）");
            }
            print_sim(&sc, &sum);
            let fs = findings(&sc, &sum);
            println!("\n发现");
            if fs.is_empty() {
                println!("  ✓ 没有问题");
            }
            for f in &fs {
                println!("  {} {}", if f.warn { "⚠" } else { "·" }, f.msg);
            }
            ExitCode::SUCCESS
        }
        "clash" => print_clash(&sc, runs, seed),
        // 每个条件单独改掉，故事变多少
        "pull" => {
            yuyu_server::weave::pulls(&sc).iter().for_each(|p| println!("{:>3.0}  {}", p.most(), p.say()));
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}

/// 有一条规矩被破坏就算不通过。
fn print_clash(sc: &yuyu_server::scenario::Scenario, runs: usize, seed: u64) -> ExitCode {
    use yuyu_server::clash::{simulate, stress, Tally};
    use yuyu_server::promise::{touches, Outcome};
    if sc.promises.is_empty() {
        println!("这个情景没有写约定，只用随机编的约定检查规矩。");
    }
    let mut bad: Vec<String> = Vec::new();
    for pro in [false, true].into_iter().filter(|_| !sc.promises.is_empty()) {
        println!("\n{}，每种玩家 {runs} 局（每局都与“同样行动、没有约定”对照）", if pro { "人物会自己行动（Pro）" } else { "Standard" });
        for (f, t) in simulate(sc, runs, seed, pro) {
            let o = |k| t.outcomes.get(&k).copied().unwrap_or(0);
            println!("  {}：约定 {} 件（做到 {}，没做到 {}，来不及 {}），给关键场面让路 {} 次", f.name(), t.made, o(Outcome::Kept), o(Outcome::Broken), o(Outcome::Void), t.yielded);
            println!(
                "      因约定而变：结局 {}，节点结果 {}，节点时间 {}，漏掉必经体验 {}；结局分布最多偏 {:.1} 个百分点；违反规矩 {} 处",
                pct(t.ending_flips, t.runs).trim(), pct(t.landing_flips, t.runs).trim(), pct(t.timing_flips, t.runs).trim(), pct(t.musts_lost, t.runs).trim(), t.drift(), t.broken_rules.len()
            );
            for e in &sc.endings {
                print!("      {} {} → {}", e.label, pct(*t.base.get(&e.id).unwrap_or(&0), t.runs).trim(), pct(*t.endings.get(&e.id).unwrap_or(&0), t.runs).trim());
            }
            println!();
            bad.extend(t.broken_rules);
        }
    }
    let sets = (runs / 10).max(20);
    for pro in [false, true] {
        let t: Tally = stress(sc, sets, 10, seed, pro);
        println!("\n随机编的约定{}：{} 套，共 {} 局，约定 {} 件，违反规矩 {} 处", if pro { "（Pro）" } else { "" }, sets, t.runs, t.made, t.broken_rules.len());
        bad.extend(t.broken_rules);
    }
    let touch = touches(sc);
    if !touch.is_empty() {
        println!("\n约定能影响到的主线（经由当事人的信任）");
        for (r, v) in touch {
            println!("  {}：{}", sc.role(&r).map_or(r.as_str(), |x| x.name.as_str()), v.join("；"));
        }
    }
    bad.sort();
    bad.dedup();
    for b in &bad {
        println!("  ⚠ {b}");
    }
    println!("\n{}", if bad.is_empty() { "✓ 每一局都收住了" } else { "✗ 有收不住的情况" });
    if bad.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

fn print_sim(sc: &yuyu_server::scenario::Scenario, s: &Summary) {
    println!("\n结局分布（共 {} 局，每种风格 {} 局）", s.runs, s.runs / Style::ALL.len());
    print!("  {:<14}", "");
    for st in Style::ALL {
        print!("{:>9}", st.name());
    }
    println!("{:>9}", "合计");
    for e in &sc.endings {
        print!("  {:<14}", e.label);
        for st in Style::ALL {
            let m = &s.by_style[&st];
            let total: usize = m.values().sum();
            print!("{:>10}", pct(m.get(&e.id).copied().unwrap_or(0), total));
        }
        println!("{:>10}", pct(s.endings.get(&e.id).copied().unwrap_or(0), s.runs));
    }

    if !sc.musts.is_empty() {
        println!("\n必经体验：经历到的比例");
        for m in &sc.musts {
            print!("  {:<14}", "");
            for st in Style::ALL {
                print!("{:>9.1}%", 100.0 - s.missed(&m.id, st));
            }
            println!("   {}", m.text);
        }
    }

    println!("\n落地状态");
    for n in &sc.nodes {
        let m = s.landings.get(&n.id);
        let fired: usize = m.map_or(0, |m| m.values().sum());
        let fb = s.fallbacks.get(&n.id).copied().unwrap_or(0);
        println!("  {}  {}（保底触发 {}）", n.id, n.purpose, pct(fb, fired).trim());
        for l in &n.landings {
            println!("      {}  {}", pct(m.and_then(|m| m.get(&l.id)).copied().unwrap_or(0), fired), l.label);
        }
    }

    println!("\n事件素材出现率（按局）");
    for st in &sc.storylets {
        println!("  {}  {}", pct(s.storylets.get(&st.id).copied().unwrap_or(0), s.runs), st.id);
    }

    if !sc.props.is_empty() {
        println!("\n桌上的东西出现率（按局）");
        for p in &sc.props {
            let n = s.props.get(&p.id).copied().unwrap_or(0);
            println!("  {}  {}{}", pct(n, s.runs), p.name, if n == 0 { "　⚠ 模拟中从没出现，检查出现条件" } else { "" });
        }
    }

    println!("\n行动卡使用率");
    for c in &sc.cards {
        println!("  {}  {}", pct(s.cards.get(&c.id).copied().unwrap_or(0), s.card_total), c.name);
    }
}

/// 图形化编辑界面的本机服务。
mod serve {
    use axum::extract::Query;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde::Deserialize;
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::process::ExitCode;
    use tower_http::services::ServeDir;
    use yuyu_server::author::{lint, Level};
    use yuyu_server::scenario::{parse_yaml, to_yaml, Scenario};
    use yuyu_server::sim::{findings, simulate, Style};

    pub(crate) fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
    }
    pub(crate) fn dir() -> PathBuf {
        std::env::var("YUYU_SCENARIOS").map(PathBuf::from).unwrap_or_else(|_| root().join("scenarios"))
    }
    /// 只接受 scenarios 目录下的 .yaml 文件名，不接受路径。
    pub(crate) fn safe(name: &str) -> Option<PathBuf> {
        let ok = name.ends_with(".yaml")
            && !name.starts_with('.')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
        ok.then(|| dir().join(name))
    }

    pub fn run() -> ExitCode {
        let rt = tokio::runtime::Runtime::new().expect("tokio");
        rt.block_on(async {
            let addr = std::env::var("YUYU_AUTHOR_ADDR").unwrap_or_else(|_| "127.0.0.1:8788".into());
            if let Err(e) = edition() {
                eprintln!("{e}");
                return ExitCode::from(1);
            }
            let web = root().join("author-web");
            let app = Router::new()
                .route("/api/files", get(files))
                .route("/api/file", get(file))
                .route("/api/check", post(check))
                .route("/api/save", post(save))
                .route("/api/try", post(try_start))
                .route("/api/try/next", post(try_next))
                .route("/api/make", post(make_start).get(make_poll))
                .route("/api/make/stop", post(make_stop))
                .route("/api/agent", post(agent_turn))
                .route("/api/edition", get(edition_info))
                .merge(
                    Router::new()
                        .route("/api/lab/factors", post(lab_factors))
                        .route("/api/lab/compare", post(lab_compare))
                        .route("/api/lab/export", post(lab_export))
                        .route("/api/lab/group", post(lab_group))
                        .route("/api/lab/play", post(lab_play).get(lab_poll))
                        .route_layer(axum::middleware::from_fn(pro_only)),
                )
                .fallback_service(ServeDir::new(web));
            let listener = match tokio::net::TcpListener::bind(&addr).await {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("无法监听 {addr}：{e}");
                    return ExitCode::from(1);
                }
            };
            println!("YUYU Social Studio：http://{addr}  （情景目录 {}）", dir().display());
            axum::serve(listener, app).await.map(|_| ExitCode::SUCCESS).unwrap_or(ExitCode::from(1))
        })
    }

    async fn files() -> Json<Value> {
        let mut v: Vec<String> = std::fs::read_dir(dir())
            .map(|it| {
                it.filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| safe(n).is_some())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        Json(json!(v))
    }

    #[derive(Deserialize)]
    struct NameQ {
        name: String,
    }

    async fn file(Query(q): Query<NameQ>) -> Json<Value> {
        let Some(p) = safe(&q.name) else { return Json(json!({ "error": "文件名不合法" })) };
        let text = match std::fs::read_to_string(&p) {
            Ok(t) => t,
            Err(e) => return Json(json!({ "error": e.to_string() })),
        };
        match parse_yaml(&text) {
            Ok(sc) => Json(json!({ "scenario": sc })),
            Err(e) => Json(json!({ "error": format!("YAML 无法解析：{e}"), "raw": text })),
        }
    }

    fn report(sc: &Scenario, runs: usize) -> Value {
        let errors = sc.validate();
        if !errors.is_empty() {
            return json!({ "errors": errors });
        }
        let lints: Vec<Value> =
            lint(sc).into_iter().map(|l| json!({ "warn": l.level == Level::Warn, "msg": l.msg })).collect();
        let sum = simulate(sc, runs, 1);
        let mut fs: Vec<Value> = findings(sc, &sum).into_iter().map(|f| json!({ "warn": f.warn, "msg": f.msg })).collect();
        // 有 Pro 内容时，附上规则版 Pro 的统计
        if yuyu_server::pro::has_pro_content(sc) {
            let p = yuyu_server::pro::stats(sc, 60, 7);
            for w in p["warnings"].as_array().into_iter().flatten() {
                fs.push(json!({ "warn": true, "msg": format!("Pro：{}", w.as_str().unwrap_or("")) }));
            }
            let line = |k: &str| p[k].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("，")).unwrap_or_default();
            fs.push(json!({ "warn": false, "msg": format!("Pro 结局：{}", line("endings")) }));
            if !sc.acts.is_empty() {
                fs.push(json!({ "warn": false, "msg": format!("Pro 人物行动发生的比例：{}", line("acts")) }));
            }
            fs.push(json!({ "warn": false, "msg": format!("Pro：平均每局人物之间私下传话 {} 次；{} 的局里有人主动来找你", p["gossip_per_run"].as_str().unwrap_or(""), p["someone_comes_to_player"].as_str().unwrap_or("")) }));
        }
        let by_style: Vec<Value> = Style::ALL
            .iter()
            .map(|st| {
                let m = sum.by_style.get(st).cloned().unwrap_or_default();
                let missed: std::collections::BTreeMap<&str, f64> = sc.musts.iter().map(|x| (x.id.as_str(), sum.missed(&x.id, *st))).collect();
                json!({ "style": st.name(), "endings": m, "runs": m.values().sum::<usize>(), "missed": missed })
            })
            .collect();
        json!({
            "errors": [],
            "lints": lints,
            "findings": fs,
            "versions": yuyu_server::tier::versions(sc),
            "sim": {
                "runs": sum.runs,
                "endings": sum.endings,
                "by_style": by_style,
                "landings": sum.landings,
                "fallbacks": sum.fallbacks,
                "storylets": sum.storylets,
                "props": sum.props,
                "cards": sum.cards,
                "card_total": sum.card_total,
            }
        })
    }

    #[derive(Deserialize)]
    struct CheckReq {
        scenario: Value,
        runs: Option<usize>,
    }

    // ───────── 生成：选版本 → 一段设想（或现有情景）→ 成稿 ─────────
    // 要一两分钟，放到后台跑，界面隔一会儿来问走到哪一步了。同时只跑一份。
    #[derive(Default)]
    struct Job {
        id: String,
        steps: Vec<String>,
        result: Option<Value>,
        task: Option<tokio::task::AbortHandle>,
    }
    static JOB: std::sync::Mutex<Option<Job>> = std::sync::Mutex::new(None);

    fn with_job<T>(id: &str, f: impl FnOnce(&mut Job) -> T) -> Option<T> {
        JOB.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|j| j.id == id).map(f)
    }

    #[derive(Deserialize)]
    struct MakeReq {
        tier: String,
        #[serde(default)]
        premise: String,
        /// k12（默认）/ college
        #[serde(default)]
        stage: String,
        /// romance / sex_ed，默认都不写
        #[serde(default)]
        topics: Vec<String>,
        /// 给了就是把这份情景补成指定版本，不给就是从设想新写
        scenario: Option<Value>,
    }
    async fn make_start(Json(req): Json<MakeReq>) -> Json<Value> {
        use yuyu_server::tier::{self, Tier};
        let no = |m: &str| Json(json!({ "ok": false, "message": m }));
        let Some(t) = Tier::parse(&req.tier) else { return no("先选一个版本") };
        let kind = match yuyu_server::draft::Kind::parse(&req.stage, &req.topics) {
            Ok(k) => k,
            Err(e) => return no(&e),
        };
        let Some(llm) = yuyu_server::llm::Llm::from_env() else { return no("没有模型密钥，无法生成") };
        match &req.scenario {
            None if req.premise.trim().chars().count() < 10 => return no("写一两句：谁、在哪、因为什么事卡住了"),
            Some(s) if !yuyu_server::draft::problems(s).is_empty() => return no("这个情景还有格式问题，先修好"),
            _ => {}
        }
        let id = uuid::Uuid::new_v4().to_string();
        {
            let mut slot = JOB.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(old) = slot.as_ref().filter(|j| j.result.is_none()).and_then(|j| j.task.as_ref()) {
                old.abort();
            }
            *slot = Some(Job { id: id.clone(), ..Default::default() });
        }
        let jid = id.clone();
        let task = tokio::spawn(async move {
            let say = |m: &str| {
                with_job(&jid, |j| j.steps.push(m.to_string()));
            };
            let before = yuyu_server::llm::used();
            let mut r = match req.scenario {
                Some(mut v) => {
                    let mut log = Vec::new();
                    let before = v.clone();
                    let missing = tier::equip(&llm, &mut v, t, &mut log, &say, &mut Default::default()).await;
                    if v == before && !missing.is_empty() {
                        json!({ "ok": false, "message": log.join("；") })
                    } else {
                        json!({ "ok": true, "scenario": v, "errors": [], "log": log, "missing": missing })
                    }
                }
                None => match tier::make(&llm, &req.premise, &kind, t, &say).await {
                    Ok((v, errors, log, missing)) => json!({ "ok": true, "scenario": v, "errors": errors, "log": log, "missing": missing }),
                    Err(e) => json!({ "ok": false, "message": format!("生成失败：{e}") }),
                },
            };
            r["usage"] = json!(yuyu_server::llm::used_since(&before));
            with_job(&jid, |j| j.result = Some(r));
        });
        with_job(&id, |j| j.task = Some(task.abort_handle()));
        // 任务万一中途崩了，也要让界面知道
        let wid = id.clone();
        tokio::spawn(async move {
            if task.await.is_err() {
                with_job(&wid, |j| j.result = Some(json!({ "ok": false, "message": "已停止" })));
            }
        });
        Json(json!({ "ok": true, "job": id }))
    }

    #[derive(Deserialize)]
    struct JobQ {
        job: String,
    }
    async fn make_poll(Query(q): Query<JobQ>) -> Json<Value> {
        Json(with_job(&q.job, |j| json!({ "steps": j.steps, "result": j.result })).unwrap_or_else(|| json!({ "steps": [], "result": { "ok": false, "message": "这次生成已经被新的替换" } })))
    }
    async fn make_stop(Json(q): Json<JobQ>) -> Json<Value> {
        with_job(&q.job, |j| j.task.as_ref().map(|t| t.abort()));
        Json(json!({ "ok": true }))
    }

    // ───────── 实验台 ─────────
    #[derive(Deserialize)]
    struct LabReq {
        scenario: Value,
        #[serde(default)]
        factor: String,
        #[serde(default)]
        values: Vec<String>,
        #[serde(default)]
        runs: usize,
        #[serde(default)]
        seed: u64,
        /// 演一局：人物由模型决定
        #[serde(default)]
        free: bool,
    }

    /// 这份 YUYU Social Studio 随哪个版本提供。研究功能只随 Pro 开放。
    pub(crate) fn edition() -> Result<yuyu_server::tier::Tier, String> {
        match std::env::var("YUYU_STUDIO_EDITION") {
            Ok(v) if !v.trim().is_empty() => yuyu_server::tier::Tier::parse(v.trim()).ok_or_else(|| format!("YUYU_STUDIO_EDITION 写的是“{v}”：可以写 lite、standard、pro")),
            _ => Ok(yuyu_server::tier::Tier::Pro),
        }
    }
    pub(crate) fn research() -> bool {
        edition() == Ok(yuyu_server::tier::Tier::Pro)
    }
    pub(crate) const PRO_ONLY: &str = "研究功能只随 Pro 提供";
    async fn edition_info() -> Json<Value> {
        Json(json!({ "research": research() }))
    }
    async fn pro_only(req: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
        use axum::response::IntoResponse;
        if research() { next.run(req).await } else { (axum::http::StatusCode::FORBIDDEN, no(PRO_ONLY)).into_response() }
    }

    fn lab_scenario(v: Value) -> Result<Scenario, String> {
        let sc: Scenario = serde_json::from_value(v).map_err(|e| format!("数据不完整：{e}"))?;
        let errs = sc.validate();
        if errs.is_empty() { Ok(sc) } else { Err(format!("还有 {} 处格式问题，先修好", errs.len())) }
    }
    fn no(m: impl Into<String>) -> Json<Value> {
        Json(json!({ "ok": false, "message": m.into() }))
    }
    async fn lab_run(req: LabReq) -> Result<(Scenario, yuyu_server::lab::Trial), String> {
        let sc = lab_scenario(req.scenario)?;
        tokio::task::spawn_blocking(move || {
            let t = yuyu_server::lab::run(&sc, &req.factor, &req.values, (req.runs / 5).clamp(4, 200), req.seed)?;
            Ok((sc, t))
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn lab_factors(Json(req): Json<LabReq>) -> Json<Value> {
        match lab_scenario(req.scenario) {
            Ok(sc) => Json(json!({ "ok": true, "factors": yuyu_server::lab::factors(&sc) })),
            Err(e) => no(e),
        }
    }
    async fn lab_compare(Json(req): Json<LabReq>) -> Json<Value> {
        match lab_run(req).await {
            Ok((sc, t)) => Json(json!({ "ok": true, "table": yuyu_server::lab::table(&sc, &t) })),
            Err(e) => no(e),
        }
    }
    async fn lab_export(Json(req): Json<LabReq>) -> axum::response::Response {
        use axum::response::IntoResponse;
        match lab_run(req).await {
            Ok((sc, t)) => ([(axum::http::header::CONTENT_TYPE, "application/zip")], yuyu_server::lab::export(&sc, &t)).into_response(),
            Err(e) => (axum::http::StatusCode::BAD_REQUEST, no(e)).into_response(),
        }
    }
    /// 把某一组变成一份独立的情景，用来试玩或另存。
    async fn lab_group(Json(req): Json<LabReq>) -> Json<Value> {
        let r = lab_scenario(req.scenario).and_then(|sc| yuyu_server::lab::with(&sc, &req.factor, req.values.first().map_or("", |v| v.as_str())));
        match r {
            Ok(sc) => Json(json!({ "ok": true, "scenario": sc })),
            Err(e) => no(e),
        }
    }

    fn played(sc: &Scenario, w: &yuyu_server::engine::World, ev: &[yuyu_server::engine::Event], seed: u64) -> Value {
        let ending = sc.endings.iter().find(|e| Some(&e.id) == w.ending.as_ref());
        json!({
            "ok": true, "simulated": true, "scenario": sc.id, "title": sc.title, "version": sc.version, "seed": seed,
            "mode": if w.models.is_empty() { "fixed" } else { "free" }, "models": w.models,
            "ending": ending.map(|e| &e.label), "ending_text": w.generated.ending.as_ref().or(ending.map(|e| &e.summary)),
            "backstage": yuyu_server::lab::backstage(sc, w, ev, true), "thoughts": w.agents.thoughts,
        })
    }
    // 模型人物演一局要一两分钟：后台跑，界面来问。同时只跑一局，不影响正在进行的生成。
    type Playing = Option<(String, Option<Value>, Option<tokio::task::AbortHandle>)>;
    static PLAYING: std::sync::Mutex<Playing> = std::sync::Mutex::new(None);

    async fn lab_play(Json(req): Json<LabReq>) -> Json<Value> {
        let sc = match lab_scenario(req.scenario) {
            Ok(s) => s,
            Err(e) => return no(e),
        };
        let seed = req.seed;
        if !req.free {
            let w = yuyu_server::lab::play(&sc, Style::Explorer, seed, 0).world;
            let (w, ev) = yuyu_server::lab::replayed(&sc, &w);
            return Json(played(&sc, &w, &ev, seed));
        }
        let Some(llm) = yuyu_server::llm::Llm::from_env().map(std::sync::Arc::new) else { return no("没有模型密钥，只能用“固定”") };
        let id = uuid::Uuid::new_v4().to_string();
        let set = |id: &str, v: Value| {
            let mut p = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(x) = p.as_mut().filter(|x| x.0 == id) {
                x.1 = Some(v);
            }
        };
        if let Some((_, None, Some(t))) = PLAYING.lock().unwrap_or_else(|e| e.into_inner()).replace((id.clone(), None, None)) {
            t.abort();
        }
        let jid = id.clone();
        let task = tokio::spawn(async move {
            let mut r = super::prorun::one(&llm, &sc, seed).await;
            r.world.models.insert(llm.model.clone());
            set(&jid, played(&sc, &r.world, &r.events, seed));
        });
        if let Some(x) = PLAYING.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|x| x.0 == id) {
            x.2 = Some(task.abort_handle());
        }
        let wid = id.clone();
        tokio::spawn(async move {
            if task.await.is_err() {
                set(&wid, json!({ "ok": false, "message": "没有演完" }));
            }
        });
        Json(json!({ "ok": true, "job": id }))
    }
    async fn lab_poll(Query(q): Query<JobQ>) -> Json<Value> {
        let p = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        Json(match p.as_ref().filter(|x| x.0 == q.job) {
            Some((_, Some(v), _)) => v.clone(),
            Some(_) => json!({ "ok": true, "job": q.job }),
            None => json!({ "ok": false, "message": "已经换成新的一局" }),
        })
    }

    // ───────── 作者助手 ─────────
    // 会话放在内存里：作者每说一句，带上编辑器里当前的情景；助手改过的情景随结果返回编辑器。
    static AGENTS: std::sync::OnceLock<tokio::sync::Mutex<std::collections::HashMap<String, yuyu_server::agent::Session>>> = std::sync::OnceLock::new();

    #[derive(Deserialize)]
    struct AgentReq {
        session: Option<String>,
        message: String,
        scenario: Value,
    }
    async fn agent_turn(Json(req): Json<AgentReq>) -> Json<Value> {
        let Some(llm) = yuyu_server::llm::Llm::from_env() else {
            return Json(json!({ "ok": false, "message": "没有模型密钥，助手不可用" }));
        };
        let map = AGENTS.get_or_init(Default::default);
        let id = req.session.filter(|s| !s.is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let mut s = map.lock().await.remove(&id).unwrap_or_else(yuyu_server::agent::Session::new);
        // 作者可能在两轮之间手动改过：以编辑器里的为准，并告诉助手
        let edited = !s.msgs.is_empty() && s.doc != req.scenario;
        s.doc = req.scenario;
        let msg = if edited { format!("（作者在编辑器里手动改过情景，需要时重新 read）{}", req.message) } else { req.message };
        let t = yuyu_server::agent::turn(&llm, &mut s, &msg).await;
        let doc = s.doc.clone();
        map.lock().await.insert(id.clone(), s);
        Json(json!({ "ok": true, "session": id, "turn": t, "scenario": doc }))
    }

    // ───────── 一键试玩 ─────────
    // 在本机另开一个端口，启动一份和课堂完全相同的学生端：数据库是临时文件，只装当前编辑中的情景，
    // 预先建好试玩班级与账号，浏览器免密码进入。复盘课由作者工具代替老师逐层打开。
    struct Trial {
        app: yuyu_server::api::App,
        task: tokio::task::JoinHandle<()>,
        db: PathBuf,
    }
    static TRIAL: tokio::sync::Mutex<Option<Trial>> = tokio::sync::Mutex::const_new(None);

    #[derive(Deserialize)]
    struct TryReq {
        scenario: Value,
        tier: String,
        /// Pro：人物固定，不用模型
        #[serde(default)]
        fixed: bool,
    }

    async fn try_start(Json(req): Json<TryReq>) -> Json<Value> {
        if req.fixed && !research() {
            return no(PRO_ONLY);
        }
        let sc: Scenario = match serde_json::from_value(req.scenario) {
            Ok(s) => s,
            Err(e) => return Json(json!({ "ok": false, "message": format!("数据不完整：{e}") })),
        };
        let errs = sc.validate();
        if !errs.is_empty() {
            return Json(json!({ "ok": false, "message": format!("还有 {} 处格式问题，先修好再试玩", errs.len()) }));
        }
        match start_trial(sc, yuyu_server::tier::Tier::parse(&req.tier).unwrap_or(yuyu_server::tier::Tier::Lite).id(), req.fixed).await {
            Ok((url, has_llm)) => Json(json!({ "ok": true, "url": url, "llm": has_llm })),
            Err(e) => Json(json!({ "ok": false, "message": format!("试玩启动失败：{e}") })),
        }
    }

    async fn start_trial(sc: Scenario, tier: &str, fixed: bool) -> anyhow::Result<(String, bool)> {
        use std::collections::BTreeMap;
        use std::sync::Arc;
        use yuyu_server::store::{Account, Class, Store};
        let mut slot = TRIAL.lock().await;
        if let Some(old) = slot.take() {
            old.task.abort();
            let _ = std::fs::remove_file(&old.db);
        }
        // 清掉以前（包括上次退出作者工具时）留下的试玩数据库
        if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("yuyu_try_") && (n.ends_with(".db") || n.ends_with(".db-wal") || n.ends_with(".db-shm")) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let db = std::env::temp_dir().join(format!("yuyu_try_{}.db", uuid::Uuid::new_v4()));
        let store = Store::open(&format!("sqlite:{}", db.display())).await?;
        store
            .put_class(&Class { id: "try".into(), name: "试玩".into(), scenario_id: sc.id.clone(), teacher: "author_t".into(), review_layer: 0, tier: tier.into() })
            .await?;
        // 密码字段放一个不可能匹配的值：只能用下面的令牌进入
        store.put_account(&Account { id: "author".into(), name: "作者试玩".into(), role: "student".into(), class_id: Some("try".into()) }, "!").await?;
        let token = store.new_token("author").await?;
        let llm = yuyu_server::llm::Llm::from_env().map(Arc::new);
        let has_llm = llm.is_some();
        let app = Arc::new(yuyu_server::api::Inner {
            store,
            scenarios: BTreeMap::from([(sc.id.clone(), Arc::new(sc))]),
            lock: tokio::sync::Mutex::new(()),
            talks: Default::default(),
            llm,
            min_group: 1,
            classroom: true,
            topics: vec![yuyu_server::scenario::Topic::Romance, yuyu_server::scenario::Topic::SexEd],
            fixed,
        });
        let cookie = format!("yuyu_token={token}; HttpOnly; SameSite=Lax; Path=/");
        let router = yuyu_server::api::router(app.clone())
            .route(
                "/try/enter",
                get(move || {
                    let cookie = cookie.clone();
                    async move {
                        (axum::http::StatusCode::FOUND, [(axum::http::header::SET_COOKIE, cookie), (axum::http::header::LOCATION, "/play.html".to_string())])
                    }
                }),
            )
            .fallback_service(ServeDir::new(root().join("web")));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        *slot = Some(Trial { app, task, db });
        Ok((format!("http://127.0.0.1:{port}/try/enter"), has_llm))
    }

    async fn try_next() -> Json<Value> {
        let slot = TRIAL.lock().await;
        let Some(t) = slot.as_ref() else { return Json(json!({ "ok": false, "message": "还没有开始试玩" })) };
        let layer = match t.app.store.class("try").await {
            Ok(Some(c)) => c.review_layer,
            _ => return Json(json!({ "ok": false, "message": "试玩数据丢失，请重新开始" })),
        };
        if layer >= 5 {
            return Json(json!({ "ok": false, "message": "复盘课的各层都已经打开" }));
        }
        match t.app.store.set_class_layer("try", layer + 1).await {
            Ok(()) => Json(json!({ "ok": true, "layer": layer + 1 })),
            Err(e) => Json(json!({ "ok": false, "message": e.to_string() })),
        }
    }

    async fn check(Json(req): Json<CheckReq>) -> Json<Value> {
        let sc: Scenario = match serde_json::from_value(req.scenario) {
            Ok(s) => s,
            Err(e) => return Json(json!({ "errors": [format!("数据不完整：{e}")] })),
        };
        let runs = req.runs.unwrap_or(200).min(2000);
        // 模拟是纯计算，放到阻塞线程，避免卡住服务。
        let v = tokio::task::spawn_blocking(move || report(&sc, runs))
            .await
            .unwrap_or_else(|e| json!({ "errors": [e.to_string()] }));
        Json(v)
    }

    #[derive(Deserialize)]
    struct SaveReq {
        name: String,
        scenario: Value,
    }

    async fn save(Json(req): Json<SaveReq>) -> Json<Value> {
        let Some(p) = safe(&req.name) else {
            return Json(json!({ "ok": false, "message": "文件名只能用字母、数字、下划线和连字符，以 .yaml 结尾" }));
        };
        let sc: Scenario = match serde_json::from_value(req.scenario) {
            Ok(s) => s,
            Err(e) => return Json(json!({ "ok": false, "message": format!("数据不完整，没有保存：{e}") })),
        };
        let yaml = match to_yaml(&sc) {
            Ok(y) => y,
            Err(e) => return Json(json!({ "ok": false, "message": e })),
        };
        let mut backup = None;
        if p.exists() {
            let hist = dir().join(".history");
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let b = hist.join(format!("{}.{secs}.yaml", req.name.trim_end_matches(".yaml")));
            if let Err(e) = std::fs::create_dir_all(&hist).and_then(|_| std::fs::copy(&p, &b)) {
                return Json(json!({ "ok": false, "message": format!("备份失败，没有保存：{e}") }));
            }
            backup = Some(b.display().to_string());
        }
        let head = "# 由 YUYU Social Studio 保存。原文件的注释不保留，旧版本在 scenarios/.history/。\n";
        if let Err(e) = std::fs::write(&p, format!("{head}{yaml}")) {
            return Json(json!({ "ok": false, "message": e.to_string() }));
        }
        Json(json!({ "ok": true, "backup": backup, "errors": sc.validate() }))
    }
}

/// MCP 服务：让 Codex、Claude Code 这类 agent 直接读、改、检查、模拟情景文件。
/// 通过标准输入输出收发 JSON-RPC（每行一条）；标准输出只写协议消息，日志写到标准错误。
/// 不需要YUYU Social Lab这边的模型密钥：写作由接入方自己的模型完成，这里只提供确定性的工具。
mod mcp {
    use super::serve::{dir, safe};
    use serde_json::{json, Value};
    use std::io::{BufRead, Write};
    use std::process::ExitCode;
    use yuyu_server::agent;
    use yuyu_server::draft;
    use yuyu_server::scenario::{parse_yaml, to_yaml, Scenario};

    const INSTRUCTIONS: &str = "YUYU Social Lab 的情景创作工具 YUYU Social Studio。情景是校园社交沙盘推演的剧本：人物、信息（谁知道什么）、行动卡、事件素材（学生做某事时的反应）、三节课的关键节点、结局。\
动手前先调用 guide 读格式和写法；改完一定 check；调结局难易先 why 找瓶颈；想确认“学生这样做会发生什么”用 walk。\
涉及人物性格、关系、秘密、结局走向这类创作方向，用户没给明确方向时，先提方案问用户。每次修改前自动备份到 scenarios/.history/。";

    fn tools() -> Value {
        let file = json!({ "type": "string", "description": "情景文件名，如 campus_fair.yaml" });
        let sections = json!({ "type": "string", "enum": ["meta", "roles", "facts", "cards", "storylets", "nodes", "endings", "props", "survey", "open_items", "acts", "musts", "promises"] });
        json!([
            { "name": "guide", "description": "情景格式、写作要求和“有记忆点”的写法。动手写或改之前先读。", "inputSchema": { "type": "object", "properties": {} } },
            { "name": "list_scenarios", "description": "列出情景文件。", "inputSchema": { "type": "object", "properties": {} } },
            { "name": "outline", "description": "一个情景各部分有哪些条目（id 和名字）。", "inputSchema": { "type": "object", "properties": { "file": file }, "required": ["file"] } },
            { "name": "read", "description": "读一个部分的完整内容，可只读指定 id。", "inputSchema": { "type": "object", "properties": { "file": file, "section": sections, "ids": { "type": "array", "items": { "type": "string" } } }, "required": ["file", "section"] } },
            { "name": "edit", "description": "修改情景并保存（先备份）。upsert 按 id 合并到原条目（只写要改的字段，null 删除字段；数组字段整体替换），没有同 id 则新增；remove 按 id 删除；set 替换没有 id 的字段（title、conflict、anchors、player、open_items 等）。修改后格式不对就不保存，返回问题。",
              "inputSchema": { "type": "object", "properties": { "file": file,
                "upsert": { "type": "object", "description": "{部分名: [条目]}" }, "remove": { "type": "object", "description": "{部分名: [id]}" }, "set": { "type": "object" } }, "required": ["file"] } },
            { "name": "create", "description": "新建一个情景文件（文件名不能已存在）。scenario 是完整情景 JSON；格式不对不保存。", "inputSchema": { "type": "object", "properties": { "file": file, "scenario": { "type": "object" } }, "required": ["file", "scenario"] } },
            { "name": "check", "description": "格式校验 + 静态检查 + 多局模拟：结局分布和需要处理的问题。", "inputSchema": { "type": "object", "properties": { "file": file }, "required": ["file"] } },
            { "name": "why", "description": "结局诊断：每个结局条件里每一小句在模拟章末成立的比例，以及条件成立却被前面结局抢走的比例。", "inputSchema": { "type": "object", "properties": { "file": file }, "required": ["file"] } },
            { "name": "review", "description": "写作质量评审（会调用模型）：另一位编辑对照 8 条写法逐条判断有 / 弱 / 缺，附原文依据和一句改法；依据在原文里找不到的标“未核实”。只评不改。", "inputSchema": { "type": "object", "properties": { "file": file }, "required": ["file"] } },
            { "name": "canon", "description": "设定核对（会调用模型）：有没有人说出自己不该知道的事、做了“绝不会做”的事、前后说法打架。每条都按“谁知道什么”的记录核实过，仍可能有误报。只提醒不改。", "inputSchema": { "type": "object", "properties": { "file": file }, "required": ["file"] } },
            { "name": "pro_stats", "description": "规则版 Pro（人物各自行动）跑 500 局：结局分布、每件人物行动发生的比例、信息被私下传开的比例、有人来找主角的比例，以及没发生过的人物行动。不调用模型。", "inputSchema": { "type": "object", "properties": { "file": file }, "required": ["file"] } },
            { "name": "pro_sample", "description": "用模型人物完整跑 1 到 2 局（会调用模型，每局约 2 万词元）：返回学生看到的经过、幕后人物做了什么、心里话、按这一局写的结局，以及裁判作废、拦下的次数。用来看 Pro 的实际效果。", "inputSchema": { "type": "object", "properties": { "file": file, "runs": { "type": "integer", "minimum": 1, "maximum": 2 } }, "required": ["file"] } },
            { "name": "walk", "description": "按指定玩法从头走一遍，返回学生看到的台词、旁白和结局。steps 例：[{\"card\":\"ask_private\",\"target\":\"B\"},{\"finish\":true}]，finish 表示这节课结束。", "inputSchema": { "type": "object", "properties": { "file": file, "steps": { "type": "array", "items": { "type": "object" } } }, "required": ["file", "steps"] } }
        ])
    }

    fn load(file: &str) -> Result<Value, String> {
        let p = safe(file).ok_or("文件名只能用字母、数字、下划线和连字符，以 .yaml 结尾")?;
        let text = std::fs::read_to_string(&p).map_err(|e| format!("读不到 {file}：{e}"))?;
        let sc = parse_yaml(&text).map_err(|e| format!("YAML 无法解析：{e}"))?;
        serde_json::to_value(sc).map_err(|e| e.to_string())
    }

    /// 写入前备份旧文件；格式不对不写。
    fn store(file: &str, v: &Value, must_be_new: bool) -> Result<Value, String> {
        let p = safe(file).ok_or("文件名只能用字母、数字、下划线和连字符，以 .yaml 结尾")?;
        if must_be_new && p.exists() {
            return Err(format!("{file} 已存在；改现有情景请用 edit"));
        }
        let errs = draft::problems(v);
        if !errs.is_empty() {
            return Ok(json!({ "saved": false, "format_errors": errs, "note": "格式不对，没有保存，文件保持原样" }));
        }
        let sc: Scenario = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
        let yaml = to_yaml(&sc)?;
        let mut backup = None;
        if p.exists() {
            let hist = dir().join(".history");
            let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let b = hist.join(format!("{}.{ms}.yaml", file.trim_end_matches(".yaml")));
            std::fs::create_dir_all(&hist).and_then(|_| std::fs::copy(&p, &b)).map_err(|e| format!("备份失败，没有保存：{e}"))?;
            backup = Some(b.display().to_string());
        }
        let head = "# 由 YUYU Social Studio 保存。原文件的注释不保留，旧版本在 scenarios/.history/。\n";
        std::fs::write(&p, format!("{head}{yaml}")).map_err(|e| e.to_string())?;
        Ok(json!({ "saved": true, "backup": backup }))
    }

    fn call(name: &str, a: &Value) -> Result<Value, String> {
        let file = a["file"].as_str().unwrap_or("");
        match name {
            "guide" => Ok(json!(format!("{}\n\n{}\n\n{}\n\n{}\n\n{}\n\n行动卡常用：私下聊聊 ask_private（target 角色）、当众挑明 call_out、公开说出 relay_public（target 信息）、私下告诉 tell_private（target 信息，to 角色）、澄清或道歉 apologize、先观察 observe。\n事件素材的选择：同一张卡、同一目标下，取条件满足的条目里 priority 最高的；相同时取排在后面的。", draft::FORMAT, draft::PROMISE_FORMAT, draft::PRO_FORMAT, draft::RULES, draft::CRAFT))),
            "list_scenarios" => {
                let mut v: Vec<String> = std::fs::read_dir(dir()).map_err(|e| e.to_string())?
                    .filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| safe(n).is_some()).collect();
                v.sort();
                Ok(json!(v))
            }
            "outline" => Ok(agent::outline(&load(file)?)),
            "read" => Ok(agent::read(&load(file)?, a)),
            "check" => Ok(agent::check(&load(file)?)),
            "why" => Ok(agent::why(&load(file)?)),
            "walk" => Ok(agent::walk(&load(file)?, a)),
            "pro_stats" => {
                let doc = load(file)?;
                let errs = draft::problems(&doc);
                if !errs.is_empty() {
                    return Ok(json!({ "format_errors": errs }));
                }
                let sc: Scenario = serde_json::from_value(doc).map_err(|e| e.to_string())?;
                Ok(yuyu_server::pro::stats(&sc, 100, 7))
            }
            "review" => {
                let doc = load(file)?;
                let llm = yuyu_server::llm::Llm::from_env().ok_or("没有配置模型密钥（~/.config/yuyu/llm.env），评审用不了")?;
                let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
                let r = rt.block_on(yuyu_server::review::review(&llm, &doc)).map_err(|e| e.to_string())?;
                Ok(json!({ "summary": yuyu_server::review::summary(&r), "detail": r }))
            }
            "canon" => {
                let doc = load(file)?;
                let llm = yuyu_server::llm::Llm::from_env().ok_or("没有配置模型密钥（~/.config/yuyu/llm.env），设定核对用不了")?;
                let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
                let r = rt.block_on(yuyu_server::canon::audit(&llm, &doc, false)).map_err(|e| e.to_string())?;
                Ok(json!({ "summary": yuyu_server::canon::summary(&r), "detail": r }))
            }
            "pro_sample" if !super::serve::research() => Err(super::serve::PRO_ONLY.into()),
            "pro_sample" => {
                let doc = load(file)?;
                let errs = draft::problems(&doc);
                if !errs.is_empty() {
                    return Ok(json!({ "format_errors": errs }));
                }
                let sc: Scenario = serde_json::from_value(doc).map_err(|e| e.to_string())?;
                let llm = std::sync::Arc::new(yuyu_server::llm::Llm::from_env().ok_or("没有配置模型密钥（~/.config/yuyu/llm.env），模型人物用不了")?);
                let runs = a["runs"].as_u64().unwrap_or(1).clamp(1, 2);
                let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
                let mut out = Vec::new();
                for i in 0..runs {
                    let r = rt.block_on(super::prorun::one(&llm, &sc, 1 + i));
                    out.push(json!({ "ending": r.ending, "transcript": r.text, "model_decisions": r.by_model, "overruled": r.overruled, "lines_blocked": r.stats.lines_blocked, "thoughts_blocked": r.stats.thoughts_blocked, "thoughts_rewritten": r.stats.thoughts_rewritten, "failed_calls": r.stats.failed }));
                }
                Ok(json!(out))
            }
            "edit" => {
                let doc = load(file)?;
                let mut c = draft::merge(&doc, a);
                draft::normalize(&mut c);
                let mut note = vec![];
                draft::drop_shadowed(&mut c, &mut note);
                if c == doc {
                    return Err("没有改动：参数应是 upsert {部分名: [条目]} / remove {部分名: [id]} / set {字段: 值}".into());
                }
                let mut r = store(file, &c, false)?;
                r["note"] = json!(note);
                Ok(r)
            }
            "create" => {
                let mut v = a["scenario"].clone();
                draft::normalize(&mut v);
                store(file, &v, true)
            }
            other => Err(format!("没有 {other} 这个工具")),
        }
    }

    fn handle(m: &Value) -> Option<Value> {
        let id = m.get("id")?.clone(); // 没有 id 的是通知，不回复
        let method = m["method"].as_str().unwrap_or("");
        let result = match method {
            "initialize" => json!({
                "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "yuyu-author", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }),
            "ping" => json!({}),
            "tools/list" => json!({ "tools": tools() }),
            "tools/call" => {
                let name = m["params"]["name"].as_str().unwrap_or("");
                let mut args = m["params"]["arguments"].clone();
                if !args.is_object() {
                    args = json!({});
                }
                match call(name, &args) {
                    Ok(v) => json!({ "content": [{ "type": "text", "text": if let Some(s) = v.as_str() { s.to_string() } else { serde_json::to_string_pretty(&v).unwrap_or_default() } }] }),
                    Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
                }
            }
            _ => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("不支持 {method}") } })),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    pub fn run() -> ExitCode {
        eprintln!("YUYU Social Studio MCP 服务已启动（情景目录 {}）", dir().display());
        let stdin = std::io::stdin();
        let mut out = std::io::stdout();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(m) => handle(&m),
                Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
            };
            if let Some(r) = reply {
                if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                    break;
                }
            }
        }
        ExitCode::SUCCESS
    }
}

/// `author pro`：用模型人物完整跑几局。模拟玩家每局用同一个种子，所以几局之间的不同主要来自人物。
/// 每局写一份经过（学生看到的 + 幕后 + 心里话）到 --out 目录，最后汇总检查结果、耗时和用量。
mod prorun {
    use std::collections::BTreeSet;
    use std::fmt::Write as _;
    use std::process::ExitCode;
    use std::sync::Arc;
    use std::time::Instant;
    use yuyu_server::engine::{self, Event, Step, PLAYER};
    use yuyu_server::mind;
    use yuyu_server::pro;
    use yuyu_server::scenario::{load_file, Scenario};
    use yuyu_server::sim::{candidates, pick, Rng, Style};

    pub fn main(args: &[String]) -> ExitCode {
        let Some(file) = args.first() else { return super::usage() };
        let (mut runs, mut seed, mut out) = (5usize, 1u64, String::from("pro_runs"));
        let mut it = args.iter().skip(1);
        while let Some(a) = it.next() {
            match (a.as_str(), it.next()) {
                ("--runs", Some(v)) => runs = v.parse().unwrap_or(runs),
                ("--seed", Some(v)) => seed = v.parse().unwrap_or(seed),
                ("--out", Some(v)) => out = v.clone(),
                _ => return super::usage(),
            }
        }
        let sc = match load_file(&std::path::PathBuf::from(file)) {
            Ok(s) => s,
            Err(e) => {
                println!("✗ 读不了这个文件：{e}");
                return ExitCode::from(1);
            }
        };
        let Some(llm) = yuyu_server::llm::Llm::from_env().map(Arc::new) else {
            println!("✗ 没有配置模型密钥（~/.config/yuyu/llm.env），跑不了模型人物");
            return ExitCode::from(1);
        };
        let _ = std::fs::create_dir_all(&out);
        let rt = tokio::runtime::Runtime::new().expect("tokio");
        let mut paths = Vec::new();
        let mut ok = true;
        for i in 1..=runs {
            let r = rt.block_on(one(&llm, &sc, seed));
            let f = format!("{out}/{}_{i}.md", sc.id);
            let _ = std::fs::write(&f, &r.text);
            println!(
                "第 {i} 局：{}｜模型决定 {} 次（作废 {}，调用失败 {}）｜拦下台词 {}、心里话 {}｜心里话重写 {}（仍重复不用 {}）｜一次行动平均 {:.1}s 最长 {:.1}s｜收束平均 {:.1}s｜词元 输入 {} 输出 {}｜{f}",
                r.ending, r.by_model, r.overruled, r.stats.failed, r.stats.lines_blocked, r.stats.thoughts_blocked, r.stats.thoughts_rewritten, r.stats.thoughts_dropped,
                avg(&r.act_ms), max(&r.act_ms), avg(&r.end_ms), r.tokens.0, r.tokens.1
            );
            if !r.anchor_ok {
                ok = false;
            }
            paths.push(r.path);
        }
        // 几局之间人物的经过有多不一样
        let mut sims = Vec::new();
        for a in 0..paths.len() {
            for b in a + 1..paths.len() {
                let (x, y) = (&paths[a], &paths[b]);
                let inter = x.intersection(y).count() as f64;
                let uni = x.union(y).count().max(1) as f64;
                sims.push(inter / uni);
            }
        }
        if !sims.is_empty() {
            println!("\n几局之间人物经过的重合度（0 完全不同，1 完全一样）：平均 {:.2}，最高 {:.2}", sims.iter().sum::<f64>() / sims.len() as f64, sims.iter().cloned().fold(0.0, f64::max));
        }
        let (pi, po) = yuyu_server::llm::usage();
        println!("合计词元：输入 {pi}，输出 {po}");
        println!("{}", yuyu_server::llm::used_since(&Default::default()).join("\n"));
        if ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
    }

    fn avg(v: &[u128]) -> f64 {
        if v.is_empty() { 0.0 } else { v.iter().sum::<u128>() as f64 / v.len() as f64 / 1000.0 }
    }
    fn max(v: &[u128]) -> f64 {
        v.iter().max().copied().unwrap_or(0) as f64 / 1000.0
    }

    pub(crate) struct Res {
        pub(crate) text: String,
        pub(crate) ending: String,
        pub(crate) by_model: u32,
        pub(crate) overruled: u32,
        pub(crate) stats: mind::Stats,
        pub(crate) act_ms: Vec<u128>,
        pub(crate) end_ms: Vec<u128>,
        pub(crate) tokens: (u64, u64),
        pub(crate) path: BTreeSet<String>,
        pub(crate) anchor_ok: bool,
        pub(crate) world: engine::World,
        pub(crate) events: Vec<Event>,
    }

    fn name<'a>(sc: &'a Scenario, id: &'a str) -> &'a str {
        sc.role(id).map(|r| r.name.as_str()).unwrap_or(id)
    }

    fn show(sc: &Scenario, evs: &[Event], t: &mut String) {
        for e in evs.iter().filter(|e| e.seen_by(PLAYER)) {
            let _ = match (e.kind.as_str(), e.actor.as_deref()) {
                ("action", _) => writeln!(t, "\n**你：{}**", e.text),
                ("say", Some(a)) => writeln!(t, "- {}：“{}”", name(sc, a), e.text),
                ("narration" | "node", _) => writeln!(t, "- （{}）", e.text),
                ("system", _) => writeln!(t, "\n### {}", e.text),
                _ => Ok(()),
            };
        }
    }

    pub(crate) async fn one(llm: &Arc<yuyu_server::llm::Llm>, sc: &Scenario, seed: u64) -> Res {
        let t0 = yuyu_server::llm::usage();
        let mut stats = mind::Stats::default();
        let talks = yuyu_server::ctx::Talks::default();
        let mut rng = Rng::new(seed);
        let (mut w, mut events) = pro::new_world(sc, true);
        let mut t = format!("# {}（Pro，模型人物）\n", sc.title);
        show(sc, &events, &mut t);
        let (mut act_ms, mut end_ms) = (Vec::new(), Vec::new());
        while !w.chapter_done {
            let mut acted = 0;
            loop {
                if acted > 0 && w.ap * 2 <= sc.ap_per_unit && rng.unit() < 0.15 {
                    break;
                }
                let Some(req) = pick(&mut rng, candidates(sc, &w, Style::Explorer)) else { break };
                let start = Instant::now();
                let ds = mind::prepare_act(llm, &talks, "试跑", sc, &w, &events, &req, None, &mut stats).await;
                w.agents.decided.extend(ds);
                match pro::step(sc, &mut w, &req) {
                    Ok(ev) => {
                        act_ms.push(start.elapsed().as_millis());
                        show(sc, &ev, &mut t);
                        events.extend(ev);
                        acted += 1;
                    }
                    Err(_) => break,
                }
            }
            let unit = w.unit;
            let start = Instant::now();
            let ds = mind::prepare_finish(llm, &talks, "试跑", sc, &w, &events, &mut stats).await;
            w.agents.decided.extend(ds);
            let before = w.agents.moves.len();
            let (_, ev) = pro::end(sc, &mut w).expect("能收束");
            end_ms.push(start.elapsed().as_millis());
            let _ = writeln!(t, "\n> 第 {unit} 节课后，幕后：");
            for m in &w.agents.moves[before..] {
                if m.kind == "idle" && m.phase != "visit" {
                    continue;
                }
                let what = match m.kind.as_str() {
                    "tell" => format!("告诉{}：{}", m.to.as_deref().map(|x| if x == PLAYER { "你" } else { name(sc, x) }).unwrap_or(""), m.fact.as_deref().and_then(|f| sc.fact(f)).map(|f| f.text.as_str()).unwrap_or("")),
                    "approach" => format!("去找{}", name(sc, m.to.as_deref().unwrap_or(""))),
                    "avoid" => format!("躲开{}", name(sc, m.to.as_deref().unwrap_or(""))),
                    "seek" => "打算下节课来找你".into(),
                    "act" => sc.acts.iter().find(|a| Some(&a.id) == m.act.as_ref()).map(|a| a.label.clone()).unwrap_or_default(),
                    _ => "没说什么".into(),
                };
                let _ = writeln!(t, "> - {}{}：{what}", name(sc, &m.who), if m.model { "" } else { "（规则版）" });
            }
            show(sc, &ev, &mut t);
            events.extend(ev);
        }
        if let Some(p) = yuyu_server::ending::prompt(sc, &w, &events) {
            w.generated.ending = yuyu_server::ending::write(llm, sc, &w, &p).await;
        }
        let ev = engine::ending_view(sc, &w);
        let ending = ev.as_ref().map(|e| e.label.clone()).unwrap_or_default();
        let _ = writeln!(t, "\n## 结局：{ending}{}\n\n{}\n\n## 复盘：每个人当时在想什么\n", if w.generated.ending.is_some() { "（模型按这一局写）" } else { "（作者原文）" }, ev.map(|e| e.summary).unwrap_or_default());
        for th in &w.agents.thoughts {
            let _ = writeln!(t, "- 第 {} 节｜{}｜{}｜{}", th.unit, th.name, th.doing, th.text);
        }
        // 锚点：结局、时限节点照常结算（由引擎保证）；这里核对每节课都收束、章节结束有结局
        let anchor_ok = w.chapter_done && w.ending.is_some() && w.history.iter().filter(|s| matches!(s, Step::Finish)).count() as u32 == sc.units;
        let path = w.agents.moves.iter().filter(|m| m.kind != "idle").map(|m| format!("{}{}{:?}{:?}{:?}", m.who, m.kind, m.to, m.fact, m.act)).collect();
        let t1 = yuyu_server::llm::usage();
        Res {
            text: t,
            ending,
            by_model: w.agents.by_model,
            overruled: w.agents.overruled,
            stats,
            act_ms,
            end_ms,
            tokens: (t1.0 - t0.0, t1.1 - t0.1),
            path,
            anchor_ok,
            world: w,
            events,
        }
    }
}
