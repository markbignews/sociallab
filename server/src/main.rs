use yuyu_server::{api, llm, scenario, store};

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use tower_http::services::ServeDir;

fn load_scenarios(dir: &PathBuf) -> anyhow::Result<BTreeMap<String, Arc<scenario::Scenario>>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("yaml") {
            continue;
        }
        let sc = scenario::load_file(&path).map_err(|e| anyhow::anyhow!("{}：{e}", path.display()))?;
        let errs = sc.validate();
        if !errs.is_empty() {
            anyhow::bail!("{} 校验失败：\n  {}", path.display(), errs.join("\n  "));
        }
        out.insert(sc.id.clone(), Arc::new(sc));
    }
    if out.is_empty() {
        anyhow::bail!("{} 下没有情景文件", dir.display());
    }
    Ok(out)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let scenario_dir = std::env::var("YUYU_SCENARIOS").map(PathBuf::from).unwrap_or_else(|_| root.join("scenarios"));
    let web_dir = std::env::var("YUYU_WEB").map(PathBuf::from).unwrap_or_else(|_| root.join("web"));
    let db = std::env::var("YUYU_DB").unwrap_or_else(|_| "sqlite:yuyu.db".into());
    let addr = std::env::var("YUYU_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".into());

    let topics = api::read_topics(&std::env::var("YUYU_TOPICS").unwrap_or_default()).map_err(|e| anyhow::anyhow!("YUYU_TOPICS：{e}"))?;
    let scenarios = load_scenarios(&scenario_dir)?;
    let app = Arc::new(api::Inner {
        store: store::Store::open(&db).await?,
        scenarios,
        lock: Mutex::new(()),
        llm: llm::Llm::from_env().map(Arc::new),
        talks: Default::default(),
        min_group: std::env::var("YUYU_MIN_GROUP").ok().and_then(|x| x.parse().ok()).unwrap_or(5),
        classroom: std::env::var("YUYU_CLASSROOM").is_ok_and(|v| v == "1"),
        topics,
        fixed: std::env::var("YUYU_PRO_FIXED").is_ok_and(|v| v == "1"),
    });
    let hidden: Vec<&str> = app.scenarios.values().filter(|s| !app.allows(s)).map(|s| s.title.as_str()).collect();
    if !hidden.is_empty() {
        println!("学校没有开放的题材，这些故事不显示：{}（用 YUYU_TOPICS 打开，例如 romance,sex_ed）", hidden.join("、"));
    }
    match &app.llm {
        Some(l) => println!("模型已接入：{}（自由输入与每节课生成可用）", l.model),
        None => println!("没有找到模型密钥：自由输入关闭，单元报告用作者预写内容"),
    }
    let classroom = app.classroom;
    let router = api::router(app).fallback_service(ServeDir::new(web_dir));
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("YUYU Social Lab 已启动：http://{addr}（{}）", if classroom { "课堂模式：学校账号登录" } else { "单人模式：打开页面选情景就能玩；课堂功能已关闭，设 YUYU_CLASSROOM=1 打开" });
    axum::serve(listener, router).await?;
    Ok(())
}
