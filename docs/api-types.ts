// YUYU Social Lab 学生端接口的类型定义。
// 与 server/src/api.rs、engine.rs、whatif.rs、pro.rs、flow.rs 的实际返回一致；说明见 docs/接口说明.md。
// 约定：字段为 null 表示“没有”；可选字段（?:）在不适用时整项不出现。

// ───────── 通用 ─────────

export type Tier = "lite" | "standard" | "pro";

/** HTTP 4xx / 5xx 时的返回体。 */
export interface ApiError {
  status: "error";
  message: string;
}

/** HTTP 200，但这一步按规则做不了（卡不可用、章节已结束、复盘层未打开等）。把 message 原样显示给学生即可。 */
export interface Rejected {
  status: "rejected";
  message: string;
}

export interface Ok {
  status: "ok";
}

// ───────── 情景里的基本元素 ─────────

export type FactKind = "fact" | "private" | "rumor" | "opinion";
export type TargetKind = "none" | "role" | "fact";
export type Scope = "private" | "public";

export interface FactView {
  id: string;
  text: string;
  kind: FactKind;
}

export interface RoleView {
  id: string;
  name: string;
  title: string;
  /** 说话习惯，一句话。 */
  style: string;
  /** 由信任与合作意愿合计得出：棋子离玩家的远近。 */
  distance: "靠近" | "原位" | "疏远";
  /** 由信任得出：棋子的朝向。 */
  facing: "正对你" | "侧身" | "背对你";
}

export interface CardView {
  id: string;
  name: string;
  /** 消耗的精力（行动点）。 */
  cost: number;
  /** none：拖到桌面中央；role：拖到某个角色身上；fact：针对一条信息。 */
  target: TargetKind;
  scope: Scope;
  /** 为真时还需要一个接收者（例如“私下告诉某人”：target 是信息，to 是角色）。 */
  to_role: boolean;
}

export interface PropView {
  id: string;
  name: string;
  text: string;
}

export interface EndingView {
  label: string;
  /** 结局画面。Standard 和 Pro 局有模型时是按这一局写的，最后一句是作者原文。 */
  summary: string;
}

export type EventKind = "action" | "say" | "narration" | "node" | "scene" | "system" | "check";

export interface Event {
  seq: number;
  unit: number;
  kind: EventKind;
  /** 说话或行动的人：角色 id，玩家为 "player"；旁白为 null。 */
  actor: string | null;
  text: string;
  /** 谁看得到；学生端收到的都包含 "player"。 */
  visible_to: string[];
  /** 这条事件让玩家得知的信息 id。 */
  revealed: string[];
  /** 关键节点事件所属的节点 id。 */
  node: string | null;
}

/** Pro：桌上画出来的人物动静。 */
export interface Mark {
  /** whisper 说了悄悄话（a → b）/ close 走近了 / apart 疏远了 / visit 来找你（只有 a）。 */
  kind: "whisper" | "close" | "apart" | "visit";
  a: string;
  b?: string;
}

// ───────── 玩家视图：推演页的全部状态 ─────────

export interface PlayerView {
  title: string;
  conflict: string;
  me: { name: string; desc: string };
  /** 当前第几节课（从 1 开始）。 */
  unit: number;
  units: number;
  /** 剩余精力。 */
  ap: number;
  ap_per_unit: number;
  chapter_done: boolean;
  /** play：推演中；review：推演结束，进入复盘课。 */
  phase: "play" | "review";
  /** 复盘课已打开到第几层，0 为还没开始。 */
  review_layer: number;
  roles: RoleView[];
  /** 玩家知道的信息。 */
  facts: FactView[];
  /** 信息迷雾：玩家已经意识到、但还不知道的事（只给一句提示）。 */
  fog: string[];
  /** 现在能用的行动卡；用不了的卡不在列表里。 */
  cards: CardView[];
  /** 玩家看得到的全部事件，按顺序。 */
  log: Event[];
  /** 章节结束后才有。 */
  ending: EndingView | null;
  props: PropView[];
  /** Pro 局为真：人物会自己行动。 */
  pro: boolean;
  /** Pro：上节课后谁和谁说了悄悄话、走近、疏远，这节课谁来找你。非 Pro 或章节结束后为空。 */
  marks: Mark[];
}

