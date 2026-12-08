# 架构（现状）

> 只写**代码里读不出来的**东西：分层、依赖方向、跨模块不变量、数据从哪到哪。
>
> 与代码**同一批提交**更新。两者不一致时以代码为准，然后回来改这里 —— 这份文件是代码的摘要，不是它的上司。
>
> 单模块内部的结构不写：读那个文件比读这里快。

## 原语

不可再分的构件，其余一切由它们组合。数量不设上限 —— 判据是「拆开之后，每一半还能单独成立吗」，能，就说明它还不是原语。每个写：**是什么、唯一入口在哪、禁止什么、违反时怎么看见。**

每次写 plan 都从这里开始：这次动到哪几个原语、要不要新增一个。新增必须能回答「它为什么不可再分、谁组合它、唯一入口是什么」，答不出就是分层没想清。

| 原语            | 是什么                                       | 唯一入口                                             | 禁止                                                   | 违反时怎么看见                                             |
| --------------- | -------------------------------------------- | ---------------------------------------------------- | ------------------------------------------------------ | ---------------------------------------------------------- |
| 任务写入        | 把一条记录落到 `logs/<id>.json`              | `AppState` 六个入口：`create_draft` / `create_drafts` / `patch` / `delete` / `reorder_drafts` / `copy_draft`（id 与 seq 只在这六个入口内分配） | 其他代码写日志文件、自己造 id / seq、拼 `logs/` 路径；出现第七个写入口（必须证明前六个做不到，并同提交改本条） | 出现第二个写者；`AppState.root` 在 `records.rs` 之外被读；`grep "Change::"` 命中 `records.rs` 之外；`grep "pub fn" records.rs` 里写记录的函数 ≠ 6 |
| 快照            | 进程内只读全量视图（索引 + 指针级读视图）     | `Snapshot` 的 `load` / `get` / `upsert` / `merge` / `remove` / `replace_all`；`AppState::load_all` 只从 `logs/` 重读出报告（不装快照、不动水位） | 绕过 `Snapshot` 直接改内存；另建第二份任务表；在 `snapshot.rs` 之外持有 `Arc<Vec<Arc<TaskRecord>>>` | 出现第二个顺序视图或第二个 `by_id`/`order`；直接改内部 `RwLock`；写路径不经过 `upsert`/`merge`/`remove` |
| 状态迁移        | 一条记录从旧状态走到新状态                   | `can_transition` + `records::write_locked` 落盘前校验 | 直接给 `status` 赋值                                    | `write_locked` 之外出现状态赋值；日志里出现非法迁移或回退 |
| 定价            | 一次发布或一条任务花多少点                   | P1 起：`price()`                                     | UI 和命令层算价                                         | `price()` 之外出现价格计算；报价与 `spent` 不一致          |
| 素材判据        | 一张图 / 一批图能不能用（存在、格式、单张 20 MB、合计 150 MB、张数） | `app::admit::inspect`（批量、给 `SpecIndex`）+ `app::admit::admit`（带模型张数）：唯一读 fs 的校验入口 | 别处 `fs::metadata` 判素材大小 / 格式；前端自己列扩展名白名单去过滤拖入 | `MAX_IMAGE_BYTES` / `MAX_TOTAL_BYTES` 出现在 `admit.rs` 之外；`src/` 里出现 `IMAGE_EXTENSIONS` / `isImagePath` |
| 产物路径        | 一条记录的产物绝对路径与「在不在」           | `app::view::present_path`（内部唯一 `long_path` + 唯一 stat） | 别处拼输出目录、别处 `is_file()` 判既有产物；`runner` 的**新下载落点**（`date_subdir`）不并进来 —— 它拼的是「要写到哪」 | `grep "\.join(relative)\|\.join(&file\.path)"` 在 `view.rs` 之外命中；命令层自己包 `long_path` |
| 状态分组        | 一个状态属于待发 / 排队 / 在跑 / 已结束       | `domain::status` 的 `StatusRow.stage` 一列（11 行表）；`stage(status)` 只读这一列 | 另写一张映射表；前端 `switch` 归类；`counts` 用「不占槽就算结束」的否定式 | `src/` 里出现状态归类 `switch` / `stageOf`；`view::counts` 直接读 `holds_slot` |
| 出网            | 一切上游 HTTP 请求                           | `adapters::http::Http`（实现 `CatalogTransport`，唯一 `reqwest::blocking::Client`） | 其他代码建 client、直接 `reqwest`、加第二个端点          | 出现第二个 client 或第二个端点；`grep 'reqwest::'` 只命中 `adapters/http.rs` |
| 目录            | 上游 `apiCode` / 价格 / 维护态的带过期缓存视图；能力来自本地清单 | `CatalogStore::new` / `snapshot` / `refresh`；解析是纯函数 `parse_catalog(body, local_models)` | 其他代码发目录 GET、读写 `data/cache/catalog.json`、把上游能力字段当真值、硬编码价格；把目录当任务真值 | `reqwest::` 在 `adapters/http.rs` 之外；`catalog.json` 在 `app/catalog.rs` 之外被打开；`parse_catalog` 读 `supportedRatios` 等能力字段 |
| 本地模型清单    | 模型能力的唯一真源：有哪些模型、每个模型能选什么参数 | `app::model_list::load`（缺文件写默认、坏文件停启动） | 别处打开 `data/models.json`；按 code 硬编码能力特例；第二份能力表 | `models.json` 在 `model_list.rs` 之外被打开；下拉出现清单外的模型 |
| 事件            | 状态变更通知                                 | `Events::emit`（`changed` / `deleted` / `bulk_changed` 只是包装） | 写成功前发；组件自造事件                                | 事件早于落盘；UI 收到事件后读到旧快照                      |
| 前端 / Tauri 入口 | 命令注册与前端调用                         | `lib.rs` + `commands/`（`state` / `composer` / `drafts` / `tasks` / `settings` / `library` / `presets` / `transfer`，共 39 条命令，全部在 `generate_handler!` 注册）；`src/api/` 是唯一调用封装，文件框与拖放也在那里 | 组件直接 `invoke` / `listen` / `plugin-dialog`；别处注册命令；命令里写业务规则 | 出现 `invoke` / `listen` / `@tauri-apps/`（`src/api/` 之外）；命令未注册或前端调用不存在的命令 |
| 素材库 | 目录即真相的素材池：扫描、复制、删除 | `app::library` 的 `scan` / `copy_into` / `remove` / `add`；`save_task_to_library` 归档产物 | 建索引 / 清单 / 引用计数；删除前检查引用；`data/library` 在 `library.rs` 之外被枚举 | `app/library.rs` 出现 `write_atomic` / `fs::write`（库目录只放素材，不放清单）；出现第二个 `read_dir(library)` |
| 预设 | 单清单 + 每个预设一个素材子目录 | `app::presets::PresetStore` 的 `load` / `save` / `delete` / `apply`；清单原子写，坏清单备份后空列表启动 | 别处打开 `manifest.json`；引用任务记录；`assets` 存绝对路径 | `manifest.json` 在 `app/presets.rs` 之外被打开；`Preset` 里出现任务字段 |
| 缩略图缓存 | 派生缓存，可随时整目录清空 | `app::thumbs::thumb`（唯一生成点）+ `app::thumbs::thumbs_for`；策略 `domain::cache::evict_plan`；fs `adapters::thumbs` | 第二个生成点；把解码结果进内存缓存；容量常量写在别处 | 两个 `THUMB_CACHE_MAX_*` 定义；`thumb(` 在 `app/thumbs.rs` 之外被调用 |
| 转移格式 | `.jsonl` 的解析与序列化 | `domain::transfer::{parse_jsonl, format_jsonl}`；读文件 `adapters::transfer::read_lines`；落盘走 `AppState::create_drafts` | 导入自己写 `logs/`、自己造 id / seq；第二套素材校验（复用 `admit` / `collect`）；`read_to_string` 整文件读 | 出现第二个 jsonl 解析器；导入路径绕过 `create_drafts` |
| 配置            | 应用配置与默认值的读写（不再持有模型清单）   | `ConfigStore`（`load` / `get` / `save` / `reload`）  | 直接读写 `data/config.json`；另立默认值；旧 `models` / `LINK_VIDEO_MODELS` 分支 | `config.json` 在 `ConfigStore` 之外被打开；两套默认值或两个写入口；`grep LINK_VIDEO_MODELS` 有命中 |
| 后台执行        | 唯一的任务调度与执行者                       | `Runner` 的 `start` / `publish` / `pause` / `resume` / `shutdown`；内部 `Scheduler` 是唯一算槽位与顺序的地方 | 第二个调度者；进程内槽位计数器；`in_flight` 落盘；worker 自己判断槽位 | 槽位计数出现在 `app::runner::occupied_slots` 之外；`select_due` 之外出现任务挑选；`logs/` 里出现队列 |
| 通知            | 完成 / 限流提醒的判定与发送                  | `app::notify` 的纯判定 + `NotifySink`；`record_batch` 是 `last_notified_batch` 唯一写者 | 组件或 worker 直接发系统通知；第二处写 `last_notified_batch`；通知读 `logs/` | `NotificationExt` 只出现在 `lib.rs`；`last_notified_batch` 在 `notify.rs` 之外被赋值 |
| 进程内存        | RSS 只读探针                                 | `adapters::memory::MemoryProbe`（生产 `OsMemory`，测试 `FakeMemory`） | 业务层直接读 OS 内存；读数失败时暂停队列 | `rss_bytes` 在 `runner.rs` 之外被调用；读不到 RSS 却暂停了新提交 |

