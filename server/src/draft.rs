//! 作者工具：AI 写情景初稿。
//!
//! 分两段生成（先骨架，再各行动的反应），合并后用引擎同一套校验检查，有格式问题就把问题交回模型修，最多两轮。
//! 结果只是草稿：放进编辑器，不自动保存，作者看过检查、模拟和试玩再决定。发给模型的只有作者写的设想。

use crate::llm::Llm;
use crate::scenario::{Card, Ending, Fact, Must, Node, OpenItem, Prop, Question, Role, Scenario, Storylet, bounds, Stage, Topic};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

pub const FORMAT: &str = r#"情景数据格式（JSON）：
- 角色 roles：4 个，id 用 A B C D；字段 id, name（中文名）, title（身份）, pronoun（他/她）, wants, fears, style（说话习惯）, secret（一个小秘密）, trust, coop（对玩家的初始信任与合作意愿，整数 -1、0 或 1）。
- 信息 facts：6 到 8 条；字段 id（英文小写下划线）, text, kind（fact 事实 / private 私密 / rumor 传闻 / opinion 观点）, known_by（一开始谁知道，角色 id 或 player）,
  aware_by（可选：谁知道“有这回事”但不知道内容；含 player 时学生端显示迷雾）, fog_label（可选，迷雾文字，如“周屿延误的原因：未知”）, reveal（public / chapter_end / never）。
  至少一条玩家意识到但不知道的关键信息（aware_by 含 player），它的 reveal 用 never，只能通过赢得某个角色的信任听到。
- 条件写成字符串表达式：flag.名字、rel.角色.trust >= 1、rel.角色.coop < 0、knows.player.信息id、knows.角色.信息id、seen.事件素材id、task.进度名 >= 2、unit == 2、ap <= 3、landing.节点id.落地id，
  用 and / or / not 和括号组合。标记名、进度名用英文小写下划线。
- 效果 effects：数组，每项只有一个键：{"flag": "名字"}、{"unflag": "名字"}、{"trust": {"role": "B", "delta": 1}}、{"coop": {"role": "B", "delta": -1}}、
  {"inform": {"fact": "信息id", "to": ["present"]}}（to 可写角色 id、player、present 在场者、all 所有人）、{"task": {"id": "进度名", "delta": 1}}、{"ap_next": -1}。
- 关键节点 nodes：3 个，window 分别 [1,1] [2,2] [3,3]；字段 id, purpose（剧情作用）, window, when（可选，触发条件，如 "ap <= 3"）, effects, required（字符串数组，节点发生后必须成立的条件，可空）,
  presentations（2 到 3 种场面：{when 可选, by: 角色id, scope: public/private, text}，最后一个不带 when）, landings（2 到 3 个：{id, label 给老师看, recap 给学生看的一句叙事, when 可选}，最后一个不带 when）。
  节点是故事往前走的主路：每一局都会来，但来了之后发生什么，由学生前面的所作所为决定。不同的场面要真的是不同的事（谁站出来、谁沉默、事情变好还是变僵），不是同一件事换个说法；
  when 用学生常做的事（找过谁、说过什么、某人的信任高低），让几种场面和结果都常常出现，没有哪一种占到八成以上；前面做得好，这一场就可以是好事。
- 结局 endings：3 个，{id, label, when, summary, mood}，最后一个不带 when；label 是这个结局自己的名字（画面里的一样东西或一句话），不写基调；mood 是基调：bright 皆大欢喜 / mixed 有得有失 / heavy 遗憾。不强求有 bright；写了就要合理：一定有 when，文字里的和好、解决，都能从前面发生的事里找到来处；summary 写成一个有画面的场景，两三句。
- 桌上的东西 props：3 到 4 件，{id, name, when 可选, text}，text 是第一人称看到的样子，让人记得住的具体物件。
- 课前课后题 survey：2 道，{id, text（一段情境 + 一个问题）, options: [{id: a, text}, ...]（4 个选项，没有标准答案）}。
- 未决事项 open_items：{when, text}，2 到 3 条。
- 必经体验 musts：{id, text, when}，2 到 3 条。这一章无论怎么玩都要让学生经历到的事；text 写“经历到什么”（例如“手里有别人的秘密，得决定说不说”），不写“学会什么”；when 是章末算作经历到的条件，
  优先用一条关键信息 knows.player.X 或一个专门的标记，最多并列三四种情况，不要把各种行为都列进去。只给作者和老师看。
  每条至少有两条不同的路能让 when 成立（找不同的人，或用不同的行动），其中一条在第 1 节课第一步就能碰到；
  再写一个兜底场面 bring：{unit（从第几节课起，不能是最后一节）, by: 角色id, scope: public/private, text, effects}。一直没碰到的玩家，会在那节课过半时看到这一场：
  这个人自己把事情带到玩家面前。by 必须是本来就知道这件事、也有理由来找玩家的人；effects 要直接让 when 成立；只带来处境，不替玩家做选择。
- 事件素材 storylets：{id, card, target（角色 id 或信息 id，可选）, to（可选，私下告诉的接收者）, when（可选）, priority（整数，越大越优先；兜底用 -1）, once（可选 true）,
  narrate（可选，第二人称旁白）, effects, say: [{role, text}]}。同一张卡、同一目标下取条件满足、优先级最高的一条。
  say 里写到的人每次都会开口。条件（when）里判断不了玩家找的是谁：想让被找的人自己回应，就给每个可能的对象各写一条带 target 的素材
  （例如 invite_a、invite_c，各自 target 写那个角色、只写他自己的台词）；不带 target 的兜底只写旁白或所有人都合适的反应。"#;

pub const RULES: &str = "写作要求：校园社交情景，第一人称体验；人物有各自的难处，没有坏人；不说教、不评价对错；不出现自伤、暴力、真实学校或真实人物；\
台词口语、短、像真人说话；旁白只写看到听到的，不预告后果；不出现“节点”“数值”这类词。";

/// 让故事被记住的写法。初稿和作者助手共用。
/// Pro（多 Agent）用到的字段。都可选；没有时人物按默认规则行动。
pub const PRO_FORMAT: &str = "Pro（多 Agent：每个人物自己行动）用到的字段，都是可选的：\n\
- 角色 bonds：{其他角色id: -3 到 3 的整数} 和其他角色的初始亲疏（只写一边即可）；knot：心结，一句话，这个人一直放不下的事；inner：心里话的口吻，最好带一两句样例；never：[这个人绝不会说或做的事]。\n\
- 信息 tell_trust：对主角的信任至少多少，知道的人才会告诉主角；tell_bond：和对方至少多亲近，才会私下告诉另一个角色（私密信息默认都是 2，其他默认 0）。\n\
- 顶层 acts：人物不需要玩家推动、自己会做的事，每条 {id, by: 角色id, label: 第三人称短句, when: 条件, effects: [效果], trace: 主角当时看得到的痕迹（第二人称旁白；不写表示当时看不到）, thought: 做这件事时心里想的, weight: 倾向，默认 1}。\n\
- 条件里可以写 bond.A.B（两个角色之间的亲疏）。";

/// Standard 和 Pro 都有的：学生说过的话，后来有没有做到。
pub const PROMISE_FORMAT: &str = "约定（Standard 和 Pro 用，可选）：顶层 promises，学生可以答应别人的事，每条：\n\
{id: 英文小写下划线, to: 答应的是谁（角色 id）, text: 答应了什么（短句，接在“你答应过江禾：”后面读得通，那个人用名字或他 / 她，不用“你”）, when: 条件，什么时候说得上这件事, \
keep: [{card: 行动卡 id, target: 对象 id, to: 告诉谁}] 做了其中任何一件就算做到, avoid: [同样的格式] 做了其中任何一件就算没做到, \
void: 条件，成立之后做不做都没有意义了, kept: 做到之后学生看到的一小段, broken: 没做到时看到的一小段, late: 事情赶在前面、来不及时看到的一小段}\n\
- keep 和 avoid 只写一个：答应去做一件事写 keep，答应不做一件事（例如不说出去）写 avoid。target、to 不写表示任意，尽量写明。无目标的卡不能写 target；只有“还要指定告诉谁”的卡才能写 to。\n\
- 行动必须正好就是答应的那件事，用现有的行动卡做得出来。写了 keep 一定要写 late；关键场面会让这件事失去意义时写 void，例如 node.节点id。写 avoid 的不用写 void 和 late：到时候没说出去，就是守住了。\n\
- 程序只看得出做没做，看不出先后：不要写“在……之前先……”“先……再……”这种约定。\n\
- when 最好用 seen.素材id：那个人刚在这条素材里流露出这个意思，学生才说得出“我帮你”“我不会说的”。\n\
- 关键场面一定照常发生，约定改变不了它；后果只有一种，就是那个人对学生的信任加一或减一，由程序结算，不写 effects。\n\
- kept、broken、late 各写那个人一个具体的动作，最多带一句话，像这件事留在了心里。只说这件约定本身：不断定学生做了别的什么（例如“你直接去问别人了？”），不编别人后来做了什么（例如“他已经自己去问了”），不替关键场面、结局下结论，不说教、不责备、不点明道理；\
它们可能在答应之后的任何一节课出现，所以不写具体时间，也不假设别的事已经发生或还没发生。";