// ───────── 单节课报告 ─────────

export interface Voice {
  role: string;
  name: string;
  lines: string[];
}

export interface Report {
  unit: number;
  timeline: Event[];
  /** 这节课新知道的信息。 */
  learned: FactView[];
  voices: Voice[];
  /** 这节课局面落定成什么样，叙事句（作者写的）。 */
  story: string[];
  /** 本节课的生成叙述；为 null 时显示 story。 */
  narration: string | null;
  /** 还悬着的事。 */
  open: string[];
  ending: EndingView | null;
  /** 固定的一句边界说明，显示在报告底部。 */
  boundary: string;
}

/** 进入推演时，上一节课的简短回顾。 */
export interface Recap {
  unit: number;
  story: string[];
  narration: string | null;
  open: string[];
}

// ───────── 换位回放 ─────────

export interface Replay {
  role: string;
  name: string;
  /** 复盘课第 2 层打开后为完整回放；之前只含玩家自己也知道的内容。 */
  full: boolean;
  facts: FactView[];
  events: Event[];
}

// ───────── 复盘课 ─────────

export interface LayerInfo {
  n: number;
  title: string;
  open: boolean;
}

export interface FlowStep {
  unit: number;
  who: string;
  name: string;
  /** 经由什么得知。 */
  via: string;
}

export interface FactFlow {
  id: string;
  text: string;
  kind: FactKind;
  steps: FlowStep[];
  /** 到章末仍然不知道的人（名字）。 */
  never_knew: string[];
}

export interface RelChange {
  unit: number;
  role: string;
  field: "trust" | "coop";
  delta: number;
  cause: string;
}

export interface RelStory {
  role: string;
  name: string;
  changes: RelChange[];
  end_trust: number;
  end_coop: number;
}

export interface Alt {
  label: string;
  happened: boolean;
}

export interface NodePath {
  purpose: string;
  unit: number | null;
  /** 为真表示这件事在时间窗末尾“自己发生了”。 */
  fallback: boolean;
  landings: Alt[];
}

/** 可以回去换一种做法的时刻（“如果”推演的入口）。 */
export interface Moment {
  /** 传给 /api/play/whatif 的 step。 */
  step: number;
  unit: number;
  text: string;
}

/** Pro：某个时刻某个人心里在想什么。 */
export interface Thought {
  unit: number;
  seq: number;
  who: string;
  name: string;
  /** 当时在做什么（第三人称），例如“周晚私下跟苏晴说了一件事”。 */
  doing: string;
  text: string;
}

/** 分支流程图（第 4 层起）。 */
export interface Flow {
  /** 每个关键节点一列，最后一列是结局。 */
  columns: {
    title: string;
    items: {
      key: string;
      label: string;
      /** 自己这一局走到了这里。 */
      mine: boolean;
      /** 全班有人走到过这里（人数够了才会为真）。 */
      class: boolean;
      /** 自己走到的那一格附上叙事句，其他为 null。 */
      recap: string | null;
    }[];
  }[];
  edges: { from: string; to: string; mine: boolean; class: boolean }[];
  /** 全班数据是否显示（走完全章的人数达到最小人数）。 */
  class_shown: boolean;
}

export interface SurveyQuestion {
  id: string;
  text: string;
  options: { id: string; text: string }[];
}

/** 各层内容只在打开后出现；未打开的层为 null。 */
export interface Review {
  layer: number;
  layers: LayerInfo[];
  ending: EndingView | null;
  /** 第 1 层：整章重看。 */
  timeline: Event[] | null;
  /** 第 2 层：每个角色的完整视角。 */
  perspectives: Replay[] | null;
  /** 第 3 层：信息怎么传开。 */
  flows: FactFlow[] | null;
  /** 第 3 层：关系为什么变了。 */
  relations: RelStory[] | null;
  /** 第 4 层：本局走过的路和没走的路。 */
  paths: NodePath[] | null;
  endings: Alt[] | null;
  moments: Moment[] | null;
  /** Pro，第 2 层起。 */
  thoughts?: Thought[];
  /** Pro，第 2 层起：每个人什么时候对谁做了什么，按时间排；玩家自己的行动也在里面（who 为 "player"）。 */
  backstage?: Beat[];
  /** 第 4 层起。 */
  flow?: Flow | null;
  /** 课堂模式第 5 层：课后题。 */
  survey?: { phase: "post"; questions: SurveyQuestion[]; done: boolean };
  scenario_id: string;
  /** 单人模式为真：复盘由玩家自己逐层打开，只有前 4 层。 */
  solo: boolean;
}

