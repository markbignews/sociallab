//! 情景数据：从 scenarios/*.yaml 载入，并做作者层面的校验。
//! 情景写在数据里而不是代码里；后续作者工具与 Pro 院系定制都基于这个格式。

use crate::expr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub id: String,
    pub version: u32,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub conflict: String,
    pub units: u32,
    pub ap_per_unit: u32,
    /// 设定锚点：所有档位都不能改变的事实与规则。Standard 导演模型的约束输入。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[allow(dead_code)]
    pub anchors: Vec<String>,
    /// 给谁玩：决定语气和能写的题材。
    #[serde(default, skip_serializing_if = "Stage::is_k12")]
    pub stage: Stage,
    /// 用到的敏感题材。由作者在生成时选；学校可以决定要不要出现（见 api.rs 的 topics）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub topics: Vec<Topic>,
    pub player: Player,
    pub roles: Vec<Role>,
    pub facts: Vec<Fact>,
    pub cards: Vec<Card>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub storylets: Vec<Storylet>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub endings: Vec<Ending>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_items: Vec<OpenItem>,
    /// 必经体验：这一章无论怎么玩，都要让学生经历到的事。只给作者和老师看，不进学生端。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub musts: Vec<Must>,
    /// 桌上的东西：条件满足时出现在沙盘上，学生点开看到一句第一人称的描述。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<Prop>,
    /// 作者工具显示用的中文名称，键是条件里的路径，例如 `flag.asked_b: 已经问过周屿`。不影响推演。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    /// 课前 / 课后匿名情景题（同一组题，前后各答一次，只按班级汇总）。没有标准答案。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub survey: Vec<Question>,
    /// Pro：人物自己会做的事（不需要玩家推动），由 Agent 在条件满足时选择。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acts: Vec<AgentAct>,
    /// Standard：学生可以答应别人的事（规矩见 promise.rs）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub promises: Vec<PromiseDef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    #[default]
    K12,
    College,
}

impl Stage {
    fn is_k12(&self) -> bool {
        *self == Stage::K12
    }
    pub fn who(self) -> &'static str {
        match self {
            Stage::K12 => "中学生",
            Stage::College => "大学生",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Romance,
    /// 性教育，只用于大学
    SexEd,
}

impl Topic {
    pub fn parse(s: &str) -> Option<Topic> {
        match s.trim() {
            "romance" => Some(Topic::Romance),
            "sex_ed" => Some(Topic::SexEd),
            _ => None,
        }
    }
}

/// 这个学段和题材下能写什么、写到哪里为止。写故事和演故事用同一份。
pub fn bounds(stage: Stage, topics: &[Topic]) -> String {
    let mut out = String::new();
    if topics.contains(&Topic::Romance) {
        out.push_str(match stage {
            Stage::K12 => "可以写好感、被传闲话、怎么说和怎么拒绝；不写确定恋爱关系之后的亲密接触。",
            Stage::College => "可以写暧昧、恋爱、拒绝和分手；不细写亲密动作。",
        });
    } else {
        out.push_str("不写恋爱。");
    }
    if topics.contains(&Topic::SexEd) && stage == Stage::College {
        out.push_str("这是性教育题材：可以平实地谈同意与拒绝、避孕、健康检查、伴侣或同伴的压力和边界；说到医学常识只写公认的，拿不准就让人物去问校医院；人物都已满 18 岁。");
    } else {
        out.push_str("不写性话题。");
    }
    out.push_str("任何时候都不写性行为的过程和露骨的描写。");
    out
}

/// 一件可以答应的事。keep 和 avoid 只写一个：答应去做某事，或答应不做某事（例如不说出去）。
/// 后果固定为当事人的信任加一或减一，不能写别的效果。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PromiseDef {
    pub id: String,
    /// 答应的是谁
    pub to: String,
    /// 答应了什么，接在“你答应过某某：”后面
    pub text: String,
    /// 什么时候可能答应这件事
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// 做了其中任何一件就算做到
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<Match>,
    /// 做了其中任何一件就算失信
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<Match>,
    /// 这个条件成立后，做不做都没有意义了
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub void: Option<String>,
    /// 三种收法，各一段场面文字
    pub kept: String,
    pub broken: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub late: String,
}

