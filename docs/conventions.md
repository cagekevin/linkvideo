# 项目约定

> 本文件只收已确定约定；`TECH.md` 是计划书，未定项留在 `TECH.md` / `plan/`，确定后再迁进来。
>
> link-video 的项目约定：技术栈、目录、命令、编码规则与测试分层。
> 治理流程（开工确认 / 体检 / ADR / 债务 / 交付）见 [governance.md](governance.md)。
> 产品行为见 `PRD.md`，技术设计与分层见 `TECH.md`。
> ADR 的处理规则见 [governance.md](governance.md) 的 ADR 章节；新增约定写进本文件。

## 概览

link-video 是一个桌面应用：Tauri 2 外壳 + React/Vite 前端（TypeScript / TSX）+ Rust 后端。由 Tauri 官方脚手架（`create-tauri-app`，react-ts 模板）生成，前后端依赖由仓库根目录的 `setup.sh` 一键安装。

## 编码原则

收敛到满足当前需求的最简、持久设计，直接落地。你落地的那个改动，就是最终保留的设计。

- Make routine judgment calls yourself. Ask when readings of the request lead to materially different work; when no one can answer, take the reading the code supports and state it in your report.
- Fix the root cause at the abstraction that owns it. Carry the change through every layer it touches, and leave unrelated areas intact.
- Open with a tracer bullet: the smallest end-to-end slice that works, grown in complete layers. Add a concept, configuration option, or extension point only for a use case that exists now.
- One representation, one execution path. Move every in-repository consumer to the final interface, and delete the obsolete API, schema, implementation, configuration, tests, and documentation in the same change. The final interface stands alone: no adapter, deprecated alias, dual read or write, fallback, feature flag, or migration layer beside it.
- A compatibility path exists only for a verified external constraint: a deployed consumer, a public contract, persisted production data, or a staged rollout. An assumed consumer is not a constraint. Isolate the path, name the condition that removes it, and let the final state shape the core. When production state cannot change atomically, ship an explicit, reversible migration with a defined end.
- Validate untrusted data where it enters, then trust it. Type it as `unknown`, narrow it with a schema or a type guard, and make invalid states unrepresentable so later code does not re-check them. `any` is not a type in this repo. Back every type assertion and non-null assertion with a runtime check or a stated invariant. Catch an error only where you recover from it or add context; let the rest propagate.
- Names carry the meaning. A comment states a why the code cannot: an external constraint, counterintuitive behavior, an invariant, or a tradeoff. It speaks to the next reader, never about the change, its history, or its reviewer. Delete a comment that restates the code or has gone stale.
- Lint serves the design. When a rule's concern applies, fix the code. When a rule misfires on the idiom a library documents, keep the idiom and turn the rule off for that library's files with a targeted config, with a comment naming the idiom.
- Reuse before you write: search the repo's own modules, then its dependencies, their docs, and their types. Otherwise add one mature, maintained library when it lowers total complexity or raises reliability, at the latest stable version the toolchain accepts, and follow its current docs. One library per capability; a few lines of domain logic stay inline.

## 目录职责