export interface Beat {
  unit: number;
  when: "课上" | "课间";
  who: string;
  name: string;
  to?: string;
  /** 做了什么，接在名字后面读；人物自己会做的事是一整句，可能以名字开头。 */
  what: string;
  /** 说的原话（模型人物才有）。 */
  said?: string;
  /** 说的是哪件事，作者原文；和 said 对照能看出走样。 */
  fact?: string;
  /** 这之后两个人的亲疏。 */
  bond?: string;
  /** 玩家当时看得到。 */
  seen: boolean;
}

// ───────── “如果”推演 ─────────

export interface WhatIfOptions {
  moment: string;
  cards: { id: string; name: string; target: TargetKind; to_role: boolean }[];
  roles: { id: string; name: string }[];
  facts: { id: string; name: string }[];
}

export interface WhatIfLine {
  who: string | null;
  text: string;
}

export interface WhatIf {
  moment: string;
  instead: string;
  /** 当时真实发生的反应。 */
  then_real: WhatIfLine[];
  /** 换一种做法，当场的反应。 */
  then_alt: WhatIfLine[];
  /** 关系上的不同，每条一句话。 */
  people: string[];
  /** 这条线上会多知道的事。 */
  learned: string[];
  changes: { purpose: string; was: string; now: string; recap: string | null }[];
  ending_real: EndingView | null;
  ending_alt: EndingView | null;
  /** 之后有几步在这条线上做不了。 */
  skipped: number;
}

// ───────── 请求与响应 ─────────

/** GET /api/solo */
export interface SoloInfo {
  scenarios: { id: string; title: string; stage: "k12" | "college"; conflict: string; units: number; roles: number }[];
  /** 这个浏览器上一次玩的情景与档位。 */
  current: { scenario: string; tier: Tier } | null;
  /** 服务器是否配置了模型。为 false 时 Standard 不可用；Pro 可用，人物按规则行动。 */
  llm: boolean;
}

/** POST /api/solo */
export interface SoloStartReq {
  scenario: string;
  tier: Tier;
  /** 为真时重新开一局（旧的局保留）。 */
  restart?: boolean;
}

/** POST /api/play */
export interface EnterResp {
  view: PlayerView;
  /** 能不能打字。Lite 一律为 false；为 false 时不要显示输入框。 */
  free_input: boolean;
  /** 第 2 节课起、章节未结束时有。 */
  recap: Recap | null;
  /** 课堂模式下，开始前还没答过课前题时有。 */
  survey: { phase: "pre"; questions: SurveyQuestion[] } | null;
  scenario_id: string;
  intro: {
    title: string;
    conflict: string;
    me: string;
    roles: { id: string; name: string; title: string }[];
    units: number;
  };
}

/** POST /api/play/actions：出一张卡（card），或者提交一句自由输入（text）。 */
export interface ActReq {
  /** 幂等键：同一个 request_id 重发，返回第一次的结果，不会再结算一次。 */
  request_id?: string;
  card?: string;
  /** 卡的 target 为 role 时是角色 id，为 fact 时是信息 id。 */
  target?: string | null;
  /** 卡的 to_role 为真时：接收的角色 id。 */
  to?: string | null;
  /** 不带 card 时：学生输入的一句话。 */
  text?: string;
  /** 确认自由输入后出卡时，带上学生的原话。 */
  said?: string;
  /** 确认时把 proposal.promise 原样带回（Standard / Pro）。没有 said 时不算。 */
  promise?: string | null;
}