/// 一类行动。target、to 不写表示任意。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Match {
    pub card: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Pro：一个人物可能自己去做的事。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAct {
    pub id: String,
    /// 谁会做（角色 id）
    pub by: String,
    /// 做的是什么（第三人称短句，作者工具与复盘里显示）
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// 玩家看得到的痕迹（第二人称旁白）；不写表示玩家当时看不到，只能事后知道。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<String>,
    /// 做这件事时心里在想什么（复盘时揭开）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thought: String,
    /// 相对倾向，默认 1
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    pub name: String,
    pub desc: String,
}

/// 角色卡：目标与立场之外，还记录想要什么、害怕什么、说话习惯和一个小秘密。
/// wants / fears / secret 供作者工具与模型上下文使用。
#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub id: String,
    pub name: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wants: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fears: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub style: String,
    /// 他 / 她。导演模型写旁白时用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pronoun: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub secret: String,
    /// Pro：和其他角色的初始亲疏（-3..=3），键是角色 id。只写一边即可。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bonds: BTreeMap<String, i32>,
    /// Pro：心结——这个人心里一直放不下的事，决定他在没人推动时想什么。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub knot: String,
    /// Pro：这个人心里话的口吻，最好带一两句样例（模型写心里话时以此为准）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub inner: String,
    /// Pro：这个人绝不会说的话、做的事（模型 Agent 的硬约束）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub never: Vec<String>,
    /// 对玩家的初始信任与合作意愿，范围 -3..=3。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub trust: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub coop: i32,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    Fact,
    Private,
    Rumor,
    Opinion,
}

/// 揭示等级：决定复盘与换位回放能否展示这条事实。
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Reveal {
    Public,
    ChapterEnd,
    Never,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub id: String,
    pub text: String,
    pub kind: FactKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_by: Vec<String>,
    /// 意识到“这里有件事自己不知道”的人；玩家在其中时，前端以迷雾显示 fog_label。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aware_by: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog_label: Option<String>,
    pub reveal: Reveal,
    /// Pro：知道的人至少要对玩家有这么高的信任，才会主动告诉玩家。不写时私密信息为 2，其他为 0。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tell_trust: Option<i32>,
    /// Pro：知道的人和对方至少要这么亲近，才会私下告诉另一个角色。不写时私密信息为 2，其他为 0。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tell_bond: Option<i32>,
}

impl Fact {
    pub fn trust_needed(&self) -> i32 {
        self.tell_trust.unwrap_or(if self.kind == FactKind::Private { 2 } else { 0 })
    }
    pub fn bond_needed(&self) -> i32 {
        self.tell_bond.unwrap_or(if self.kind == FactKind::Private { 2 } else { 0 })
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    None,
    Role,
    Fact,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Private,
    Public,
}

/// 行动卡：每张卡消耗行动点，私下或公开。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub cost: u32,
    pub target: TargetKind,
    pub scope: Scope,
    /// 为 true 时，目标事实会告知所有在场者（例如“公开转告”）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub reveals_target: bool,
    /// 针对信息的卡：为 true 时还要选一个接收的角色（例如“私下告诉某人”）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub to_role: bool,
    /// 什么时候这张卡出现在手上。留空表示一直可用。用不了的卡不显示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
}

/// 事件素材：某张卡（对某个目标）在条件满足时的结果。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Storylet {
    pub id: String,
    pub card: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 只对需要接收者的卡有效：告诉的是谁。留空表示任何人。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub priority: i32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub once: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narrate: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub say: Vec<Line>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Standard 导演模型改写时必须原样保留这句（揭开秘密的台词默认保留）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<RelDelta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coop: Option<RelDelta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inform: Option<Inform>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unflag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskDelta>,
    /// 下一单元的行动点增减，用来表达“承担更多会占用以后的时间”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ap_next: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelDelta {
    pub role: String,
    pub delta: i32,
}

