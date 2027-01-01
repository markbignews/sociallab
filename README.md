# YUYU Social Lab

**AI 社会关系模拟与认知探索平台。**

源码公开，按 [PolyForm Noncommercial 1.0.0](LICENSE) 使用。**协议许可范围之外的商业使用须另行取得授权。**

进入一个故事，尝试沟通、合作、拒绝与修复，观察不同选择如何影响人物关系和事件走向，再通过复盘理解每个人当时知道什么、在意什么。

YUYU Social Lab 面向学生的个人体验与课堂活动。情景中的人物拥有各自的目标和信息视野，玩家通过行动卡或自然语言参与故事。一章包含若干推演单元（默认 3 个）和一节复盘课，支持跨单元续玩。

本仓库依据 **PRD V3.14** 与 **TDD V1.10** 实现，包含 Rust 后端、学生与教师网页、情景作者工具和两份示例情景。当前为可运行的演示原型，默认采用匿名单人模式，课堂功能按需开启。

## 体验档位

三档共用规则引擎、情景格式、存档与复盘能力。

| 档位 | 当前体验 | 模型依赖 |
| --- | --- | --- |
| **Lite** | 作者预写的行动与事件，由规则推进；配置模型后，在单元结束时生成叙述与报告 | 可不配置 |
| **Standard** | 在既有故事与关键节点内，由导演模型生成角色回应和场景呈现 | 当前选情景页需要配置模型才能选择 |
| **Pro** | 人物有各自的目标、知情范围与关系，会主动行动、私下传话；复盘可查看心里话 | 无模型时使用规则版人物行动 |

规则引擎负责合法行动、状态变化、信息可见范围和结局判定。模型在这些约束内生成文字与人物行动候选；生成失败或校验不通过时退回作者原文或规则结果。

PRD 描述完整产品目标，当前实现范围和待完成事项见 [部署交接](handoff.md)。例如，Standard 在关键节点之间生成新事件的能力仍待完善。

## 快速开始

需要 Rust 工具链（原项目开发环境为 Rust 1.100）和桌面 Chromium 浏览器。当前前端为原生 HTML、CSS、JavaScript，无需 Node.js 构建，也不需要单独安装数据库服务或 Redis。

```bash
git clone https://github.com/markbignews/sociallab.git
cd sociallab/server
cargo test --release --locked
cargo run --release --locked
```

