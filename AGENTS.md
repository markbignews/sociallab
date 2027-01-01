# 给编码智能体的约定

Codex、Claude Code 和其他工具共用这一份。工具之间不直接通信，一切通过仓库交接。

## 开工

1. 读 `handoff.md`，重点看“进行中与下一步”。
2. `git fetch`，看 `git status` 和最近几条提交。工作区有不是你改的内容，先问用户，不要覆盖、暂存或丢弃。
3. 在 `server/` 下跑 `cargo test --release`，确认起点是好的。

## 收工

1. 再跑一次测试。没过或没跑，照实写出来。
2. 更新 `handoff.md` 的“进行中与下一步”。接口变了，同时改 `docs/接口说明.md` 和 `docs/api-types.ts`。
3. 用户同意后提交并推送。不提交就要离开时，在“进行中与下一步”里写明哪些文件还没提交。

## Git

- 提交和 PR 不署任何 AI 工具的名字，不加 `Co-Authored-By`、会话链接或“由某某生成”。
- 仓库是公开的。密钥、个人邮箱、本机绝对路径、真实学生信息都不能提交。
- 不改写已经推送的历史，不强推。确实需要时先问用户，并确认没有别的工具正在改。
- 同一时间只让一个工具改同一个文件夹。要并行，各用一个分支和单独的 `git worktree`。

## 项目规矩

完整的在 `handoff.md` 的“不能破坏的规矩”，改代码前先读。最容易碰到的几条：

- 走向、数值、谁知道什么，由程序决定；模型只写文字，失败时退回作者原文。
- 产品不说教，界面不加解释性文字。
- 课堂功能默认关闭（`YUYU_CLASSROOM=1` 才打开），代码不要删。
- 生成质量有问题就改工具，不改单个故事。
- 模型提示里不变的放前面、每次都变的放最后，否则费用会涨。
- 模型密钥只放在环境变量或 `~/.config/yuyu/llm.env`。
- 作者工具没有登录，只能在本机用。

## 常用命令

在 `server/` 下运行：

```bash
cargo test --release
cargo build --release
./target/release/yuyu-server                          # http://127.0.0.1:8787
./target/release/author serve                         # 作者工具网页
./target/release/author check ../scenarios/情景.yaml   # 检查情景
```

网页 `web/` 改完刷新即可；`author-web/` 编译在 `author` 里，改完要重新构建。