本机 HTTP `/tasks` 是第 9 个入口：只监听 `127.0.0.1:17864`，每个请求必须带 `Authorization: Bearer <data/http-token>`；串行处理，不校验 Origin。传输在 `adapters::local_http`，业务编排在 `app::service`，两者只通过 `Endpoint + body` 连接。

## 根目录

根只放**长期存在**的东西，其余一律有归属。

| 放什么     | 例                                                                     |
| ---------- | ---------------------------------------------------------------------- |
| 前端       | `src/`、`index.html`、`vite.config.ts`、`vitest.config.ts`、`tsconfig.json`、`tsconfig.node.json` |
| 后端       | `src-tauri/`                                                           |
| 文档       | `docs/`、`daily/`、`README.md`、`AGENTS.md`                            |
| 脚本       | `scripts/`、`setup.sh`                                                 |
| 依赖与锁   | `package.json`、`package-lock.json`                                    |

**不放**：临时文件、构建产物、本地数据、一次性脚本、随手写的 `test-*.ts`。

| 东西                 | 去哪                                            | 已被忽略 |
| -------------------- | ----------------------------------------------- | -------- |
| 依赖                 | `node_modules/`                                 | 是       |
| 构建与测试产物       | `dist/`、`coverage/`、`release/`、`test-results/`、`playwright-report/`、`*.tsbuildinfo` | 是       |
| 临时文件、导出、抓包 | `.tmp/`                                         | 是       |
| 本地数据库           | `*.db`、`*.sqlite`、`*.sqlite3`                 | 是       |
| 日志、备份           | `*.log`、`*.bak`                                | 是       |
| 环境、编辑器与缓存   | `.env`、`.env.*`、`.DS_Store`、`.idea`、`.vscode/`（`settings.json`、`extensions.json` 例外）、`.vitest/`、`.tanstack/`、`scripts/.probe`、`.metrics`、`*.local`、`__pycache__/`、`*.pyc` | 是       |
| 一次性的验证脚本     | `scripts/`，用完删                              | 否       |