pub const CRAFT: &str = "让故事有记忆点、有感染力的写法：\n\
1. 一件贯穿全章的具体物件（放进“桌上的东西”）：开头就在，结局里再出现，意思已经变了。\n\
2. 埋伏与回响：第 1 节课一句不起眼的台词或一个细节，到第 3 节课或结局才让人明白它的意思。\n\
3. 每个人物一个反差：表面一套、底下一套（嘴硬但一直在做、热心却怕被看见），用动作和半句话表现，不用旁白解释。\n\
4. 一个转折时刻：学生得知某件事之后，之前看到的一切换了意思。它来自信任换来的私下谈话，而不是旁白交代。\n\
5. 结局是自己挣来的：好结果看得出来自学生前面做过的事，来得合情合理：谁先松了口、哪件事说开了，前面都有过；没解决的事可以还留着，不一笔带过。不必凑一个圆满的，也不必为了深刻硬留遗憾；有遗憾的结局，失去的要具体，也来自前面做过或没做的事。\n\
6. 结局落在一个画面上：不写总结和评价，写一个镜头（谁在哪、手里拿着什么、说了或没说哪句话）。\n\
7. 台词短，有潜台词，不直接说情绪；沉默、停顿、没说完的话比解释有力。\n\
8. 至少一句会被记住的话：学生下课后可能会复述的那一句，放在转折或结局附近。\n\
这些都只在故事里发生，不说教、不点明道理。";

/// 给谁玩、写不写敏感题材。由作者在生成时选，写进情景里，之后每一步都照它来。
#[derive(Debug, Clone, Default)]
pub struct Kind {
    pub stage: Stage,
    pub topics: Vec<Topic>,
}

impl Kind {
    pub fn of(v: &Value) -> Kind {
        let get = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
        Kind { stage: serde_json::from_value(get("stage")).unwrap_or_default(), topics: serde_json::from_value(get("topics")).unwrap_or_default() }
    }
    /// 界面和外部工具传来的写法；说不通的组合直接退回。
    pub fn parse(stage: &str, topics: &[String]) -> Result<Kind, String> {
        let stage = match stage.trim() {
            "" | "k12" => Stage::K12,
            "college" => Stage::College,
            s => return Err(format!("不认识的学段“{s}”：写 k12 或 college")),
        };
        let topics = crate::api::read_topics(&topics.join(","))?;
        if stage == Stage::K12 && topics.contains(&Topic::SexEd) {
            return Err("性教育题材只用于大学".into());
        }
        Ok(Kind { stage, topics })
    }
}

pub fn system(k: &Kind) -> String {
    let scene = match k.stage {
        Stage::K12 => "故事发生在中学，人物是东亚的中学生。",
        Stage::College => "故事发生在大学（宿舍、社团、小组作业、兼职、实习这类处境），人物是东亚的大学生，都已成年，说话做事像大学生，不像中学生。",
    };
    format!("你是校园社交情景的编剧，按给定格式输出一个 json 对象。\n{FORMAT}\n{RULES}\n{scene}\n题材边界：{}\n{CRAFT}", bounds(k.stage, &k.topics))
}

/// 固定的通用行动卡；模型可以另加最多两张情景专属的卡。
fn base_cards() -> Value {
    json!([
        { "id": "ask_private", "name": "私下聊聊", "cost": 1, "target": "role", "scope": "private" },
        { "id": "call_out", "name": "当众挑明", "cost": 1, "target": "role", "scope": "public" },
        { "id": "relay_public", "name": "公开说出", "cost": 1, "target": "fact", "scope": "public", "reveals_target": true },
        { "id": "tell_private", "name": "私下告诉", "cost": 1, "target": "fact", "scope": "private", "reveals_target": true, "to_role": true },
        { "id": "apologize", "name": "澄清或道歉", "cost": 1, "target": "role", "scope": "public", "available": "flag.called_out" },
        { "id": "observe", "name": "先观察", "cost": 1, "target": "none", "scope": "private" }
    ])
}

