# 2026-12-10 · asset scope 与顶栏一排 · 施工图

- **状态**：待落地
- **对应 PRD**：`docs/PRD.md` §任务中心的筛选
- **会碰到哪几条 ADR**：0005（一个能力一个入口）、0008（先拆兜底）

## 0. 边界

做：① `assetProtocol.scope` 改成静态 `["**"]`，删掉 `lib.rs` 运行时 `asset_roots` 授权循环与 `root::asset_roots`；② 任务中心顶栏「标题 + 计数 + 估算 + 筛选 + 搜索 + ⋯」合并为一行。

不做：不改 `assetUrl` 单入口；不改素材判据与上传；不改任务状态。

## 1. 真相

| 数据 | 类型 | owner | 落在哪 | 谁写 | 谁读 | 失败停在哪 |
| --- | --- | --- | --- | --- | --- | --- |
| 本地文件可读范围 | 配置 | `tauri.conf.json` 的 `assetProtocol.scope` | 静态配置 | 构建时 | WebView asset 协议 | 不在 scope 的文件被拒，图片落占位 |

冲突时：可读范围只有 `assetProtocol.scope` 一处，没有运行时的第二份目录清单。

## 2. 现状偏差（体检）

1. `tauri.conf.json:26` scope 只列 `$APPDATA/**` 与 macOS app 目录；`lib.rs:216-240` 运行时再授权 `asset_roots`（output/library/thumbs/paste/presets）。**G 盘素材两类都不在**，任务卡垫图 `asset://` 加载失败，落到「无图」。视频在 `output/` 下所以能显示。
2. `asset_roots` 与静态 scope 是两套判据 —— 正是本轮要砍的「叠多套兜底」。
3. `TaskCenter.tsx` 顶栏三行：标题（AppShell）、估算、筛选搜索。

## 3. 改动

- `tauri.conf.json`：`scope: ["**"]`（抄 lovart；本地单机工具，素材可以是任意盘符）。
- `lib.rs`：删掉 setup 里的 `asset_roots` 授权循环与 `scope_root` / `scope_service` 两个只为它存在的变量。
- `adapters/root.rs`：删 `asset_roots` 与 `asset_roots_covers_every_shown_dir`。
- `architecture.md`：更新「播放只有一条路」不变量：scope 由 `tauri.conf.json` 一处给出，不再有运行时 `allow_directory`。
- `AppShell.tsx`：删标题行，把 `total` 传给 `TaskCenter`。
- `TaskCenter.tsx`：头部改一行，`任务中心 N 条` + `X 点 · 剩 Y` + 筛选 + 搜索 + `⋯`，必填项 shrink-0，搜索框 `flex-1 min-w-0`。

## 4. 原语与不变量

`assetUrl` 仍是 `convertFileSrc` 唯一入口；可读范围只在 `assetProtocol.scope`。违反时：`lib.rs` 出现 `allow_directory`，或 `root::asset_roots` 重新出现。

## 5. 验证与回执

- `cargo test`、`npm run build`。
- 手工：打开历史任务，垫图应显示（G 盘素材）；顶栏一行不换行。
- 部署 `npm run deploy:win -- D:\project\link`。
- 回退：恢复 `tauri.conf.json` scope、`lib.rs` 循环、`root.rs` 函数与测试、两处布局，无 schema 变更。