`.tmp/` 里的东西随时可以删：要留下的是结论，不是文件。

**判断标准**：这个文件三个月后还在吗？在 ⇒ 根或对应目录；不在 ⇒ `.tmp/`，并且不许进 git。

## 分层

当前已建 `src-tauri/src/` 下的 `domain/`、`app/`、`adapters/`、`commands/`。`commands/` 有八个模块、39 条命令，全部在 `lib.rs` 的 `generate_handler!` 注册；`src/api/` 已有 `types` / `commands` / `events` / `files` 四个文件，`invoke` / `listen` / `convertFileSrc` 只在这里出现；React 是 PRD 三区布局（左任务中心、右上编辑区、右下待发），只消费 `get_state` 快照与事件。当前依赖方向是 `domain ← app → adapters`：`app` 可直接使用 `adapters::fs` / `adapters::log` / `adapters::clock` / `adapters::http` / `adapters::local_http` / `adapters::root`，`adapters` 不反向依赖 `app` / `domain`，`domain` 不碰 Tauri / HTTP / fs。`app` 现有 `admit` / `catalog` / `config` / `model_list` / `enqueue`（含 `prepare`）/ `preflight` / `records` / `runner` / `notify` / `service` / `snapshot` / `startup`（`prepare` + `finish`）/ `view` / `library` / `presets` / `thumbs` / `paste`（含 `gc`）；`domain` 现有 `naming` / `cache` / `transfer`。`Runner` 内部是发布线程 + `Scheduler` + 最多 10 个 worker：`Scheduler` 每轮算槽位与顺序：`occupied_slots` = 在途 Submit 数 + 快照里占槽但不在途的条数（`in_flight` 顺带做去重），`upload_lock` 保证上传串行；系统通知实现放在 `lib.rs`，`app::notify` 只依赖 `NotifySink`，`adapters::memory` 只提供 RSS 读数。`AppState` 持有私有的 `root: PathBuf`、`config: ConfigStore`、`snapshot: Snapshot`、`events: Events`、`log: LogSink`、`clock: Arc<dyn Clock>` 与 `write_lock: Mutex<Watermark>`；`Watermark { taken_ids, next_seq }` 是进程内身份水位，启动时从 `BootIndex` 装入，删除不回退，只有持锁的写者能推进；事件只经 `Events::emit` 发出（`changed` / `deleted` / `bulk_changed` 只是包装）。`Boot` 另持有 `CatalogStore`、本地模型清单、`Runner` 与本机 HTTP 句柄；`run()` 在窗口 setup 后起一次性后台 `refresh(force = true)`，失败保留旧目录、不阻断启动。`run()` 在 `tauri::Builder` 之前按 `prepare`（目录 / 锁 / 日志 / token / `ready=false`）→ 本机 HTTP（`ready=false`）→ `finish`（装载 / 配置 / 目录 / `AppState` / `Runner` / `Service` / 恢复）→ `ready=true` → `runner.start()` 的顺序启动，并持有返回的 `Boot` 直到进程退出；启动失败按 `BootFailure.exit_code` 退出。暂不拆 `crates/link-core`，等真有第二个消费者再拆。