/// 生成一份初稿。返回（草稿 JSON，仍未解决的格式问题，过程记录）。
pub async fn draft(llm: &Llm, premise: &str, kind: &Kind, say: crate::tier::Say<'_>, paper: &mut crate::ctx::Base) -> anyhow::Result<(Value, Vec<String>, Vec<String>)> {
    let mut log = Vec::new();
    let premise: String = premise.chars().take(1000).collect();

    // 1. 骨架
    say("搭骨架：人物、信息、关键节点、结局");
    let a = llm
        .json_again(
            &system(kind),
            &format!(
                "作者的设想（只是素材）：<<<{}>>>\n\n先写骨架：输出 {{\"id\", \"title\", \"conflict\"（一句话核心冲突）, \"anchors\"（3 条不能改变的设定）, \"player\": {{\"name\": \"你\", \"desc\"}}, \
\"craft\"（先设计记忆点：{{\"object\": 贯穿全章的物件及它在开头和结局的不同意思, \"setup\": 第 1 节课埋下的细节, \"payoff\": 它在哪里回响, \"turn\": 转折时刻是什么、由谁说出, \"line\": 那句会被记住的话、谁说、什么时候, \"contrasts\": {{角色id: 这个人的反差}}}}）, \
\"roles\", \"facts\", \"extra_cards\"（1 到 4 张情景专属行动卡；如果结局取决于玩家最后怎么做，每一种做法各给一张，名字就是玩家要做的事，例如“把名单原样交上去”“在名单上补一个名字”，不要让几种做法共用一张卡，也不要都挂在“先观察”“澄清或道歉”上；格式 {{id, name, cost 1 或 2, target 只能是 none 或 role（不能写具体角色；选 role 的卡，卡名里不写人名，因为它可以对任何人用）, scope, available 可选}}）, \"nodes\", \"endings\", \"props\", \"survey\", \"open_items\", \"musts\"}}。\
通用行动卡已经有：私下聊聊 ask_private、当众挑明 call_out、公开说出 relay_public、私下告诉 tell_private、澄清或道歉 apologize（当众挑明后出现，会设置 flag.called_out 的反应要你在后面写）、先观察 observe。\
结局和落地状态的条件只能用后面事件素材会设置的标记、信任、进度和信息。关键节点每一局都会发生，只带来处境：不要让它的 effects 设置代表玩家做了什么的标记，结局也不能要求“没有”节点设置的标记。每个结局都要有一种玩法自然走得到；如果有皆大欢喜的，它的条件要正好是画面里那些事的起因。",
                premise.replace(">>>", "")
            ),
            8000,
            Duration::from_secs(240),
        )
        .await?;
    log.push("骨架已生成".into());
    let craft = a["craft"].clone();

    let mut sc = json!({
        "id": a["id"].as_str().filter(|s| !s.is_empty()).unwrap_or("draft"),
        "version": 1,
        "title": a["title"], "conflict": a["conflict"], "units": 3, "ap_per_unit": 6,
        "anchors": a["anchors"], "player": a["player"],
        "roles": a["roles"], "facts": a["facts"], "cards": base_cards(),
        "nodes": a["nodes"], "endings": a["endings"], "props": a["props"], "survey": a["survey"], "open_items": a["open_items"], "musts": if a["musts"].is_array() { a["musts"].clone() } else { json!([]) },
        "storylets": []
    });
    if kind.stage == Stage::College {
        sc["stage"] = json!(kind.stage);
    }
    if !kind.topics.is_empty() {
        sc["topics"] = json!(kind.topics);
    }
    if let (Some(cards), Some(extra)) = (sc["cards"].as_array_mut(), a["extra_cards"].as_array()) {
        cards.extend(extra.iter().take(4).cloned());
    }

    // 2. 各行动的反应：分两批写，避免一次输出过长被截断
    let skeleton = serde_json::to_string(&sc)?;
    let common = "骨架里节点、落地、结局、未决事项用到的每个标记和进度，都必须有事件素材设置它（两批合起来）；\
那条 never 的关键信息只能在信任 >= 2 时由知道它的人说出；让至少一个结局需要多次私下接触同一个人才能达到，另一个结局容易达到。\
每条必经体验 musts 的 when，要有至少两条不同的素材（不同的人或不同的行动）能让它成立，其中至少一条没有前提、第一步就能碰到。\
事件素材 id 用英文小写下划线，两批之间不重复。";
    let batches = [
        "第一批：只写和人物有关的卡。每个角色的“私下聊聊”3 条：第一次（once）、信任够了以后的深一层（揭开该角色知道的私密信息，用 inform 告诉 present）、兜底（priority -1）；\
每个角色的“当众挑明”1 条（设置 flag.called_out，信任或合作下降）；“澄清或道歉”每个角色 1 条。共约 20 条。",
        "第二批：“公开说出”“私下告诉”针对关键信息各写几条，带上 target（信息 id），私下告诉可带 to；再各写一条不带 target 的兜底；\
“先观察”至少 2 条，含 1 条兜底；情景专属卡每张至少 1 条，代表一种选择的卡各自设置自己的那个标记。共约 14 条。",
    ];
    let mut all = Vec::new();
    for (i, batch) in batches.iter().enumerate() {
        say(&format!("写事件素材（{}/{}）", i + 1, batches.len()));
        let done: Vec<&str> = all.iter().filter_map(|x: &Value| x["id"].as_str()).collect();
        let b = llm
            .json_again(
                &system(kind),
                &format!(
                    "这是已经写好的情景骨架：\n{skeleton}\n\n记忆点设计（要在事件素材里落实：埋伏写进第 1 节课能遇到的台词或旁白，转折写进信任够了以后的私下谈话，那句话原样写进台词）：{craft}\n\n现在写事件素材，输出 {{\"storylets\": [...]}}。\n{batch}\n{common}\n已有的事件素材 id：{}",
                    done.join(", ")
                ),
                8000,
                Duration::from_secs(240),
            )
            .await?;
        let got = b["storylets"].as_array().cloned().unwrap_or_default();
        log.push(format!("事件素材第 {} 批 {} 条", i + 1, got.len()));
        all.extend(got);
    }
    sc["storylets"] = Value::Array(all);
    normalize(&mut sc);
    drop_shadowed(&mut sc, &mut log);

    say("检查格式");
    // 3. 格式校验与修正。机械的错误程序直接改，剩下的才交给模型
    mend(&mut sc, &mut log);
    crate::musts::face(&mut sc, &mut log);
    // 必经体验的结构（有没有、有没有兜底场面、兜底管不管用）和格式一起把关
    let strict = |v: &Value| -> Vec<String> {
        let e = problems(v);
        if e.is_empty() { crate::musts::gaps(v).into_iter().chain(crate::outcome::gaps(v)).collect() } else { e }
    };
    let mut errs = strict(&sc);
    for round in 1..=3 {
        if errs.is_empty() {
            break;
        }
        log.push(format!("第 {round} 轮格式修正：{} 处问题", errs.len()));
        if let Some(mut c) = repair(llm, paper, &sc, &errs, &mut log).await {
            normalize(&mut c);
            crate::canon::keep_late(&sc, &mut c, &mut log);
            mend(&mut c, &mut log);
            drop_shadowed(&mut c, &mut log);
            crate::musts::face(&mut c, &mut log);
            let e2 = strict(&c);
            // 格式问题清掉、只剩结构问题，也算进步
            if e2.len() <= errs.len() || (problems(&c).is_empty() && !problems(&sc).is_empty()) {
                sc = c;
                errs = e2;
            }
        }
    }
    let errs = problems(&sc);
    let gaps = if errs.is_empty() { crate::musts::gaps(&sc) } else { vec![] };
    if !gaps.is_empty() {
        log.push(format!("必经体验还有 {} 处没写好：{}", gaps.len(), gaps.join("；")));
    }
    log.push(if errs.is_empty() { "格式校验通过".into() } else { format!("还剩 {} 处格式问题，需要作者手动修", errs.len()) });
    // 4. 可玩性：用作者工具同一套检查与模拟，把明确的问题交回模型修
    if errs.is_empty() {
        say("模拟试玩，找走不通的地方");
        let mut memo = BTreeMap::new();
        let mut empty = prove(llm, &mut sc, &mut memo, &mut log).await;
        tune(&mut sc, &mut log);
        let mut warns: Vec<String> = empty.iter().cloned().chain(playability(&sc)).collect();
        let mut best = score(&sc) + empty.len() * 6;
        // 从这里起，必经体验的条件不许靠放宽来过关
        let mut base = Vec::new();
        crate::musts::remember(&mut base, &sc);
        for round in 1..=6 {
            // 四轮之后只为走不到的结局再试两轮
            let stuck: Vec<String> = warns.iter().filter(|m| m.starts_with("结局") || m.starts_with("各结局")).cloned().collect();
            if warns.is_empty() || (round > 4 && !stuck.iter().any(|m| m.starts_with("结局"))) {
                break;
            }
            say(&format!("修正第 {round} 轮，还有 {} 处", warns.len()));
            // 一次只交最靠前的几条：改得少，写坏的也少
            let top: Vec<String> = if round > 4 { stuck } else { warns.iter().take(8).cloned().collect() };
            let Some(mut c) = repair(llm, paper, &sc, &top, &mut log).await else { continue };
            normalize(&mut c);
            crate::canon::keep_late(&sc, &mut c, &mut log);
            mend(&mut c, &mut log);
            salvage(&sc, &mut c, &mut log);
            drop_shadowed(&mut c, &mut log);
            crate::musts::restore(&base, &mut c, &mut log);
            drop_nulls(&mut c);
            let bad = problems(&c);
            if bad.is_empty() {
                tune(&mut c, &mut log);
            }
            if !bad.is_empty() {
                log.push(format!("第 {round} 轮可玩性修正没有采用：改坏了格式（{}）", bad[0]));
                continue;
            }
            if crate::musts::gaps(&c).len() > crate::musts::gaps(&sc).len() {
                log.push(format!("第 {round} 轮可玩性修正没有采用：兜底场面改坏了"));
                continue;
            }
            let empty_now = prove(llm, &mut c, &mut memo, &mut log).await;
            let now = score(&c) + empty_now.len() * 6;
            log.push(format!("第 {round} 轮可玩性修正：问题分 {best} → {now}{}", if now < best { "" } else { "，没有变好，不采用" }));
            if now < best {
                empty = empty_now;
                warns = empty.iter().cloned().chain(playability(&c)).collect();
                sc = c;
                best = now;
            }
        }
        log.push(if warns.is_empty() { "可玩性检查通过".into() } else { format!("可玩性还有 {} 处提醒，见右侧检查", warns.len()) });
    }
    // 5. 设定核对：只提醒作者，不自动改（读台词会有误报）
    if errs.is_empty() {
        say("核对设定有没有矛盾");
        match crate::canon::audit(llm, &sc, true).await {
            Ok(r) => {
                let found = crate::canon::summary(&r);
                log.push(if found.is_empty() { "设定核对：没发现矛盾".into() } else { format!("设定核对：{} 处可能有矛盾，请看一眼：{}", found.len(), found.join("；")) });
            }
            Err(e) => log.push(format!("设定核对没跑成：{e}")),
        }
    }
    Ok((sc, errs, log))
}

