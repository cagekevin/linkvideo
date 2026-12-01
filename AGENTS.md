# 智能体指南

link-video 是 Tauri 2 桌面应用：React/TSX 前端 + Rust 后端，由官方 `create-tauri-app`（react-ts 模板）生成。

- 装依赖：`bash setup.sh`
- 开发：`npm run tauri dev`
- 校验：`npm run build`（含 `tsc`）与 `cd src-tauri && cargo check`

## 怎么干活

1. **开工**：先读 `docs/context.md`、本次能力对应的 `docs/spec/<能力>.md`、`docs/conventions.md` 和相关 ADR；第一句回复确认读了什么、最相关条款是什么。找不到 spec 就先说明，不许假装读过。
2. **改码**：先写 `docs/plan/<日期>-<能力>.md` 再动代码；改行为先改 spec 再改代码；分层、依赖方向或跨模块不变量变了，同步改 `docs/architecture.md`。卡住时先想能不能造工具、攻前提，而不是试第三种修法。
3. **体检**：动手前对照 spec / conventions / ADR / architecture 找偏差，只出清单不改行为；动手后确认删净、分环验证、出回执（含怎么撤）。`npm run build` 和 `cargo check` 全绿不等于体检通过。
4. **检查**：复杂度看 `node scripts/scan.mjs`（只出事实，不进门禁），决定性检查用 `node scripts/probe.mjs`（注入→跑→断言→无条件还原）。
5. **交付**：回答四问——动了哪个入口、旧入口消费者迁完没、同一能力有几个入口、下一个智能体看不看得懂。出现两条线就不许说完成。

## 沟通

1. 第一句给动作方案：做什么、改哪里、什么结论；不写「让我看看 / 好的」。
2. 多步任务编号 `1. 2. 3.`，每步一个动作。
3. 报错就事论事：原因 + 修法。
4. 结尾给一个能立刻动手的下一步：一条命令、一次点击或打开一个文件。
5. 例行维护直接做完再报告，不先问。只有要删可达能力、改对外契约或改不兼容默认值时才停下来问。

## 按需查看

- [docs/conventions.md](docs/conventions.md) — 技术约定：目录、命令、编码规则、测试分层。
- [docs/governance.md](docs/governance.md) — 制度资产：文档体系分层、ADR 与债务账本怎么维护。
- 产品行为见 `docs/PRD.md`，技术设计见 `docs/TECH.md`，文档冲突时谁赢见 `docs/README.md`。