| 层                | 目录                                                                 | 只放                                                         | 不许放                                                         |
| ----------------- | -------------------------------------------------------------------- | ------------------------------------------------------------ | -------------------------------------------------------------- |
| React 视图        | `src/`（`src/api/` 之外）                                            | 组件、页面、样式、投影 store                                 | `invoke` / `listen`、文件与网络访问、任务表                    |
| TS 契约           | `src/api/`                                                           | 命令与事件的 TS 类型、`invoke` / `listen` 封装                | React 组件、业务状态                                           |
| Tauri 适配        | `src-tauri/src/lib.rs`、`src-tauri/src/commands/`                    | 命令注册、参数转换、错误映射、长命令 `spawn_blocking` / 入队   | 业务规则、HTTP / fs 直调、直接改状态、同步长任务               |
| 应用服务 / 领域   | `src-tauri/src/app/`、`src-tauri/src/domain/`                        | 编排、状态机、校验、`AppState` 与 `logs/` 的唯一写入口        | Tauri / HTTP / fs 具体依赖（领域侧）                           |
| 端口 / 适配器     | `src-tauri/src/adapters/`                                            | HTTP 与时钟的端口 trait、fs / log 具体模块及适配实现          | 反向依赖应用服务或领域；一次抽六个端口                         |

### 目录命名

目录名必须是**一个职责**，不是垃圾桶。判据：能一句话说出「这里面只放什么」，说不出来就该拆。

- **禁**：`utils/`、`common/`、`helpers/`、`misc/`、`shared/` —— 这些名字等于「还没想清」。
- **`src/clients/` 是外部客户端的唯一构造点**：一个外部系统一个文件（`api.ts`、`auth.ts`、`query-client.ts`）。用户看得见的失败呈现放 `src/feedback/`。出现第三类东西（格式化、业务规则、组件）就另开目录，不许往里塞。
- **判据是职责数，不是行数**：一个文件只承担一个职责 —— 出现第二个「为什么要改它」的理由，就是两个职责，该拆。200 行的纯计算可以只有一个职责；80 行里塞了校验、格式化、发请求就是三个。目录同理：里面有几个职责，就是几件事。
- **按职责命名，不按技术层命名**：`billing/`、`viewport/`、`export/` 是好名字；`services/`、`models/`、`types/` 不是。

### 模块头

每个模块（一个文件，或一个目录的入口）开头三行，缺一行就说明没想清：

1. **为什么存在**：它解决什么，没有它会被什么替代。
2. **不做什么**：最容易被人塞进来的那件事，明确拒绝。
3. **边界**：谁能调它、它调谁、出问题从哪查。

理由写在代码里，不写进 ADR —— ADR 只收判据（三条都成立才写），切分理由留在模块头，跟着代码一起改。