/// 常见的形状错误在本地直接改：该是数组的地方给了单个值，就包成数组（不交给模型）。
pub fn normalize(v: &mut Value) {
    const LISTS: &[&str] = &["known_by", "aware_by", "required", "effects", "say", "presentations", "landings", "options", "anchors", "window"];
    const INTS: &[&str] = &["trust", "coop", "delta", "cost", "priority", "ap_next", "units", "ap_per_unit", "version"];
    fn walk(v: &mut Value, in_inform: bool) {
        match v {
            Value::Object(m) => {
                // 列表写成空值，等于没写
                m.retain(|k, x| !(x.is_null() && LISTS.contains(&k.as_str())));
                for (k, x) in m.iter_mut() {
                    let wrap = (LISTS.contains(&k.as_str()) || (in_inform && k == "to")) && !x.is_array() && !x.is_null();
                    // 台词上的 keep 是真假值，约定里的 keep 是一组行动
                    let wrap = wrap || (matches!(k.as_str(), "keep" | "avoid") && x.is_object());
                    if wrap {
                        *x = Value::Array(vec![x.take()]);
                    }
                    // 结局的基调写成中文或别的词：认得出就换成规定的写法，认不出就当没标
                    if k == "mood" {
                        let s = x.as_str().unwrap_or("").to_lowercase();
                        let has = |ks: &[&str]| ks.iter().any(|k| s.contains(k));
                        *x = match () {
                            _ if has(&["bright", "圆满", "欢喜"]) => Value::from("bright"),
                            _ if has(&["mixed", "有得有失"]) => Value::from("mixed"),
                            _ if has(&["heavy", "遗憾"]) => Value::from("heavy"),
                            _ => Value::Null,
                        };
                    }
                    // 整数字段给了小数或数字字符串：取整
                    if INTS.contains(&k.as_str()) {
                        let n = x.as_f64().or_else(|| x.as_str().and_then(|t| t.trim().parse().ok()));
                        if let (Some(n), false) = (n, x.is_i64() || x.is_u64()) {
                            *x = json!(n.round() as i64);
                        }
                    }
                    walk(x, k == "inform");
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, false)),
            _ => {}
        }
    }
    walk(v, false);
}

/// 去掉被完全相同的另一条挡住、永远不会出现的事件素材（确定性处理，不交给模型）。
pub fn drop_shadowed(sc: &mut Value, log: &mut Vec<String>) {
    let Ok(parsed) = serde_json::from_value::<Scenario>(sc.clone()) else { return };
    let pairs = crate::author::shadowed(&parsed);
    let hidden: std::collections::BTreeSet<String> = pairs.iter().map(|(h, _)| h.clone()).collect();
    if hidden.is_empty() {
        return;
    }
    if let Some(arr) = sc["storylets"].as_array_mut() {
        arr.retain(|x| !x["id"].as_str().is_some_and(|id| hidden.contains(id)));
    }
    // 条件里提到被去掉的那条，改成留下的那条
    conds(sc, &mut |t| for (h, w) in &pairs { *t = replace_word(t, &format!("seen.{h}"), &format!("seen.{w}")) });
    log.push(format!("去掉 {} 条重复的事件素材", hidden.len()));
}

/// 让模型只回传需要整体替换的顶层字段。
async fn repair(llm: &Llm, paper: &mut crate::ctx::Base, sc: &Value, issues: &[String], log: &mut Vec<String>) -> Option<Value> {
    let prompt = format!(
        "{}\n上面的情景有问题。请只输出需要改的条目：{{\"upsert\": {{\"storylets\": [改正或新增的条目], \"endings\": [...], ...}}, \"remove\": {{\"storylets\": [要删除的 id]}}, \"set\": {{\"顶层字段\": 新值}}}}。\
upsert 里的条目按 id 合并到同 id 的原条目（只需写要改的字段，字段写 null 表示删除），没有同 id 的就作为新条目（新条目要写全）；不要把没改的条目抄一遍。没有 id 的字段（如 open_items、anchors、player）用 set 整体替换。保持人物、故事和文字风格不变，只做让问题消失所需的最小修改。\
先解决排在前面的根因：条件里用到但没人设置的标记，要在合适的事件素材 effects 里加上 {{\"flag\": 名字}}；到不了的结局，照提示里的原因改：“试过有用”的可以直接照做；说玩家没得选的，要加卡（放进 upsert 的 cards）把选择分到不同的动作上；说标记太容易设上的，从多余的素材里去掉它。\
“必经体验”的问题：不许改它的 text 和 when，也不许删（改了会被程序恢复）；照提示里的卡点，给不同的人或不同的行动补一条能设置同一信息、同一标记的素材，或者去掉卡住的前提；没有兜底场面就补 bring。\
“演的都是同一种场面”“结果都是”的问题：改那个节点 presentations / landings 的 when，用学生常做的事来分；整组重写时把原有的文字一起带上。\
“几乎只有一个结局”的问题：调整结局条件或补上能设置相关标记的事件素材，让不同玩法走向不同结局。\n问题：\n{}",
        paper.show(sc),
        issues.iter().take(30).cloned().collect::<Vec<_>>().join("\n"),
    );
    match llm.json_again(&system(&Kind::of(sc)), &prompt, 8000, Duration::from_secs(240)).await {
        Ok(v) if v["upsert"].is_object() || v["remove"].is_object() || v["set"].is_object() => Some(merge(sc, &v)),
        Ok(_) => {
            log.push("修正结果格式不对，保留上一版".into());
            None
        }
        Err(e) => {
            log.push(format!("修正失败：{e}"));
            None
        }
    }
}

/// 按 id 合并模型给出的修改：upsert 替换或新增条目，remove 删除，set 整体替换没有 id 的字段。
pub fn merge(sc: &Value, v: &Value) -> Value {
    let mut out = sc.clone();
    if let Some(m) = v["set"].as_object() {
        for (k, x) in m {
            if out.get(k).is_some() && k != "id" {
                out[k] = x.clone();
            }
        }
    }
    if let Some(m) = v["remove"].as_object() {
        for (k, ids) in m {
            let ids: Vec<&str> = ids.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            if let Some(arr) = out[k.as_str()].as_array_mut() {
                arr.retain(|x| !x["id"].as_str().is_some_and(|id| ids.contains(&id)));
            }
        }
    }
    if let Some(m) = v["upsert"].as_object() {
        for (k, items) in m {
            // 可选的部分还没有时，先建一个空的，不然新增会被悄悄丢掉
            if matches!(k.as_str(), "musts" | "acts" | "promises" | "open_items" | "props" | "survey") && out[k.as_str()].is_null() {
                out[k.as_str()] = json!([]);
            }
            let (Some(arr), Some(items)) = (out.get_mut(k.as_str()).and_then(Value::as_array_mut), items.as_array()) else { continue };
            for it in items {
                match it["id"].as_str().and_then(|id| arr.iter().position(|x| x["id"].as_str() == Some(id))) {
                    // 按字段合并：模型常只给出要改的字段；给 null 表示删掉这个字段
                    Some(i) => match (arr[i].as_object_mut(), it.as_object()) {
                        (Some(old), Some(new)) => {
                            for (f, x) in new {
                                if x.is_null() {
                                    old.remove(f);
                                } else {
                                    old.insert(f.clone(), x.clone());
                                }
                            }
                        }
                        _ => arr[i] = it.clone(),
                    },
                    None => arr.push(it.clone()),
                }
            }
        }
    }
    out
}

/// 作者工具右侧“检查”里标为一定要处理的问题（静态检查 + 模拟）。
/// 根因（没人设置的标记、会漏掉的必经体验、到不了的结局）排在前面，并写明卡在哪；同一类的大量提醒归并成一条，免得淹没根因。
pub fn playability(v: &Value) -> Vec<String> {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return vec![] };
    let lints: Vec<String> = crate::author::lint(&sc).into_iter().filter(|l| matches!(l.level, crate::author::Level::Warn)).map(|l| l.msg).collect();
    let s = crate::sim::simulate(&sc, 200, 7);
    let f: Vec<String> = crate::sim::findings(&sc, &s).into_iter().filter(|f| f.warn || f.msg.contains("怎么做大多走到同一个结局")).map(|f| f.msg).collect();
    let (musts, f): (Vec<_>, Vec<_>) = f.into_iter().partition(|m| m.starts_with("必经体验"));
    let mut out = musts;
    let (endings, rest): (Vec<_>, Vec<_>) = f.into_iter().partition(|m| m.starts_with("结局"));
    let (opening, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|m| m.starts_with("开局"));
    let (styles, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|m| m.contains("型玩家有"));
    if !endings.is_empty() || !styles.is_empty() {
        // 结局为什么到不了、为什么只到一个：把每个条件小句成立的比例摆出来
        out.extend(endings);
        let why = crate::agent::why(v);
        let lines: Vec<String> = why["endings"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| match e["clauses"].as_array() {
                Some(c) => format!("{} 达到 {}（{}；被前面的结局抢走 {}）", e["id"].as_str().unwrap_or(""), e["reached"].as_str().unwrap_or(""), c.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("，"), e["true_but_earlier_ending_won"].as_str().unwrap_or("")),
                None => format!("{} 达到 {}（兜底）", e["id"].as_str().unwrap_or(""), e["reached"].as_str().unwrap_or("")),
            })
            .collect();
        out.push(format!("各结局达到的比例和条件里每一小句成立的比例：{}。成立比例低的小句就是瓶颈：放宽它，或补能设置它的素材；总是成立的就收紧", lines.join("；")));
    }
    out.extend(lints);
    if !styles.is_empty() {
        out.push(format!("{} 种玩法风格几乎都走到同一个结局，例如：{}", styles.len(), styles[0]));
    }
    if !opening.is_empty() {
        out.push(format!("{} 种开局第一步都直接决定了结局（结局条件太早就定死了），例如：{}", opening.len(), opening[0]));
    }
    let (silent, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|m| m.starts_with("事件素材") && m.contains("一次都没出现"));
    out.extend(rest);
    if !silent.is_empty() {
        let names: Vec<String> = sc.storylets.iter().filter(|st| !s.storylets.contains_key(&st.id)).map(|st| match blocker(&sc, st) {
            Some(b) => format!("{}（总被 {b} 挡住）", st.id),
            None => st.id.clone(),
        }).collect();
        out.push(format!("{} 条事件素材从没出现：{}。被挡住的：给挡在前面的那条加 once 或条件；其余的：条件太难成立", names.len(), names.join("、")));
    }
    out
}