/// to 可包含角色 id、player、present（在场者）、all（所有人）。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Inform {
    pub fact: String,
    pub to: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskDelta {
    pub id: String,
    pub delta: i32,
}

/// 关键节点：剧情作用不可变，呈现方式可变；窗口末尾未触发时保底触发。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub purpose: String,
    pub window: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
    pub presentations: Vec<Presentation>,
    pub landings: Vec<Landing>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub by: String,
    pub scope: Scope,
    pub text: String,
    /// 适合前面怎么做、怎么说的学生。Standard 和 Pro 的导演据此挑；学生看不到。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fits: String,
    /// 这种局面自己带来的后果，加在节点的 effects 之外。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// 这种局面就落到这个结果；不写就按落地状态的条件算。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Landing {
    pub id: String,
    /// 给作者、老师和复盘课看的结构化标签。
    pub label: String,
    /// 给学生看的叙事句（单元报告、上节课回顾）。不出现“节点”之类的结构词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recap: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ending {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub summary: String,
    /// 基调，只给作者和检查用，学生看不到。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mood: Option<Mood>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    /// 皆大欢喜
    Bright,
    /// 有得有失
    Mixed,
    /// 遗憾
    Heavy,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Prop {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OpenItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub text: String,
}

/// 一项必经体验。写“经历到什么”，不写“学会什么”。
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Must {
    pub id: String,
    #[serde(default)]
    pub text: String,
    /// 章末这个条件成立，就算经历到了。
    #[serde(default)]
    pub when: String,
    /// 兜底场面：到了这节课过半还没经历到，就由这个人把事情带到玩家面前。只带来处境，不替玩家做选择。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bring: Option<Bring>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bring {
    /// 从第几节课起。不能是最后一节，要留出时间让玩家决定怎么办。
    #[serde(default)]
    pub unit: u32,
    #[serde(default)]
    pub by: String,
    #[serde(default = "private")]
    pub scope: Scope,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
}

fn private() -> Scope {
    Scope::Private
}

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &i32) -> bool {
    *n == 0
}

pub fn load_file(path: &Path) -> Result<Scenario, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse_yaml(&text)
}

pub fn parse_yaml(text: &str) -> Result<Scenario, String> {
    serde_yaml::from_str(text).map_err(|e| e.to_string())
}

pub fn to_yaml(sc: &Scenario) -> Result<String, String> {
    serde_yaml::to_string(sc).map_err(|e| e.to_string())
}

impl Scenario {
    /// 写给学生看的提示：把默认的“中学生”换成这个情景的学段，并附上题材边界。
    pub fn voice(&self, prompt: &str) -> String {
        format!("{}\n题材边界：{}", prompt.replace("中学生", self.stage.who()), bounds(self.stage, &self.topics))
    }