## 依赖方向

```
domain ◀── app ──▶ adapters
```

`commands/` 已注册 39 条命令，只做参数转换、调 `Service`、错误映射；`adapters` 现有 `clock` / `fs` / `host` / `http` / `local_http` / `lock` / `log` / `memory` / `root` / `thumbs` / `transfer`；`http` 是唯一出网点，其他适配器不联网；`local_http` 只监听本机，不解析业务 JSON；`memory` 只读 RSS，不写任何东西；`thumbs` 只碰缩略图目录，`transfer` 只读 `.jsonl`。

（允许谁 import 谁；反过来会坏在哪。只写会被违反的那几条。）

| 允许                                        | 反过来 / 越级会坏在哪                                              |
| ------------------------------------------- | ------------------------------------------------------------------ |
| `app/` → `domain/`                          | 领域引应用层：纯规则带上运行时依赖，无法单测                        |
| `app/` → `adapters`（`clock` / `fs` / `http` / `lock` / `log` / `memory` / `root`） | 适配器反向引 `app/` / `domain/`：外界依赖反向决定业务，测试无法替换 |
| `domain/` → 标准库与领域值类型               | 领域引 Tauri / HTTP / fs：纯逻辑带上运行时依赖，无法单测、无法换壳  |
| `commands/` → `app/`（P4 起，已接 21 条命令）  | 命令调领域或适配器：绕过服务编排与校验，入口各写一套                |

## 跨模块不变量

> **目标态 · P1 起**

必须全仓一直成立、且类型与测试表达不了的约束。每条一句话，并写清**违反时怎么发现**。