打开 [http://127.0.0.1:8787](http://127.0.0.1:8787)，选择故事与档位即可开始。默认无需账号；同一浏览器可以接着上一局继续玩，也可以重新开始。章末由玩家逐层打开前四层复盘。

未配置模型时可先体验 Lite 或规则版 Pro。程序会自动创建本地 SQLite 数据库，默认文件为 `server/yuyu.db`。

## 配置模型

支持 OpenAI 兼容的 `chat/completions` 接口。在启动服务的终端中设置：

```bash
export YUYU_LLM_KEY='替换为你的密钥'
export YUYU_LLM_BASE='https://api.deepseek.com'
export YUYU_LLM_MODEL='deepseek-chat'

# 以下命令均在 server/ 下运行
cargo run --release --locked --bin author -- ping
cargo run --release --locked
```

`YUYU_LLM_BASE` 会直接拼接 `/chat/completions`；使用其他供应商时，按其接口要求填写基础地址，常见形式为 `https://供应商域名/v1`。示例中的地址与模型名是代码默认值，实际使用时以供应商当前支持的配置为准。

也可将配置放在项目之外的 `~/.config/yuyu/llm.env`，环境变量优先。密钥文件应设为仅本人可读写，不要提交到 Git。只有情景内容、玩家在本局经历的事和输入文字会用于模型请求，账号与姓名不发送给模型。

| 环境变量 | 默认值 | 用途 |
| --- | --- | --- |
| `YUYU_ADDR` | `127.0.0.1:8787` | 学生端服务监听地址 |
| `YUYU_DB` | `sqlite:yuyu.db` | SQLite 数据库连接地址 |
| `YUYU_WEB` | 编译时源码目录下的 `web/` | 静态资源路径，部署时需显式配置 |
| `YUYU_SCENARIOS` | 编译时源码目录下的 `scenarios/` | 情景目录，部署时需显式配置 |
| `YUYU_LLM_KEY` | 无 | 模型 API 密钥 |
| `YUYU_LLM_BASE` | `https://api.deepseek.com` | 模型接口基础地址 |
| `YUYU_LLM_MODEL` | `deepseek-chat` | 模型名称 |
| `YUYU_LLM_EXTRA` | 无 | 附加请求参数，JSON 对象 |
| `YUYU_LLM_CHAT` | DeepSeek 开，其他关 | 导演和人物接成连续对话以省费用；缓存价低于原价约四分之一时才划算 |
| `YUYU_TOPICS` | 都不开 | 学校允许出现的题材，逗号分隔：`romance`（恋爱）、`sex_ed`（性教育，只用于大学故事） |
| `YUYU_PRO_FIXED` | 无 | `1`：新开的 Pro 局人物固定，同样的做法得到同样的经过 |
| `YUYU_STUDIO_EDITION` | pro | YUYU Social Studio 随哪个版本提供：`lite`、`standard` 时没有研究功能 |
| `YUYU_CLASSROOM` | 关闭 | 设为 `1` 开启课堂功能 |
| `YUYU_MIN_GROUP` | `5` | 显示课堂汇总所需的最少完成人数 |
| `YUYU_DEBUG` | 关闭 | 设为 `1` 输出模型调用用量等调试信息 |

## 情景与 YUYU Social Studio（作者工具）

仓库附带两个示例：

| 情景 | 内容 |
| --- | --- |
| [校园活动筹备](scenarios/campus_fair.yaml) | 物料清单没有交齐，合作中的每个人都有自己的难处 |
| [熄灯之后](scenarios/lights_out.yaml) | 大学宿舍，熄灯后的声音和一份迟迟签不下来的公约 |
| [答辩前夜](scenarios/defense_eve.yaml) | 大学小组作业，分工说明上少了一个人的名字；适合演示 Pro |
| [毕业旅行的名单](scenarios/grad_trip.yaml) | 一次旅行报名，牵出群体归属、误解与没有说出口的话 |

情景以 YAML 定义人物、信息、行动、事件素材、关键节点、结局和桌面物件。作者工具提供表单编辑、故事线预览、静态检查、多种玩法模拟、结局诊断和一键试玩；配置模型后可生成初稿、补全档位内容并使用写作助手。

```bash
# 在 server/ 下运行；作者工具默认只监听本机
cargo run --release --locked --bin author -- serve

# 校验情景并运行快速模拟
cargo run --release --locked --bin author -- check ../scenarios/campus_fair.yaml

# 每种玩法模拟 2000 局
cargo run --release --locked --bin author -- sim ../scenarios/campus_fair.yaml --runs 2000

# 运行规则版 Pro 模拟
cargo run --release --locked --bin author -- sim ../scenarios/grad_trip.yaml --pro
```

作者界面位于 [http://127.0.0.1:8788](http://127.0.0.1:8788)。保存前会备份到 `scenarios/.history/`。`check` 发现需要处理的问题时返回退出码 `1`。

作者工具也提供标准输入输出形式的 MCP 服务，可供 Codex、Claude Code 等客户端接入：

```bash
# 在 server/ 下运行
cargo build --release --locked
claude mcp add yuyu-author -- /绝对路径/sociallab/server/target/release/author mcp
```

MCP 的确定性读写、检查和模拟工具可以使用接入客户端自己的模型进行写作；`review`、`canon`、`pro_sample` 等工具仍需本机配置模型。完整工具说明见 [开发指南](docs/开发指南.md)。

## 课堂模式

课堂功能默认关闭。开启后支持学校账号、老师在网页上建班和管理学生、教师进度看板、逐层开放复盘、课堂汇总及课前课后题。

```bash
# 在 server/ 下运行，仅用于本地演示
cargo run --release --locked --bin admin -- seed-demo
YUYU_CLASSROOM=1 cargo run --release --locked
```

演示教师账号为 `teacher`，密码为 `teacher`；学生账号为 `s01` 至 `s18`，密码为 `1234`。这些账号仅用于本地演示。学生只能访问自己的会话，教师只能访问自己的班级；课堂推演图达到最少完成人数后才显示，不展示人数比例。

## 项目结构

```text
sociallab/
├── server/          Rust 后端、规则引擎、模型接入与命令行工具
│   ├── src/bin/     author 作者工具、admin 账号管理
│   └── src/         规则、存储、HTTP API、导演与 Pro 人物逻辑
├── web/             学生端与教师端静态页面
├── author-web/      作者工具页面，编入 author 二进制
├── scenarios/       示例情景 YAML
├── docs/            开发指南、接口说明、类型定义与 Pro 设计
├── tools/           接口字段核对脚本
├── handoff.md       当前状态、部署方式与上线待办
├── YUYU_SocialLab_PRD_V3.14_完整版.docx
└── YUYU_SocialLab_TDD_V1.10_技术方案.docx
```

后端使用 Rust、Axum、Tokio、SQLx 和 SQLite；模型通过 reqwest 接入。TDD 中规划的 React、TypeScript、Vite 前端及 Electron 桌面交付仍属于后续工作，当前网页可直接由后端提供。

## 开发与部署

```bash
cd server
cargo test --release --locked
cargo build --release --locked
```

部署需携带 `yuyu-server` 二进制、`web/` 与 `scenarios/`，并显式设置资源路径、数据库路径与模型配置。当前采用 SQLite 和进程内状态，按单实例运行；作者工具具有文件修改和模型调用能力，仅在本机使用。

当前交接记录的验证环境为 macOS，Linux 构建和公网部署尚未验证。对外开放前还需补齐限流与模型花费上限、HTTPS Cookie 的 `Secure` 标记、数据库备份、健康检查及平滑退出，并明确面向真实未成年用户的安全求助处理方式。具体步骤与限制见 [部署交接](handoff.md)。

## 文档

| 文档 | 阅读用途 |
| --- | --- |
| [PRD V3.14 完整版](YUYU_SocialLab_PRD_V3.14_完整版.docx) | 产品定位、完整能力、三档体验与设计原则 |
| [TDD V1.10 技术方案](YUYU_SocialLab_TDD_V1.10_技术方案.docx) | 技术架构、数据格式与工程方案 |
| [部署交接](handoff.md) | 接手运行、部署及确认上线前待办 |
| [开发指南](docs/开发指南.md) | 作者工具、规则引擎、模型护栏、复盘与 MCP 细节 |
| [学生端接口说明](docs/接口说明.md) | 前端与后端对接 |
| [TypeScript 接口类型](docs/api-types.ts) | 请求、响应与视图的数据结构 |
| [Pro 多 Agent 设计](docs/Pro多Agent设计.md) | Pro 人物行为、视角与模拟机制 |

## 许可与商业使用

本项目原创代码、文档与情景数据采用标准的 [PolyForm Noncommercial License 1.0.0](LICENSE)，允许在协议规定的用途内使用、修改、分发和 fork；分发时须保留协议或协议链接及必要的版权声明。第三方依赖仍遵循各自的许可证。

协议允许非商业用途、符合条件的个人使用，并为教育、公共研究、慈善等机构规定了使用许可。**超出协议许可范围的商业化使用须事先取得相关权利人的单独书面授权**。

本仓库公开源码，采用含非商业限制的许可证。商业授权事宜可通过 [仓库维护者](https://github.com/markbignews/sociallab/issues) 联系；具体权利、例外与限制以 [LICENSE](LICENSE) 及 [官方协议原文](https://polyformproject.org/licenses/noncommercial/1.0.0) 为准。