| Path                | Owns                                                                                                                                                                                  |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src/`              | React 前端源码（TSX 组件、页面、样式），不含 `src/api/`；Vite 入口 `index.html`，静态资源在 `public/`                                                                                 |
| `src/api/`          | TS 契约层：命令与事件的 TypeScript 类型、`invoke` / `listen` 的唯一封装                                                                                                                |
| `src-tauri/src/`    | Rust 后端：`main.rs` 为入口，`lib.rs` 注册命令与插件；下分 `domain/`、`app/`、`adapters/`、`commands/`；不拆 `crates/link-core`，等真有第二个消费者再拆 |
| `src-tauri/capabilities/` | 权限清单 `default.json`，定义窗口可用的 Tauri 权限（core、opener 等）                                                                                                         |
| `src-tauri/tauri.conf.json` | Tauri 配置：productName、identifier、窗口、前端构建命令与 `frontendDist`（`../dist`）、打包图标                                                                             |
| `src-tauri/Cargo.toml` | Rust 依赖（tauri、tauri-plugin-opener、serde 等）与 release profile                                                                                                                |
| `vite.config.ts`    | Vite 配置（React 插件、开发端口 1420）                                                                                                                                                |
| `package.json`      | 前端依赖与脚本：`dev` / `build` / `preview` / `tauri`                                                                                                                                  |
| `setup.sh`          | 一键安装：npm 装前端依赖 + 校验 Tauri CLI 与 Rust 工具链                                                                                                                              |
| `docs`              | 项目记录：`PRD.md`、`TECH.md`、`conventions.md`、`governance.md`、`plan/`、`architecture.md`、`adr/`；`README.md` 说明冲突时谁赢                              |
| `daily/架构日志`    | 区域日志、债务账本与索引（`scripts/arch-index.mjs` 生成）                                                                                                                             |

开发流程：`bash setup.sh` 装齐依赖 → `npm run tauri dev` 启动（Vite dev server :1420 + Tauri 窗口）。前端改动在 dev 下热更新；Rust 改动需重新编译。发布构建：`npm run tauri build`，前端先由 `npm run build` 产出 `dist/`，Tauri 将其嵌入单文件二进制。

## 具体约定

- **分层。** React 视图（`src/`）→ TS 契约（`src/api/`）→ Tauri 适配层（`src-tauri/src/lib.rs` 及 `commands/`）→ Rust 应用服务/领域（`app/`、`domain/`）→ 端口/适配器（`adapters/`）。依赖只能朝这个方向走。端口只给 HTTP 和时钟抽 trait，fs / log 用具体模块，不一次抽六个。
- **依赖红线。** React 不读盘、不发请求、不存任务表；`invoke` / `listen` 只允许出现在 `src/api/`，用 grep 或 ESLint 规则钉住；Rust 领域不依赖 Tauri / HTTP / fs；Tauri 命令只做参数转换、调用服务、错误映射；适配器实现端口，不反向依赖应用层。命令层不阻塞 UI 线程：`import`、`plan`、`publish`、`recover` 等超过几十毫秒的命令统一 `spawn_blocking` 或后台队列后立即返回。脚手架 `App.tsx` 的直接 `invoke` 在首个能力落地时删除。
- **单真值。** 任务状态只在 Rust `AppState` + `logs/`；React 只放一个投影 store，不存第二份任务表。GUI 读快照只走 Tauri 命令 `get_state`；本机 HTTP `/state` 只给脚本，两者调同一个 service，React 不直接 `fetch`。事件只当失效通知，收到后合并到投影；断线、异常、窗口重新聚焦时重拉 `get_state`。发布可乐观清空待发，但任务中心必须用后端返回的 id 和状态，不能本地先标“已发布”。
- **契约。** 命令参数/返回、事件 payload、错误码在 `src/api/` 有唯一 TypeScript 类型，组件里不出现字符串错误；Rust 侧 serde 类型与之对应。命令名 `snake_case`（`get_state`、`create_tasks`）；事件名 `domain:event`（`task:updated`、`publish:progress`）；DTO 全部 `#[serde(rename_all = "camelCase")]`；字段只增不改名，未知字段忽略；错误统一 `AppError { code, message, details? }`，TS 侧一份联合类型。
- **持久记录是"未知字段忽略"的例外。** 落盘形状（`TaskRecord`、`TaskSnapshot`、`Attempt`、`FileEntry`、`Problem`、`Spec`、`Source`）一律 `deny_unknown_fields`：v1 的未知字段算错，进 `LoadReport.skipped` 并写 `run.log`，不静默忽略。新增、改名或删除任何持久字段，必须同一提交 bump `CURRENT_SCHEMA_VERSION`；未来版本由探针先拒，不落进旧版宽松解析。跨进程的命令 / 事件 DTO 不属于持久形状，仍按上一条忽略未知字段。
- **任务可诊断。** 装载器（`load_boot` / `load_report`）是唯一的跳过点：被跳过的记录留在原路径，带 `id`、`path`、`reason`、`detail` 进 `LoadReport.skipped`。日志只在启动处写一次（`records::log_skipped`），`AppState::load_all` 只返回报告（不改快照、不装水位）；别处不许二次过滤，也不许重读时重复写日志。
- **构建。** Vite SPA；`npm run tauri dev` 起完整窗口；`npm run build` 含 `tsc`；`cd src-tauri && cargo check`；不引入 Next / SSR。
- **Environment.** 密钥只放被忽略的 `.env`（如 `LINKFOX_API_KEY`），绝不提交；前端包里不带任何密钥。
- **Tauri 命令。** Rust 侧新增命令写在 `src-tauri/src/commands/`（在 `lib.rs` 的 `generate_handler!` 注册），用 `#[tauri::command]` 标注；前端只能经 `src/api/` 的封装调用，不在组件里直接 `invoke`；命令参数与返回值用 serde 可序列化类型，长命令按依赖红线走 `spawn_blocking` 或后台队列。
- **权限。** 新增插件能力时在 `src-tauri/capabilities/default.json` 里加对应 permission，只授予窗口实际需要的最小权限。
- **前端。** React 组件用 `.tsx` 放 `src/`，样式与组件同目录；严禁 `.jsx`/`.js` 写组件。`npm run build` 内含 `tsc` 类型检查（strict），类型不过则构建失败；用 `npm run dev` 起纯前端调试，用 `npm run tauri dev` 起完整桌面窗口。
- **配置。** 窗口、identifier、前端构建命令改 `src-tauri/tauri.conf.json`；改 identifier 会影响系统应用标识，需谨慎。
- **Generated.** `src-tauri/target/`、`dist/`、`node_modules/`、`package-lock.json` 中的依赖树由工具生成；`scripts/adr.mjs`、`scripts/debt.mjs`、`scripts/probe.mjs`、`scripts/scan.mjs`、`scripts/arch-index.mjs` 是治理工具，保持原样。
- **Scripts.** 常用命令走 `package.json` 的 npm scripts；安装动作集中在 `setup.sh`，不要另造第二套安装入口。