- `invoke` / `listen` 只出现在 `src/api/`。违反时：`src/api/` 之外 `grep "@tauri-apps/api"` 有命中，或 ESLint 规则报错。
- 任务状态唯一真值在 Rust `AppState` + `logs/`，React 只有一个投影 store。违反时：前端出现第二份任务数组的本地增删改、持久化，或把事件 payload 当任务事实直接落表。
- GUI 快照只走 Tauri 命令 `get_state`；本机 HTTP `/state` 只给脚本；React 不直接 `fetch`、不读盘。违反时：`src/` 中 `src/api/` 之外出现 `fetch(` / `XMLHttpRequest` / `@tauri-apps/plugin-fs`，或 GUI 代码请求 `/state`。
- 事件只当失效通知；断线、异常、窗口重新聚焦必须重拉 `get_state`。发布可乐观清空待发，但任务中心只用后端返回的 id 和状态。违反时：前端本地出现“已发布”标记，或事件恢复走增量合并而不重拉。
- 命令名 `snake_case`、事件名 `domain:event`、`AppError` 联合类型只在 `src/api/` 出现。违反时：组件里 `grep 'invoke("'`、`grep 'listen("'` 或字符串错误码有命中。
- 碰 fs / 网络 / opener 的命令必须走 `commands::blocking`（内部 `tauri::async_runtime::spawn_blocking`），不许占主线程，也不许占 async 运行时 worker。`#[tauri::command(async)]` 只是把同步函数丢给运行时线程，不解决问题，不许用它替代。违反时：`commands/` 里出现不在 `blocking` 闭包里的同步网络/磁盘调用；P4 已覆盖 `get_state`、`inspect_assets`、`paste_image`、`quote`、`create_tasks`、待发 7 条、任务 5 条、`set_api_key`、`refresh_catalog`，只剩 `converge_params` / `resume_queue` 是纯内存同步。
- Rust 领域不依赖 Tauri / HTTP / fs。违反时：`domain/` 出现 `use tauri::`、`reqwest` 或 `std::fs`。
- 适配器不反向依赖应用层。违反时：`adapters/` 出现 `use crate::app` 或 `use crate::domain`。
- 适配器要回调应用层时只走端口：`adapters` 定义窄 trait（`OnlineListener`），实现与装配在 `startup::finish`。违反时：`adapters/` 里出现 `Event`、`Service`、`AppState` 的名字；或同一件事有两个实现类（例如第二个「谁把翻转转成事件」的地方）。
- 动作只有一个计算点：`app::view::actions`。违反时：`app` / `commands` 里出现 `can_*` 组合判断（允许 `view::actions(...)?.can_x` 单字段读），或 `domain::status::actions` 在 `view.rs` 之外被调用。
- API Key 真源是 `data/.env`：`Http` 只存根、每次请求现读；唯一写入口是 `adapters::http::write_api_key`（原子写、保留其它行、Unix 0600）；任何投影、日志、事件只出 `hasApiKey`。违反时：`Http` 里出现 key 字段、出现第二处写 `.env`、或投影/日志里出现 `LINKFOX_API_KEY`。
- 异常退出只有一份：`.running` 由生产入口 `boot_with_events` 先读后写，正常退出（`ExitRequested`）删；`abnormalExit` 由 `finish` 在 `recover` **之前**数 `Submitting` 得到，只由 `Service` 持有并投影。违反时：`boot_at` 写标记、或除 `Service` 之外第二次产出这两个数。
- 播放只有一条路：`<video>` / `<img>` 只吃 `asset://`，URL 由 `src/api/files.ts` 的 `assetUrl` 生成；`setup` 里 `allow_directory` 的目录清单只由 `root::asset_roots(root, output_dir)` 一处给出（输出根、`data/library`、`data/cache/thumbs`、`data/paste`、`data/presets`）。违反时：组件里出现 `convertFileSrc`，或出现第二种本地文件加载方式；`lib.rs` 里出现第二个手写目录清单。
- 任务中心只读派生：`tasks` 减去 `drafts` 的 id，分组只读后端 `TaskView.stage`（Rust `StatusRow.stage` 一列），颜色只走 `toneOf`。违反时：`src/features` 里出现 `status ===` 或状态归类 `switch`，或前端自己维护第二份任务列表。
- 素材库不建索引：`data/library/` 只在 `app/library.rs` 被枚举，目录里只有素材文件（`add` / `save_task` 复制进来的、用户丢进来的），没有任何程序生成的清单。违反时：`app/library.rs` 出现 `write_atomic` / `fs::write`；库目录出现 `.json` 清单。
- 库条目能不能用只读 `usable`：`kind` 只决定占位图，`usable = kind == image` 由 Rust 给；前端不写 `kind === "image"` 判断可用性。违反时：`src/` 里出现 `kind ===` 的可用性判断（占位图 `switch` 不算）。
- 缩略图一个生成点、一套容量判据：`app::thumbs::thumb` 是唯一生成者，`THUMB_CACHE_MAX_BYTES` / `THUMB_CACHE_MAX_FILES` / `THUMB_MAX_DECODE_PIXELS` 只在 `domain/cache.rs`。违反时：出现第二个生成函数或第二处常量；解码前没有像素上限。
- 单实例与目录保护分两层：`adapters::instance` 判「本 app 有没有实例」（与 exe 放哪无关），`adapters::lock::FileLock` 只保 `data/` 不被两个进程同时写；冲突处置（叫窗口 / 结束卡死实例）只在 `adapters::window`。违反时：出现第二处 `CreateMutexW` / `share_mode`，或 `startup` / `lib` 里直接调 Win32。
- 素材判据只有一处：`preflight` 不自己 stat 素材；`MAX_IMAGE_BYTES` / `MAX_TOTAL_BYTES` 只在 `app/admit.rs`。违反时：`grep MAX_IMAGE_BYTES` 命中第二处，或 `preflight.rs` 出现 `fs::metadata`。
- 产物路径只有一处：`app` 里不存在第二处 `.join(relative)` / `.join(&file.path)`，绝对路径与存在性都从 `view::present_path` 来。违反时：`service.rs` 手拼产物路径，或命令层自己包 `long_path`。
- 状态分组只有一处：只在 Rust 的 `StatusRow.stage`；TS 不得出现状态归类。违反时：`grep stageOf src/` 有命中，或 `view::counts` 退回「不占槽就算结束」的否定式。
- 模型能力只有一份：`data/models.json` 是唯一真源，上游目录只供 `apiCode` / 价格 / `isMaintenance`，`parse_catalog` 不读 `supported*` 能力字段。违反时：下拉出现清单外模型，或 `parse_catalog` 里出现 `supportedRatios` / `supportedResolutions` / `refImageCount`。

### 地基不变量（2026-12-02 加固后）

这五条是本轮加固的结论，比上面的"目标态"更硬：**已经有测试与静态门兜着，不是待办**。