/// 同一张卡、同一对象下，没有条件、又不是只出现一次、优先级不低于它的素材：它会一直挡在前面。
fn blocker(sc: &Scenario, st: &Storylet) -> Option<String> {
    let at = sc.storylets.iter().position(|x| x.id == st.id)?;
    sc.storylets
        .iter()
        .enumerate()
        .find(|(i, x)| {
            x.id != st.id && x.card == st.card && x.when.is_none() && !x.once && (x.priority > st.priority || (x.priority == st.priority && *i < at)) && (x.target.is_none() || x.target == st.target) && (x.to.is_none() || x.to == st.to)
        })
        .map(|(_, x)| x.id.clone())
}

/// 可玩性分数，越低越好。按实际程度算，修好一半也看得出进步。
pub fn score(v: &Value) -> usize {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return usize::MAX };
    let s = crate::sim::simulate(&sc, 100, 7);
    let lints = crate::author::lint(&sc).into_iter().filter(|l| matches!(l.level, crate::author::Level::Warn)).map(|l| l.msg);
    let finds = crate::sim::findings(&sc, &s).into_iter().filter(|f| f.warn).map(|f| f.msg);
    let fixed: usize = lints
        .chain(finds)
        .map(|m| match () {
            _ if m.starts_with("结局") => 3, // 有多难到，下面按比例另算
            _ if m.starts_with("设定：") => 5,
            _ if m.contains("没有任何效果会设置它") || m.contains("永远轮不到") || m.starts_with("必经体验") => 5,
            _ if m.starts_with("节点") => 3,
            _ if m.starts_with("开局") || m.contains("型玩家有") => 0, // 下面按程度算
            _ => 1,
        })
        .sum();
    // 结局有多集中：每种风格最常见的结局超过六成的部分
    let skew: f64 = s.by_style.values().map(|m| {
        let (top, all) = (m.values().max().copied().unwrap_or(0) as f64, m.values().sum::<usize>().max(1) as f64);
        (top * 100.0 / all - 60.0).max(0.0) / 5.0
    }).sum();
    let rare = crate::reach::penalty(sc.endings.iter().map(|e| s.endings.get(&e.id).copied().unwrap_or(0) as f64 * 100.0 / s.runs.max(1) as f64));
    let crowd = s.endings.values().map(|n| (*n as f64 * 100.0 / s.runs.max(1) as f64 - crate::outcome::CROWD).max(0.0) / 2.0).sum::<f64>();
    fixed + (skew + crowd).round() as usize + rare + crate::musts::penalty(&sc, &s)
}

/// 修正里写坏的条目单独退回原样，好的留下，不因为一处写坏就整批作废。
pub fn salvage(old: &Value, new: &mut Value, log: &mut Vec<String>) {
    let mut undone = Vec::new();
    for _ in 0..6 {
        let errs = problems(new);
        if errs.is_empty() {
            break;
        }
        let mut hit = false;
        for k in ["roles", "facts", "cards", "storylets", "nodes", "endings", "props", "survey", "acts", "musts", "promises"] {
            let before = old[k].as_array().cloned().unwrap_or_default();
            let Some(arr) = new.get_mut(k).and_then(Value::as_array_mut) else { continue };
            let mut i = 0;
            while i < arr.len() {
                let id = arr[i]["id"].as_str().unwrap_or("").to_string();
                let was = before.iter().find(|x| x["id"] == id.as_str());
                let named = !id.is_empty() && errs.iter().any(|e| e.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|w| w == id));
                if named && was != Some(&arr[i]) {
                    hit = true;
                    undone.push(id);
                    match was {
                        Some(w) => arr[i] = w.clone(),
                        None => {
                            arr.remove(i);
                            continue;
                        }
                    }
                }
                i += 1;
            }
        }
        if !hit {
            break;
        }
    }
    if !undone.is_empty() {
        log.push(format!("退回写坏的 {} 条：{}", undone.len(), undone.join("、")));
    }
}

/// 结局的门槛和先后由程序试着调。
fn tune(v: &mut Value, log: &mut Vec<String>) {
    let said = crate::outcome::tune(v);
    if !said.is_empty() {
        log.push(format!("程序调整关键场面：{}", said.join("；")));
    }
    let said = crate::reach::tune(v);
    if !said.is_empty() {
        log.push(format!("程序调整结局条件：{}", said.join("；")));
    }
    spread(v, false, log);
}