    pub fn role(&self, id: &str) -> Option<&Role> {
        self.roles.iter().find(|r| r.id == id)
    }
    pub fn fact(&self, id: &str) -> Option<&Fact> {
        self.facts.iter().find(|f| f.id == id)
    }
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn card(&self, id: &str) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == id)
    }
    fn is_person(&self, id: &str) -> bool {
        id == "player" || self.role(id).is_some()
    }

    /// 作者层面的校验。返回全部问题；为空表示通过。
    pub fn validate(&self) -> Vec<String> {
        let mut errs = Vec::new();
        dup(&mut errs, "角色", self.roles.iter().map(|r| r.id.as_str()));
        dup(&mut errs, "事实", self.facts.iter().map(|f| f.id.as_str()));
        dup(&mut errs, "行动卡", self.cards.iter().map(|c| c.id.as_str()));
        dup(&mut errs, "事件素材", self.storylets.iter().map(|s| s.id.as_str()));
        dup(&mut errs, "节点", self.nodes.iter().map(|n| n.id.as_str()));

        for f in &self.facts {
            for p in f.known_by.iter().chain(&f.aware_by) {
                if !self.is_person(p) {
                    errs.push(format!("事实 {}：未知人物 {p}", f.id));
                }
            }
        }

        for s in &self.storylets {
            let ctx = format!("事件素材 {}", s.id);
            match self.card(&s.card) {
                None => errs.push(format!("{ctx}：未知行动卡 {}", s.card)),
                Some(c) => {
                    if let Some(t) = &s.target {
                        let ok = match c.target {
                            TargetKind::Role => self.role(t).is_some(),
                            TargetKind::Fact => self.fact(t).is_some(),
                            TargetKind::None => false,
                        };
                        if !ok {
                            errs.push(format!("{ctx}：目标 {t} 与行动卡 {} 不匹配", c.id));
                        }
                    }
                }
            }
            if let Some(to) = &s.to {
                if !self.card(&s.card).is_some_and(|c| c.to_role) {
                    errs.push(format!("{ctx}：只有需要接收者的卡才能写 to"));
                } else if self.role(to).is_none() {
                    errs.push(format!("{ctx}：接收者 {to} 不存在"));
                }
            }
            self.check_cond(&ctx, &s.when, &mut errs);
            self.check_effects(&ctx, &s.effects, &mut errs);
            for l in &s.say {
                if self.role(&l.role).is_none() {
                    errs.push(format!("{ctx}：台词角色 {} 不存在", l.role));
                }
                self.check_cond(&ctx, &l.when, &mut errs);
            }
        }

        for c in &self.cards {
            if c.to_role && c.target != TargetKind::Fact {
                errs.push(format!("行动卡 {}：只有针对信息的卡才能要求接收者", c.id));
            }
            self.check_cond(&format!("行动卡 {}", c.id), &c.available, &mut errs);
        }

        for n in &self.nodes {
            let ctx = format!("节点 {}", n.id);
            match n.window.as_slice() {
                [a, b] if *a >= 1 && a <= b && *b <= self.units => {}
                _ => errs.push(format!("{ctx}：触发窗口必须是 [起始单元, 结束单元]，且在 1..={} 之内", self.units)),
            }
            self.check_cond(&ctx, &n.when, &mut errs);
            self.check_effects(&ctx, &n.effects, &mut errs);
            for r in &n.required {
                self.check_cond(&ctx, &Some(r.clone()), &mut errs);
            }
            if n.presentations.last().map_or(true, |p| p.when.is_some()) {
                errs.push(format!("{ctx}：最后一种呈现方式不能带条件，作为兜底"));
            }
            for p in &n.presentations {
                self.check_effects(&ctx, &p.effects, &mut errs);
                if let Some(l) = p.landing.as_ref().filter(|l| !n.landings.iter().any(|x| &x.id == *l)) {
                    errs.push(format!("{ctx}：场面写了落到 {l}，可没有这个落地状态"));
                }
                if self.role(&p.by).is_none() {
                    errs.push(format!("{ctx}：呈现者 {} 不存在", p.by));
                }
                self.check_cond(&ctx, &p.when, &mut errs);
            }
            if n.landings.last().map_or(true, |l| l.when.is_some()) {
                errs.push(format!("{ctx}：最后一种落地状态不能带条件，作为兜底"));
            }
            for l in &n.landings {
                self.check_cond(&ctx, &l.when, &mut errs);
            }
        }

        if self.endings.last().map_or(true, |e| e.when.is_some()) {
            errs.push("结局：至少一个结局，且最后一个不能带条件，作为兜底".into());
        }
        for e in &self.endings {
            self.check_cond(&format!("结局 {}", e.id), &e.when, &mut errs);
        }
        for o in &self.open_items {
            self.check_cond("未决事项", &o.when, &mut errs);
        }
        dup(&mut errs, "必经体验", self.musts.iter().map(|m| m.id.as_str()));
        for m in &self.musts {
            if m.text.trim().is_empty() || m.when.trim().is_empty() {
                errs.push(format!("必经体验 {}：还没写完，要写清经历到什么、怎样算经历到了", m.id));
                continue;
            }
            self.check_cond(&format!("必经体验 {}", m.id), &Some(m.when.clone()), &mut errs);
            if let Some(b) = &m.bring {
                let ctx = format!("必经体验 {} 的兜底场面", m.id);
                let last = self.units.saturating_sub(1).max(1);
                if !(1..=last).contains(&b.unit) {
                    errs.push(format!("{ctx}：unit 要在 1 到 {last} 之间，留出时间让玩家决定怎么办"));
                }
                if self.role(&b.by).is_none() {
                    errs.push(format!("{ctx}：角色 {} 不存在", b.by));
                }
                if b.text.trim().is_empty() {
                    errs.push(format!("{ctx}：还没写场面文字"));
                }
                self.check_effects(&ctx, &b.effects, &mut errs);
            }
        }
        let mut ps = HashSet::new();
        for p in &self.props {
            if !ps.insert(p.id.as_str()) {
                errs.push(format!("桌上的东西 {} 编号重复", p.id));
            }
            self.check_cond(&format!("桌上的东西 {}", p.id), &p.when, &mut errs);
        }
        let mut acts = HashSet::new();
        for a in &self.acts {
            let ctx = format!("人物行动 {}", a.id);
            if !acts.insert(a.id.as_str()) {
                errs.push(format!("{ctx} 编号重复"));
            }
            if self.role(&a.by).is_none() {
                errs.push(format!("{ctx}：未知角色 {}", a.by));
            }
            self.check_cond(&ctx, &a.when, &mut errs);
            self.check_effects(&ctx, &a.effects, &mut errs);
        }
        dup(&mut errs, "约定", self.promises.iter().map(|p| p.id.as_str()));
        for p in &self.promises {
            let ctx = format!("约定 {}", p.id);
            if self.role(&p.to).is_none() {
                errs.push(format!("{ctx}：角色 {} 不存在", p.to));
            }
            if p.keep.is_empty() == p.avoid.is_empty() {
                errs.push(format!("{ctx}：keep（要去做的）和 avoid（不能做的）写一个，也只写一个"));
            }
            if p.text.trim().is_empty() || p.kept.trim().is_empty() || p.broken.trim().is_empty() {
                errs.push(format!("{ctx}：答应了什么、做到和没做到的场面都要写"));
            }
            if (p.void.is_some() || !p.keep.is_empty()) && p.late.trim().is_empty() {
                errs.push(format!("{ctx}：答应去做某事，或写了 void，就要写来不及时的场面 late"));
            }
            self.check_cond(&ctx, &p.when, &mut errs);
            self.check_cond(&ctx, &p.void, &mut errs);
            for m in p.keep.iter().chain(&p.avoid) {
                let Some(c) = self.card(&m.card) else {
                    errs.push(format!("{ctx}：未知行动卡 {}", m.card));
                    continue;
                };
                let ok = m.target.as_ref().is_none_or(|t| match c.target {
                    TargetKind::Role => self.role(t).is_some(),
                    TargetKind::Fact => self.fact(t).is_some(),
                    TargetKind::None => false,
                });
                if !ok || m.to.as_ref().is_some_and(|t| !c.to_role || self.role(t).is_none()) {
                    errs.push(format!("{ctx}：行动 {} 的对象不对", m.card));
                }
            }
        }
        for r in &self.roles {
            for (o, v) in &r.bonds {
                if self.role(o).is_none() || o == &r.id {
                    errs.push(format!("角色 {} 的亲疏：{o} 不是另一个角色", r.id));
                }
                if !(-3..=3).contains(v) {
                    errs.push(format!("角色 {} 对 {o} 的亲疏 {v} 超出 -3..3", r.id));
                }
            }
        }
        if self.stage == Stage::K12 && self.topics.contains(&Topic::SexEd) {
            errs.push("性教育题材只用于大学（stage: college）".into());
        }
        let mut qs = HashSet::new();
        for q in &self.survey {
            if !qs.insert(q.id.as_str()) {
                errs.push(format!("情景题 {} 重复", q.id));
            }
            if q.options.len() < 2 {
                errs.push(format!("情景题 {} 至少要有两个选项", q.id));
            }
            let mut os = HashSet::new();
            for o in &q.options {
                if !os.insert(o.id.as_str()) {
                    errs.push(format!("情景题 {} 的选项 {} 重复", q.id, o.id));
                }
            }
        }
        errs
    }

    fn check_cond(&self, ctx: &str, cond: &Option<String>, errs: &mut Vec<String>) {
        let Some(s) = cond else { return };
        match expr::parse(s) {
            Err(m) => errs.push(format!("{ctx}：条件“{s}”无法解析：{m}")),
            Ok(e) => {
                let mut ps = Vec::new();
                expr::paths(&e, &mut ps);
                for p in ps {
                    if let Err(m) = self.check_path(&p) {
                        errs.push(format!("{ctx}：条件“{s}”中{m}"));
                    }
                }
            }
        }
    }

    fn check_path(&self, p: &[String]) -> Result<(), String> {
        let s: Vec<&str> = p.iter().map(|x| x.as_str()).collect();
        match s.as_slice() {
            ["flag", _] | ["task", _] | ["unit"] | ["ap"] => Ok(()),
            ["bond", a, b] => {
                if self.role(a).is_none() || self.role(b).is_none() {
                    Err(format!("亲疏 bond.{a}.{b} 里有未知角色"))
                } else {
                    Ok(())
                }
            }
            ["rel", r, k] => {
                if self.role(r).is_none() {
                    Err(format!("未知角色 {r}"))
                } else if *k != "trust" && *k != "coop" {
                    Err(format!("关系只支持 trust 或 coop，而不是 {k}"))
                } else {
                    Ok(())
                }
            }
            ["knows", who, f] => {
                if !self.is_person(who) {
                    Err(format!("未知人物 {who}"))
                } else if self.fact(f).is_none() {
                    Err(format!("未知事实 {f}"))
                } else {
                    Ok(())
                }
            }
            ["node", n] => self.node(n).map(|_| ()).ok_or(format!("未知节点 {n}")),
            ["seen", s] => {
                if self.storylets.iter().any(|x| x.id == *s) {
                    Ok(())
                } else {
                    Err(format!("未知事件素材 {s}"))
                }
            }
            ["landing", n, l] => match self.node(n) {
                None => Err(format!("未知节点 {n}")),
                Some(node) if node.landings.iter().any(|x| x.id == *l) => Ok(()),
                Some(_) => Err(format!("节点 {n} 没有落地状态 {l}")),
            },
            _ => Err(format!("无法识别的引用 {}", p.join("."))),
        }
    }

    fn check_effects(&self, ctx: &str, effects: &[Effect], errs: &mut Vec<String>) {
        for e in effects {
            for d in e.trust.iter().chain(e.coop.iter()) {
                if self.role(&d.role).is_none() {
                    errs.push(format!("{ctx}：效果中的角色 {} 不存在", d.role));
                }
            }
            if let Some(i) = &e.inform {
                if self.fact(&i.fact).is_none() {
                    errs.push(format!("{ctx}：告知的事实 {} 不存在", i.fact));
                }
                for t in &i.to {
                    if !(t == "present" || t == "all" || self.is_person(t)) {
                        errs.push(format!("{ctx}：告知对象 {t} 无效"));
                    }
                }
            }
        }
    }
}

fn dup<'a>(errs: &mut Vec<String>, what: &str, ids: impl Iterator<Item = &'a str>) {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            errs.push(format!("{what} id 重复：{id}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_round_trip_keeps_content() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios/campus_fair.yaml");
        let a = load_file(&p).unwrap();
        let b = parse_yaml(&to_yaml(&a).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&a).unwrap(), serde_json::to_value(&b).unwrap());
        assert!(b.validate().is_empty());
    }
}