- **写入口只有六个**：`create_draft` / `create_drafts` / `patch` / `delete` / `reorder_drafts` / `copy_draft`，**六个之外一个都不许加**；第七个必须证明前六个做不到，并同提交改本条。id 与 seq 只由 `AppState` 在写锁内分配（`Watermark { taken_ids, next_seq }` 与锁同体）。`patch` 带 `expected_status`（CAS），返回 `Option<TaskRecord>`：`Some` = 已落盘，`None` = 前置状态不符、什么都没写；`status` 非空时 `expected_status` 必须非空。`reorder_drafts` / `copy_draft` 只置换 `Draft` 自己的 seq，用 `write_locked(SeqScope::BatchChecked)` + 一次 `finish_batch`。违反时：`Change` 出现在 `records.rs` 之外，或 `pub fn` 写记录的函数数 ≠ 6，或状态迁移没带期望状态。
- **记录带版本、严格解析**：`schemaVersion` 缺省按当前版本（2）读，**只认当前版本**，其它值一律 `unsupported_schema`；全部持久类型 `deny_unknown_fields`，未知字段进 `LoadReport.skipped`，不静默忽略。新增或删除持久字段必须同提交 bump 版本。违反时：`record_*_is_skipped` 系列测试变红，或缺省字段被静默补值。
- **装载是唯一过滤点**：`load_boot` / `load_report` 共用一次遍历与 `parse_record`；`AppState::new` 只接收已过滤记录；日志只在启动处写一次（`records::log_skipped`）。违反时：`AppState::new` 里出现 `check_invariants`，或运行期重读时 `run.log` 增长。
- **不变量读写共用**：`check_invariants` 同时是写门与读门，违反写不进盘、读进 `skipped`；`attempt_count <= attempts.len()`（不是相等）、时间戳有序。`Failed => error` 不是不变量（没有 PRD 依据）。违反时：`load_all_reports_inconsistent_record` 或 `write_rejects_inconsistent_record` 变红。
- **不可逆就 durable**：终态（`Done` / `NoArtifact` / `Failed` / `Expired`）、进入 `Running`、`task_id` / `batch_id` 走 fsync；draft 导入与中间态不 fsync（已知窗口）。「已持续」只经 `elapsed_since_state` 算，一律夹到非负。违反时：`durable_for_matrix` 与 `done_patch_uses_durable_write` 变红。

## 数据流

> **目标态 · P1 起**

主路径：从哪进 → 在哪变形 → 落到哪 → 谁读回。每一步写「谁写、谁读、失败停在哪」。

1. **启动读取。** React 挂载 → `src/api/` 调 `get_state` → Rust 应用服务用 `AppState` + `logs/` 生成全量快照 → 投影 store 建立。本机 HTTP `/state` 只给脚本，与 `get_state` 调同一个 service；React 不直接 `fetch`。失败停在 `src/api/`，由错误码呈现，不落半份状态。
2. **事件更新。** 应用服务改状态后发 `domain:event` → `src/api/` 的 `listen` 收到后当失效通知，合并到投影；断线、异常、窗口重新聚焦时重拉 `get_state` 全量替换，不把事件 payload 当第二份任务表。
3. **写请求。** 组件 → `src/api/` 函数 → `invoke` → `commands/`（参数转换）→ `app/`（编排、校验）→ `domain/`（规则）→ 端口（HTTP / 时钟）或 `adapters/` 的 fs / log 具体模块。
4. **长命令。** `import`、`plan`、`publish`、`recover` 进入 `commands/` 后立即 `spawn_blocking` 或入队返回；进度走 `publish:progress` 等事件，最终结果由后续 `get_state` 对齐。发布可乐观清空待发，任务中心必须用后端返回的 id 和状态，不本地先标“已发布”。
5. **落盘与通知。** 应用服务更新 `AppState` 并写 `logs/`，成功后才发事件；写失败不更新投影，错误经命令边界映射成 `AppError` 返回，状态停在失败前。
6. **失败分界。** 参数错误停在命令边界；领域规则拒绝停在应用服务；IO / 网络错误由适配器返回给服务，不把原始错误穿透到 UI。
7. **目录。** 启动先读 `data/cache/catalog.json`，坏缓存只进 `problems`、不阻断；窗口起来后后台 `refresh(force = true)` 一次，成功替换并清 `problems`、失败保留旧目录。读目录只走 `CatalogStore::snapshot()`；零可用是有效目录（`entries` 全是 `Unavailable`），不是拉取失败。

## 运行与部署

（怎么起、怎么发、环境变量从哪来。命令写进 `README.md`，这里只写约束。）