## 测试

只有当测试的期望值来自独立于代码的来源（需求、验收标准、成文契约或领域规则，并在实现之前写下），这个测试才值得维护。从实现反推出来的测试只是复述代码，什么也抓不到。

测试边界：Rust 纯逻辑写单测；前端**只测纯函数**（`src/lib/*.ts` 这类「输入 → 输出」的解析、格式化、估算），组件、渲染、样式、DOM 一律不写测试 —— 那些用 `npm run tauri dev` 走窗口验。跨层调用不在前端 mock 里断言，必须走真实 Tauri 窗口。别为「界面上有没有这个按钮」写测试：它复述 JSX，改一次布局就红一次，抓不到任何回归。

Rust 测试的临时目录固定在 `src-tauri/target/test-tmp`（`adapters::test_support::TempDir`），不读系统 `%TEMP%` / `$TMPDIR`。测试不得依赖目录 ACL 或完整性级别；Windows 上也不要为跑测试去改机器设置。

- Cover a change with the broadest test that reaches it. 纯逻辑（命名、价格、状态机、解析）在 Rust 侧写成单元测试（与源码同文件 `#[cfg(test)]` 或 `tests/`）；跨前端与 Rust 的调用做端到端验证。
- Test behavior at the boundary that owns it: the exported Tauri command, the Rust module, the React component. A test that breaks under a behavior-preserving refactor is pinned to the implementation; move it to that boundary.
- Before adding a test, name the regression that makes it fail, and confirm no type, schema, lint rule, or existing test already catches it. Each contract has one owning test; extend its table of cases rather than adding a near-copy.
- Run this repo's own code for real. A fake stands in only for a service this repo does not run, with the reason next to it and a contract test that pins the request and response it imitates.
- Watch every new test go red before it goes green. A bug fix starts from a test that reproduces the bug.
- When a test fails, fix the code. Change, skip, or weaken an assertion only when the specified behavior changed, and say so in your report.

| Layer       | Location                                     | Runs against                                      | Write it for                                                                             |
| ----------- | -------------------------------------------- | ------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| Unit        | Rust `#[cfg(test)]` / `src-tauri/tests/*.rs` | `cargo test`（无 I/O 的纯逻辑）                   | Branching logic: pricing, permissions, state machines, parsers, calculations, edge cases |
| Integration | 前端 `src/**/*.test.ts(x)`（如引入 Vitest）  | `npm test`（组件与纯函数）                        | React 组件行为、前端状态与工具函数                                                       |
| End-to-end  | 手工 / 自动化驱动 Tauri 窗口                 | `npm run tauri dev` 打开真实窗口走用户路径        | Journeys that decide whether the product works                                           |

Rust 单测用 `cd src-tauri && cargo test`；前端构建校验用 `npm run build`；完整桌面窗口用 `npm run tauri dev`。测试预期值必须来自需求、验收标准或文档契约，不得从实现反推。