/// 中文里成对的英文引号换成中文引号。
pub fn quotes(v: &mut Value) {
    match v {
        Value::String(s) => {
            for q in ['\'', '"'] {
                if s.matches(q).count() >= 2 && s.matches(q).count() % 2 == 0 && s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
                    let mut open = false;
                    *s = s.chars().map(|c| if c == q { open = !open; if open { '“' } else { '”' } } else { c }).collect();
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(quotes),
        Value::Object(o) => o.values_mut().for_each(quotes),
        _ => {}
    }
}

/// 没有任何地方会设置的标记，永远是“没有”：条件里多余的“或它”“且没有它”去掉，意思不变。
pub fn unhang(v: &mut Value, log: &mut Vec<String>) {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return };
    let flags: Vec<String> = crate::author::lint(&sc).into_iter().filter(|l| l.msg.contains("没有任何效果会设置它")).filter_map(|l| Some(l.msg.split("flag.").nth(1)?.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next()?.to_string())).collect();
    if flags.is_empty() {
        return;
    }
    let old = v.clone();
    conds(v, &mut |t| {
        if t.contains('(') {
            return;
        }
        for f in &flags {
            let (yes, no) = (format!("flag.{f}"), format!("not flag.{f}"));
            let ors: Vec<String> = t.split(" or ").map(|p| p.split(" and ").filter(|x| x.trim() != no).collect::<Vec<_>>().join(" and ")).collect();
            let keep: Vec<&String> = ors.iter().filter(|p| !p.split(" and ").any(|x| x.trim() == yes)).collect();
            // 全都靠它、或去掉之后成了永远成立的，就不动，留给作者看
            if !keep.is_empty() && ors.iter().all(|p| !p.is_empty()) {
                *t = keep.into_iter().cloned().collect::<Vec<_>>().join(" or ");
            }
        }
    });
    if *v != old {
        log.push(format!("去掉条件里没人设置的标记：{}", flags.join("、")));
    }
}

/// 不用模型、程序就能做的整理：引号、碰不到的素材、结局的分布。
pub fn tidy(v: &mut Value, pro: bool, log: &mut Vec<String>) {
    quotes(v);
    unhang(v, log);
    prune(v, log);
    spread(v, pro, log);
}

/// 怎么玩都碰不到的事件素材，最后清掉。别处的条件提到它的留着，清掉后问题变多的也留着。
pub fn prune(v: &mut Value, log: &mut Vec<String>) {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return };
    let s = crate::sim::simulate(&sc, 400, 7);
    let pro = crate::sim::simulate_mode(&sc, 100, 7, true);
    let mut gone = Vec::new();
    for st in sc.storylets.iter().filter(|x| !s.storylets.contains_key(&x.id) && !pro.storylets.contains_key(&x.id)) {
        if crate::sim::seek(&sc, &st.id, 300).is_some() {
            continue;
        }
        let mut c = v.clone();
        if let Some(a) = c["storylets"].as_array_mut() {
            a.retain(|x| x["id"] != st.id.as_str());
        }
        let key = format!("seen.{}", st.id);
        let text = c.to_string();
        let named = text.match_indices(&key).any(|(i, _)| !text[i + key.len()..].starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_'));
        if !named && problems(&c).len() <= problems(v).len() && crate::musts::gaps(&c).len() <= crate::musts::gaps(v).len() {
            *v = c;
            gone.push(st.id.clone());
        }
    }
    if !gone.is_empty() {
        log.push(format!("清掉 {} 条怎么玩都碰不到的事件素材：{}", gone.len(), gone.join("、")));
    }
}

/// 结局扎堆的，程序在现有条件上分一分。
pub fn spread(v: &mut Value, pro: bool, log: &mut Vec<String>) {
    let said = crate::reach::spread(v, pro);
    if !said.is_empty() {
        log.push(format!("程序把结局分开一些：{}", said.join("；")));
    }
}

/// 除了必经体验，还有没有别处用到这个标记。
fn used_outside_musts(v: &Value, flag: &str) -> bool {
    let mut d = v.clone();
    if let Some(o) = d.as_object_mut() {
        o.remove("musts");
    }
    let key = format!("flag.{flag}");
    let t = d.to_string();
    t.match_indices(&key).any(|(i, _)| !t[i + key.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
}

/// 把 storylet 上只为这条必经体验服务的标记摘掉。
fn unhook(v: &mut Value, must: &str, storylet: &str) {
    let when = v["musts"].as_array().into_iter().flatten().find(|m| m["id"] == must).and_then(|m| m["when"].as_str()).unwrap_or("").to_string();
    let flags: Vec<String> = when.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')).filter_map(|w| w.strip_prefix("flag.")).filter(|f| !used_outside_musts(v, f)).map(String::from).collect();
    for s in v.get_mut("storylets").and_then(Value::as_array_mut).into_iter().flatten().filter(|s| s["id"] == storylet) {
        if let Some(e) = s.get_mut("effects").and_then(Value::as_array_mut) {
            e.retain(|x| !x["flag"].as_str().is_some_and(|f| flags.iter().any(|y| y == f)));
        }
    }
}

/// 算作“经历过”必经体验的素材，要真的演出那件事。空挂的标记由程序摘掉；摘不掉的（条件直接点了它）返回给模型改。
/// 判过的记在 memo 里，文字没变就不重判。
async fn prove(llm: &Llm, v: &mut Value, memo: &mut BTreeMap<String, bool>, log: &mut Vec<String>) -> Vec<String> {
    let Ok(sc) = serde_json::from_value::<Scenario>(v.clone()) else { return vec![] };
    let key = |m: &str, s: &str| {
        let text = sc.musts.iter().find(|x| x.id == m).map_or("", |x| x.text.as_str());
        let st = sc.storylets.iter().find(|x| x.id == s);
        format!("{m}|{text}|{s}|{}", st.map_or(String::new(), |x| json!([x.narrate, x.say]).to_string()))
    };
    let all = crate::canon::must_sources(&sc);
    let fresh: std::collections::BTreeSet<_> = all.iter().filter(|(m, s)| !memo.contains_key(&key(m, s))).cloned().collect();
    if let Some(no) = crate::canon::hollow(llm, &sc, &fresh).await {
        for (m, s) in &fresh {
            memo.insert(key(m, s), no.iter().any(|x| x["must"] == m.as_str() && x["storylet"] == s.as_str()));
        }
    }
    let empty: Vec<_> = all.into_iter().filter(|(m, s)| memo.get(&key(m, s)) == Some(&true)).collect();
    for (m, s) in &empty {
        unhook(v, m, s);
    }
    let left = serde_json::from_value::<Scenario>(v.clone()).map(|x| crate::canon::must_sources(&x)).unwrap_or_default();
    let off: Vec<&str> = empty.iter().filter(|p| !left.contains(p)).map(|(_, s)| s.as_str()).collect();
    if !off.is_empty() {
        log.push(format!("{} 条素材没有演出必经体验，不再算“经历过”：{}", off.len(), off.join("、")));
    }
    empty.iter().filter(|p| left.contains(p)).map(|(m, s)| format!("必经体验 {m} 把事件素材 {s} 算作“经历过”，可它的文字里没有那件事。从 {m} 的条件里去掉它，或把它的台词改成真的演出那件事")).collect()
}

/// inform 的对象写成了字段名（target、to、role）：就是在场的人。
fn fix_targets(v: &mut Value) -> usize {
    match v {
        Value::Object(o) => {
            let mut n = 0;
            if let Some(to) = o.get_mut("inform").and_then(|i| i.get_mut("to")).and_then(Value::as_array_mut) {
                for x in to.iter_mut().filter(|x| matches!(x.as_str(), Some("target" | "to" | "role"))) {
                    *x = json!("present");
                    n += 1;
                }
            }
            n + o.values_mut().map(fix_targets).sum::<usize>()
        }
        Value::Array(a) => a.iter_mut().map(fix_targets).sum(),
        _ => 0,
    }
}

/// 写成 null 的字段、列表里的 null，都当作没写。
fn drop_nulls(v: &mut Value) -> usize {
    match v {
        Value::Object(o) => {
            let before = o.len();
            o.retain(|_, x| !x.is_null());
            before - o.len() + o.values_mut().map(drop_nulls).sum::<usize>()
        }
        Value::Array(a) => {
            let before = a.len();
            a.retain(|x| !x.is_null());
            before - a.len() + a.iter_mut().map(drop_nulls).sum::<usize>()
        }
        _ => 0,
    }
}

/// 机械的格式错误，程序直接改，不占用模型的修正轮次：
/// 最后一个结局、落地状态、呈现带了条件；多写了不存在的字段；漏了标签；把信息 id 当成素材 id 写进 seen。
pub fn mend(v: &mut Value, log: &mut Vec<String>) {
    let mut n = 0;
    n += drop_nulls(v);
    let last_free = |arr: &mut Vec<Value>| -> usize {
        let cond = |x: &Value| x["when"].as_str().is_some_and(|w| !w.trim().is_empty());
        if arr.last().is_none_or(|x| !cond(x)) {
            return 0;
        }
        match arr.iter().position(|x| !cond(x)) {
            Some(i) => {
                let x = arr.remove(i);
                arr.push(x);
            }
            None => {
                if let Some(o) = arr.last_mut().and_then(Value::as_object_mut) {
                    o.remove("when");
                }
            }
        }
        1
    };
    let name_it = |x: &mut Value, n: &mut usize| {
        if x.is_object() && x["label"].as_str().is_none_or(str::is_empty) {
            let t: String = ["name", "recap", "summary", "id"].iter().find_map(|k| x[*k].as_str()).unwrap_or("未命名").chars().take(16).collect();
            x["label"] = json!(t);
            *n += 1;
        }
    };
    if let Some(a) = v["endings"].as_array_mut() {
        a.iter_mut().for_each(|x| name_it(x, &mut n));
        n += last_free(a);
    }
    for node in v["nodes"].as_array_mut().into_iter().flatten() {
        if let Some(a) = node["landings"].as_array_mut() {
            a.iter_mut().for_each(|x| name_it(x, &mut n));
            n += last_free(a);
        }
        if let Some(a) = node["presentations"].as_array_mut() {
            n += last_free(a);
        }
    }
    for st in v["storylets"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        if let Some(c) = st.remove("available") {
            st.entry("when").or_insert(c);
            n += 1;
        }
    }
    // seen.信息id → knows.player.信息id
    let ids = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|x| x["id"].as_str().map(String::from)).collect::<Vec<_>>();
    let (facts, stories) = (ids("facts"), ids("storylets"));
    conds(v, &mut |t| {
        let words: Vec<String> = t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')).filter_map(|w| w.strip_prefix("seen.")).filter(|id| !stories.iter().any(|s| s == id) && facts.iter().any(|f| f == id)).map(String::from).collect();
        for id in words {
            *t = replace_word(t, &format!("seen.{id}"), &format!("knows.player.{id}"));
            n += 1;
        }
    });
    // 卡名里写着某个人、却能对谁都用：没指明对象的素材就是只对这个人的
    let named: Vec<(String, String)> = v["cards"].as_array().into_iter().flatten().filter(|c| c["target"] == "role").filter_map(|c| {
        let name = c["name"].as_str()?;
        let who: Vec<&str> = v["roles"].as_array()?.iter().filter(|r| r["name"].as_str().is_some_and(|n| !n.is_empty() && name.contains(n))).filter_map(|r| r["id"].as_str()).collect();
        (who.len() == 1).then(|| Some((c["id"].as_str()?.to_string(), who[0].to_string())))?
    }).collect();
    for s in v["storylets"].as_array_mut().into_iter().flatten().filter(|s| s["target"].is_null()) {
        if let Some((_, r)) = named.iter().find(|(c, _)| s["card"] == c.as_str()) {
            s["target"] = json!(r);
            n += 1;
        }
    }
    // “他还不知道自己本来就知道的事”永远不成立：想说的是“还没告诉主角”
    let held: Vec<String> = v["facts"].as_array().into_iter().flatten().flat_map(|f| f["known_by"].as_array().into_iter().flatten().filter_map(|r| Some((r.as_str().filter(|r| *r != "player")?, f["id"].as_str()?))).map(|(r, f)| format!("knows.{r}.{f}"))).collect();
    conds(v, &mut |t| {
        for h in &held {
            let said = format!("not {h}");
            while let Some(i) = t.match_indices(&said).map(|(i, _)| i).find(|i| !t[i + said.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')) {
                let fact = h.splitn(3, '.').nth(2).unwrap_or_default();
                t.replace_range(i..i + said.len(), &format!("not knows.player.{fact}"));
                n += 1;
            }
        }
    });
    // “所有人”展开成每个角色
    let roles: Vec<Value> = v["roles"].as_array().into_iter().flatten().map(|r| r["id"].clone()).collect();
    for f in v["facts"].as_array_mut().into_iter().flatten() {
        for k in ["known_by", "aware_by"] {
            let Some(a) = f.get_mut(k).and_then(Value::as_array_mut) else { continue };
            let had = a.len();
            a.retain(|x| !["all", "everyone", "所有人", "全体"].iter().any(|w| x == w));
            if a.len() < had {
                for r in roles.iter().cloned().chain([json!("player")]) {
                    if !a.contains(&r) {
                        a.push(r);
                    }
                }
                n += 1;
            }
        }
    }
    n += fix_targets(v);
    n += strip_unknown(v);
    drop_nulls(v); // 上面按名字取可选字段时，缺的会被补成 null
    if n > 0 {
        log.push(format!("程序直接改好 {n} 处格式"));
    }
}

/// 走遍所有条件。
fn conds(v: &mut Value, f: &mut dyn FnMut(&mut String)) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match x {
                    Value::String(t) if k == "when" || k == "available" || k == "void" => f(t),
                    Value::Array(a) if k == "required" => a.iter_mut().for_each(|y| if let Value::String(t) = y { f(t) }),
                    _ => conds(x, f),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| conds(x, f)),
        _ => {}
    }
}

fn replace_word(t: &str, from: &str, to: &str) -> String {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    let (mut out, mut cur) = (String::new(), String::new());
    for c in t.chars().chain([' ']) {
        if word(c) {
            cur.push(c);
        } else {
            out.push_str(if cur == from { to } else { &cur });
            cur.clear();
            out.push(c);
        }
    }
    out.trim_end().to_string()
}

/// 逐条试读，遇到不认识的字段就去掉（从外层往里找，去掉之后能往前走才算数）。
fn strip_unknown(v: &mut Value) -> usize {
    use crate::scenario::PromiseDef;
    fn each<T: serde::de::DeserializeOwned>(v: &mut Value, key: &str) -> usize {
        let mut n = 0;
        for x in v[key].as_array_mut().into_iter().flatten() {
            for _ in 0..8 {
                let Err(e) = serde_json::from_value::<T>(x.clone()).map(|_| ()) else { break };
                let e = e.to_string();
                let Some(field) = e.strip_prefix("unknown field `").and_then(|r| r.split('`').next()) else { break };
                let mut at = Vec::new();
                find_key(x, field, String::new(), &mut at);
                at.sort_by_key(|p| p.matches('/').count());
                let Some(y) = at.iter().find_map(|p| {
                    let mut y = x.clone();
                    y.pointer_mut(p)?.as_object_mut()?.remove(field);
                    (serde_json::from_value::<T>(y.clone()).map(|_| ()).err().map(|e| e.to_string()).as_deref() != Some(e.as_str())).then_some(y)
                }) else { break };
                *x = y;
                n += 1;
            }
        }
        n
    }
    fn find_key(v: &Value, key: &str, at: String, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if m.contains_key(key) {
                    out.push(at.clone());
                }
                m.iter().for_each(|(k, x)| find_key(x, key, format!("{at}/{k}"), out));
            }
            Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| find_key(x, key, format!("{at}/{i}"), out)),
            _ => {}
        }
    }
    each::<Role>(v, "roles") + each::<Fact>(v, "facts") + each::<Card>(v, "cards") + each::<Storylet>(v, "storylets") + each::<Node>(v, "nodes") + each::<Ending>(v, "endings")
        + each::<Prop>(v, "props") + each::<Question>(v, "survey") + each::<OpenItem>(v, "open_items") + each::<Must>(v, "musts") + each::<PromiseDef>(v, "promises")
}