export interface ActDone {
  status: "ok";
  /** 这一步产生的、玩家看得到的事件。 */
  events: Event[];
  view: PlayerView;
}

/** 自由输入识别为一个行动，请学生确认；确认后把 proposal 作为 ActReq 再发一次（带上 said）。 */
export interface ActConfirm {
  status: "confirm";
  question: string;
  /** promise：学生在原话里答应了一件事（Standard / Pro），question 里已经写明。 */
  proposal: { card: string; target: string | null; to: string | null; promise: string | null };
}

/** 没理解或在这个故事里做不了。 */
export interface ActClarify {
  status: "clarify";
  message: string;
}

/** 触及安全底线：剧情暂停，显示 message。 */
export interface ActSafety {
  status: "safety";
  category: string;
  message: string;
}

/** 自由输入暂时不可用，只能用卡片。 */
export interface ActCardsOnly {
  status: "cards_only";
  message: string;
}

export type ActResp = ActDone | ActConfirm | ActClarify | ActSafety | ActCardsOnly | Rejected;

/** POST /api/play/finish */
export type FinishResp = { status: "ok"; report: Report; view: PlayerView } | Rejected;

/** POST /api/play/whatif */
export interface WhatIfReq {
  step: number;
  card: string;
  target?: string | null;
  to?: string | null;
}
export type WhatIfResp = { status: "ok"; result: WhatIf } | Rejected;

/** POST /api/play/review/next（单人模式） */
export type NextLayerResp = { status: "ok"; review_layer: number } | Rejected;

/** GET /api/me */
export interface Me {
  account: string;
  name: string;
  role: "student" | "teacher";
  class: { id: string; name: string; tier: Tier } | null;
  must_change: boolean;
}

// ───────── 课堂模式（YUYU_CLASSROOM=1 时才有） ─────────

/** POST /api/login */
export interface LoginReq {
  account: string;
  password: string;
}
export interface LoginResp {
  status: "ok";
  role: "student" | "teacher";
  name: string;
  /** 还在用初始密码：先 POST /api/password，否则进不了推演。 */
  must_change: boolean;
}

/** POST /api/password → {status:"ok"} | Rejected */
export interface PasswordReq {
  old: string;
  new: string;
}

/** GET /api/teacher/options */
export interface ClassOptions {
  scenarios: { id: string; title: string }[];
  llm: boolean;
}

/** POST /api/teacher/classes 与 …/{id}/settings */
export interface ClassReq {
  name: string;
  scenario: string;
  tier: Tier;
}

/** POST /api/teacher/classes/{id}/students，体 {names: string[]} */
export type AddStudentsResp = { status: "ok"; students: { account: string; name: string; password: string }[] } | Rejected;

/** POST /api/play/survey */
export interface SurveyReq {
  phase: "pre" | "post";
  /** 题目 id → 选项 id；每道题都要答。 */
  answers: Record<string, string>;
}

/** GET /api/teacher/classes */
export type TeacherClasses = { id: string; name: string; scenario: string | null }[];

/** GET /api/teacher/classes/{id} */
export interface ClassBoard {
  /** started：有人开始过，不能再换情景和版本。 */
  class: { id: string; name: string; tier: Tier; scenario_id: string; started: boolean };
  /** 每个选项的百分比；答题人数不到 min_group 时为 null。情景没有题时整项为 null。 */
  survey: {
    pre_n: number;
    post_n: number;
    questions: { text: string; options: { text: string; pre: number | null; post: number | null }[] }[];
  } | null;
  /** 安全提醒：只有类别与时间，没有原文。 */
  alerts: { id: number; account: string; name: string; category: string; at: string }[];
  scenario: { title: string; units: number };
  review_layer: number;
  layers: string[];
  min_group: number;
  /** 走完全章的人数。 */
  done: number;
  students: { account: string; name: string; state: "not_started" | "playing" | "done" | "stale"; unit?: number }[];
  /** 走完的人数达到 min_group 才有：只标出现过哪些局面，不给比例。 */
  paths: {
    nodes: { purpose: string; landings: { label: string; taken: boolean }[] }[];
    endings: { label: string; taken: boolean }[];
  } | null;
  flow: Flow | null;
}
