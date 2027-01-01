# YUYU Social Lab 部署交接

写于 2027-01-01。给接手部署的人或智能体（Codex 等）。先读这一份，细节再查 `README.md` 与 `docs/开发指南.md`。

## 现在是什么状态

- 学生端后端 + 一个基本网页前端：能完整玩 Lite / Standard / Pro 三档，能复盘。匿名进入，不用账号。
- YUYU Social Studio（作者工具：本机网页、命令行、MCP）：能写、检查、模拟、一键生成三个版本。
- 129 项自动测试通过（macOS）。在空目录里只靠环境变量启动、游玩、重启续玩，试过可用。
- **没有在 Linux 上构建或运行过，没有上过公网。** 下面标“未试”的都是建议写法。
- GitHub 仓库：[markbignews/sociallab](https://github.com/markbignews/sociallab)，公开仓库，默认分支 `main`；品牌统一为 **YUYU Social Lab**。
- 许可：[PolyForm Noncommercial License 1.0.0](LICENSE)。协议许可范围之外的商业使用须另行书面授权，详见 README 与 LICENSE。

## 进行中与下一步

每次收工更新这一节（约定见 [AGENTS.md](AGENTS.md)）。最近更新：2027-01-01。

- **刚做完**：老师在网页上建班和管理学生，全班流程有自动测试（`server/tests/classroom.rs`）。课堂功能仍默认关闭。PRD V3.14、TDD V1.10 已写入课堂管理。
- **当前方向**：只做本地演示，先不考虑上线；“对公网开放之前必须补”那一节暂缓。
- **等用户**：完整玩一局 Pro，反馈哪里假、无聊或重复；学生说出像求助的话时怎么处理；老师重设密码后能登录学生账号，正式给学校用之前要定办法。
- **刚做完（约定）**：Standard / Pro 会记住学生答应过的事。YUYU Social Studio 补 Standard 时自动写约定、自动撞关键场面、自动退回重写；模型识别已接好。细节见开发指南“约定”。用户的方向：Standard 给一定程度的自由，不做无序开放，兼顾教学和词元成本。
- **刚做完（关键场面与结局）**：流程会保证节点里发生什么随前面的行为变。不要求有圆满的结局，也不设比例；写了就要由前面的事合理地带出来（用户定），见开发指南。两个样例按新标准各有节点要处理（grad_trip 2 项、campus_fair 1 项），用户要求不手改剧情，等用户同意后用流程重新生成。
- **成本与预算**：三档已按新实现重测并写入 PRD V3.14 的 14.3（3000 人每周约 9 / 47 / 74 元）。
- **版本定位（2027-01-01 用户定）**：Lite 主要面向 K12，只用卡片；Standard 面向高校非心理系和没有心理系的学校的心理健康课程；Pro 保留为实验与研究版。YUYU Social Studio 随 Pro 附赠，Lite 与 Standard 可单独加购。恋爱、性教育题材由作者（生成时）或学校（`YUYU_TOPICS`）决定，默认都不开；露骨描写任何版本都不写。
- **刚做完（按新定位）**：Lite 关掉打字（服务端也拒收）；Standard / Pro 的关键场面由导演从备好的走法里按言行挑（`src/scene.rs`），结局画面按局写；Studio 生成时选学段和题材；第一个大学情景 `scenarios/lights_out.yaml`（熄灯之后）由 Studio 生成，没有手改。
- **刚做完（Pro 与 Studio）**：实验台（演一局、条件对比、导出模拟数据、固定 / 自由、片段写进故事），研究功能只随 Pro 开放（用户定）；学生复盘第 2 层多了“你不在的时候”；存档记录模型名称；Studio 按版本默认学段。见开发指南“实验与研究”。
- **待做**：研究者自备问卷与条件对比打通（真人参与，先定伦理方案）。
- **已知**：恋爱类（两个人互相牵连）的故事生成后，结局容易偏向一种，通常剩 8 条左右可玩性提醒；宿舍类剩 0 到 4 条。
- **等用户定**：YUYU Social Studio 单独销售时现行许可允许学校免费使用，仓库要不要先转为私有。
- **刚做完（流程把关）**：生成流程新增几道检查和自动修正（人物关系要牵动故事、圆满结局来得合理、结局不扎堆、清掉碰不到的素材等），见开发指南“生成的把关”。样例出问题一律改流程再重新生成，不手改剧情。Pro 演示样例 `scenarios/defense_eve.yaml`（答辩前夜）由流程生成。
- **交互方案**：队友反映现在的推演页会蒙。三种学生端、三层研究人员端的可玩样本和说明在 `docs/交互方案/`，推荐“点人”与“一句话实验”，等用户和队友定了再改正式页面。
- **下一步可做**：campus_fair 还没补约定（用编辑器的“生成”补 Standard）。
- **还没试**：课堂里多人同时用模型。
- **没提交的文件**：`docs/本地测试报告_2027-01-01.md`，里面有演示账号的密码，公开前先问用户。

## 最快跑起来

需要 Rust（开发用 1.100）。不需要 Node、数据库服务或 Redis。

```bash
cd server
cargo test --release
cargo build --release
export YUYU_LLM_KEY=你的密钥            # 任意 OpenAI 格式的接口
export YUYU_LLM_BASE=https://…/v1       # 不填就是 DeepSeek；程序在后面接 /chat/completions
export YUYU_LLM_MODEL=模型名
./target/release/author ping            # ✓ 才往下走
./target/release/yuyu-server            # http://127.0.0.1:8787
```

没有密钥也能启动：Lite 使用作者预写内容，Pro 的人物按规则行动，自由输入关闭；当前选情景页会禁用 Standard。

密钥不随项目交接，接手的人用自己的。不要写进仓库、文档、前端或日志。

## 目录

| 路径 | 内容 |
|---|---|
| `server/src/` | 后端。规则 `engine.rs`；Pro `pro.rs`、`mind.rs`；模型请求 `llm.rs`；提示的拼法 `ctx.rs` |
| `web/` | 学生端网页，纯静态，由后端直接提供，没有外部资源 |
| `scenarios/*.yaml` | 情景，启动时读入；有一份格式不对服务就拒绝启动。两份都是测试样本 |
| `author-web/` | 作者工具网页，编进 `author` |
| `docs/` | `接口说明.md`、`api-types.ts`（换前端看这两份）、`Pro多Agent设计.md` |
| `server/target/`、`server/pro_runs/` | 构建产物与旧的试跑记录，不要上传 |

## 环境变量

| 名字 | 默认 | 说明 |
|---|---|---|
| `YUYU_ADDR` | 127.0.0.1:8787 | 监听地址 |
| `YUYU_WEB` | 编译时的源码路径 | **服务器上必须设**，指向 `web/` |
| `YUYU_SCENARIOS` | 编译时的源码路径 | **服务器上必须设**，指向 `scenarios/` |
| `YUYU_DB` | sqlite:yuyu.db | SQLite 文件，自动创建 |
| `YUYU_LLM_KEY` / `_BASE` / `_MODEL` | 无 / DeepSeek / deepseek-chat | 模型 |
| `YUYU_LLM_EXTRA` | 无 | 附加请求参数（json 对象） |
| `YUYU_LLM_CHAT` | DeepSeek 开，其他关 | 导演和人物接成连续对话。总输入变多、按原价计的变少，缓存价低于原价约四分之一时才划算 |
| `YUYU_DEBUG` | 无 | 打印每次模型调用的用量等调试信息 |
| `YUYU_TOPICS` | 无 | 学校开放的题材，逗号分隔：`romance`、`sex_ed` |
| `YUYU_PRO_FIXED` | 无 | `1`：新开的 Pro 局人物固定，同样的做法得到同样的经过 |
| `YUYU_STUDIO_EDITION` | pro | YUYU Social Studio 随哪个版本提供：`lite`、`standard` 时没有研究功能 |
| `YUYU_CLASSROOM` | 无 | `1` 打开课堂管理。**演示阶段保持关闭，代码别删** |
| `YUYU_MIN_GROUP` | 5 | 课堂统计最少人数 |

DeepSeek 官方现在列出的模型名是 `deepseek-flash` 和 `deepseek-v4-pro`；默认的 `deepseek-chat` 是旧名，2027-01-01 仍可用。换成 `deepseek-flash` 时它默认开思考模式，加 `YUYU_LLM_EXTRA='{"thinking":{"type":"disabled"}}'`。换模型只验证过能连通，没有比较过内容质量。

## 部署（未试）

1. 在目标系统上构建（或同架构的 Linux 构建机），只带走 `yuyu-server`、`web/`、`scenarios/`。
2. 例如放到 `/opt/yuyu/`，数据库放 `/var/lib/yuyu/`，密钥放 `/etc/yuyu.env`（权限 600）。
3. systemd：

```ini
[Unit]
After=network-online.target
[Service]
User=yuyu
EnvironmentFile=/etc/yuyu.env
Environment=YUYU_ADDR=127.0.0.1:8787
Environment=YUYU_WEB=/opt/yuyu/web
Environment=YUYU_SCENARIOS=/opt/yuyu/scenarios
Environment=YUYU_DB=sqlite:/var/lib/yuyu/yuyu.db
ExecStart=/opt/yuyu/yuyu-server
Restart=on-failure
[Install]
WantedBy=multi-user.target
```

4. 前面放反向代理（Caddy 或 Nginx）做 HTTPS，读超时设 120 秒以上（收束一节课要等模型）。
5. 只跑一个实例：SQLite 加进程内状态，不支持多实例。

冒烟：

```bash
A=http://127.0.0.1:8787; J=/tmp/yuyu.jar
H='content-type: application/json'
curl -s -o /dev/null -w '%{http_code}\n' $A/                                  # 200
curl -s -c $J -b $J -H "$H" -d '{"scenario":"grad_trip","tier":"lite"}' $A/api/solo
curl -s -c $J -b $J -H "$H" -d '{}' $A/api/play
curl -s -b $J -H "$H" -d '{"request_id":"t1","card":"ask_private","target":"A"}' $A/api/play/actions
```

然后用桌面 Chromium 各开一局三档；重启服务，确认能接着玩。

## 对公网开放之前必须补

按顺序：

1. **限流和花费上限。** `/api/solo` 匿名可用，现在没有任何限制，谁都能刷光模型余额。至少做：按 IP 限制开局和行动频率；全站每日词元上限，到了就退回无模型模式（这条路现成）。同时在供应商后台设额度。
2. **Cookie 加 `Secure`。** 现在没有，上 HTTPS 后要加。
3. **备份。** 没有备份，也没有显式设置 WAL。先用 `sqlite3 yuyu.db ".backup …"` 定时备份。
4. **健康检查与平滑退出。** 没有专门的接口；暂时可用 `GET /api/solo`。没有处理 SIGTERM。
5. **在 Linux 上跑一遍全部测试。**
6. **安全提示。** 学生输入像求助或自伤的话时，只显示一段固定文字，没有人会收到提醒。面向真实未成年人开放前，需要项目负责人决定怎么处理。

## 大致花费

同一套固定玩法各跑一局（3 节课、每节 6 步，DeepSeek）：

| | 调用 | 输入 | 命中缓存 | 输出 |
|---|---|---|---|---|
| Standard 一局 | 21 次 | 6.9 万 | 89% | 0.19 万 |
| Pro 一局 | 48 次 | 10.9 万 | 85% | 0.28 万 |
| 生成一份 Pro 初稿（3 份平均） | 24 次 | 9.8 万 | 66% | 1.8 万 |

按 2027-01-01 `deepseek-flash` 的价格（每百万词元：未命中 $0.15、命中 $0.003、输出 $0.6，工作日高峰翻倍），Pro 一局约 $0.0045，高峰约 $0.009。价格和模型名以官方页面为准：https://api-docs.deepseek.com/quick_start/pricing

## 不能破坏的规矩

- 规则由程序算，模型只写文字。走向、数值、谁知道什么，不交给模型决定；模型失败必须能退回作者原文。
- 模型只收到情景内容和玩家输入的话，不发账号、姓名。给某个人物的提示里不能有他不知道的事。
- 产品不说教；界面不加解释性文字；推演时不显示数值和规则词。
- 作者工具（`author serve`、`author mcp`）没有登录，能改文件、能花钱，**不能放到公网**。
- 课堂隐私（打开课堂功能时）：老师只看汇总；安全提醒只存类别和时间；问卷不能对应到账号。初始密码第一次登录必须改。走完的学生不能重开或移出（对比前后两张全班图会认出人）。
- 不改两份样本情景的剧情。生成质量有问题，改工具，不改单个故事。
- 新写模型提示时，不变的放前面、每次都变的放最后（见 README“上下文管理”），否则费用会涨。

## 已知不足

- 生成的初稿通常还剩几条可玩性提醒，要作者再改；设定核对会有误报。
- Standard 在节点之间不生成新的事件（有意如此：可控的自由）。
- 前端是基本版，正式前端可以另做，接口不用动。

## 相关文档

- [PRD V3.14 完整版](YUYU_SocialLab_PRD_V3.14_完整版.docx)
- [TDD V1.10 技术方案](YUYU_SocialLab_TDD_V1.10_技术方案.docx)
- [开发指南](docs/开发指南.md)