/// 用引擎的同一套规则检查：先看能不能读成情景，再做语义校验。
pub fn problems(v: &Value) -> Vec<String> {
    match serde_json::from_value::<Scenario>(v.clone()) {
        Err(e) => {
            let mut out = locate(v);
            if out.is_empty() {
                out.push(format!("数据结构：{e}"));
            }
            out
        }
        Ok(sc) => sc.validate(),
    }
}

/// 整体读不进来时逐项检查，指出是哪一部分的第几项、id 是什么，方便模型或作者定位。
fn locate(v: &Value) -> Vec<String> {
    use crate::scenario::*;
    fn each<T: serde::de::DeserializeOwned>(v: &Value, key: &str, out: &mut Vec<String>) {
        match v.get(key) {
            None => {}
            Some(Value::Array(items)) => {
                for (i, x) in items.iter().enumerate() {
                    if let Err(e) = serde_json::from_value::<T>(x.clone()) {
                        let id = x["id"].as_str().map(|s| format!("（id {s}）")).unwrap_or_default();
                        out.push(format!("数据结构：{key} 第 {} 项{id}：{e}", i + 1));
                    }
                }
            }
            Some(_) => out.push(format!("数据结构：{key} 应该是数组")),
        }
    }
    let mut out = Vec::new();
    each::<Role>(v, "roles", &mut out);
    each::<Fact>(v, "facts", &mut out);
    each::<Card>(v, "cards", &mut out);
    each::<Storylet>(v, "storylets", &mut out);
    each::<Node>(v, "nodes", &mut out);
    each::<Ending>(v, "endings", &mut out);
    each::<OpenItem>(v, "open_items", &mut out);
    each::<Must>(v, "musts", &mut out);
    each::<Prop>(v, "props", &mut out);
    each::<Question>(v, "survey", &mut out);
    each::<PromiseDef>(v, "promises", &mut out);
    if serde_json::from_value::<Player>(v["player"].clone()).is_err() {
        out.push("数据结构：player 需要 name 和 desc".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mending_does_not_add_nulls() {
        let mut v = json!({ "nodes": [{ "id": "n" }], "storylets": [] });
        mend(&mut v, &mut vec![]);
        assert!(!v.to_string().contains("null"), "{v}");
    }

    #[test]
    fn a_flag_that_only_serves_the_must_is_unhooked() {
        let mut v = json!({
            "musts": [{ "id": "m", "when": "flag.heard or flag.told" }],
            "storylets": [{ "id": "s", "effects": [{ "flag": "heard" }, { "flag": "told" }] }, { "id": "t", "effects": [{ "flag": "heard" }] }],
            "endings": [{ "when": "flag.told" }, { "when": "flag.heard_more" }]
        });
        unhook(&mut v, "m", "s");
        assert_eq!(v["storylets"][0]["effects"], json!([{ "flag": "told" }]), "结局也用到的标记不动");
        assert_eq!(v["storylets"][1]["effects"], json!([{ "flag": "heard" }]), "别的素材不动");
    }

    #[test]
    fn nulls_anywhere_count_as_not_written() {
        let mut v = json!({ "a": null, "b": [{ "say": null, "id": "x" }, null], "c": { "d": { "e": null } } });
        assert_eq!(drop_nulls(&mut v), 4);
        assert_eq!(v, json!({ "b": [{ "id": "x" }], "c": { "d": {} } }));
    }

    #[test]
    fn base_cards_parse_and_existing_scenarios_have_no_problems() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let sc = crate::scenario::load_file(&p).unwrap();
        assert!(problems(&serde_json::to_value(&sc).unwrap()).is_empty());
        let mut v = serde_json::to_value(&sc).unwrap();
        v["cards"] = base_cards();
        // 换成通用卡后，引用了已删除卡的事件素材会被报出来，而不是静默通过
        assert!(!problems(&v).is_empty());
        v["storylets"] = json!("不是数组");
        assert_eq!(problems(&v), vec!["数据结构：storylets 应该是数组".to_string()]);
        v["storylets"] = json!([]);
        v["cards"].as_array_mut().unwrap().push(json!({ "id": "ask_lin", "name": "问问", "cost": 1, "scope": "private", "target": "C" }));
        assert!(problems(&v)[0].starts_with("数据结构：cards 第 7 项（id ask_lin）"));
    }
}

#[cfg(test)]
mod shadow_tests {
    use super::*;

    #[test]
    fn mechanical_errors_are_fixed_without_the_model() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let good = serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap();
        let mut v = good.clone();
        let last = v["endings"].as_array().unwrap().len() - 1;
        v["endings"][last]["when"] = json!("flag.eve");
        v["nodes"][2]["landings"][0].as_object_mut().unwrap().remove("label");
        v["storylets"][0]["available"] = json!("flag.eve");
        v["storylets"][1]["say"][0]["mood"] = json!("犹豫");
        v["nodes"][0]["when"] = json!("seen.parents_ok or ap <= 3");
        assert!(!problems(&v).is_empty());
        let mut log = vec![];
        mend(&mut v, &mut log);
        assert_eq!(problems(&v), Vec::<String>::new(), "{log:?}");
        assert_eq!(v["nodes"][0]["when"], "knows.player.parents_ok or ap <= 3");
        assert_eq!(v["storylets"][0]["when"], "flag.eve");
        assert_eq!(v["storylets"][1]["say"][0]["text"], good["storylets"][1]["say"][0]["text"], "台词不能动");
        // 没毛病的不动
        let mut g = good.clone();
        mend(&mut g, &mut vec![]);
        assert_eq!(g, good);
    }

    #[test]
    fn one_bad_item_does_not_sink_the_whole_repair() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/grad_trip.yaml");
        let old = serde_json::to_value(crate::scenario::load_file(&p).unwrap()).unwrap();
        let mut new = merge(&old, &json!({ "upsert": { "storylets": [
            { "id": "ask_b_first", "when": "knows.player.nothing_like_this" },
            { "id": "ask_a_first", "narrate": "她看了眼手机。" },
            { "id": "brand_new", "card": "no_such_card" } ] } }));
        salvage(&old, &mut new, &mut vec![]);
        assert!(problems(&new).is_empty());
        let get = |v: &Value, id: &str| v["storylets"].as_array().unwrap().iter().find(|x| x["id"] == id).cloned();
        assert_eq!(get(&new, "ask_b_first"), get(&old, "ask_b_first"));
        assert_eq!(get(&new, "ask_a_first").unwrap()["narrate"], "她看了眼手机。");
        assert!(get(&new, "brand_new").is_none());
    }

    #[test]
    fn new_musts_are_kept_when_the_section_was_missing() {
        let v = json!({ "upsert": { "musts": [{ "id": "m", "text": "t", "when": "flag.a" }], "typo": [{ "id": "x" }] } });
        let m = merge(&json!({ "title": "a" }), &v);
        assert_eq!(m["musts"][0]["id"], "m");
        assert!(m.get("typo").is_none());
    }

    #[test]
    fn identical_storylets_are_flagged_and_dropped() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        let sc = crate::scenario::load_file(&p).unwrap();
        assert!(crate::author::shadowed(&sc).is_empty(), "现有情景不应有被挡住的素材");
        let mut v = serde_json::to_value(&sc).unwrap();
        let mut dup = v["storylets"][0].clone();
        let orig = dup["id"].as_str().unwrap().to_string();
        dup["id"] = json!("dup_copy");
        dup["once"] = json!(false);
        v["storylets"].as_array_mut().unwrap().push(dup);
        // 原条若是 once，复制品排在后面且同优先级 → 原条被挡住；否则复制品不会被选中以外的情况也要能报出来
        let parsed: Scenario = serde_json::from_value(v.clone()).unwrap();
        let sh = crate::author::shadowed(&parsed);
        // 复制品不是“只出现一次”，同卡同对象的原条（以及优先级更低的兜底）都被它挡住
        assert!(sh.contains(&(orig.clone(), "dup_copy".to_string())));
        assert!(sh.iter().all(|(_, by)| by == "dup_copy"));
        let mut log = vec![];
        drop_shadowed(&mut v, &mut log);
        assert!(v["storylets"].as_array().unwrap().iter().all(|x| x["id"] != json!(orig)));
        assert!(problems(&v).is_empty());
    }
}

