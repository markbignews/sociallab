//! 账号与班级管理（学校分配账号，不开放注册）。
//!
//!   admin import <名单.csv>        导入或更新账号与班级
//!   admin teacher <账号> <姓名> <密码>   建一个老师账号（班级和学生由老师在网页上建）
//!   admin passwd <账号> <新密码>    重设密码
//!   admin seed-demo                建三个演示班（老师 teacher / teacher；学生 s01—s18 / 1234）
//!
//! 名单 CSV 每行：账号,姓名,角色(student/teacher),班级ID,班级名称,情景ID,初始密码
//! 老师行的班级列表示他负责的班级（会建立或更新班级）；学生行的班级列表示他所在的班级。
//! 第一行以“账号”开头时视为表头跳过。数据库位置读 YUYU_DB（默认 sqlite:yuyu.db）。

use yuyu_server::store::{hash_pw, Account, Class, Store};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db = std::env::var("YUYU_DB").unwrap_or_else(|_| "sqlite:yuyu.db".into());
    let store = Store::open(&db).await?;
    match args.first().map(String::as_str) {
        Some("import") => {
            let path = args.get(1).ok_or_else(|| anyhow::anyhow!("用法：admin import <名单.csv>"))?;
            let text = std::fs::read_to_string(path)?;
            let (mut t, mut s) = (0, 0);
            for (n, line) in text.lines().enumerate() {
                let line = line.trim().trim_start_matches('\u{feff}');
                if line.is_empty() || (n == 0 && line.starts_with("账号")) {
                    continue;
                }
                let c: Vec<&str> = line.split(',').map(str::trim).collect();
                if c.len() < 7 || c[0].is_empty() || c[6].is_empty() {
                    anyhow::bail!("第 {} 行需要 7 列：账号,姓名,角色,班级ID,班级名称,情景ID,初始密码（第 8 列版本可选：lite / standard / pro）", n + 1);
                }
                let role = match c[2] {
                    "teacher" | "老师" => "teacher",
                    "student" | "学生" => "student",
                    x => anyhow::bail!("第 {} 行：角色应为 student 或 teacher，而不是 {x}", n + 1),
                };
                let class_id = (!c[3].is_empty()).then(|| c[3].to_string());
                if role == "teacher" {
                    if let Some(id) = &class_id {
                        store
                            .put_class(&Class {
                                id: id.clone(),
                                name: c[4].into(),
                                scenario_id: c[5].into(),
                                teacher: c[0].into(),
                                review_layer: 0,
                                tier: match c.get(7).map(|x| x.trim()) {
                                    Some("standard") | Some("Standard") => "standard".into(),
                                    Some("pro") | Some("Pro") => "pro".into(),
                                    _ => "lite".into(),
                                },
                            })
                            .await?;
                    }
                    t += 1;
                } else {
                    s += 1;
                }
                let a = Account { id: c[0].into(), name: c[1].into(), role: role.into(), class_id: if role == "student" { class_id } else { None } };
                store.put_account(&a, &hash_pw(c[6])?).await?;
            }
            println!("已导入：老师 {t} 个，学生 {s} 个。");
        }
        Some("teacher") => {
            let (Some(id), Some(name), Some(pw)) = (args.get(1), args.get(2), args.get(3)) else { anyhow::bail!("用法：admin teacher <账号> <姓名> <密码>") };
            if store.account_with_pw(id).await?.is_some() {
                anyhow::bail!("账号 {id} 已经有了；改密码用 admin passwd");
            }
            store.put_account(&Account { id: id.clone(), name: name.clone(), role: "teacher".into(), class_id: None }, &hash_pw(pw)?).await?;
            println!("已建立老师账号 {id}。");
        }
        Some("passwd") => {
            let (Some(id), Some(pw)) = (args.get(1), args.get(2)) else { anyhow::bail!("用法：admin passwd <账号> <新密码>") };
            let Some((a, _)) = store.account_with_pw(id).await? else { anyhow::bail!("没有账号 {id}") };
            store.set_pw(&a.id, &hash_pw(pw)?, false, None).await?;
            println!("已重设 {id} 的密码。");
        }
        Some("seed-demo") => {
            store.put_account(&Account { id: "teacher".into(), name: "王老师".into(), role: "teacher".into(), class_id: None }, &hash_pw("teacher")?).await?;
            // 两个演示班：一班“校园活动筹备”（s01—s06），二班“毕业旅行的名单”（s07—s12）
            // 三班和二班是同一个故事，用 Standard（导演模型），方便对比
            for (class, name, scenario, tier, range) in [
                ("demo", "演示一班", "campus_fair", "lite", 1..=6),
                ("demo2", "演示二班", "grad_trip", "lite", 7..=12),
                ("demo3", "演示三班", "grad_trip", "standard", 13..=18),
            ] {
                store
                    .put_class(&Class { id: class.into(), name: name.into(), scenario_id: scenario.into(), teacher: "teacher".into(), review_layer: 0, tier: tier.into() })
                    .await?;
                for i in range {
                    let id = format!("s{i:02}");
                    store
                        .put_account(&Account { id: id.clone(), name: format!("学生{i:02}"), role: "student".into(), class_id: Some(class.into()) }, &hash_pw("1234")?)
                        .await?;
                }
            }
            println!("演示班已建立：老师 teacher / teacher；一班（校园活动筹备）s01—s06，二班（毕业旅行的名单，Lite）s07—s12，三班（同一个故事，Standard）s13—s18，密码 1234。");
        }
        _ => println!("用法：admin import <名单.csv> | admin teacher <账号> <姓名> <密码> | admin passwd <账号> <新密码> | admin seed-demo"),
    }
    Ok(())
}