#[cfg(test)]
mod merge_tests {
    use super::*;
    #[test]
    fn merge_by_id() {
        let _sc = json!({ "title": "a", "storylets": [{ "id": "x", "n": 1 }, { "id": "y", "n": 1 }], "open_items": [1] });
        let sc = json!({ "title": "a", "storylets": [{ "id": "x", "n": 1 }, { "id": "y", "n": 1, "k": 1, "w": "c" }], "open_items": [1] });
        let v = json!({ "upsert": { "storylets": [{ "id": "y", "n": 2, "w": null }, { "id": "z", "n": 3 }] }, "remove": { "storylets": ["x"] }, "set": { "open_items": [2], "id": "hack" } });
        let m = merge(&sc, &v);
        assert_eq!(m["storylets"], json!([{ "id": "y", "n": 2, "k": 1 }, { "id": "z", "n": 3 }]));
        assert_eq!(m["open_items"], json!([2]));
        assert!(m.get("id").is_none());
    }
}

#[cfg(test)]
mod normalize_tests {
    use super::*;
    #[test]
    fn wraps_single_values() {
        let mut r = json!({ "roles": [{ "trust": 0.5, "coop": "1" }], "effects": [{ "trust": { "role": "A", "delta": 1.0 } }] });
        normalize(&mut r);
        assert_eq!(r["roles"][0], json!({ "trust": 1, "coop": 1 }));
        assert_eq!(r["effects"][0]["trust"], json!({ "role": "A", "delta": 1 }), "trust 是对象时不取整，只取整里面的 delta");
        let mut v = json!({ "facts": [{ "known_by": "A" }], "storylets": [{ "to": "B", "effects": { "inform": { "fact": "f", "to": "present" } } }] });
        normalize(&mut v);
        assert_eq!(v["facts"][0]["known_by"], json!(["A"]));
        assert_eq!(v["storylets"][0]["to"], json!("B"), "事件素材的 to 是单个接收者，不能包");
        assert_eq!(v["storylets"][0]["effects"][0]["inform"]["to"], json!(["present"]));
    }

    #[test]
    fn a_person_cannot_be_unaware_of_what_he_knows_from_the_start() {
        let mut v = json!({
            "roles": [{ "id": "A" }], "facts": [{ "id": "x", "known_by": ["A"] }, { "id": "x2", "known_by": [] }],
            "storylets": [{ "id": "s", "when": "not knows.A.x and not knows.A.x2" }]
        });
        mend(&mut v, &mut Vec::new());
        assert_eq!(v["storylets"][0]["when"], "not knows.player.x and not knows.A.x2");
    }

    #[test]
    fn dropped_twin_keeps_references_and_all_means_everyone() {
        let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml")).unwrap();
        let mut v: Value = serde_yaml::from_str(&text).unwrap();
        let mut twin = v["storylets"].as_array().unwrap().iter().find(|s| s["once"] != true).unwrap().clone();
        let keep = twin["id"].as_str().unwrap().to_string();
        twin["id"] = json!("twin_x");
        twin["priority"] = json!(-9);
        v["storylets"].as_array_mut().unwrap().push(twin);
        v["props"] = json!([{ "id": "p1", "name": "东西", "text": "东西", "when": "seen.twin_x" }]);
        v["facts"][0]["aware_by"] = json!(["all"]);
        drop_shadowed(&mut v, &mut vec![]);
        mend(&mut v, &mut vec![]);
        assert_eq!(v["props"][0]["when"], json!(format!("seen.{keep}")));
        assert!(problems(&v).is_empty(), "{:?}", problems(&v));
    }
}
