# link-video · 技术设计

> **本文怎么读：每个类型只在这里定义一次。** 别处只写「见 §X」，不重复代码 —— 同名两份定义，实现者必然照错的那份写。
>
> 用户看得见的行为在 `PRD.md`。

---

## 0. 一张图

```
拖拽/粘贴/文件框/素材库/历史 ┐
界面按钮                      ├→ admit() → write() → logs/<id>.json
本机 HTTP ───────────────────┘                │
                                              ├→ view() → 界面 / /state / 导出 / 诊断
                                              └→ run.log（旁路）
```

**17 个原语：**

| 层 | 原语 |
|---|---|
| 存储 | `load_one` / `load_all` / `view` + 写入口 `create_draft` / `create_drafts` / `patch` / `delete` |
| 校验 | `admit` / `collect` / `price` / `preflight` |
| 标识与命名 | `new_id` / `file_name`（含 `slugify`） |
| 时间 | `clock`（wall + mono） |
| 状态 | `row(status)` |

**5 个组合动作**：`enqueue` / `submit` / `poll` / `download` / `recover`。

组合动作不引入新概念，只是把原语串起来。

---

## 1. 技术栈与分层

| 层 | 选型 | 为什么 |
|---|---|---|
| 外壳 | Tauri 2 | 单文件二进制，用户不用装 Node |
| 后端 | Rust | 队列长期跑，无 GC 停顿 |
| 前端 | React + Vite + TypeScript/TSX（Tauri 官方 react-ts 脚手架） | 标准脚手架，组件化、类型安全；`npm run build` 含 `tsc` 检查 |
| HTTP | `reqwest` blocking | 并发 ≤ 10，全程等 API，tokio 用不上 |
| 本机接口 | `tiny_http` | 只服务本机，不需要 hyper |

### 1.1 为什么不用 tokio

并发最多 10 条，时间几乎全花在等上游（一次 4–5 分钟）。异步的价值在「单线程扛几千连接」，这里没有。

代价：阻塞代码没有 `Send`/`Sync`/lifetime 约束，少踩很多坑。

### 1.2 前端是编译期嵌入的

`frontendDist: "../dist"`，前端由 Vite 构建进 `dist/`，Tauri 打包时嵌入。改过前端源码必须重新 `npm run build`（或 `npm run tauri dev` 热更新）。

### 1.3 分层

当前真实目录是 `src-tauri/src/` 下的 `domain/`、`app/`、`adapters/`、`commands/`；`commands/` 目前是空骨架。入口有三类：React 视图、P2 的本机 HTTP、P4 才注册的 Tauri 命令；三类入口共用 `app/` 的编排与同一个 `AppState`。

```
src/ React       127.0.0.1:17863（P2）      Tauri 命令（P4）
      └───────────────┬──────────────────────┘
                      ↓
              app/  编排 · 状态机 · 唯一写入口
                 ↓              ↓
             domain/         adapters/
            纯规则        fs/log/clock/http/本机 HTTP server
```

依赖方向：`domain ← app → adapters`。`domain/` 不碰 Tauri / HTTP / fs；`adapters/` 不反向依赖 `app/` / `domain/`。这不是靠 `crates/link-core` 的 Cargo 边界强制，当前靠目录约定、单测与事实检查（`grep` 只输出事实，不进门禁）维护。暂不拆 crate，等真有第二个消费者再拆。

`queue` / `task` / `deliver` 是 P2/P3 在 `app/` 内串起来的能力，不建同名顶层目录；组合动作只复用已有原语，不新增顶层层。

---

## 2. 原语

### 2.1 标识

| 名字 | 长什么样 | 谁给 | 变不变 |
|---|---|---|---|
| `id` | `a3f9c1e2`（8 位十六进制） | 程序，入队时 | **永不变** |
| `batch_id` | `b7d21f04`（8 位十六进制） | 程序，发布时 | 不变 |
| `task_id` | `2127604932748652544`（19 位数字） | 上游，提交成功后 | 不变 |

```rust
fn random_hex8() -> String { format!("{:08x}", rand_u32()) }

/// 唯一性对 logs/ 里全部文件名。
pub fn new_id(root: &Path) -> String {
    let taken = all_ids(root);
    loop {
        let id = random_hex8();
        if !taken.contains(&id) { return id; }
    }
}

/// 唯一性对记录里出现过的所有 batch_id。
pub fn new_batch_id(root: &Path) -> String {
    let taken = all_batch_ids(root);
    loop {
        let id = random_hex8();
        if !taken.contains(&id) { return id; }
    }
}
```

**`id` 与提示词无关。** 理由：

| 用提示词哈希的问题 | 后果 |
|---|---|
| 待发能改提示词 | 一改哈希就变，磁盘文件找不到了 |
| 两条相同提示词 | 算出同一个 id，记录互相覆盖 |

**`id` 和 `batch_id` 共用 8 位值空间，但查重范围不同** —— 各自管各自的唯一性。撞了后果是「两个批次混成一个」，查起来极难。

**磁盘文件用 `id` 不用 `task_id`**：排队中的条目还没有 `task_id`。用它命名 = 没提交的条目没有文件 = 断点续跑第一步就找不到。

### 2.2 文件名

两个名字，两个用途：

| 名字 | 长什么样 | 用途 | 会变吗 |
|---|---|---|---|
| **内部名** | `<id>.mp4` | 下载落盘、幂等判断 | **永不变** |
| **显示名** | 按 `nameFormat` 生成 | 界面、资源管理器 | 提示词改了会变 |

```rust
/// 下载落盘用。
pub fn internal_name(id: &str) -> String {
    format!("{id}.mp4")
}

/// 用户看到的文件名。config 是参数，不全局读。
pub fn display_name(record: &TaskRecord, config: &Config) -> String {
    let base = match config.name_format {
        NameFormat::SummaryId => {
            let s = slugify(&record.prompt, 20);
            if s.is_empty() { record.id.clone() } else { format!("{s}_{}", record.id) }
        }
        NameFormat::IdOnly => record.id.clone(),
        NameFormat::Custom => expand_template(&config.name_template, record, &record.id),
    };
    format!("{base}.mp4")
}
```

```rust
pub fn slugify(text: &str, max_len: usize) -> String {
    // ① 换行/制表 → 空格
    // ② 删非法字符 \ / : * ? " < > |
    // ③ 连续空白 → 单下划线
    // ④ trim；全空则 "prompt"
    // ⑤ 截到 max_len 个字符（按字符数不是字节）
}
```

#### 重名：`_rN` 在最后，且必须独占创建

```rust
/// 返回一个已经用 create_new 独占打开的文件。不返回名字。
pub fn create_target(dir: &Path, desired: &str) -> io::Result<(File, String)> {
    let stem = desired.trim_end_matches(".mp4");

    if let Ok(f) = create_exclusive(&dir.join(desired)) {
        return Ok((f, desired.to_string()));
    }
    for n in 1..=999 {
        let candidate = format!("{stem}_r{n}.mp4");
        if let Ok(f) = create_exclusive(&dir.join(&candidate)) {
            return Ok((f, candidate));
        }
    }
    // 兜底：毫秒时间戳，仍然 create_new
    let candidate = format!("{stem}_r{}.mp4", now_ms());
    let f = create_exclusive(&dir.join(&candidate))?;
    Ok((f, candidate))
}

fn create_exclusive(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}
```

**必须返回句柄，不能只返回名字** —— 只返回名字的话，调用方再 `fs::write` 那一步不是独占的，两个进程会互相覆盖。

**命名空间定死：`<按格式生成的部分>_r<N>.mp4`。** `_rN` 永远在最后。

#### 路径边界

| 坑 | 处理 |
|---|---|
| 结尾的点和空格（Windows 静默去掉） | `trim_end_matches(['.', ' '])` |
| 大小写不敏感盘（`A.jpg` = `a.jpg`） | 查重时 `to_lowercase()` |
| 260 字符上限 | 用 `\\?\` 前缀，**不截短** |

```rust
#[cfg(windows)]
fn long_path(p: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    if !p.is_absolute() {
        return p.to_path_buf();
    }

    let wide: Vec<u16> = p.as_os_str().encode_wide().collect();
    let long_prefix = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if wide.len() <= 240 || wide.starts_with(&long_prefix) {
        return p.to_path_buf();
    }

    if wide.starts_with(&[b'\\' as u16, b'\\' as u16]) {
        let mut prefixed = OsString::from(r"\\?\UNC\");
        prefixed.push(OsString::from_wide(&wide[2..]));
        PathBuf::from(prefixed)
    } else {
        let mut prefixed = OsString::from(r"\\?\");
        prefixed.push(p.as_os_str());
        PathBuf::from(prefixed)
    }
}
```

**示例用 `OsString` 前缀，保留非 UTF-8，并补 UNC：** `\\server\share` 转 `\\?\UNC\server\share`；非绝对路径原样返回，不拼 `\\?\`。**不截短路径**：截短会让两个不同任务算出同一个文件名，后一个覆盖前一个。`\\?\` 把上限提到 32767。

**`long_path()` 必须在所有落盘点调用**，否则定义了也不用：

| 落盘点 | 调用 |
|---|---|
| `write_atomic_durable()` 的 `File::create(&tmp)` | 是 |
| `download()` 的 `File::create(part)` | 是 |
| `replace_file()` 的两个参数 | 是 |
| `rename_noreplace()` 的两个参数 | 是 |
| `create_target()` 的 `create_exclusive()` | 是 |
| `fs::metadata()` / `exists()` 检查 | 是 |

```rust
fn write_atomic_durable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let path = long_path(path);        // ← 入口就转
    let tmp = long_path(&sibling_tmp(&path));
    // ...
}
```

**只在「预览文件名」时算对、真正落盘时失败**是最糟的 —— 用户看到名字，点发布，然后报错。

**只在 Windows 生效**：其他平台 `long_path()` 原样返回。

### 2.3 时间

```rust
pub trait Clock: Send + Sync {
    fn wall_ms(&self) -> u64;        // 墙钟：落盘、跨进程比较
    fn mono_ms(&self) -> u64;        // 单调钟：算耗时
}

pub struct RealClock;
pub struct FakeClock { wall: AtomicU64, mono: AtomicU64 }   // 测试用
```

**落盘一律毫秒整数，不用 ISO 字符串。**

| 用途 | 用哪个 | 为什么 |
|---|---|---|
| `ready_at`（退避到期） | `wall_ms` | 跨进程、重启后还要比 |
| 超时判断、已持续 | `mono_ms` | NTP 改墙钟不影响 |
| 日志时间戳 | `wall_ms` | 人对得上「几点断的」 |
| `created_at` / `updated_at` | `wall_ms` | 落盘，给人看 |

#### 「已持续」要两个钟

```rust
pub state_since_wall: u64,            // 落盘
#[serde(skip)] pub state_since_mono: Option<u64>,   // 不落盘
```

| 场景 | 用哪个 |
|---|---|
| 进程内显示「已持续 02:14」 | `mono_ms() - state_since_mono` |
| 重启后显示 | `wall_ms() - state_since_wall` |
| 排序比较 | `state_since_wall` |

P0 读回后不补基准：`state_since_mono = None`，重启后的「已持续」只用 `state_since_wall`（墙钟）。补基准留给 P3 的恢复流程，且不落盘。

**唯一算法入口**（纯函数，不碰 `Clock` trait）：

```rust
pub fn elapsed_since_state(record: &TaskRecord, now_wall: u64, now_mono: u64) -> u64 {
    match record.state_since_mono {
        Some(mono) => now_mono.saturating_sub(mono),
        None => now_wall.saturating_sub(record.state_since_wall),
    }
}
```

一律 `saturating_sub`：墙钟回拨时返回 0，不返回负数或巨大值。调用方若发现 `now_wall < state_since_wall` 且 `state_since_mono.is_none()`，另记一条 WARN —— 读数只能当下限。**不许各自拿两个钟相减**，否则同一条记录在不同界面显示不同「已持续」。

#### 时钟回拨

```rust
const CLOCK_SKEW_THRESHOLD_MS: u64 = 30 * 60 * 1000;   // 大于最大退避 900s

fn is_ready(now: u64, ready_at: u64) -> bool {
    if ready_at == 0 || now >= ready_at { return true; }
    // now 比 ready_at 早太多 ⇒ 不是正常退避，是时钟回拨
    ready_at.saturating_sub(now) > CLOCK_SKEW_THRESHOLD_MS
}
```

### 2.4 状态

```rust
pub enum TaskStatus {
    Draft, Pending, Submitting, Running, Timeout, Unresolved,
    DownloadFailed, Done, NoArtifact, Failed, Expired,
}
```

**11 个状态的全部属性写在一张表里。界面、接口、日志、筛选、排序都从它取。**

```rust
pub struct StatusRow {
    pub status: TaskStatus,
    pub wire: &'static str,
    pub label: &'static str,
    pub holds_slot: bool,
    pub terminal: bool,
    pub stage: Stage,               // Draft | Queued | Running | Finished
    pub job: Option<Job>,
    pub priority: u32,
}

/// 动作是派生真相，不进状态表：条件是本地文件在不在、有没有 task_id、是不是终态、是不是待发。
pub struct Actions {
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_load_into_editor: bool,
    pub can_play: bool,
    pub can_open_folder: bool,
    pub can_save_to_library: bool,
    pub can_download: bool,
    pub can_retry: bool,
    pub can_mark_lost: bool,
}

pub fn actions(record: &TaskRecord, files_present: bool, now: u64) -> Actions { ... }

pub enum Job { Submit, Recheck, RecheckFinal, Redownload }

/// 任务分组：`counts` 的四个数与前端筛选同读它，前端不自己归类。
pub enum Stage { Draft, Queued, Running, Finished }

pub const TABLE: [StatusRow; 11] = [ ... ];

pub fn row(status: TaskStatus) -> &'static StatusRow {
    TABLE.iter().find(|r| r.status == status)
        .expect("状态表漏了这个状态")
}

**分组是表里的一列，不是一条推导规则。** `unresolved` 与 `download_failed` 既不占槽、也不是终态，却必须算「已结束」—— 所以 `Stage` 只能显式写在 `StatusRow` 里。`view::counts` 按 `stage` 数三个数（running / queued / finished），前端筛选读投影的 `TaskView.stage`（`/state` 同字段），两边同一个来源。

/// 迁移是否合法。合法迁移写在一张表里，不散在 if。
pub fn can_transition(from: TaskStatus, to: TaskStatus) -> bool {
    const LEGAL: &[(TaskStatus, TaskStatus)] = &[
        // 入队 → 发布 → 提交
        (Draft, Pending),
        (Pending, Submitting),
        // 提交结果
        (Submitting, Running),
        (Submitting, Pending),      // 可重试的失败
        (Submitting, Failed),       // 确定性失败
        (Submitting, Pending),      // worker panic 回退
        // 轮询
        (Running, Done),
        (Running, DownloadFailed),
        (Running, NoArtifact),
        (Running, Failed),
        (Running, Timeout),
        (Running, Expired),
        // 超时与兜底
        (Timeout, Running),
        (Timeout, Done),
        (Timeout, DownloadFailed),
        (Timeout, NoArtifact),
        (Timeout, Failed),
        (Timeout, Unresolved),
        (Timeout, Expired),
        (Unresolved, Running),
        (Unresolved, Done),
        (Unresolved, DownloadFailed),
        (Unresolved, NoArtifact),
        (Unresolved, Failed),
        (Unresolved, Expired),
        // 补下载
        (DownloadFailed, Done),
        // 重试
        (Failed, Pending),
        (Expired, Pending),
        (NoArtifact, Pending),
    ];
    LEGAL.contains(&(from, to))
}
```

- `can_edit` = 待发；`can_delete` = 所有状态单条可删。
- 有片（`Done` 且 `files_present`）：播放 / 打开文件夹 / 载入编辑区 / 存素材库。
- 没片（`Done` / `DownloadFailed` / `NoArtifact` / `Failed` / `Expired` 且本地文件不在）：下载 / 重试 / 标记为丢失；`can_download` 还要有 `task_id`，重试不需要。
- 运行中（`Running` / `Timeout` / `Unresolved` / `Submitting` / `Pending`）不提供下载和重试，避免重复提交。

**`can_transition` 是白名单** —— 不在表里的迁移一律拒绝。`write()` 落盘前查一次，非法迁移返回 `Problem::internal`。

`Done` 是终态，除了删除没有出边。

**注意 `(Submitting, Pending)` 出现两次**（可重试失败 + worker panic 回退），语义不同但目标状态相同 —— 白名单只关心「能不能到」，不关心为什么。

| wire | label | 占槽 | 终态 | job | 优先 |
|---|---|---|---|---|---|
| `draft` | 待发 | 否 | 否 | — | — |
| `pending` | 排队中 | 否 | 否 | `Submit` | 2 |
| `submitting` | 提交中 | **是** | 否 | — | 99 |
| `running` | 生成中 | **是** | 否 | `Recheck` | 1 |
| `timeout` | 超时 | **是** | 否 | `Recheck` | 0 |
| `unresolved` | 未解决 | 否 | 否 | `RecheckFinal` | 3 |
| `download_failed` | 下载失败 | 否 | 否 | `Redownload` | 4 |
| `done` | 已完成 | 否 | **是** | — | 99 |
| `no_artifact` | 无产物 | 否 | **是** | — | 99 |
| `failed` | 失败 | 否 | **是** | — | 99 |
| `expired` | 已失效 | 否 | **是** | — | 99 |

**动作不进状态表。** `actions(record, files_present, now)` 从事实算：本地文件在不在、有没有 `task_id`、是不是终态。状态表只回答「这条记录现在是什么」，不回答「用户能点什么」。

**动作只有一个计算点**：`app::view::actions(record, output_dir, now)` 自己 stat 后转交 `domain::status::actions`。`view()` 输出 `actions` 走它（用已算出的 present，不二次 stat），`Service` 的写命令复核也走它。`app` / `commands` 里不许出现 `can_*` 的组合判断 —— 拼法一分叉，`can_play` 就会在界面为真、在命令里为假。

**单条删除按 `holds_slot` 拦。** `submitting / running / timeout` 占着并发位：删掉记录会让 `slots_in_use` 立刻少一格，而上游那条还在跑、还在扣点，实际并发超过设定值。所以 `can_delete = !holds_slot`，单删与 P5 批量用同一个判据。`running` 不是唯一要拦的——`submitting` 阶段 `task_id` 还没落盘，删了连凭据都不剩；`timeout` 上游仍在跑且 `job = Recheck` 在跟进。

`match` 穷尽 —— 加状态编译器直接报错。

### 2.5 槽位：从状态派生，无信号量

```rust
fn slots_in_use(records: &[TaskRecord]) -> usize {
    records.iter().filter(|r| row(r.status).holds_slot).count()
}
```

**不维护计数器，也不用信号量。**

调度循环每轮读一次当前并发配置：

```rust
loop {
    let snapshot = SNAPSHOT.load();          // Arc clone，锁只持有一瞬
    if slots_in_use(&snapshot) < config.concurrency {
        // 取下一个可跑的任务
    } else {
        // 等事件
    }
}
```

**改并发数立刻生效**，因为每轮都重新读配置和重新数槽位。

不需要 `add_permits` 那套 —— 那个用 `available_permits()` 当总许可，5 条在跑时改成 7 会变成 12，改成 2 又降不下来。

`Timeout` 仍占槽：服务端还在跑，放走它就会超额。

### 2.6 记录

```rust
pub struct TaskRecord {
    pub schema_version: u32,             // 持久形状版本；缺省按 1 读，新记录写 1
    pub id: String,                      // 8 位短码，永不变
    pub batch_id: Option<String>,        // 发布时才有
    pub task_id: Option<String>,         // 上游 19 位，提交成功才有
    pub status: TaskStatus,
    pub seq: Option<u32>,                // draft 的排序号

    pub prompt: String,
    pub model: String,                   // code，不是 api_code
    pub resolution: String,
    pub ratio: Option<String>,           // 新记录恒 Some；None 仅兼容旧记录
    pub duration: u32,
    pub voice: bool,
    pub images: Vec<Spec>,

    pub files: Vec<FileEntry>,
    pub files_missing: bool,
    pub relocated_from: Option<String>,  // 相对 output_dir 的旧路径
    pub lost: bool,

    pub error: Option<Problem>,
    pub attempts: Vec<Attempt>,          // 每次提交尝试
    pub attempt_count: u32,              // 网络类失败次数
    pub upload_attempts: u32,
    pub download_attempts: u32,
    pub timeout_count: u32,
    pub busy_retries: u32,
    pub gone_count: u32,             // 连续「上游明确说不存在」的次数
    pub ready_at: u64,

    pub snapshot: Option<TaskSnapshot>,  // draft 为 None；入队时 Some

    pub created_at: u64,
    pub submitted_at: Option<u64>,
    pub state_since_wall: u64,
    #[serde(skip)] pub state_since_mono: Option<u64>,
    pub updated_at: u64,
}
```

**没有 `deleted` 字段。** 删除就是删文件 —— 见 §5.7。

**持久形状严格解析。** `TaskRecord` / `TaskSnapshot` / `Attempt` / `FileEntry` / `Problem` / `Spec` / `Source` 全部 `deny_unknown_fields`：v1 遇到未知字段是错误，进 `LoadReport.skipped`（原因 `unknown_field`），不静默忽略、不补默认、不改文件。新增、改名或删除任何持久字段，都必须同一提交 bump `CURRENT_SCHEMA_VERSION`；不支持的版本（`0` 或高于当前）先由探针判 `unsupported_schema` 拒掉，不落进 v1 的严格解析。

```rust
pub struct FileEntry {
    pub path: String,        // 相对 output_dir，如 2026-12-01/a3f9c1e2.mp4
    pub name: String,        // 显示名，如 镜头推进_a3f9c1e2.mp4
    pub bytes: u64,
}

pub struct Attempt {
    pub at: u64,
    pub task_id: Option<String>,
    pub status: AttemptStatus,
    pub error: Option<Problem>,
    pub points: Option<u32>,     // 只有真正建单成功才有
}

pub enum AttemptStatus { Submitting, Accepted, Failed }
```

`path` **相对 `output_dir`，不相对工作区** —— 输出目录能改到 `E:/videos`，存相对工作区的路径会拼出 `E:/videos/output/...`，多一层。

`dateSubdir` 关掉时 `path` 是 `a3f9c1e2.mp4`。`output_dir` 由 `resolve_output(root, &config.output_dir)` 得到，拼接永远 `output_dir.join(path)` 一次。

### 2.7 每个状态的不变量

`TaskRecord` 是扁平结构，11 个状态共用一套字段 —— 编译器不管你。所以给每个状态一条不变量。

| 状态 | 不变量 |
|---|---|
| `draft` | `task_id == null`、`batch_id == null`、`seq.is_some()` |
| `pending` | `task_id == null`、`seq == null` |
| `submitting` | `task_id == null` |
| `running` | `task_id.is_some()` |
| `timeout` | `task_id.is_some()`、`timeout_count >= 1` |
| `unresolved` | `task_id.is_some()` |
| `download_failed` | `task_id.is_some()` |
| `done` | `files` 非空（除非 `lost`） |
| `no_artifact` | `files` 为空 |
| `failed` | 无 |
| `expired` | `task_id.is_some()` |

`snapshot` 是额外不变量：**所有状态都必须有 `snapshot`**（P1 起；v1 语义收紧，旧 `snapshot: None` 的 draft 按 `invariant` 跳过，不迁移）。

```rust
fn check_invariants(r: &TaskRecord, now: u64) -> Result<(), Problem> {
    let err = |m: &str| Err(Problem::internal_at(now, m));
    if r.snapshot.is_none() {
        return err("记录必须有 snapshot");
    }
    match r.status {
        Draft => {
            if r.task_id.is_some() { return err("draft 不该有 task_id"); }
            if r.batch_id.is_some() { return err("draft 不该有 batch_id"); }
            if r.seq.is_none() { return err("draft 必须有 seq"); }
        }
        Pending => {
            if r.task_id.is_some() { return err("pending 不该有 task_id"); }
            if r.seq.is_some() { return err("pending 不该有 seq"); }
        }
        Submitting => {
            if r.task_id.is_some() { return err("submitting 不该有 task_id"); }
        }
        Running | Unresolved | DownloadFailed => {
            if r.task_id.is_none() { return err("该状态必须有 task_id"); }
        }
        Timeout => {
            if r.task_id.is_none() { return err("timeout 必须有 task_id"); }
            if r.timeout_count < 1 { return err("timeout 的 timeout_count 必须 >= 1"); }
        }
        Expired => {
            if r.task_id.is_none() { return err("expired 必须有 task_id"); }
        }
        Done => {
            if r.files.is_empty() && !r.lost { return err("done 必须有产物"); }
        }
        NoArtifact => {
            if !r.files.is_empty() { return err("no_artifact 不该有产物"); }
        }
        Failed => {}
    }
    // 记录自洽（与状态无关）
    if u64::from(r.attempt_count) > r.attempts.len() as u64 {
        return err("attempt_count 不能大于 attempts 长度");
    }
    if r.created_at > r.updated_at { return err("created_at 不能晚于 updated_at"); }
    if r.state_since_wall > r.updated_at { return err("state_since_wall 不能晚于 updated_at"); }
    Ok(())
}
```

**记录自洽**（与状态无关，每个状态都查）：

| 规则 | 为什么 |
|---|---|
| `attempt_count <= attempts.len()` | 调度按 `attempt_count` 判上限，账本按 `attempts` 求和。**不是相等**：上传失败 / `AuthFailed` / `Hard` / `Concurrency` / `RateLimit` 只追加 `attempts`，只有 `Transient` 增加 `attempt_count`；重试还会重置 `attempt_count` 而保留 `attempts` |
| `created_at <= updated_at` | 倒挂会让「已持续」为负或巨大 |
| `state_since_wall <= updated_at` | 同上；`state_since_mono` 不落盘，重启后由 wall 兜底 |

`Failed => error` **不是**不变量：TECH / PRD 没有这条契约，从实现反推的期望不进 `check_invariants`。要加先在 PRD 或 TECH 写清。

| 时机 | 不通过 |
|---|---|
| `write()` 落盘前 | **拒绝写入**（不改文件、不改快照、不发事件） |
| 启动扫描 / 运行期重读 | 进 `LoadReport.skipped`（`invariant`），记日志，**不阻断启动**（旧版本写的记录可能不符合新规则） |

### 2.8 配置与快照

```rust
pub struct Config {
    // 全局参数：改完立刻生效
    pub concurrency: usize,          // 1–10
    pub submit_interval_ms: u64,     // 0–600000

    // 快照参数：入队时写进记录
    pub task_timeout_min: u32,       // 1–60
    pub max_timeouts: u32,           // 1–10
    pub poll_interval_sec: u32,      // 10–120
    pub max_attempts: u32,           // 0–10
    pub max_busy_retries: u32,       // 默认 1000；P3 未消费，见 TD-03-14
    pub download_retries: u32,       // 默认 3

    pub rate_limit_alert_hours: u32, // 默认 6

    pub models: Vec<String>,         // 模型白名单
    pub defaults: Defaults,

    // 输出
    pub output_dir: String,          // 默认 "output"
    pub previous_output_dir: Option<String>,
    pub date_subdir: bool,
    pub name_format: NameFormat,
    pub name_template: Option<String>,

    // 界面
    pub clear_editor_after_queue: bool,
    pub confirm_before_publish: bool,
    pub confirm_preset_overwrite: bool,
    pub confirm_delete_running: bool,
    pub notify_on_finish: bool,
    pub sound_on_finish: SoundOnFinish,

    pub last_notified_batch: Option<String>,   // 通知去重
}

pub enum NameFormat { SummaryId, IdOnly, Custom }

pub enum SoundOnFinish {
    Off,                       // 关
    SystemDefault,             // 系统默认
    Custom { path: String },   // 自定义文件
}

/// P0 的唯一配置持有者：`load` / `get` / `save` / `reload`。
pub struct ConfigStore {
    path: PathBuf,
    inner: RwLock<Arc<Config>>,
}

// inner 的 read/write 中毒用 unwrap_or_else(|e| e.into_inner())，不能永久拒绝配置读写。

/// 新建一条时编辑区的初始值，取值与 PRD §16「默认参数」一致。
pub struct Defaults {
    pub model: String,              // 模型 code，如 "GEMINI_OMNI_FLASH_1_1"
    pub resolution: String,         // 如 "720P"
    pub ratio: String,              // 始终有值，默认 9:16
    pub duration: u32,              // 秒
}

pub struct TaskSnapshot {
    pub task_timeout_min: u32,
    pub max_timeouts: u32,
    pub poll_interval_sec: u32,
    pub max_attempts: u32,
    pub max_busy_retries: u32,
    pub download_retries: u32,
    pub concurrency: usize,          // 只记录，不生效
    pub taken_at: u64,
}

impl TaskSnapshot {
    /// 唯一转换入口。只在入队时调用。
    pub fn from(config: &Config, now: u64) -> Self { ... }
}
```

**P0 的 `Config` / `Defaults` 反序列化同时用 `#[serde(default)]` + `#[serde(deny_unknown_fields)]`：** 缺字段走默认，拼错键（如 `concurreny`）报错，不静默落回默认。

**两类参数的边界：**

| 类别 | 参数 | 生效方式 |
|---|---|---|
| 全局 | `concurrency`、`submit_interval_ms` | 改完立刻生效，所有任务共享 |
| 快照 | 其余六个 | 入队时写进记录，之后只认自己那份 |

**为什么快照：** 你改「单条超时 20 分钟 → 5 分钟」，如果立刻对所有任务生效，已经在跑 12 分钟的那几条会当场被判超时 —— 而它们已经扣过钱了。

`concurrency` 记进快照只为排查时知道「这条跑的时候并发是几」，**不参与调度**。

### 2.9 素材、输入、计划

```rust
pub struct Spec {
    pub source: Source,
    pub kind: MediaKind,
    pub size_at_admit: Option<u64>,   // 入队时的大小，上传前比对
}

pub enum Source { Local(PathBuf), Url(String) }
pub enum MediaKind { Image, Video, Audio }

pub struct Wish {
    pub images: Vec<Spec>,
    pub model: Option<String>,
    pub resolution: Option<String>,
    pub ratio: Ratio,
    pub duration: Option<u32>,
    pub prompt: Option<String>,
    pub voice: Option<bool>,        // None = 用户没动过
}

/// 两态：没选 / 具体值；所有模型都支持比例，没选按 9:16
pub enum Ratio { NotChosen, Value(String) }

pub struct Plan {
    pub model: Model,
    pub resolution: String,
    pub duration: u32,
    pub prompt: String,
    pub ratio: String,              // 始终有值，默认 9:16
    pub voice: bool,
}
```

**`Wish.ratio` 两态，`Plan.ratio` 始终是具体字符串。** 所有模型都支持比例：`NotChosen` 取 `9:16`，不在列表就取第一个支持值；`Value` 不在列表才是 `Problem::invalid`。

**`Wish.voice: Option<bool>`，`Plan.voice: bool`。** 不变量：`model.has_voice == false` 时 `plan.voice` 必须 `false`。

**`Plan` 不带价格、不带素材。** 价格只在 `price(plan, catalog, now)` 算；素材由 `admit` 产出，`enqueue` 直接写 `DraftInput.images`，P2 `preflight` 读 `TaskRecord.images`。同一批图片只有一个形状，不再让 `Plan.images` 持有 admit 之前的副本。


### 2.10 错误

**全程序只有一种错误形状。**

```rust
pub struct Problem {
    pub kind: ProblemKind,
    pub message: String,            // 人话，直接显示
    pub detail: Option<String>,     // 上游原文 / HTTP 状态码 / 具体数字
    pub retryable: bool,
    pub field: Option<String>,      // 哪个字段
    pub allowed: Vec<String>,       // 可选值
    pub alternatives: Vec<String>,  // 兼容字段：当前无生产者，恒为空；界面不读不展示
    pub subject: Option<Subject>,   // 这条错误是「谁」的
    pub at: u64,                    // 毫秒
}

pub enum ProblemKind {
    Invalid, Missing, NotFound, TooLarge,               // 输入
    Network, Upstream5xx, Upstream4xx, Auth,            // 网络
    ContentReview, NoArtifact, Expired,                // 上游语义
    Upload, Download, Verify, Storage,                  // 本地
    Internal, Unknown,
}

/// 错误指向的对象。不同边界有不同坐标系。
pub enum Subject {
    Task(String),           // 按 id
    RequestIndex(usize),    // /tasks 的请求体数组下标
    DraftOrder(usize),      // 界面的待发顺序
    SpecIndex(usize),       // 素材槽位置
}
```

**`allowed` 不是装饰** —— 界面要渲染成：

```
Seedance 2.0 mini 不支持分辨率 4K
  可选：480P / 720P / 1080P
```

`alternatives` 只作为 P0 持久形状的兼容字段保留：P1/P2 不产生，界面不读、不渲染，脚本也不得依赖。对应债务 `TD-01-1`。

**`subject` 解决「index 相对谁」** —— 之前一个 `usize` 在三个边界有三种含义。

**`kind` 是落盘字段**，重启后还能「按类处理」：`retryable: true` 才显示重试按钮，`kind: ContentReview` 显示「改提示词」。

**`Problem::internal_at(now, message)`** 是领域内部错误构造：`at = now`，不读全局钟、不填 0；调用方把 `Clock.wall_ms()` 传进来。

**文案在构造时写死，不在界面层拼。** 校验错误的 `message` 由 `validate` 生成（它知道模型名和允许值），网络错误的由 `task` 生成（它知道状态码）。

两个内部错误分支都能转成 `Problem`：

```rust
pub struct Invalid(pub Vec<Problem>);           // plan() 失败，带全部问题
pub enum PauseReason { AuthFailed(Problem), StorageFailure(Problem), UserRequested }
```

### 2.11 模型与定价

```rust
pub struct Model {
    pub code: String,              // SEED_MINI
    pub api_code: String,          // doubao-seedance-2-0-mini
    pub name: String,              // Seedance 2.0 mini
    pub resolutions: Vec<String>,
    pub ratios: Vec<String>,       // 必填、非空
    pub durations: Vec<u32>,
    pub max_images: u32,           // 0 = 不支持参考图
    pub has_voice: bool,
    pub pricing: Pricing,
}

pub enum ModelEntry {
    Available(Model),
    Unavailable { code: String, reason: String }, // reason 可直接显示
}

pub struct Catalog {
    pub entries: Vec<ModelEntry>,  // 按白名单顺序，一个 code 一条
    pub fetched_at: u64,
}
```

**不维护 `skipped` / `missing` / `maintenance` 三份清单**：一个 code 一条 `ModelEntry`，不可用时 `reason` 直接说明「维护中 / 上游未提供 / 字段不完整 / 价格结构无法识别」。P4 只显示，不再映射。

**白名单固定 4 个模型**（`config.models`），目录仍会拉 13 个，但只加载这 4 个：

| code | api_code | 图 | 语音 | 分辨率 | 比例 | 时长 |
|---|---|---|---|---|---|---|
| `SEED_MINI` | `doubao-seedance-2-0-mini` | 9 | 是 | 480P / 720P / 1080P | 9:16 / 16:9 / 1:1 / 4:3 / 3:4 / 21:9 | 5 / 10 / 15 |
| `SEED_V25` | `doubao-seedance-2-5` | 30 | 是 | 480P / 720P / 1080P | 同上 | 5 / 10 / 15 / 20 / 25 / 30 |
| `SEED` | `doubao-seedance-2-0` | 9 | 是 | 480P / 720P / 1080P | 同上 | 5 / 10 / 15 |
| `GEMINI_OMNI_FLASH_1_1` | `LF_OM_1_1_FLASH` | 10 | 否 | 720P / 1080P / 4K | 16:9 / 9:16 | 5 / 10 / 15 |

**上游接口支持参考视频 / 参考音频，本期不暴露，模型不建模。** `admit` 只校验图片；150 MB 的字节上限仍然独立生效。

#### 定价三个类型

上游的 `pricing` 有三种长相，**加载时解析成枚举，之后只 `match`**：

```rust
pub enum Pricing {
    Flat(BTreeMap<String, u32>),                       // ② 分辨率 → 单价
    ByVoice {                                          // ③ 语音 → 分辨率 → 时长
        voice: BTreeMap<String, BTreeMap<u32, u32>>,
        no_voice: BTreeMap<String, BTreeMap<u32, u32>>,
    },
    ByDuration(BTreeMap<String, BTreeMap<u32, u32>>),  // ① 分辨率 → 时长
}

impl Pricing {
    /// 只做形状解析；查价只在 `price(plan, catalog, now)` 一处。
    pub fn from_json(value: &Value) -> Option<Self>;
}

pub fn price(plan: &Plan, catalog: &Catalog, now: u64) -> Result<u32, Vec<Problem>>;
```

**不猜形状。** 旧写法「先查分辨率、查不到再查 voice」会让形状 ② 缺某个分辨率时被误判成形状 ③，`None` 同时表示「没这个价」和「看不懂结构」。

解析失败在加载时就报 —— 之后 `None` 只剩「没这个价」一个含义。

内置白名单 4 个模型当前都是 `ByDuration`，但 `Pricing` **三种解析都要保留** —— 目录里不在白名单的模型仍可能返回另外两种形状，解析器不能按白名单收窄。

### 2.12 批次与快照

```rust
/// 从记录派生，不单独存。
pub struct Batch {
    pub id: String,
    pub created_at: u64,
    pub total: u32,
    pub terminal: u32,
    pub failed: u32,
}

impl Batch {
    pub fn finished(&self) -> bool { self.terminal == self.total }
}

pub struct QueueSnapshot {
    pub total: u32,        // 不含 draft
    pub running: u32,      // holds_slot
    pub queued: u32,       // pending
    pub finished: u32,     // 非在跑非排队（含失败 / 未解决 / 下载失败）
    pub spent_total: u32,  // 所有 attempts[].points 求和
    pub ready: bool,       // 启动扫描完成没
}
```

**`Batch` 从记录派生**，不单独存文件。通知去重用 `config.last_notified_batch` —— 一个字段够。

**`spent_total` 是 PRD「已花约」的数据来源** —— 所有尝试的点数之和，不是「最后一次」。

### 2.13 预设

```rust
pub struct Preset {
    pub id: String,
    pub name: Option<String>,      // None = 未命名，界面用正文首行前 16 字兜底
    pub text: String,              // 非空
    pub assets: Vec<PresetAsset>,
}

pub struct PresetAsset {
    pub file: String,              // 相对 data/presets/ 的路径：<预设 id>/<序号>.<扩展名>
    pub kind: MediaKind,                // Image | Video | Audio
}
```

`manifest.json` 就是 `Vec<Preset>`。`assets` 的顺序就是素材槽的顺序。

**每个预设一个子目录**（`data/presets/<id>/`）：删除预设时整目录删，不用靠文件名前缀猜归属。素材是**副本**，库里原图删了不影响预设。

**显示名由 Rust 给**：`PresetView.displayName` = 名字 → 正文首行前 16 个**字符** → 「未命名」。前端只渲染，不截字（与 `statusLabel` 同口径）。

**视图（`list_presets`）**：每条 `images[]` 给 `{ file, present, absPath }` —— `present` 与 `absPath` 来自同一个 `asset_path`；卡片缩略图直接用第一个 `present` 的 `absPath`（`data/presets` 已在 asset scope 里），不再另生成一份缩略图。编辑态打开时用 `apply_preset` 拿回 `specs` 预填素材，前端不再传 `images: []`。

**保存是「暂存目录 + 换名」，不是「先删后写」**（编辑态的素材源就是旧 `<id>/` 里的副本，顺序反了就是删源再复制）：

1. 复制到 `<id>.tmp-<短码>/`；
2. 全部校验通过（素材重验走 `admit::inspect`，不信任前端传的 `sizeAtAdmit`）；
3. 删旧 `<id>/` → `fs::rename(tmp, <id>)`（Windows 上 `rename` 不能覆盖已存在目录，所以这一步不原子）；
4. 最后写 manifest（原子写）。

任何一步失败只删 `tmp`，不碰 `<id>/`。第 3 步「旧目录已删、tmp 未改名」之间断电，`load` 会收养 `<id>.tmp-*`（`<id>` 不存在就改名回去，存在就删临时目录），所以最多回到「已完成的旧版本」。`manifest.json` 写失败（第 4 步）是已知残余窗口：素材已换成新目录、清单仍是旧的，表现为「缺 N 个素材」；重存一次即恢复。

### 2.13.1 素材库与预设的异常边界

这两个都是「用户能在文件管理器里随便动」的目录 —— 所以文件损坏、被删、被改名是**常态**，不是异常。

**总原则：坏一个不影响其他。** 单个文件坏了就跳过它并标记，不阻断面板打开、不阻断程序启动。

#### 一、素材库

**库 = 目录本身，不建索引。** 每次打开重扫，所以「文件被删」不需要特殊处理 —— 下次扫就没了。

| 情况 | 表现 |
|---|---|
| 文件正常 | 缩略图 |
| 图片损坏（解不出） | 灰底 + 破图图标 + 文件名 |
| 视频解不出首帧 | 通用视频占位图（同 §8.1） |
| 音频无法读时长 | 波形图标 + 文件名（不显示时长） |
| 文件是 0 字节 | 灰底 + 「空文件」 |
| 扩展名认识但内容是别的东西 | 按魔数判，不符就归「损坏」 |

**缩略图生成失败不抛错，返回 `None`：**

```rust
fn thumb_for(path: &Path) -> Option<PathBuf> {
    // 图片：直接缩放
    // 视频：MF / AVFoundation 取首帧
    // 任何一步失败 ⇒ None
    None
}
```

界面：

```rust
match thumb_for(&path) {
    Some(t) => img(t),
    None => placeholder(kind_of(&path)),   // 按类型给占位图
}
```

**不给「重新生成」按钮** —— 缩略图是按需生成的，下次打开会自动重试。给按钮等于让用户手动修一个他自己修不了的东西。

**点损坏的文件会怎样：**

| 操作 | 结果 |
|---|---|
| 加进素材槽 | `admit()` 拦下，`Problem::invalid("这张图损坏了")` |
| 删除 | 正常删（文件系统操作，不需要解码） |

**素材库面板永远能打开** —— 扫目录失败（权限、盘掉线）才提示：

```
素材库读不出来：拒绝访问 D:/link-video/data/library
[重试]
```

不给「打开目录」：程序里「打开」类命令已有多条，再加一条就是第 N 条路径（记 `TD-P5-3`，P6 与帮助菜单一起收成一条）。

#### 二、预设

`manifest.json` 是**整表一个 JSON**，坏了就是整份坏 —— 和素材库（每文件独立）不同。

##### `manifest.json` 解析失败

```
① 不覆盖原文件
② 备份成 manifest.json.broken-<时间戳>
③ 用空列表启动（预设列表为空）
④ 界面提示一次：
   ⚠️ 预设清单损坏，已备份到 manifest.json.broken-20261201-041233
      预设列表暂时是空的，可以从备份文件里手工恢复
      [打开备份文件]  [知道了]
```

**不阻断启动** —— 预设是锦上添花，不该让程序打不开。

**不静默用空列表** —— 用户会以为预设全丢了。

##### 单条预设结构不对

`manifest.json` 能解析成 JSON，但某条缺字段（比如没有 `text`）：

```rust
fn load_presets(path: &Path) -> PresetsLoad {
    let raw: Vec<Value> = serde_json::from_str(&text)?;
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    for (i, v) in raw.iter().enumerate() {
        match parse_preset(v) {
            Ok(p) => ok.push(p),
            Err(e) => bad.push(BadPreset { index: i, reason: e }),
        }
    }
    PresetsLoad { presets: ok, bad }
}
```

| 情况 | 处理 |
|---|---|
| 单条缺字段 | **跳过这条**，其余照常加载 |
| `bad` 非空 | 界面顶部提示「有 2 条预设读不出来」，可展开看是哪几条 |

**坏的条目在保存时会被丢掉** —— 用户下次保存预设时，`manifest.json` 只写好的那些。所以提示里要说清「坏的那 2 条会在下次保存时消失，需要的话先手工备份」。

##### 预设引用的素材文件被删

`PresetAsset.file` 是 `data/presets/` 下的文件名。文件被删了：

| 位置 | 表现 |
|---|---|
| 预设列表卡片 | 缩略图位置显示破图占位，卡片**仍可点** |
| 点开取用 | 缺的素材**跳过并提示**，其余照常填进编辑区 |
| 保存这条预设 | 缺的素材自动从 `assets` 移除（下次保存后就不再引用它） |

点开取用时：

```
这条预设里的 1 个素材已丢失（a.jpg），已跳过
其余内容已填进编辑区
[知道了]
```

**不整条拒绝** —— 用户想要的是提示词，素材丢了不该连提示词都用不了。

**为什么不整条拒绝：** 预设的核心价值是提示词文本。素材是附加的。因为一张图丢了就拒绝整个预设，等于把小问题放大成大问题。

##### 预设保存失败

| 情况 | 处理 |
|---|---|
| 磁盘满 | `Problem::storage`，弹「保存失败：磁盘空间不足」，**原清单不动** |
| 目录不可写 | 同上 |
| 写入中途崩 | 原子写保证（`write_atomic_durable`）—— 要么旧清单、要么新清单，不会半截 |

#### 三、两者的边界对比

| 维度 | 素材库 | 预设 |
|---|---|---|
| 存储形态 | 目录，每文件独立 | 单个 `manifest.json` |
| 坏一个文件 | 跳过那个，其余正常 | — |
| 清单坏了 | 不存在清单 | 备份 + 空列表 + 提示 |
| 文件被删 | 下次扫就没了，不需要处理 | 卡片标破图，取用时跳过 |
| 能否阻断启动 | 不能 | 不能 |

**共同原则：用户能在文件管理器里动的东西，程序必须假设它会坏。**

---

### 2.14 存储

```rust
pub mod paths {
    pub fn root() -> &Path;
    pub fn task(root: &Path, id: &str) -> PathBuf;       // logs/<id>.json
    pub fn config(root: &Path) -> PathBuf;               // data/config.json
    pub fn env(root: &Path) -> PathBuf;                  // data/.env
    pub fn library(root: &Path) -> PathBuf;              // data/library/
    pub fn presets(root: &Path) -> PathBuf;              // data/presets/
    pub fn thumbs(root: &Path) -> PathBuf;               // data/cache/thumbs/
    pub fn catalog_cache(root: &Path) -> PathBuf;        // data/cache/catalog.json
    pub fn log(root: &Path) -> PathBuf;                  // logs/run.log
    pub fn token(root: &Path) -> PathBuf;                // data/http-token
}

/// 输出目录的唯一解析入口。
/// `dir` 是绝对路径就直接用；相对路径相对工作区根目录。
/// 默认 `config.output_dir == "output"` ⇒ `<root>/output`，不会拼成 `output/output`。
pub fn resolve_output(root: &Path, dir: &str) -> PathBuf {
    let p = Path::new(dir);
    if p.is_absolute() { p.to_path_buf() } else { root.join(p) }
}

pub fn load_one(root: &Path, id: &str) -> Result<TaskRecord, Problem>;

/// 启动装载：一次遍历产出好记录、跳过清单与水位；只出报告，不写日志。
pub(crate) fn load_boot(root: &Path, now: u64) -> Result<BootLoad, Problem>;  // BootLoad { report, index }
/// 运行期重读：只返回报告，不携带也不改写启动水位，不写日志。
fn load_report(root: &Path, now: u64) -> Result<LoadReport, Problem>;         // LoadReport { records, skipped }
```

装载器是唯一过滤点：`load_boot` / `load_report` 共用同一次遍历与同一个 `parse_record`；`load_one` 与写门共用同一个 `parse_record`，但失败返回 `Problem`、不返回半份记录。坏文件、坏 JSON、未知字段、不支持的版本（`0` 或高于当前）、违反不变量一律进 `LoadReport.skipped`（`read_failed` / `parse_failed` / `unknown_field` / `unsupported_schema` / `invariant`），文件留在原路径。**日志只在启动处写一次**：`startup` 调 `records::log_skipped(&log, &report.skipped)` 逐条写 `run.log`；`AppState::load_all` 只返回报告，避免运行期重读把同一批跳过记录反复灌进日志。`AppState::new` 只接收已过滤记录与 `BootIndex`，不再二次过滤。记录顺序固定 `(created_at ASC, seq ASC [None 在后], id ASC)`，不依赖目录枚举。`load_one` 入口先 `is_valid_id`，不拼 `../`。
pub fn load_config(root: &Path) -> Result<Config, Problem>;
```

**输出目录不进 `paths`** —— 它有配置覆盖，必须走 `resolve_output(root, &config.output_dir)`。`publish` / `view` / `download` / `.part` 清理 / 旧目录查找都只走这一个函数，不许各自 `paths::output(root).join(...)`。

**四个数据目录的拼法在 `adapters::root`**：`library(root)` / `presets(root)` / `thumbs(root)` / `paste(root)`（P5 起；此前因为只有一个消费者没建）。配置文件路径仍是 `app/config.rs` 的私有 `config_path`，目录缓存路径仍是 `app/catalog.rs` 的私有 `catalog_cache`。

**别处不许 `format!("logs/{id}.json")`** —— 路径拼错编译器不管。

### 2.15 校验

```rust
/// 素材准入。查：存在、扩展名 + 魔数、单文件大小、参考图上限、合计 ≤ 150 MB。
/// 扩展名白名单：图 jpg/jpeg/png/webp；扩展名与魔数必须指向同一格式。
/// 唯一读文件系统的校验入口，在 `app/admit.rs`；`domain` 不碰 fs。
pub fn admit(images: &[Spec], model: &Model, now: u64) -> Result<Vec<Spec>, Vec<Problem>>;

/// 参数校验。不算价。collect 收集全部问题，从不提前返回。
pub fn collect(model: &Model, wish: &Wish, now: u64) -> Vec<Problem>;
/// 只在 collect 为空时返回 Plan；失败带全部 Problem，不用第二套错误类型。
pub fn plan(model: &Model, wish: &Wish, now: u64) -> Result<Plan, Vec<Problem>>;

/// 算价。唯一一处；用当前目录，不用 Plan 里的模型快照。
pub fn price(plan: &Plan, catalog: &Catalog, now: u64) -> Result<u32, Vec<Problem>>;

/// 花钱前的唯一闸门。GUI 的「发布」和 /tasks 都调它。
/// P2 只做 ③④⑤；参数与语音已由 `prepare` 的 `admit + plan` 做过。
pub fn preflight(
    inputs: &[DraftInput],
    catalog: &Catalog,
    output_dir: &Path,
    base: Subject,
    now: u64,
) -> Result<(), Vec<Problem>>;
```

`base` 只取变体：`Subject::RequestIndex(_)` / `Subject::DraftOrder(_)`；实际下标由输入位置重写，
传其他变体是调用方错误。`preflight` 三步全过才返回 `Ok(())`：

| # | 检查 |
|---|---|
| ① | 算得出价（`price()`，唯一一处） |
| ② | 素材文件都存在（`DraftInput.images` 的 `Local` 路径） |
| ③ | 单条素材合计 ≤ 150 MB；磁盘余量 P2 不做（记债） |

`collect` **收集全部问题，不是第一条就停**。它把分辨率 / 比例 / 时长错误一起返回。

`plan` 只在 `collect` 为空时返回 `Plan`，否则返回 `Err(Vec<Problem>)` —— 一次把全部问题交给调用方，不新增 `Invalid` 包装。

`preflight` 的三步也要跑完再汇总：某条素材文件不存在，不应让同一条的价格错误被吞掉。素材检查读 `DraftInput.images`（`prepare` 已补 `size_at_admit`），不从 `Plan` 取；`Plan` 只放提交参数。参数合法性在 `prepare` 里已由 `admit + plan` 一次报全，`preflight` 不重复跑。

**`admit` 收 `now`** —— 它产出带 `Problem.at` 的错误；但读盘仍只在 `app` 层，`domain` 不碰 fs。

**`collect` 不算价** —— 之前 `collect(check_price)` 和 `plan()` 各算一次，同一件事算两遍。

### 2.16 读出口

```rust
pub fn view(
    record: &TaskRecord,
    catalog: &Catalog,
    output_dir: &Path,
) -> Result<serde_json::Value, Problem>;
```

**三个参数够了，不需要 `config`。** `output_dir` 由调用方用 `resolve_output(root, &config.output_dir)` 解析好后传入；`view()` 自己不再拼目录。

`files[].name` 直接用 `FileEntry.name`（下载改名时写入，之后不变），**不在 view 里重算**。

| 重算显示名 | 用存好的 |
|---|---|
| 用户改了 `nameFormat`，所有历史任务的显示名都变 | 历史记录保持当时的名字 |
| 每次 view 都要查 config + 算摘要 | 零成本 |
| 磁盘文件名和界面显示可能不一致 | 一致 |

```json
{
  "viewVersion": 1,
  "id": "a3f9c1e2",
  "batchId": "b7d21f04",
  "status": "running",
  "statusLabel": "生成中",
  "stage": "running",
  "prompt": "商品展示，镜头缓慢推进",
  "model": "SEED_MINI",
  "modelName": "Seedance 2.0 mini",
  "resolution": "480P",
  "ratio": "9:16",
  "duration": 5,
  "voice": false,
  "images": [{ "source": { "type": "local", "path": "D:/a.jpg" }, "kind": "image", "sizeAtAdmit": null }],
  "files": [
    { "path": "2026-12-01/a3f9c1e2.mp4", "name": "镜头推进_a3f9c1e2.mp4",
      "bytes": 2025074, "present": true, "absPath": "D:/output/2026-12-01/a3f9c1e2.mp4" }
  ],
  "filesMissing": false,
  "lost": false,
  "unitCost": 35,
  "spent": 70,
  "error": null,
  "attemptCount": 0,
  "downloadAttempts": 0,
  "createdAt": 1796096891000,
  "submittedAt": 1796096891000,
  "stateSinceWall": 1796096942000
}
```

派生字段只有四个：`statusLabel`（查表）、`stage`（查 `StatusRow.stage` 那一列）、`modelName`（查 catalog）、`files[].present` / `files[].absPath`（同一次 stat，同一个 `view::present_path`）。

**`files[].name` 不是派生字段** —— 它直接取存好的 `FileEntry.name`（下载改名时写入），不在 `view()` 里按 `display_name` 重算。上面的对照表就是理由。

`unitCost` 取 `attempts` 里**最后一个 `Some(points)`**（历史价，不是当前目录价）——查询失败追加的 `None` 不能把它冲掉。
`spent` 取 `attempts` 全部 `points` 求和。

#### `present` / `absPath` 的 stat 策略

唯一入口是 `view::present_path(file, output_dir, now) -> Result<Option<PathBuf>, Problem>`：里面 `long_path(output_dir.join(file.path))` 拼一次、`metadata` 查一次，`present` 与 `absPath` 都从这一个返回值派生（`reveal_target` / `save_task_to_library` 也走它）。P2 不做 2 秒缓存（记债），每次 `view` 都 `stat`：

- `Ok(metadata)` 且是文件 ⇒ `present: true`，`absPath` 给绝对路径；
- `NotFound` ⇒ `present: false`、`absPath: null`（正常态，不报错）；
- 其他 IO 错误（权限、不是目录等）⇒ `view` 返回 `Err(Problem)`，`/state` 映射 500，不谎报丢失。

**路径是 `output_dir` 拼 `FileEntry.path` 后的完整路径，且必须过 `long_path`** —— 用相对路径 stat 会查错目录；Windows 上超过 260 字符不包前缀会假阴性（「界面能播、打开文件夹说没有产物」）。`runner` 的新下载落点（`date_subdir`）拼的是「要写到哪」，不是「既有产物在不在」，不并进这里。

`filesMissing` 由本次 `present` 派生：有任何一条 `present: false` 才是 `true`；没有产物时 `false`。`TaskRecord.files_missing` 是 v1 遗留字段，P2 起不再写、不再读；删除它要 bump `CURRENT_SCHEMA_VERSION` 并提供 v1→v2 迁移（见 `TD-03-8`）。

#### `viewVersion` 是契约版本

字段集变了就 +1。契约测试钉住字段集。

#### 为什么返回 `Value` 不是结构体

`TaskView` + `FileView` + `ErrorView` 是三个类型加一堆 `impl`。用一个函数返回 `Value`：加字段只改一处，四个消费者自动一致。

代价是编译期不检查字段名 —— **用 `viewVersion` + 契约测试兜**。

#### 导出是投影，不是 `view()`

```rust
pub fn to_export(record: &TaskRecord) -> serde_json::Value;
```

`view()` 多了 `present`/`modelName`/`statusLabel`/`unitCost`/`spent`，导出的是 `queue.jsonl` 那九个字段。**`to_export()` 的输出必须能被导入原样吃回去** —— 契约测试钉住这条。

---

## 3. 写路径

### 3.1 唯一写入口

```rust
impl AppState {
    /// 新建一条待发：id / seq 在锁内从水位分配，写成功后水位才推进，失败不推进。
    pub fn create_draft(&self, input: DraftInput) -> Result<TaskRecord, Problem>;
    /// 批量：seq 从水位连续分配，逐条落盘，结束时一次 `snapshot.merge` + 一次 `BulkChanged`；
    /// 中途失败返回 `BulkWriteError { written, problem }`，水位停在已写部分之后。
    pub fn create_drafts(&self, inputs: Vec<DraftInput>) -> Result<Vec<TaskRecord>, BulkWriteError>;
    /// 就地更新：命中快照就不读盘（未命中回退 `load_one`）→ `apply` → 写门 → 落盘 → 快照 → 事件。
    pub fn patch(&self, id: &str, patch: RecordPatch) -> Result<TaskRecord, Problem>;
    /// 删除不 load：坏 JSON 也能删；文件不存在 ⇒ NotFound；仍持 write_lock。
    pub fn delete(&self, id: &str) -> Result<(), Problem>;
}
```

**这四行就是全部写入口。** `Change` 是 `records` 的内部类型、不导出；`AppState::root` 与 `record_path` 私有，外部没有第二条写 `logs/` 的路。

`SeqCheck` 已删除：`Create` 的 id / seq 由水位保证唯一，创建路径一次目录都不读；只有 `Patch` 自带 `seq` 时才用 `seq_taken(root, except_id, seq)` 查盘去重。

`seq` 是 Draft 的全局唯一键；`taken_ids` / `next_seq` 由同一把写锁保护，启动从 `logs/` 装入，**删除不回退**（进程内不复用 id 与 seq），重启从幸存 `logs/` 重算才释放。

`next_seq` 逼近 `u32::MAX` 时，`create_draft` / `create_drafts` 直接返回「seq 已用尽」，**不用 `saturating_add` 静默分配重复 seq**：水位卡在同一个值再分配出去，就是两条记录共用一个 seq。代价是永远不发放 `u32::MAX` 这一个值（4×10⁹ 条记录之后的事，不值得为它加一套更大的水位类型）。

**`Delete` 真删文件。** 不需要墓碑：`Patch` 走的是 `load_one`，文件没了就返回 `NotFound`，worker 知道该中止 —— **这是结构保证的，不靠字段**。

### 3.2 `RecordPatch`

```rust
pub struct RecordPatch {
    pub status: Option<TaskStatus>,
    pub batch_id: Option<String>,
    pub task_id: Option<String>,
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub resolution: Option<String>,
    pub ratio: Option<String>,
    pub duration: Option<u32>,
    pub voice: Option<bool>,
    pub images: Option<Vec<Spec>>,
    pub files: Option<Vec<FileEntry>>,
    pub files_missing: Option<bool>,
    pub relocated_from: Option<String>,
    pub lost: Option<bool>,
    pub error: Option<Problem>,
    pub attempt_count: Option<u32>,
    pub upload_attempts: Option<u32>,
    pub download_attempts: Option<u32>,
    pub timeout_count: Option<u32>,
    pub busy_retries: Option<u32>,
    pub gone_count: Option<u32>,
    pub ready_at: Option<u64>,
    pub submitted_at: Option<u64>,
    pub seq: Option<u32>,
    pub snapshot: Option<TaskSnapshot>,
    pub attempt: Option<Attempt>,     // 追加，不是覆盖
    pub clear: Vec<Clear>,            // 显式清空
}

pub enum Clear { TaskId, Files, Seq, Error, Ratio, RelocatedFrom }
```

#### `None` = 不动，永远不是置空

**硬规则，没有例外。** 清空用 `clear`。

**为什么不用 `Option<Option<T>>`：** 那能表达三态，但写出来是 `Some(None)`，读的人要停两秒。`clear: Vec<Clear>` 一眼看得出这次要清什么。

#### `apply` 是唯一把 patch 落到字段上的地方

```rust
fn apply(r: &mut TaskRecord, p: RecordPatch, clock: &dyn Clock) -> Result<(), Problem> {
    let from = r.status;
    for c in &p.clear {
        match c {
            Clear::TaskId => r.task_id = None,
            Clear::Files => r.files.clear(),
            Clear::Seq => r.seq = None,
            Clear::Error => r.error = None,
            Clear::Ratio => r.ratio = None,
            Clear::RelocatedFrom => r.relocated_from = None,
        }
    }
    if let Some(v) = p.status { r.status = v; }
    if let Some(v) = p.batch_id { r.batch_id = Some(v); }
    if let Some(v) = p.task_id { r.task_id = Some(v); }
    if let Some(v) = p.prompt { r.prompt = v; }
    if let Some(v) = p.model { r.model = v; }
    if let Some(v) = p.resolution { r.resolution = v; }
    if let Some(v) = p.ratio { r.ratio = Some(v); }
    if let Some(v) = p.duration { r.duration = v; }
    if let Some(v) = p.voice { r.voice = v; }
    if let Some(v) = p.images { r.images = v; }
    if let Some(v) = p.files { r.files = v; }
    if let Some(v) = p.files_missing { r.files_missing = v; }
    if let Some(v) = p.relocated_from { r.relocated_from = Some(v); }
    if let Some(v) = p.lost { r.lost = v; }
    if let Some(v) = p.error { r.error = Some(v); }
    if let Some(v) = p.attempt_count { r.attempt_count = v; }
    if let Some(v) = p.upload_attempts { r.upload_attempts = v; }
    if let Some(v) = p.download_attempts { r.download_attempts = v; }
    if let Some(v) = p.timeout_count { r.timeout_count = v; }
    if let Some(v) = p.busy_retries { r.busy_retries = v; }
    if let Some(v) = p.gone_count { r.gone_count = v; }
    if let Some(v) = p.ready_at { r.ready_at = v; }
    if let Some(v) = p.submitted_at { r.submitted_at = Some(v); }
    if let Some(v) = p.seq { r.seq = Some(v); }
    if let Some(v) = p.snapshot { r.snapshot = Some(v); }
    if let Some(a) = p.attempt { r.attempts.push(a); }

    if r.status != from {
        r.state_since_wall = clock.wall_ms();
        r.state_since_mono = Some(clock.mono_ms());
    }
    r.updated_at = clock.wall_ms();
    Ok(())
}
```

#### 一次状态迁移必须一个 patch

重试那条最危险：

```
❌ 分两次：
   Patch { status: Pending }              ← 崩在这里
   Patch { clear: [TaskId] }

   重开后 status = pending 但 taskId 还是旧的
   → 拿旧 taskId 查一条已重置的任务 → 标 done
   → 用户以为重试成功，实际新任务没提交

✅ 一次：
   Patch {
       status: Some(Pending),
       clear: vec![Clear::TaskId, Clear::Files, Clear::Error],
       attempt_count: Some(0),
       upload_attempts: Some(0),
       timeout_count: Some(0),
       busy_retries: Some(0),
       ready_at: Some(0),
   }
```

**`write()` 是原子的**（读改写 + 落盘在一次锁内），只要一次传全就对。

### 3.3 何时 durable

```rust
fn durable_for(change: &Change) -> bool {
    match change {
        // Create 只可能是 draft（write_locked 拒绝其它）—— draft 不是花钱边界，丢了重新导入即可
        Change::Create(_) => false,
        Change::Patch(p) => {
            let status_irreversible = p.status.is_some_and(|s| {
                s == Running || row(s).terminal       // 花钱边界 + 四个终态
            });
            status_irreversible
                || p.task_id.is_some()      // 拿到任务号 = 花钱边界
                || p.batch_id.is_some()     // 发布
        }
    }
}
```

**判定只有这一处。** 调用方不需要知道什么叫 fsync。

**终态也必须 fsync。** `Done` / `NoArtifact` / `Failed` / `Expired` 是不可逆结果：产物已经生成、钱已经花掉，落盘前崩溃会让重启后的状态回退，重试还可能因为上游过期无法恢复。中间态（`Pending` / `Submitting` / `Timeout` / `DownloadFailed`）重算即可，不付 fsync 的代价。`terminal` 只从状态表 `row(s).terminal` 取，不手写状态名。

#### 为什么 `Create(draft)` 不 durable

导入 5000 条 = 5000 次 fsync，机械盘上 5–15ms 一次，仍可能到分钟级。而 draft 不是花钱边界 —— 丢了重新导入即可。

| 操作 | 条数 | durable | 耗时 |
|---|---|---|---|
| 单条入队 | 1 | 否 | 忽略 |
| 导入 | 5000 | 否 | 秒级 |
| 发布 | 5000 | 是（`batch_id`） | 后台发布线程，不阻塞请求 |

**发布仍然是 durable 的** —— 那是花钱边界，慢也得慢。慢的是后台发布线程：`/tasks` 和 GUI 拿到 `batchId` 就返回，进度通过 `PublishProgress` 事件显示（§5.2）。

**导入的额外优化：** 5000 条用 buffered 写，中途失败没有回滚 —— 但 draft 状态本来就是「可重新导入」的，用户重新导入一次即可（`new_id` 保证不冲突，旧的会变成重复草稿，用户自己删）。

### 3.4 写失败必须暂停

```rust
if let Err(p) = write(root, &id, change) {
    scheduler.pause(PauseReason::StorageFailure(p));
}
```

**一条记录写不进去，立刻停止提交新任务。** 状态写不进去但任务可能已经提交 —— 重开就重复提交，比「少跑几条」严重得多。

正在跑的继续跑完（已经扣过钱），新的不再提交。不静默重试，不降级成内存。

---

## 4. 读路径

### 4.1 快照

```rust
// app/snapshot.rs
type SortKey = (u64, u32, String);      // (created_at, seq.unwrap_or(u32::MAX), id)

struct Inner {
    by_id: HashMap<String, Arc<TaskRecord>>,
    order: BTreeMap<SortKey, String>,
    view: Option<Arc<Vec<Arc<TaskRecord>>>>,   // 脏时置空
}

pub struct Snapshot { inner: RwLock<Inner> }

impl Snapshot {
    /// 顺序视图：脏时按 order 物化一次，之后到下次写之前返回同一个 Arc。
    pub fn load(&self) -> Arc<Vec<Arc<TaskRecord>>>;
    /// 单条读取：命中返回同一条 Arc，不复制记录内容。
    pub fn get(&self, id: &str) -> Option<Arc<TaskRecord>>;
    pub fn upsert(&self, record: TaskRecord);
    pub fn merge(&self, records: Vec<TaskRecord>);
    pub fn remove(&self, id: &str);
    pub fn replace_all(&self, records: Vec<TaskRecord>);
}

pub struct AppState {
    root: PathBuf,                          // 私有：外部不许自己拼 logs/ 路径
    pub config: ConfigStore,
    pub snapshot: Snapshot,
    pub events: Events,
    pub log: LogSink,
    pub clock: Arc<dyn Clock>,
    write_lock: Mutex<Watermark>,           // Watermark { taken_ids, next_seq }
}
```

**写是 O(log n) 索引更新，不再深拷贝整表。** `upsert` 先按 `by_id` 删旧键（`seq` 被清空时旧键必须删，否则同一条记录在 `order` 里出现两次），再写新 `Arc<TaskRecord>`，并让 `view` 失效。

**读代价写死**：一次写之后第一次 `load()` = O(n) 次 `Arc` 指针复制 + 一个 Vec 分配（不复制记录内容），之后到下次写之前 = O(1) `Arc` 克隆；`get(id)` 是一次哈希查找 + 指针克隆。

**Patch 的读取顺序**：`snapshot.get(id)` 命中 → 只把这一条 clone 成可写副本（单条复制，不是整表），`apply` 完再 `upsert` 新 `Arc`；未命中 → `load_one(id)`，保持坏记录拒绝语义。因此命中快照时 `state_since_mono` 会被保留（进程内单调钟起点不丢），这是契约而不是副作用。

**为什么要包一个类型：** `RwLock<Inner>` 本身没有 `load` / `get` / `upsert` / `remove` 这些方法 —— 直接写裸锁的话，调用处那些方法无处安放。

**P0 起不再有进程级 `SNAPSHOT` / `EVENTS` / `WRITE_LOCK` / `LOG_SINK`：** 它们是 `AppState` 的 `snapshot` / `events` / `write_lock` / `log` 字段；生产只建一个 `AppState`，测试每个用例一个。`ConfigStore` 的入口是 `load` / `get` / `save` / `reload`；手改文件只在下一次启动或显式 `reload` 生效。`AppState::new` 只接收装载器过滤好的记录，不再二次跑 `check_invariants`。

**读锁只持有 clone 那一瞬** —— `Arc::clone` 之后就放锁，之后遍历的是自己的 `Arc`，不阻塞写。锁中毒一律 `unwrap_or_else(|e| e.into_inner())`。

### 4.2 事件

```rust
pub enum Event {
    Changed { id: String, status: TaskStatus },
    Deleted { id: String },
    BulkChanged,
    PublishProgress {
        #[serde(rename = "batchId")] batch_id: String,
        done: u32,
        total: u32,
    },
    PublishDone {
        #[serde(rename = "batchId")] batch_id: String,
    },
    StorageFailed(Problem),
    Paused(PauseReason),
    Resumed,
    OnlineChanged { online: bool },
}
```

`#[serde(rename_all = "camelCase")]` 放在 enum 上只改 variant，不改字段；`PublishProgress` / `PublishDone` 的 `batch_id` 必须单独写 `rename = "batchId"`。P0 的 `create_drafts` 成功/部分成功后发一次 `BulkChanged`，不逐条发 `Changed`。

**通道与 payload（P4）**：`lib.rs` 的 `TauriSink` 是唯一映射点，一个 variant 只发一条通道。

| Event | 通道 | payload |
|---|---|---|
| `Changed` | `task:changed` | `{ type, id }` —— **不带 `status`**，界面拿不到业务值就不会自己推动作 |
| `Deleted` | `task:deleted` | `{ type, id }` |
| `BulkChanged` | `task:bulk_changed` | `{ type }` |
| `PublishProgress` | `publish:progress` | `{ type, batchId, done, total }` |
| `PublishDone` | `publish:done` | `{ type, batchId }` |
| `Paused` | `queue:paused` | `{ type, reason }` |
| `Resumed` | `queue:resumed` | `{ type }` |
| `StorageFailed` | `queue:storage_failed` | `{ type, problem }` |
| `OnlineChanged` | `net:online_changed` | `{ type, online }` |

事件只当失效通知：界面收到任何一条都重拉 `get_state`（`publish:progress` 也一样，进度真值在 `Runner::Core.publish`，见 §5.2）。窗口就绪前的事件丢弃，挂载时的 `get_state` 补齐。

**发布进度的真源是 `Runner::Core.publish`** —— 受理时写 `done = 0 / total = n`，每成功迁移一条 `+1`，`PublishDone` 后清空；`UiState.publish` 读它。界面不累计 `done`，否则进度真值会长到前端。

| 情况 | 合并成 |
|---|---|
| 16ms 内 N 条 `Changed` | 一条 `BulkChanged` |
| 16ms 内只有 1 条 | 原样发 |
| `StorageFailed` | 不合并，立刻发 |
| `PublishProgress` | 不合并；界面按 ~60ms 节流刷新进度文案，`PublishDone` 必须送达 |

**事件只带 id 和状态**，不带整条记录 —— 界面收到后按 id 从快照取。

**先落盘再发事件。** 反过来界面会先看到新状态但磁盘还是旧的。

**窗口关着时事件丢掉，不缓存** —— 重开时读全量快照。缓存事件是第二份真相。

### 4.3 `/state` 不在锁里做 stat

```rust
fn state_response(include_drafts: bool) -> Value {   // ← PRD 的 includeDrafts=1
    // 输出目录由调用方用 resolve_output(root, &config.output_dir) 解析
    // 锁内只做：clone Arc + 算 counts
    let (snapshot, counts) = {
        let arc = SNAPSHOT.load();          // clone Arc，锁只持有一瞬
        let counts = counts_of(&arc, include_drafts);
        (arc, counts)
    };

    // 锁外做 view()（里面会 stat）
    let tasks: Vec<_> = snapshot.iter()
        .filter(|r| include_drafts || r.status != Draft)   // ← 跟着参数走
        .map(|r| view(r, &catalog, &output_dir))
        .collect();

    json!({ "counts": counts, "tasks": tasks })
}

fn counts_of(records: &[TaskRecord], include_drafts: bool) -> Value {
    let live: Vec<_> = records.iter()
        .filter(|r| include_drafts || r.status != Draft)
        .collect();
    json!({
        "total": live.len(),
        "running": live.iter().filter(|r| row(r.status).holds_slot).count(),
        "queued": live.iter().filter(|r| r.status == Pending).count(),
        // 已结束 = 不在跑也不在排队；draft 永远不算结束（includeDrafts=1 时 total 会多出待发）
        "finished": live.iter().filter(|r| {
            r.status != Draft && r.status != Pending && !row(r.status).holds_slot
        }).count(),
        "spentTotal": live.iter().map(|r| r.attempts.iter()
            .filter_map(|a| a.points).sum::<u32>()).sum::<u32>(),
        "ready": READY.load(Ordering::SeqCst),
    })
}
```

**`include_drafts` 同时影响 `counts.total` 和 `tasks`** —— PRD 说「`counts.total` 含待发」，两个都要跟着走。**`finished` 永远不含 `draft`**：默认（不含待发）时 `total = running + queued + finished`；`includeDrafts=1` 时 `total` 还包含待发，四个数不再相加等于 total。

**外部脚本判「跑完没」看 `running == 0 && queued == 0`，不看 `finished == total`** —— `finished` 含 `unresolved` / `download_failed`，它们不占槽但也不算完成，`finished == total` 会提前成立。`/state` 的 `counts` 语义以此为准，PRD 同条。


**锁内只取数据，锁外才 `view()`** —— 否则 5000 条时写线程会被一条 HTTP 请求堵住。

**本期按 5000 条设计：不分页、不做虚拟列表、不做增量 `/state`，一次返回全量。**

`counts` 和 `tasks` 来自**同一个 `Arc`**，两个数字一定对得上。

---

## 5. 组合动作

### 5.1 入队

```rust
pub fn enqueue(state: &AppState, wish: Wish, catalog: &Catalog) -> Result<TaskRecord, Vec<Problem>> {
    let now = state.clock.wall_ms();
    let config = state.config.get();
    let code = wish.model.as_deref()
        .unwrap_or(&config.defaults.model)
        .to_uppercase();
    let model = match catalog.entries.iter().find(|entry| entry.code() == code) {
        Some(ModelEntry::Available(model)) => model,
        Some(ModelEntry::Unavailable { reason, .. }) =>
            return Err(vec![Problem::invalid_at(now, format!("模型 {code} 不可用：{reason}"))]),
        None => return Err(vec![Problem::invalid_at(now, format!("模型 {code} 不在目录里"))]),
    };

    // ① 素材准入 + 参数校验：两边的问题合并，全部收集完再返回
    let mut problems = Vec::new();
    let images = match admit(&wish.images, model, now) {
        Ok(images) => Some(images),
        Err(mut found) => { problems.append(&mut found); None }
    };
    let planned = match plan(model, &wish, now) {
        Ok(planned) => Some(planned),
        Err(mut found) => { problems.append(&mut found); None }
    };
    if !problems.is_empty() { return Err(problems); }
    let images = images.expect("没有问题时 images 必在");
    let planned = planned.expect("没有问题时 planned 必在");

    // ② 建 draft：id / seq / 时间戳由 AppState 在写锁内补齐，调用方不自造身份
    state
        .create_draft(DraftInput {
            prompt: planned.prompt,
            model: planned.model.code,
            resolution: planned.resolution,
            ratio: Some(planned.ratio),
            duration: planned.duration,
            voice: planned.voice,
            images,   // 用 admit 归一化后的，带 size_at_admit
            snapshot: TaskSnapshot::from(&config, now),
        })
        .map_err(|p| vec![p])
}
```

**`attempts` 入队时是空数组。** 它记录「每次提交尝试」，不是「入队动作」。提前塞一条会让账本出现「从未提交却有一条尝试」，也会让 `attempt_count` 和 `attempts.len()` 对不上。

### 5.2 发布：纯状态迁移

**发布前闸门（`quote_publish` / `publish_drafts`）复用同一个 `preflight`**：它按每条 `DraftInput` 调 `admit::inspect` —— 素材判据只有这一处（存在 / 格式 / 单张 20 MB / 合计 150 MB），`preflight` 自己不 stat。返回的 `Subject::SpecIndex` 换回 `preflight` 自己的 `Subject::RequestIndex` / `DraftOrder`（一个 `Subject` 表达不了「第 2 条的第 1 张」，所以逐张下标不保留），再并入 `problems`。价格算不出来只挡发布、不挡入队。

```rust
pub fn publish(root: &Path, ids: &[String], catalog: &Catalog, config: &Config)
    -> Result<String, Vec<Problem>>
{
    // ① 载入 + 全部必须是 draft
    let mut records = Vec::with_capacity(ids.len());
    let mut problems = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        match load_one(root, id) {
            Ok(r) => {
                if r.status != Draft {
                    problems.push(Problem {
                        kind: ProblemKind::Invalid,
                        message: format!("这条不是待发状态（当前 {:?}），不能发布", r.status),
                        subject: Some(Subject::DraftOrder(i)),
                        ..Default::default()
                    });
                }
                records.push(r);
            }
            Err(p) => problems.push(p),
        }
    }
    if !problems.is_empty() { return Err(problems); }

    // ② P2：Service 已经 prepare + preflight；publish 不再重复（输出目录走 resolve_output）

    // ③ 交给唯一的后台发布线程：它分配 batch_id 并回 ack，然后逐条 durable 迁移
    let (ack_tx, ack_rx) = std::sync::mpsc::channel();
    PUBLISHER.submit(PublishJob { root: root.to_path_buf(), ids: ids.to_vec(), ack: ack_tx });

    // ④ 只等 batch_id，不等逐条落盘
    ack_rx.recv().map_err(|_| vec![Problem::internal("发布线程已退出")])
}
```

```rust
struct PublishJob {
    root: PathBuf,
    ids: Vec<String>,
    ack: Sender<String>,                 // 回 batch_id
}

/// 唯一的发布落盘者。后台线程串行跑，batch_id 不会与还没落盘的批次撞。
fn publisher_loop(rx: Receiver<PublishJob>) {
    for job in rx {
        let batch_id = new_batch_id(&job.root);
        if job.ack.send(batch_id.clone()).is_err() { continue; }   // 调用方已经走了

        let total = job.ids.len() as u32;
        for (i, id) in job.ids.iter().enumerate() {
            // 只迁还是 draft 的：等待落盘期间被删 / 被别的批次拿走 ⇒ 跳过
            let moved = state.patch(id, RecordPatch {
                status: Some(Pending),
                expected_status: Some(Draft),
                batch_id: Some(batch_id.clone()),
                clear: vec![Clear::Seq],
                ..Default::default()
            });
            match moved {
                Ok(Some(_)) => EVENTS.emit(Event::PublishProgress {
                    batch_id: batch_id.clone(), done: i as u32 + 1, total,
                }),
                Ok(None) => {}
                Err(p) => {
                    // 存储失败 ⇒ 登记 storage；已经迁的保持 pending，本条及之后仍是 draft
                    log_storage(id, p);
                    break;
                }
            }
        }
        EVENTS.emit(Event::PublishDone { batch_id });
    }
}
```

`PUBLISHER` 在启动流程里创建（§5.6 ⑤），整个进程只有这一个发布落盘线程 —— 排队串行，不并发抢 `batch_id`。

**P2 现状：** `/tasks` 的 `Service` 已先跑 `preflight`；`Runner::publish(Vec<String>)` 先验证全部记录存在且是 `draft`，不是就返回 `Err(Vec<Problem>)`（`Subject::DraftOrder(i)`），再分配 `batchId` 并把作业投给发布线程。发布线程逐条用 `patch(expected_status: Some(Draft))` 迁移，不手写文件；`Ok(None)` 表示等待期间被删/被别的批次拿走，直接跳过。每成功迁移一条发 `PublishProgress`，整批结束发 `PublishDone`。代码见 `app/runner.rs`。

#### 四条必须有的保护

| 保护 | 为什么 |
|---|---|
| **唯一的后台发布线程** | GUI 和 `/tasks` 同时发也只排队串行，两批不会互相覆盖 `batchId` |
| **全部必须 `draft`** | 否则第二批会给已经在 `pending`/`running` 的记录换新 `batchId`，甚至重复提交 |
| **`preflight` 用 `resolve_output`** | 参数表里没有 `output_dir`，且默认 `"output"` 不能拼成 `output/output` |
| **逐条 `patch(expected_status: Draft)`** | 等待落盘期间记录被删 / 被再次发布时跳过，不覆盖别人的 `batchId` |

`preflight` 返回 `Vec<Problem>`，`patch` 返回 `Problem` —— **手动包成 `vec![p]`**，不实现 `From<Problem> for Vec<Problem>`（那会让所有 `?` 都变隐式，掩盖错误来源）。

**发布不新建记录，不改快照，不写 `attempts`。**

- 记录已经是 `draft`，发布只把它改成 `pending`
- `TaskSnapshot` 在**入队**时已经取好，发布不动它
- `attempts` 等真正提交时才写

**崩在中间：** 前 3 条 `pending`，后 7 条还 `draft`。启动时 `recover()` 看到 `draft` 就当待发 —— 用户重新发布剩下 7 条即可。

**不需要 `FinishPublish` 补做动作**，也不需要「`batchId` 标记发布已开始」：发布不花钱，重发一次是安全的。

**发布请求不等 durable 落盘。** 5000 条发布 = 5000 次 fsync（§3.3）—— 这个耗时在后台发布线程里，不在 `/tasks` 的响应里，也不占 GUI 调用。调用方拿到 `batchId` 就返回；界面点完立刻把待发清空并显示「已发布」（乐观更新），`PublishProgress` 事件驱动「发布中 320/5000」的进度，`PublishDone` 结束。落盘期间关掉程序，未迁的记录仍是 `draft`（§5.6 的 `recover` 照旧处理），重开后重新发布即可。

### 5.3 提交

```
取到一条 pending
  → 上传素材（串行，一次一条）
  → 拿 URL
  → 建单
  → 拿到 task_id ⇒ durable 写
```

```rust
fn submit(root: &Path, id: &str, catalog: &Catalog, config: &Config) -> Result<(), Problem> {
    // ① 认领：CAS —— 只有当前是 pending 才写 submitting
    //    写失败（记录已被别的 worker 认领 / 已删）⇒ 直接返回，不提交
    let claimed = write_if(root, id, |r| r.status == Pending, Change::Patch(RecordPatch {
        status: Some(Submitting),
        ..Default::default()
    }))?;
    if !claimed {
        return Ok(());   // 别人抢到了，什么都不做
    }

    let record = load_one(root, id)?;

    // ② 上传（不花钱）
    let urls = match upload_all(&record.images) {
        Ok(u) => u,
        Err(e) => {
            record_failure(root, &record, e, FailureStage::Upload)?;
            return Ok(());
        }
    };

    // ③ 建单（花钱）
    let body = build_body(&record, &urls);
    let cost = catalog.price(&record.model, &record.resolution,
                              record.duration, record.voice);

    match create_task(&body) {
        Ok(task_id) => {
            // 拿到任务号 = 花钱边界，durable
            write(root, id, Change::Patch(RecordPatch {
                status: Some(Running),
                task_id: Some(task_id.clone()),
                submitted_at: Some(now_ms()),
                attempt: Some(Attempt {
                    at: now_ms(),
                    task_id: Some(task_id),
                    status: AttemptStatus::Accepted,
                    error: None,
                    points: cost,          // ← 提交时按当时目录价，不再是 None
                }),
                ..Default::default()
            }))?;
        }
        Err(e) => {
            record_failure(root, &record, e, FailureStage::Submit)?;
        }
    }
    Ok(())
}
```

#### 认领必须是 CAS

`load` 之后直接写 `Submitting` 不是原子的 —— 调度器或恢复流程把同一条投递两次，两个 worker 都会提交，**扣两次钱**。

```rust
/// 条件写：只有 check 为真才写。返回 false = 条件不满足，什么都没写。
fn write_if(
    root: &Path,
    id: &str,
    check: impl Fn(&TaskRecord) -> bool,
    change: Change,
) -> Result<bool, Problem> {
    let _guard = WRITE_LOCK.lock();
    let Ok(r) = load_one(root, id) else { return Ok(false) };
    if !check(&r) { return Ok(false); }
    // ... 与 write() 相同的落盘逻辑
    Ok(true)
}
```

**为什么不用「保证单点出队」：** 那依赖调度器永不出错。CAS 是结构保证 —— 就算投递两次，第二次写不进去。

#### 失败分支必须记账

`create_task` 的 `Err` 分支是全文最关键的一条路径 —— 它决定「重试几次、退避多久、记不记账」。

```rust
enum FailureStage { Upload, Submit }

fn record_failure(
    root: &Path,
    record: &TaskRecord,
    e: Problem,
    stage: FailureStage,
) -> Result<(), Problem> {
    let class = classify_problem(&e);
    let now = now_ms();

    match stage {
        // 上传失败：401/403 是 key 的问题 —— 暂停队列、留 Pending；其余计入 upload_attempts
        FailureStage::Upload => {
            if matches!(class, ErrorClass::AuthFailed) {
                write(root, &record.id, Change::Patch(RecordPatch {
                    status: Some(Pending),          // 等换 key，不置 Failed
                    error: Some(e.clone()),
                    attempt: Some(Attempt {
                        at: now, task_id: None,
                        status: AttemptStatus::Failed,
                        error: Some(e.clone()), points: None,
                    }),
                    ..Default::default()
                }))?;
                scheduler.pause(PauseReason::AuthFailed(e));
            } else {
                write(root, &record.id, Change::Patch(RecordPatch {
                    status: Some(Failed),
                    error: Some(e.clone()),
                    upload_attempts: Some(record.upload_attempts + 1),
                    attempt: Some(Attempt {
                        at: now, task_id: None,
                        status: AttemptStatus::Failed,
                        error: Some(e), points: None,   // 没花钱
                    }),
                    ..Default::default()
                }))?;
            }
        }

        // 建单失败：按 ErrorClass 决定
        FailureStage::Submit => match class {
            ErrorClass::AuthFailed => {
                write(root, &record.id, Change::Patch(RecordPatch {
                    status: Some(Pending),      // 留 Pending，等换 key
                    error: Some(e.clone()),
                    attempt: Some(Attempt {
                        at: now, task_id: None,
                        status: AttemptStatus::Failed,
                        error: Some(e.clone()), points: None,
                    }),
                    ..Default::default()
                }))?;
                scheduler.pause(PauseReason::AuthFailed(e));
            }

            ErrorClass::Concurrency | ErrorClass::RateLimit => {
                let wait = backoff_for(class, record.busy_retries);
                write(root, &record.id, Change::Patch(RecordPatch {
                    status: Some(Pending),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries + 1),
                    error: Some(e),
                    attempt: Some(Attempt {
                        at: now, task_id: None,
                        status: AttemptStatus::Failed,
                        error: Some(e), points: None,
                    }),
                    ..Default::default()
                }))?
            }

            ErrorClass::Transient => {
                let n = record.attempt_count + 1;
                let next = if n >= record.snapshot.max_attempts {
                    TaskStatus::Failed
                } else {
                    TaskStatus::Pending
                };
                write(root, &record.id, Change::Patch(RecordPatch {
                    status: Some(next),
                    ready_at: Some(now + backoff_for(class, n)),
                    attempt_count: Some(n),
                    error: Some(e),
                    attempt: Some(Attempt {
                        at: now, task_id: None,
                        status: AttemptStatus::Failed,
                        error: Some(e), points: None,
                    }),
                    ..Default::default()
                }))?
            }

            ErrorClass::Hard => write(root, &record.id, Change::Patch(RecordPatch {
                status: Some(Failed),
                error: Some(e),
                attempt: Some(Attempt {
                    at: now, task_id: None,
                    status: AttemptStatus::Failed,
                    error: Some(e), points: None,
                }),
                ..Default::default()
            }))?,
        },
    }
    Ok(())
}
```

**每次失败都追加一条 `attempts`** —— 对账时「试了几次、每次为什么失败」查得到。

| 阶段 | `attempt_count` | `upload_attempts` | `attempts` | 花钱 |
|---|---|---|---|---|
| 上传失败 | 不增 | +1 | 追加一条 | 否 |
| 上传 `AuthFailed` | 不增 | 不变 | 追加一条 | 否 |
| 建单 `Transient` | +1 | 不变 | 追加一条 | 可能（响应丢了） |
| 建单 `Concurrency`/`RateLimit` | 不增 | 不变 | 追加一条 | 否 |
| 建单 `Hard` | 不增 | 不变 | 追加一条 | 否 |
| 建单 `AuthFailed` | 不增 | 不变 | 追加一条 | 否 |

**上传换来的 URL 只用于这一次提交** —— 它 8 小时过期，不落盘。下次重试要重新上传（除非素材本来就是公网 URL）。

**关窗口那 5 秒只等提交，不等上传** —— 上传不花钱，中断了下次重传即可。

**`shutdown()` 不 join 任何线程**：返回后进程退出，调度 / 发布 / worker 线程可能还在写。靠两条兜底：记录只做原子写（磁盘上只有旧文件或新文件，不会半截）；残留的 `.tmp` / `.part` 由下次启动清理（§7.1 与「`.part` 清理」）。正在提交的那条等满 5 秒仍未落盘，就留 `submitting` 交给下次启动恢复。

#### 上传串行

```rust
static UPLOAD_LOCK: Mutex<()> = Mutex::new(());
```

`uploadByBase64` 的内存峰值是文件大小的 4 倍（读 → base64 → 拼 JSON → 序列化）。上传逐张进行，不做上传前可用内存预检；OOM 由系统兜底并记录诊断。

### 5.3.1 错误分类

上游和网络的错误先分类，再决定「重试 / 退避 / 暂停 / 失败」。

```rust
pub enum ErrorClass {
    /// 429：只对当前任务退避，其他任务照常跑
    RateLimit,
    /// 402 / 409：只对本任务退避（等槽位）
    Concurrency,
    /// 401 / 403：暂停整个队列，等换 key
    AuthFailed,
    /// 网络 / 408 / 5xx：按 `attempt_count` 重试
    Transient,
    /// 400 / 404 / 内容审核：重试无意义
    Hard,
}

/// 统一分类：建单 / 查询 / 上传都用它。
fn classify(http_status: u16, payload: &Value) -> ErrorClass {
    match http_status {
        401 | 403 => ErrorClass::AuthFailed,
        402 | 409 => ErrorClass::Concurrency,
        429 => ErrorClass::RateLimit,
        400 | 404 => ErrorClass::Hard,
        s if s >= 500 || s == 0 => ErrorClass::Transient,
        _ => ErrorClass::Hard,
    }
}
```

| 类别 | 计数 | 退避 | 状态 |
|---|---|---|---|
| `RateLimit` | 不计 | 60s → 120s → 240s → 480s → 900s 封顶 | 当前任务退避，留 `Pending` |
| `Concurrency` | 不计 `attempt_count`，计 `busy_retries` | 5s → 10s → 20s → 40s → 60s 封顶 | 留 `Pending` |
| `AuthFailed` | 不计 | — | 暂停队列，留 `Pending` |
| `Transient` | **计 `attempt_count`** | 1s → 2s → 4s | 超上限转 `Failed` |
| `Hard` | 不计 | — | 转 `Failed` |

**`Concurrency` 和 `RateLimit` 不能计入 `attempt_count`** —— 那是「排队」，不是「失败」。混进去会让默认 3 次的重试把「另一批占着几小时」直接判死。

#### P2 子集：不暂停队列

P2 只有一个执行线程，没有「暂停整批」的调度器。失败落点收窄为：

| 类别 | 记录 | 后续 |
|---|---|---|
| `AuthFailed` | 提交阶段留 `pending` + `error`；查询阶段保持 `running` + `error` | **不重投**，下次启动恢复再试（换 key 续跑归 P3） |
| `Concurrency` / `RateLimit` | 提交留 `pending` + `ready_at` + `busy_retries+1`；查询保持 `running` + `ready_at` + 计数 | 按 `ready_at` 退避重投，不暂停队列 |
| `Transient` | 提交按 `attempt_count`，查询按同一上限 | 到 `max_attempts` 才 `failed` |
| `Hard` | `failed` | 不重试 |

上传阶段的 P2 子集：401/403 留 `pending` 不重投；429 按 `ready_at` 退避；408/5xx/网络按 `upload_attempts` 重试，到 `max_attempts` 才 `failed`；402/409 直接 `Hard`。上传失败只加 `attempts`，不加 `attempt_count`。

**每次退避加 0–20% 抖动**，避免多条任务同一秒一起重投。

**退避时间按任务各自记**（`ready_at` 落盘），不是全局一个闸门 —— 全局闸门会被最后一条重置，一开就整批齐撞。429 只影响当前任务：它的 `ready_at` 推后，其他任务照常提交。

#### 上传的完整语义

`upload_all` 不是一个「失败就置 Failed」的黑盒。它要回答五个问题。

##### 一、单文件大小与内存

`uploadByBase64` 只收 base64，**没有分片接口**。所以：

```
读文件 N MB → base64 后 1.33N → 拼进 JSON 再一份 1.33N → 序列化再一份
峰值 ≈ 4N
```

| 文件 | 峰值 |
|---|---|
| 20 MB 图 | 80 MB |

**没有分片** —— 上游只提供整文件接口。所以只能靠三条限制：

| 限制 | 值 | 位置 |
|---|---|---|
| 单文件 | 图 20 MB | `admit()` |
| 单条合计 | 150 MB | `admit()` |
| 上传 | 逐张上传，不按合计估算内存峰值 | `upload_all()` |

```rust
fn upload_all(specs: &[Spec]) -> Result<Vec<String>, Problem> {
    let _guard = UPLOAD_LOCK.lock();          // 串行
    // 逐张上传；不做上传前可用内存预检。
    // ...
}
```

**不做上传前可用内存预检**：上传逐张进行，峰值按最大单张算，不是合计 150 MB × 4；平台读数不可靠，真 OOM 由系统兜底并记录诊断。

##### 二、重试策略

```rust
const UPLOAD_MAX_ATTEMPTS: u32 = 3;
const UPLOAD_BACKOFF_MS: [u64; 3] = [1000, 2000, 4000];
```

| 错误类别 | 重试 | 说明 |
|---|---|---|
| `Transient`（网络 / 5xx） | **是**，最多 3 次 | 1s → 2s → 4s + 0–20% 抖动 |
| `RateLimit`（429） | **是**，退避更长 | 5s → 10s → 20s |
| `AuthFailed`（401/403） | **否** | 暂停整个队列 |
| `Hard`（400/404/业务错误） | **否** | 直接失败 |

```rust
fn upload_one(spec: &Spec, attempts: &mut u32) -> Result<String, Problem> {
    loop {
        match do_upload(spec) {
            Ok(url) => return Ok(url),
            Err(p) => {
                let class = classify_problem(&p);
                if !matches!(class, ErrorClass::Transient | ErrorClass::RateLimit) {
                    return Err(p);                    // 不重试
                }
                *attempts += 1;
                if *attempts >= UPLOAD_MAX_ATTEMPTS {
                    return Err(p.with_message(format!(
                        "上传失败（已重试 {} 次）：{}", attempts, p.message
                    )));
                }
                let wait = UPLOAD_BACKOFF_MS[(*attempts - 1) as usize];
                sleep_with_jitter(wait);
            }
        }
    }
}
```

**`upload_attempts` 落盘** —— 崩了不会归零，重开后继续从上次的次数算。

**为什么上传重试和提交重试分开计：** 上传不花钱，可以放心重试 3 次；提交可能已扣点，重试要谨慎。混在一起会让「上传失败 3 次」把提交的额度也吃掉。

##### 三、部分成功怎么办

一条任务可能有多张素材。**一张失败 = 整条失败，不部分成功。**

| 方案 | 问题 |
|---|---|
| 部分成功（传上去的先建单） | 上游要的是完整素材集，少一张生成的片子就不对 |
| **整条重来** | 已传的 URL 8 小时内还能用，但为了简单，重传 |

**为什么不做「已传的复用」：** 要维护「这条任务哪几个已传成功」的中间状态，崩一次就得存盘。而重传的成本是几秒 —— 不值得为它加一套状态。

```rust
fn upload_all(specs: &[Spec]) -> Result<Vec<String>, Problem> {
    let mut urls = Vec::with_capacity(specs.len());
    for (i, spec) in specs.iter().enumerate() {
        match upload_one(spec, &mut attempts) {
            Ok(url) => urls.push(url),
            Err(p) => {
                return Err(p.with_message(format!(
                    "第 {} 个素材上传失败：{}（整条重来）", i + 1, p.message
                )));
            }
        }
    }
    Ok(urls)
}
```

##### 四、业务错误码归类

上游上传接口可能返回 `code != 200` 的业务错误（图片违规、格式拒绝）：

```json
{ "code": 30012, "msg": "image contains prohibited content" }
```

**这类错误不是网络问题，重试无用。**

```rust
fn classify_upload_error(http: u16, payload: &Value) -> ErrorClass {
    // ① HTTP 层先判
    if http == 401 || http == 403 { return ErrorClass::AuthFailed; }
    if http == 429 { return ErrorClass::RateLimit; }
    if http >= 500 || http == 0 { return ErrorClass::Transient; }
    if http == 400 || http == 404 { return ErrorClass::Hard; }

    // ② 业务码：成功码是 200，其余都是业务错误
    let code = payload.get("code").and_then(|v| v.as_i64());
    if code == Some(200) { return ErrorClass::Transient; }   // 不该走到这

    // 业务错误一律 Hard —— 重试同样的内容还是会被拒
    ErrorClass::Hard
}
```

| 业务码语义 | 归为 | 用户看到 |
|---|---|---|
| 图片违规 / 格式拒绝 | `Hard` | **上游原文**（不猜含义） |
| 文件太大 | `Hard` | 上游原文 |
| 频率限制 | `RateLimit` | 重试 |
| 未知业务码 | `Hard` | 「上游返回错误码 30012：<msg>」 |

**未知业务码不猜含义** —— 直接显示上游原文（同 §5.4 的降级策略）。

##### 五、上传前再查一次文件

`admit()` 在入队时查过，但**入队到提交之间文件可能被删、被改**（U 盘拔了、网盘断挂载、用户手动替换）。

```rust
fn verify_before_upload(spec: &Spec) -> Result<(), Problem> {
    let Source::Local(path) = &spec.source else { return Ok(()) };

    let meta = std::fs::metadata(path).map_err(|_| {
        Problem::not_found(format!("素材文件不见了：{}", path.display()))
    })?;

    // ① 大小变了 ⇒ 文件被替换过
    if let Some(expected) = spec.size_at_admit {
        if meta.len() != expected {
            return Err(Problem::invalid(format!(
                "素材文件被改过：{}（入队时 {} 字节，现在 {} 字节）",
                path.display(), expected, meta.len()
            )));
        }
    }
    Ok(())
}
```

**为什么记 `size_at_admit`：** 算 hash 要读整个文件（100 MB 文件 = 多读一遍），代价太高。**大小变了就拒绝**，大小没变但内容变了的情况接受风险 —— 那是用户自己替换了文件，不是程序能防的。

`Spec.size_at_admit` 就是为这个加的（定义见 §2.9）。

| 检查 | 时机 | 不通过 |
|---|---|---|
| 文件存在 | `admit()` + `verify_before_upload()` | 入队拒绝 / 提交前失败 |
| 格式（魔数） | `admit()` | 入队拒绝 |
| 大小 ≤ 上限 | `admit()` | 入队拒绝 |
| **大小没变** | `verify_before_upload()` | 提交前失败，**不传** |

**提交前发现文件变了 ⇒ 转 `Failed`，不传、不花钱。**

##### 六、上传失败后的状态

| 情况 | 状态 | `upload_attempts` | 花钱 |
|---|---|---|---|
| 重试后成功 | 继续建单 | +1 | 后续建单才花 |
| 重试耗尽 | `Failed` | +1 | 否 |
| 文件不存在 / 被改 | `Failed`（不重试） | 不变 | 否 |
| 业务错误（违规/格式） | `Failed`（不重试） | +1 | 否 |
| 401/403 | **留 `Pending`** | 不变 | 否 |

**401/403 留 `Pending` 不置 `Failed`** —— key 换了之后这条还能跑。

**上传失败永远不花钱** —— 所以它和「提交失败」是两种失败：前者可以放心重试，后者可能已扣点。

### 5.4 轮询

```
首次等 60s → 每 poll_interval_sec 查一次 → 单次上限 1200s
```

| 情况 | 处理 |
|---|---|
| 连续 5 次查询失败 | 抛错，转人工续查，**不重提** |
| 连续 3 个无法识别的状态 | 抛错 |
| 超时 | 返回最后一次 `Task`，可能是 `Running` |

#### 上游状态 → 本地状态

| 上游表现 | 本地 |
|---|---|
| `status = 1` 或 `2` | 保持 `Running` |
| `status = 3` + 结果 `status = 1` + `url` 非空 | 去下载 |
| `status = 3` 但无结果或无 `url` | `NoArtifact` |
| `status = 4` | `Failed` |
| 明确「任务不存在」连续 3 次 | `Expired` |
| 5xx / 网络断 | **不动**，照常重试 |
| **未知的 `status` 值** | **保持 `Running` + 告警**（见下） |

**`status = 3` 不等于有产物** —— 必须同时看结果级 `status` 和 `url`。

#### P2 子集：查询失败落点（历史；P3 口径见下）

| 上游表现 | P2 落点 |
|---|---|
| 401 / 403 | 保持 `running`，只写 `error`；**不重投**，重启再试 |
| 402 / 409 / 429 | 保持 `running` + `ready_at` + 退避计数 |
| 408 / 5xx / 网络 | 保持 `running` + `attempt_count+1`；到 `max_attempts` 才 `failed` |
| HTTP 404 | 保持 `running` + WARN；P2 不动 `gone_count`，按正常轮询继续 |
| `status = 4` | `failed`，`error.detail` 存上游原文 |
| `status = 3` 且无 `result.status = 1` + 非空 `url` | `no_artifact` |
| 未知 `status` | 保持 `running` + WARN，原始值进 `run.log` |

#### 上游变更的降级策略

上游随时可能加状态、改字段名、改错误码。**默认行为是「不判死、保留原文、告诉用户」**，不是「报错」。

##### 一、未知的 `status` 值

```
上游返回 status = 5（本地不认识）
```

| 错误做法 | 正确做法 |
|---|---|
| 判 `Failed` | **保持 `Running`** |
| 抛错终止轮询 | 继续轮询（下次可能变成认识的） |
| 界面显示「失败」 | 界面显示「未知状态」+ 原始值 |

```rust
fn map_status(raw: i64) -> StatusMapping {
    match raw {
        1 | 2 => StatusMapping::Running,
        3 => StatusMapping::Done,
        4 => StatusMapping::Failed,
        unknown => StatusMapping::Unknown(unknown),
    }
}
```

**连续 3 个不同的未知值才停止轮询**（不是 3 次同一个）—— 同一个未知值连续出现说明上游稳定地在用新状态，可能是「处理中」的细分，继续等更合理。

**3 个不同未知值**说明响应结构已经变了，继续轮询没有意义：

```
转 Unresolved，error 里存原始 JSON，界面提示「上游返回了不认识的状态，请更新程序」
```

##### 二、`resultList` 字段消失

```rust
let results = data.get("resultList")
    .and_then(|v| v.as_array())
    .cloned()
    .unwrap_or_default();   // 缺失 ⇒ 空数组，不 panic
```

| 情况 | 本地 | 界面 |
|---|---|---|
| `status = 3` + `resultList` 缺失 | `NoArtifact` | 「上游说成功，但没返回视频」+ 原始 JSON 可展开 |
| `status = 3` + `resultList = []` | `NoArtifact` | 同上 |
| `status = 3` + 有结果但 `url` 缺失 | `NoArtifact` | 「上游返回了结果但没有下载地址」 |

**三种都归 `NoArtifact`** —— 对用户来说是同一件事：上游说成了，但拿不到片子。

`error.detail` 存**原始 `data` JSON**（截 2000 字），界面上「查看上游原文」能展开。

##### 三、未知的 `errorCode`

| 情况 | 本地 |
|---|---|
| `status = 4` + 认识的 `errorCode` | `Failed`，用已知文案 |
| `status = 4` + **不认识的 `errorCode`** | `Failed`，**文案用上游原文** |

**不认识的错误码不猜含义。** 直接显示上游说了什么：

```
上游返回：errorCode=30012 errorMsg=quota exceeded for this model
（程序不认识这个错误码，以上为上游原文）
```

比编一句「生成失败」有用得多。

##### 四、字段改名（`supportedResolutions` → `resolutions`）

目录加载时：

```rust
let resolutions = tuple_of_str(row.get("supportedResolutions")).unwrap_or_default();

if resolutions.is_empty() {
    // 该 code 在 Catalog.entries 里是 Unavailable；
    // 不猜旧字段名，也不静默收敛成空列表。
    return None;
}
```

| 情况 | 处理 |
|---|---|
| 上游改名 / 都不认识 | 该模型 `Unavailable`，reason 指明「缺少分辨率」 |
| `entries` 里有 `Unavailable` | P4 直接显示 reason；不再有 `skipped` 清单 |

**不静默收敛成空列表** —— 那会让用户看到「这个模型什么都不能选」，却不知道为什么。

##### 五、响应的兜底原则

**三条，按顺序：**

| # | 原则 | 说明 |
|---|---|---|
| ① | **不 panic** | 任何字段缺失都走 `Option`/`unwrap_or_default`，不 `unwrap()` |
| ② | **不判死** | 除非上游**明确**说失败（`status = 4` 或明确错误码），否则保持当前状态 |
| ③ | **保留原文** | 不认识的响应的原始 JSON 存进 `error.detail`，界面可展开 |

**「尽量展示原始上游 JSON」是这个模块的默认行为，不是特殊分支。**

`Problem.detail` 就是放原始 JSON 的地方（定义见 §2.10）。

界面上每条错误都有「查看上游原文」，展开就是 `detail` 的原文。

##### 六、什么情况才真的判失败

只有三种：

| 情况 | 为什么 |
|---|---|
| 上游 `status = 4` | 上游明确说失败 |
| 内容审核拒绝 | 结果确定，重试无用 |
| 本地磁盘写失败 | 不是上游问题，但本地跑不下去了 |

**注意 401/403 不在「判失败」之列** —— 任意一次 401/403 就触发**暂停队列**（§5.3.1），**不重投**：提交阶段留 `pending`，查询阶段保持 `running`，换 key 后继续。判失败会让换 key 之后这些任务全成死记录。

**其余一律不判死** —— 保持当前状态，继续轮询，或者转 `Unresolved` 等人处理。

#### 超时与 `unresolved`

```rust
/// 超时先落 `Timeout`，次数到上限再落 `Unresolved`：两次写入分开，
/// 第一次写失败只会晚一轮，不会把记录卡在 `Running` 里反复重算。
fn on_poll_timeout(record: &TaskRecord, now: u64) {
    let n = record.timeout_count + 1;
    write(Change::Patch(RecordPatch {                  // Running → Timeout：仍占槽、继续查
        status: Some(TaskStatus::Timeout),
        expected_status: Some(TaskStatus::Running),
        timeout_count: Some(n),
        ready_at: Some(now + poll_interval),
        ..Default::default()
    }));

    if n >= record.snapshot.max_timeouts {             // 次数到上限：同一轮再写一次
        write(Change::Patch(RecordPatch {
            status: Some(TaskStatus::Unresolved),      // 释放槽位，下次启动再查
            expected_status: Some(TaskStatus::Timeout),
            ready_at: Some(UNRESOLVED_PARKED),
            ..Default::default()
        }));
    }
}
```

| 累计超时 | 状态 | 占槽 |
|---|---|---|
| 1 ~ `max_timeouts - 1` | `Timeout` | **是** |
| `>= max_timeouts` | 同一轮先 `Timeout` 再 `Unresolved` | 否 |

**为什么要释放：** 服务端卡住的任务会永久占住本地槽位，并发被拖垮。`Unresolved` 不占槽，下次启动 `recover()` 会给它一次 `RecheckFinal`。

**跨运行没有硬上限** —— `Unresolved` 每次启动查一轮，一直查不到就一直是 `Unresolved`（直到用户删或标 `expired`）。

#### `expired` 三条件

```rust
fn is_explicitly_gone(http_status: u16) -> bool {
    // 只认 HTTP 404：5xx / 网络 / 认证 都不是「不存在」
    http_status == 404
}
```

**只认 HTTP 404，不认任何业务码。**

**业务码的语义没有确认，不参与「任务不存在」判断。** 不认识的业务码保持当前状态，只记 WARN。**P3 不做**「连续 3 个互不相同的未知业务码 → `Unresolved`」：上游码值没确认前累计没有依据，记债 `TD-03-13`。「少判」比「误判死」好 —— 少判是任务多转一会儿，误判死是产物永久丢失。

#### 账号 / 权限问题怎么走

`classify()`（§5.3.1）只看 HTTP 状态：401/403 归到 `AuthFailed`，业务码不参与认证判断。

`AuthFailed` ⇒ **暂停队列，不重投**：提交阶段留 `pending`，查询阶段保持 `running`，换回 key 后继续。

**这条和 `expired` 是两条完全不同的路：**

| 信号 | 归类 | 记录 | 恢复 |
|---|---|---|---|
| HTTP 404 | `expired` | `Expired`（终态） | 换账号也没用 |
| HTTP 401/403 | `AuthFailed` | 提交阶段 `Pending` / 查询阶段 `Running`，都不重投 | 换 key 后继续 |

**上游真实码值没确认前，只认 HTTP 状态码。** 业务码不猜语义。

三个同时成立才标：HTTP 404、不是 5xx/网络/认证、**连续 3 次**（间隔用配置里的 `poll_interval_sec`）。

**计数必须落盘** —— 重启就归零的话，一个长跑任务永远攒不够 3 次。

```rust
// TaskRecord 加一个字段
pub gone_count: u32,    // 连续「明确不存在」的次数，命中别的响应就清零
```

| 上游响应 | `gone_count` |
|---|---|
| HTTP 404 | +1，达到 3 ⇒ `Expired` |
| 正常状态 | **清零** |
| 5xx / 网络 / 401 | 不变（不是「不存在」，也不是「存在」） |

一次抖动就判死，产物永远拿不回来。

#### 网络失败次数的口径

**统一用 `max_attempts`（默认 3），不是 5。**

| 位置 | 之前 |
|---|---|
| PRD | 3 次 |
| TECH 轮询 | 「连续 5 次查询失败」 |

改成：轮询查询失败也走 `attempt_count`，达到 `max_attempts` 转 `Failed`。

```rust
const MAX_QUERY_FAILURES: u32 = 3;   // = config.max_attempts 的默认值
```

**为什么统一：** 两个数字并存会让「为什么这条失败得比别人快」无法解释。

### 5.5 下载

```rust
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);  // 建连
const DOWNLOAD_TOTAL_TIMEOUT: Duration = Duration::from_secs(300);   // 整段总预算
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;                   // 512 MB

pub fn download(url: &str, part: &Path) -> Result<u64, Problem> {
    // 全局唯一 client；超时挂在请求上。blocking 没有独立 read_timeout，循环 deadline 再兜一层。
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .build()?;
    let deadline = Instant::now() + DOWNLOAD_TOTAL_TIMEOUT;
    let mut resp = client
        .get(url)
        .timeout(DOWNLOAD_TOTAL_TIMEOUT)
        .send()?;

    // ① Content-Type 先判
    let ct = header_lowercase(&resp, CONTENT_TYPE);
    if ct.contains("text/html") || ct.contains("text/xml") || ct.contains("application/xml") {
        return Err(Problem::verify("上游返回了错误页"));
    }

    // ② Content-Length 预检（有就看，没有也继续）
    if let Some(len) = resp.content_length() {
        if len > MAX_DOWNLOAD_BYTES {
            return Err(Problem::too_large(format!(
                "上游返回 {} MB，超过 512 MB 上限", len / 1024 / 1024
            )));
        }
    }

    // ③ 流式写，边写边查
    let mut file = File::create(part)?;
    let mut head = Vec::with_capacity(8);
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        if Instant::now() > deadline {
            return Err(Problem::network("下载超时（5 分钟）"));
        }
        let n = resp.read(&mut buf)?;
        if n == 0 { break; }

        if head.len() < 8 {
            let take = (8 - head.len()).min(n);
            head.extend_from_slice(&buf[..take]);
        }
        total += n as u64;

        // 没有 Content-Length 时的兜底
        if total > MAX_DOWNLOAD_BYTES {
            return Err(Problem::too_large("下载超过 512 MB，已中止"));
        }

        file.write_all(&buf[..n])?;
    }
    file.sync_all()?;

    // ④ 三道检查
    if total == 0 { return Err(Problem::verify("空响应")); }
    if head.len() < 8 || &head[4..8] != b"ftyp" {
        return Err(Problem::verify("不是 mp4"));
    }
    Ok(total)
}
```

**三个上限，各有各的语义：**

| 上限 | 语义 | 防什么 |
|---|---|---|
| `DOWNLOAD_CONNECT_TIMEOUT` 10s | 建立连接最多等多久 | 连不上时 worker 占槽 |
| `DOWNLOAD_TOTAL_TIMEOUT` 5min | **整段**最多花多久（连接 + 所有 read + 写盘） | 慢速持续传输（每秒 1 KB 也能拖 5 小时） |
| `MAX_DOWNLOAD_BYTES` 512 MB | 单次产物大小 | 上游返回无限流写满磁盘 |

blocking `reqwest` 没有按 read 的独立超时：唯一 client 只设 `connect_timeout`，目录 / 建单用请求级 30s，下载用请求级 300s，循环里的 `deadline` 再兜一层。三者都保留 —— 只有循环检查，socket 卡住时仍可能超过总预算；只有请求超时，某些读阻塞不会及时返回。

**512 MB 的依据：** 30 秒 4K 视频约 60 MB。512 MB 是 8 倍余量，正常任务碰不到。

**流式，不整段读内存。** 100 MB × 2 worker 整段读是 200 MB 峰值；流式是 64 KB × 2。

**看第 4–8 字节** —— mp4 的 `ftyp` 前面是 4 字节长度字段。

#### P2 子集：只下一次

P2 下载只尝试一次；任一步失败（网络、非 mp4、写盘、改名）⇒ `download_failed`，**不补下载、不下载重试**。补下载 / 下载重试 / `redownload` 归 P3。`.part` 启动清理 P2 不做（同 id 重下会覆盖自己的 `.part`，不影响正确性）。

#### 下载 → 改名的两步

```
① 下载 → <日期>/<id>.mp4.part               （临时，幂等键）
② rename → <日期>/<id>.mp4                  （内部名，幂等键）
③ rename → <日期>/<摘要>_<id>.mp4            （显示名，按 nameFormat）
```

**三步都是 `rename`，不是「打开句柄再写」。**

改名完成后写一条 `files` patch：`path` 存相对输出目录的路径（如 `2026-12-01/镜头推进_a3f9c1e2.mp4`），`name` 存最终显示名。之后 `view()` 直接读这两个字段，不再重算（§2.16）。

`create_target()` 返回句柄的用法**只适用于「直接写产物」**，下载走的是「先 `.part` 再 rename」，两者不能混：

| 做法 | 适用 | 问题 |
|---|---|---|
| `create_target()` 拿句柄直接写 | 一步写完 | **和 `.part` 冲突** |
| 下载到 `.part` → `rename` | 流式下载 | **改名目标可能已存在** |

**第 ② 步用 `replace_file`，第 ③ 步用 `rename_noreplace` 起手：**

```rust
fn rename_to_available(from: &Path, desired: &Path) -> io::Result<PathBuf> {
    // 第一次必须独占：目标存在 ⇒ 失败，绝不覆盖别的产物
    if rename_noreplace(from, desired).is_ok() {
        return Ok(desired.to_path_buf());
    }
    // 再试 _r1 .. _r999 —— 换名兜底，仍然独占，不覆盖任何已存在的产物
    let stem = desired.file_stem().unwrap().to_string_lossy();
    let dir = desired.parent().unwrap();
    for n in 1..=999 {
        let candidate = dir.join(format!("{stem}_r{n}.mp4"));
        if rename_noreplace(from, &candidate).is_ok() {
            return Ok(candidate);
        }
    }
    // 兜底：时间戳，仍然独占
    let candidate = dir.join(format!("{stem}_r{}.mp4", now_ms()));
    rename_noreplace(from, &candidate)?;
    Ok(candidate)
}
```

**第一次和 `_rN` 都必须独占。** 第一次目标存在 ⇒ 落到 `_rN`；`_rN` 是**换名**兜底，不是**覆盖**兜底 —— 同一条任务上一次重试留下的 `_r1`，不能被后一次静默覆盖（PRD §15「不覆盖」）。

**两个 rename 的分工：**

| 步骤 | 函数 | 为什么 |
|---|---|---|
| ② `.part` → `<id>.mp4` | `replace_file` | 同一个任务的幂等键，重复下载覆盖自己是对的 |
| ③ `<id>.mp4` → 显示名 | `rename_to_available` | 显示名可能和别的任务撞，第一步必须独占 |

**`replace_file` 在 Windows 上就是 `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`** —— 它能原子地覆盖已存在的目标，不需要先删。

**`rename_noreplace`**：Windows 用不带 `REPLACE_EXISTING` 的 `MoveFileExW`（目标存在 ⇒ `ERROR_ALREADY_EXISTS`）；Unix 用 `renameat2(RENAME_NOREPLACE)`，macOS 用 `renamex_np(RENAME_EXCL)`，都不可用时退到 `link(from, to)` + `unlink(from)`（目标存在时 `link` 返回 `EEXIST`）。定义见 §7.1。

**为什么不能「先检查存在再 rename」：** 两个任务同时算出同一个名字，都检查说不存在，然后都 rename，后一个覆盖前一个。独占 rename 把「检查」和「改名」合成一步。

**为什么 `.part` 不用 `create_target()`：** `.part` 名是确定的（`<id>.mp4.part`），同一个任务重复下载会覆盖自己，不存在冲突。

`<日期>/` 前缀由调用方用 `resolve_output(root, &config.output_dir)` 解析后拼，不在 `download()` 里拼目录。

#### 那 `create_target()` 还要吗

**要，但只用在「一次性写完整个文件」的场景**（比如导出 JSONL、写缩略图缓存）。下载是流式，走 `.part` + rename。

#### `.part` 清理

启动时扫**两个目录**：`resolve_output(root, &config.output_dir)`，以及 `config.previous_output_dir` 有值时再扫 `resolve_output(root, prev)`。删掉其中的 `.part`（当前目录 + 一层日期子目录），**不按 mtime 留窗口**：启动时单实例锁已持有、本进程还没开始下载，不存在并发写者；崩溃后立刻重启也能清掉。只扫一层，避免输出目录被指到更大的树时误删别人的 `.part`。

**不写死 `output/`** —— 输出目录能改到 `E:/videos`，写死会漏清真正的下载目录、误清无关目录。

#### 单产物

`done` 要求第一条成功结果可下载：

| 结果情况 | 状态 |
|---|---|
| 有 `status == 1` 且有 `url` 的结果 | `done` |
| 全部还在生成 | 继续轮询 |
| 有成功但没有 `url` | `no_artifact` |
| 全部失败 | `failed` |



**只取第一条可下载的结果** —— 本期一次生成 1 条产物，多余结果不落盘、不展示。

### 5.6 启动恢复

```rust
/// 启动扫到一条记录，决定接下来做什么。纯函数。
pub fn recover(r: &TaskRecord) -> Action {
    match r.status {
        // submitting 且有 task_id：理论上不该出现，但不能放着占槽
        Submitting if r.task_id.is_some() => Action::Queue(Job::Recheck),
        // submitting 但没 task_id：进程死在提交中
        Submitting => Action::ResetToPending,
        // 其余按状态表的 job
        _ => match row(r.status).job {
            Some(j) => Action::Queue(j),
            None => Action::Idle,
        },
    }
}

pub enum Action {
    Queue(Job),
    ResetToPending,
    Idle,
}
```

**`submitting` + 有 `task_id` 必须转 `Running` 排 `Recheck`，不能 `Idle`。**

`submitting` 是 `holds_slot = true`：如果放着不动，记录停在原地、槽位永不释放 —— 正是 worker 监督想避免的那个死法。

启动流程：

```
① 单实例判定（`instance`，失败 ⇒ 叫窗口 / 问一句 / 结束卡死实例，退出 0）；建日志（**先于 `data/lock`**）；抢 `data/lock`（目录保护）；生成 / 校验 `data/http-token`
② 清理残留：`logs/`、`data/` 下 `*.tmp` 全删（`.part` 清理 P2 不做）
③ 本机 HTTP 先起，`ready=false`
④ 扫 logs/ 全部记录，装 `AppState` / `CatalogStore` / `Runner` / `Service`
⑤ 逐条 recover()，把作业排进 `Runner` 的内存队列（`now < ready_at` 的延后）
⑥ READY = true
⑦ `runner.start()` 起发布线程 + 执行线程
```

**5000 个文件在机械盘 + 杀软下可能 10–30 秒** —— 所以界面先出，扫描后台跑，`/state` 在 `READY` 前返回 503。

**目录刷新（P1）**：启动先用 `data/cache/catalog.json` 出目录，窗口起来后后台 `refresh(force = true)` 一次；成功替换并清 `problems`，失败保留旧目录并记 `problems`，零可用仍是有效目录（`entries` 全是 `Unavailable`），不自动重试。P1 不加事件。P4 契约必须写死为：挂载时读 `snapshot()`、窗口重新聚焦时重读、手动刷新按钮调 `refresh(force = true)` 后重读。窗口一直不聚焦时，后台刷新完成不会自动改界面，这是无事件方案的已知代价，手动刷新必须保留。

**硬边界：上游没有任务列表接口。** `logs/<id>.json` 是唯一的任务清单；记录被删或文件损坏，无法向上游反查，程序也不重建。恢复只按已有记录走（`recover()`），不猜、不生成记录。建议用户备份 `logs/` 与 `output/`。记录带 `schemaVersion`，持久形状按严格解析读取；版本或字段对不上就按坏记录跳过，不向上游或缓存反推。丢了就是丢了。

### 5.7 删除

**单删与 P5 批量用同一个判据：`holds_slot` 为真的状态拒绝删除。**

```rust
// 唯一入口；Service::delete 先查 can_delete，再交给它真删
state.delete(id)
```

| 删什么状态 | 单删动作 |
|---|---|
| `draft` / `pending` / `unresolved` | 真删 |
| `done` / `failed` / `no_artifact` / `download_failed` / `expired` | 真删 |
| **`submitting` / `running` / `timeout`** | **拒绝**，返回 `Problem`，一个字节都不写 |

**为什么单删不开例外：**

| 删掉的状态 | 后果 |
|---|---|
| `submitting` | 素材已传、建单可能已扣点，`task_id` 却写不进去（`patch` 走 `load_one` 返回 `Err`），只进 `run.log`；钱花了，凭据没了 |
| `running` | `task_id` 随记录一起删，上游跑完无法对账、无法补下载 |
| `timeout` | 上游还在跑且 `job = Recheck` 在跟进，删了并发位立刻空出，设 2 实跑 3 |

`can_delete = !row(status).holds_slot` 与 `slots_in_use()` 读的是同一个字段——不是新增一条规则，是同一条事实的第二个用法。单删开例外会让「能删的记录仍占着槽」同时成立，两个计数长期对不上。

**没有「取消」接口** —— 上游不提供，所以「想立刻停」这件事本期做不到。

#### 不占槽的记录真删

**没有墓碑，没有 `deleted` 字段。** 竞态由结构保证：

```
提交线程拿到 task_id 准备落盘
  → write(root, id, Patch { task_id, status: Running })
  → write() 内部 load_one(root, id)
  → 文件不存在 ⇒ 返回 NotFound
  → 提交线程记一行日志，不写、不下载
```

**「文件不存在」本身就是墓碑。**

### 5.8 重试

```rust
write(root, id, Change::Patch(RecordPatch {
    status: Some(Pending),
    clear: vec![Clear::TaskId, Clear::Files, Clear::Error],
    attempt_count: Some(0),
    upload_attempts: Some(0),       // 重试要重新上传
    timeout_count: Some(0),
    busy_retries: Some(0),
    ready_at: Some(0),              // 清掉旧的退避到期时间
    ..Default::default()
}))?;
```

**一次写完。** 分两次写会留下「status = pending 但 taskId 还是旧的」的中间态。

`error` 必须走 `Clear::Error`，不能写 `error: Some(None)` —— `RecordPatch` 的 `None` 是「不动」，见 §3.2。

重试是**同一条记录**，不新建。旧产物留在磁盘，新产物加 `_rN`。

`attempts` 数组累积所有尝试 —— 对账时以最后一次为准，历史都在。

### 5.9 三种变更的统一形状

| 变更 | 意图 | 提交 | 清理 |
|---|---|---|---|
| 发布 | `status: draft → pending` | 后台逐条写 | `clear: [Seq]` |
| 删除 | `AppState::delete` | 删文件，不 load | — |
| 重试 | `status: failed → pending` | 一次写 | `clear: [TaskId, Files, Error]`；重置 `attempt_count` / `upload_attempts` / `timeout_count` / `busy_retries` / `ready_at` |

**崩溃恢复只有一条规则**：扫记录，`recover()` 决定动作。没有跨文件事务。

---

## 6. 上游契约

**base URL**：`https://ai-api.linkfox.com`
**鉴权**：`Authorization: Bearer <LINKFOX_API_KEY>`

### 6.1 四个端点

| 用途 | 方法 | 路径 | 花钱 |
|---|---|---|---|
| 拉模型目录 | GET | `/image/video/model/config/list?bizType=30` | 否 |
| 上传素材 | POST | `/image/v2/uploadByBase64` | 否 |
| 创建任务 | POST | `/image/v3/make/imageToVideo` | **是** |
| 查询任务 | POST | `/image/v2/make/info` | 否 |

`bizType=30` 是**唯一**接受的目录来源。

**成功判定：HTTP 2xx + `code == 200`（整数或字符串）才是成功。** `code != 200` 是业务错误，不是网络错误。成功码统一 `200`，没有别的成功值。

**拉目录不带鉴权。** 只有这个 GET 请求是例外：

```
Referer: https://wiki.linkfox.com/
User-Agent: <浏览器 UA>（原型用 Mozilla/5.0）
```

不带 `Authorization`。上传 / 建任务 / 查询才带 `Authorization: Bearer <LINKFOX_API_KEY>`。

**目录加载顺序：** 拉 13 个 → 只按 `config.models` 白名单保留 4 个；维护中的模型保留为 `ModelEntry::Unavailable`（reason「维护中」），不解析能力、不丢出列表。

### 6.2 创建任务的请求体

```json
{
  "videoType": "doubao-seedance-2-0-mini",
  "videoTime": 5,
  "prompt": "商品展示，镜头缓慢推进",
  "resolution": "480P",
  "aspectRatio": "9:16",
  "imageUrl": "https://.../a.jpg"
}
```

| 字段 | 何时带 | 值从哪来 |
|---|---|---|
| `videoType` | **恒带** | `model.api_code`（**不是 `code`**） |
| `videoTime` | 恒带 | `plan.duration` |
| `prompt` | 恒带 | `plan.prompt` |
| `resolution` | 恒带 | `plan.resolution` |
| `imageUrl` | **恰好 1 张图** | 上传返回的 `data.viewUrl`（不是 base64） |
| `imageList` | **2 张及以上** | 同上，数组 |
| `aspectRatio` | **恒带** | `plan.ratio` |
| `voice` | 仅 `true` 时 | `plan.voice` |

**请求体固定不带 `outputNum`、`video`、`audio`。**

**`imageUrl` 和 `imageList` 互斥**，不是两个都带。

**所有模型都支持比例，`aspectRatio` 恒带 `plan.ratio`** —— 默认 `9:16`；换模型不支持时取第一个支持值并提示用户。

**`videoType` 必须是 `api_code`** —— 13 个模型的 `code` 和 `api_code` 全部不同，传错的那个接口不报错，会按另一个模型生成。

### 6.3 查询与上传

查询请求：`{ "id": "2127604932748652544" }`

查询响应：

```json
{
  "code": 200,
  "data": {
    "id": "2127604932748652544",
    "status": 3,
    "errorMsg": "",
    "resultList": [
      { "status": 1, "url": "https://.../out.mp4", "outputIndex": 0 }
    ]
  }
}
```

**两套状态枚举不能混：**

| 层 | 值 | 含义 |
|---|---|---|
| 任务级 `status` | 1 / 2 / 3 / 4 | 排队 / 生成中 / 成功 / 失败 |
| 结果级 `status` | 0 / 1 / 2 | 生成中 / 成功 / 失败 |

任务 `3` = 成功，结果 `0` = 还在生成。

#### 上传：base64 换 URL

**两段式，别混：**

```
本地文件 ──base64──▶ Linkfox /uploadByBase64 ──▶ viewUrl（公网 https）
                                                      │
                                                      ▼
                                           建任务时带这个 URL
```

**本地文件不直接进建任务请求** —— 它先换成公网 URL，建任务只认 URL。

请求体：

```json
{
  "fileName": "a.jpg",
  "base64": "/9j/4AAQSkZJRgABAQ..."
}
```

| 字段 | 说明 |
|---|---|
| `fileName` | 文件名，只用于上游展示 |
| `base64` | **裸 base64，不带 `data:image/jpeg;base64,` 前缀** |

响应：

```json
{ "code": 200, "data": { "viewUrl": "https://.../a.jpg?Expires=..." } }
```

`viewUrl` **8 小时过期** —— 不落盘，每条提交前现传。

```rust
pub fn publish(spec: &Spec) -> Result<String, Problem> {
    match &spec.source {
        Source::Url(u) => Ok(u.clone()),        // 已经是 URL ⇒ 透传
        Source::Local(path) => {
            let bytes = std::fs::read(path)?;
            let b64 = base64_encode(&bytes);     // 裸 base64
            let resp = post(UPLOAD_PATH, json!({
                "fileName": path.file_name(),
                "base64": b64,
            }))?;
            resp.pointer("/data/viewUrl")
                .and_then(|v| v.as_str())
                .map(String::from)
                .ok_or_else(|| Problem::upload("上传成功但响应里没有 viewUrl"))
        }
    }
}
```

**已经是 http(s) URL 的素材直接透传，不上传。** 用户可以直接贴公网图片地址。

#### 为什么是 base64 而不是 multipart

`uploadByBase64` 是上游唯一的上传端点 —— 它只收 base64。没有 multipart 接口。

代价是内存峰值 4 倍（读 → base64 → 拼 JSON → 序列化），所以上传串行（§5.3）。

#### typed 传输与错误形状（P2）

`adapters::http::Http` 同时实现 `CatalogTransport` 与 `LinkfoxTransport`，仍是唯一 `reqwest` 客户端；上游字段名只出现在这个文件。

```rust
pub(crate) trait LinkfoxTransport: Send + Sync {
    fn upload(&self, file_name: &str, bytes: &[u8]) -> Result<String, UpstreamError>;
    fn create_task(&self, request: &CreateTaskRequest) -> Result<CreateTaskResult, UpstreamError>;
    fn query_task(&self, id: &str) -> Result<QueryTaskResult, UpstreamError>;
    fn download(&self, url: &str, part: &Path) -> Result<u64, UpstreamError>;
}
```

`UpstreamError { http_status, code, message, raw, fault }`；`Fault` → `ErrorClass` 的唯一映射：

| `Fault` | 判据 | `ErrorClass` |
|---|---|---|
| `Timeout` / `Connect` | 超时、建连失败 | Transient |
| `Status(http)` | 非 2xx | 按 §5.3.1 查 `http` |
| `Business` | 2xx 且 `code != 200` | Hard |
| `MissingKey` | `data/.env` 没有 key | AuthFailed |
| `Protocol` | 2xx、`code = 200` 但 JSON 或必需字段缺失 | Hard |

建单成功但响应无 `task_id` 走 `Protocol`，错误文案固定为「结果未知，可能已扣点，未自动重试」，**绝不重提**。

### 6.4 目录漂移检测

上游把 `supportedResolutions` 改名，程序会静默收敛成空列表 —— 用户看到「这个模型什么都不能选」，没人知道为什么。

```rust
if code.is_empty() || api_code.is_empty()
    || resolutions.is_empty() || durations.is_empty()
{
    warn!("模型数据不完整，已跳过：code={code:?}");
    return None;   // 该模型在 Catalog.entries 里是 Unavailable
}
```

**未知字段不报错**（上游加字段是正常的），**必需字段缺失才告警**。

| 目录拉不到 | 处理 |
|---|---|
| 有缓存 | 用缓存，提示「目录为缓存」 |
| 无缓存 | **不能发布** |
| 缓存超 24 小时 | P1 不判定；P4 需要时由 `CatalogSnapshot` 给明确字段，消费者不自算 |

---

## 6.5 导入的边界

三个坑：文件太大、相对路径、格式混合。

### 6.5.1 文件大小与单行长度

HTTP 接口有 8 MB 上限（`MAX_BODY`），**本地导入没有** —— 用户可以直接拖一个 500 MB 的 jsonl 进来。

```rust
const MAX_IMPORT_BYTES: u64 = 16 * 1024 * 1024;   // 16 MB
const MAX_IMPORT_LINES: usize = 5000;             // 条数上限
```

| 检查 | 不通过 |
|---|---|
| 条数 ≤ 5000 | 「这个文件有 8000 条，超过 5000 条导入上限」 |
| 文件 ≤ 16 MB | 「这个文件 48 MB，超过 16 MB 导入上限」 |

**为什么本地也要限：** 导入是一次性读入的；500 MB 文件直接吃满内存。16 MB 远大于 5000 条约 300 字节的体量，条数上限按 5000 执行。

**不再按单行限大小**：一行就是一个 JSON 对象，总字节已经受限；素材是否过大由入队时的 `admit` 判断。

**流式读，不 `read_to_string`：**

```rust
fn read_lines_limited(path: &Path) -> Result<Vec<String>, Problem> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_IMPORT_BYTES {
        return Err(Problem::too_large(format!(
            "这个文件 {} MB，超过 16 MB 导入上限",
            meta.len() / 1024 / 1024
        )));
    }

    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut lines = Vec::new();
    let mut buf = Vec::new();
    let mut lineno = 0u32;

    loop {
        buf.clear();
        // 分段读：fill_buf/consume，超过 cap 立刻停，不整行分配
        let n = read_line_capped(&mut reader, &mut buf, MAX_LINE_BYTES)?;
        if n == 0 { break; }
        lineno += 1;
        if lineno > MAX_IMPORT_LINES as u32 {
            return Err(Problem::too_large("超过 5000 条导入上限"));
        }

        let line = String::from_utf8(buf.clone())
            .map_err(|_| Problem::invalid(format!("第 {lineno} 行不是 UTF-8")))?;
        let line = line.trim_end_matches(['\r', '\n']);
        if !line.is_empty() { lines.push(line.to_string()); }
    }
    Ok(lines)
}

/// 读一行，超过 cap 立刻返回错误 —— 不把整行读进内存。
/// 用 fill_buf/consume 分段拷：每次只看 BufReader 的内部缓冲，
/// 命中换行就停，没命中才 consume 这一小段。
fn read_line_capped<R: BufRead>(r: &mut R, buf: &mut Vec<u8>, cap: usize) -> io::Result<usize> {
    loop {
        // 作用域包住 available：consume 必须等这块不可变借用结束
        let (done, used) = {
            let available = match r.fill_buf() {
                Ok(b) => b,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if available.is_empty() { return Ok(buf.len()); }   // EOF

            let (done, used) = match available.iter().position(|&b| b == b'\n') {
                Some(i) => (true, i + 1),
                None => (false, available.len()),
            };
            if buf.len() + used > cap {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("单行超过 {} MB", cap / 1024 / 1024),
                ));
            }
            buf.extend_from_slice(&available[..used]);
            (done, used)
        };
        r.consume(used);
        if done { return Ok(buf.len()); }
    }
}
```

**`BufReader::lines()` 和 `read_until` 都拦不住大行** —— 它们在返回这一行之前已经把整行读进 `buf`，`total > cap` 是读完才判。一个 100 MB 的单行照样先分配 100 MB。

`fill_buf` / `consume` 每次只暴露内部缓冲（默认 8 KB）：命中换行才拷贝到 `buf`，没命中就 `consume` 后继续。任何时刻的内存占用封顶在 `cap` + 一个缓冲块，且超限在读满 `cap` 的当下就报错，不等整行。

**文件大小先看 `metadata`** —— 不打开就知道超没超，避免白读。

### 6.5.2 相对路径素材

`images: ["a.jpg"]` 这种相对路径，相对谁？

**规则：相对 jsonl 文件所在目录。**

```
D:/batch/
├── prompts.jsonl        ← 里面写 "images": ["a.jpg"]
└── a.jpg                ← 解析成 D:/batch/a.jpg
```

```rust
fn resolve_spec(raw: &str, base: &Path) -> Spec {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return Spec { source: Source::Url(raw.into()), kind: kind_from_ext(raw) };
    }
    let p = Path::new(raw);
    let abs = if p.is_absolute() { p.to_path_buf() } else { base.join(p) };
    Spec { source: Source::Local(abs), kind: kind_from_ext(raw) }
}
```

| 写法 | 解析成 |
|---|---|
| `D:/a.jpg` | `D:/a.jpg`（绝对，原样） |
| `a.jpg` | `<jsonl 所在目录>/a.jpg` |
| `./sub/a.jpg` | `<jsonl 所在目录>/sub/a.jpg` |
| `../shared/a.jpg` | `<jsonl 所在目录>/../shared/a.jpg`（规范化后） |
| `https://...` | URL，透传不上传 |

**为什么相对 jsonl 而不是相对工作区：** 用户打包一批素材 + jsonl 一起发给同事，整个文件夹搬到哪都能用。相对工作区的话，换个工作区就全失效。

**路径规范化后如果跑出 jsonl 目录之外**（`../../etc/passwd`），**不阻止但记日志** —— 这是本地工具，用户导入自己的文件，没有安全边界可言。日志记一行方便排查「为什么导入了奇怪的东西」。

**导入后记录的 `images` 存绝对路径** —— 相对路径只在解析那一刻有用，存进记录必须是绝对的，否则换个工作区就找不到。

### 6.5.3 一个文件只能一种格式

两种格式都保留，因为「只写提示词批量跑」和「每行参数独立」是两种真实用法；拒绝的是**混用**。

首行决定整份文件的格式，后续行必须同一种：

```rust
fn detect_format(first: &Value) -> Format {
    let has_model = first.get("model").is_some();
    let has_res = first.get("resolution").is_some();
    let has_dur = first.get("duration").is_some();

    if has_model || has_res || has_dur {
        Format::Queue       // 完整任务
    } else if first.get("prompt").is_some() {
        Format::Prompts     // 只有提示词
    } else {
        Format::Unknown
    }
}
```

| 情况 | 处理 |
|---|---|
| 全部 `prompts` | 参数用编辑区当前值 |
| 全部 `queue` | 参数用文件里的 |
| **首行之后出现另一种格式** | **整份拒绝**，报行号 |
| 某行两种都不像 | **整份拒绝**，报行号 |

导入完成只报条数和格式，不再出现「同一批参数来源不一致」的提示。

**为什么不让混用：** 逐行判形状会让测试矩阵翻倍，而且同一批任务的参数来源不一致；禁止只需要一个首行判断加一行行号检查。

### 6.5.4 格式识别失败

```rust
Format::Unknown => {
    problems.push(Problem::invalid(format!(
        "第 {i} 行：既不像 prompts.jsonl（要有 prompt + images）\
         也不像 queue.jsonl（要有 prompt + model + resolution + duration）"
    )));
}
```

**整份拒绝，不是跳过那行。** 理由：格式识别不出来说明用户搞错了文件，跳过会让他以为「导入了 8 条」实际只进了 7 条。

完整的报错：

```
第 7 行：既不像 prompts.jsonl（要有 prompt + images）
         也不像 queue.jsonl（要有 prompt + model + resolution + duration）
         这一行的字段是：prompt, images, foo
共 1 处错误，未导入任何一条。
```

**把「这一行实际有什么字段」列出来** —— 用户一眼看出是多了个 `foo` 还是少了个 `model`。

### 6.5.5 导入的三道闸

```
① 文件大小 ≤ 16 MB，单行 ≤ 1 MB        ← 防内存
② 逐行解析 + 格式识别 + 字段校验        ← 防脏数据
③ 素材 admit(images)（存在、格式、单文件大小、合计 150 MB）  ← 防发布时炸
```

**全部通过才写记录。** 任何一道失败 ⇒ 一条都不导入。

---

## 6.6 离线（看上一次请求的成败，不探活）

PRD §离线：判断依据是**上一次请求的成败**，不主动探活；点发布 / 下载 / 重试失败时提示变成「当前离线」，下一次操作成功自动消失。旧稿的「每 60 秒拉一次目录」已废弃（PRD 明确否掉）。

**观测点**：`adapters::http::Http` 是唯一出网点（`post_json` / `download` / `fetch_catalog`），三个入口在返回前把结果交给 `NetStatus::observe`；判定是同文件的纯函数 `reachability(...) -> Option<bool>`（`None` = 无观测）。

| 结果 | `reachability` |
|---|---|
| 2xx 且业务码 200 / `Fault::Business` / `Fault::Protocol` / 4xx | `Some(true)`（有响应就说明网络通） |
| `Fault::Timeout` / `Fault::Connect` / 5xx / `HttpError::Body` | `Some(false)` |
| `Fault::MissingKey`（请求没发出去） | `None`（不变） |

**真源与接线**：`NetStatus { online: AtomicBool, listener: OnceLock<Arc<dyn OnlineListener>> }` 在 `adapters/http.rs`，唯一写者是 `Http`，唯一读者是 `Service::ui_state`（输出 `online`）。`adapters` 不许 `use crate::app`，所以适配器只定义端口、不构造事件：

```rust
pub(crate) trait OnlineListener: Send + Sync {
    fn online_changed(&self, online: bool);
}
```

`app` 侧实现放 `startup.rs`（装配，不是新原语），把回调转成事件：

```rust
struct OnlineEvents(Events);

impl OnlineListener for OnlineEvents {
    fn online_changed(&self, online: bool) {
        self.0.emit(Event::OnlineChanged { online });
    }
}
```

装配在 `startup::finish`：`Events` → `Http::new(root)` → `let net = http.net_status()` → `net.set_listener(Arc::new(OnlineEvents(events.clone())))` → `Service::new(…, net)`。`Http::new(root)` 签名不变，`net_status()` 只给 app 一个读句柄。

**只在翻转时发事件** —— `observe` 只处理 `Some`，先 `swap`，前后相等不回调；连续失败只有第一条事件。界面收到 `net:online_changed` 只重拉 `get_state`。

**离线不清目录缓存** —— 缓存还在，只是标「离线」；目录加载问题（`problems`）不算离线。

**初始值 `true`** —— 启动不探，第一次请求失败才知道离线。

---

## 7. 文件与原子性

### 7.1 原子写（含 fsync）

```rust
pub fn write_atomic_durable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = sibling_tmp(path);
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;              // Windows: FlushFileBuffers
    }
    replace_file(&tmp, path)?;
    Ok(())
}

fn sibling_tmp(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{:08x}.tmp", std::process::id(), rand_u32()));
    path.with_file_name(name)
}
```

**临时名带 pid + 随机后缀** —— 固定 `.tmp` 会让同一文件两次写撞同一个临时名，历史残留也会被覆盖。

#### Unix

```rust
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)?;

    // 目录 fsync：Linux 支持，macOS 会返回 EINVAL
    if let Some(dir) = to.parent() {
        match File::open(dir).and_then(|d| d.sync_all()) {
            Ok(()) => {}
            // macOS 上对目录 fd 做 fsync 会 EINVAL —— 忽略
            #[cfg(target_os = "macos")]
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
```

**macOS 上对目录 fd 做 `fsync` 返回 `EINVAL`** —— 直接 `?` 会把一次正常的 `rename` 变成写入失败。

**macOS 的替代方案：** 对**文件本身**用 `F_FULLFSYNC`（比 `fsync` 更强，真的写到盘）：

```rust
#[cfg(target_os = "macos")]
fn full_fsync(file: &File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let ret = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) };
    if ret == -1 { return Err(io::Error::last_os_error()); }
    Ok(())
}
```

`write_atomic_durable` 里：macOS 用 `F_FULLFSYNC`，其他 Unix 用 `sync_all()`。

**承诺分平台：**

| 平台 | 进程崩溃 | 断电 |
|---|---|---|
| Linux | 安全 | 安全 |
| macOS | 安全 | **安全**（`F_FULLFSYNC`） |
| Windows | 安全 | 安全（`MOVEFILE_WRITE_THROUGH`） |

#### Windows

```rust
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let f: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let t: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
    let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0x1 | 0x8) };
    if ok == 0 { return Err(io::Error::last_os_error()); }
    Ok(())
}
```

**承诺分平台：**

| 平台 | 进程崩溃 | 断电 |
|---|---|---|
| Linux / macOS | 安全 | **安全** |
| Windows | 安全 | **安全**（`MOVEFILE_WRITE_THROUGH`） |

**不保证：不丢更新。** 并发「读→改→写」仍会互相覆盖 —— 所以有 §3.1 的唯一写入口。

#### 独占 rename（不覆盖已有目标）

```rust
#[cfg(windows)]
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let f: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let t: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // 只有 MOVEFILE_WRITE_THROUGH，没有 MOVEFILE_REPLACE_EXISTING：
    // 目标存在 ⇒ ERROR_ALREADY_EXISTS
    let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), 0x8) };
    if ok == 0 { return Err(io::Error::last_os_error()); }
    Ok(())
}

#[cfg(unix)]
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    // Linux: renameat2(AT_FDCWD, from, AT_FDCWD, to, RENAME_NOREPLACE)
    // macOS: renamex_np(from, to, RENAME_EXCL)
    // 系统不支持时：link(from, to)?; unlink(from)?
    //   —— 目标存在时 link 返回 EEXIST，同样不覆盖
}
```

**它和 `replace_file` 是两种语义，不能混用：** `replace_file` 覆盖目标（原子写、同一任务的 `.part` 落盘）；`rename_noreplace` 目标存在就失败（显示名抢注，§5.5）。

### 7.2 单实例：两层

| 层 | 管什么 | 实现 |
| --- | --- | --- |
| ① `adapters::instance` | **本 app 是否已有实例**（与 exe 放哪无关） | Windows `CreateMutexW` + `ERROR_ALREADY_EXISTS`；Unix `flock` 临时文件。`Guard` 活到进程退出 |
| ② `adapters::lock::FileLock` | **这个 `data/` 是否被别的进程写着** | `data/lock`，Windows `share_mode(0)` 独占打开、Unix `libc::flock(LOCK_EX | LOCK_NB)` |

**为什么不是一层**：`FileLock` 锁的是 `<exe 目录>/data/lock`，把 exe 拷到两个目录就能起两个实例。单实例的粒度必须是「一个 app 一个实例」，所以 ① 用系统级互斥；② 降级为目录保护（同一目录、不同版本 exe 的极端情况）。

**判定放在 `run()` 最前，早于建窗口** —— WebView2 在 `setup` 之前创建，两个实例撞上时 WebView2 先失败 ⇒ Tauri panic ⇒ 闪退。

**冲突处置**（`adapters::window`）：`FindWindowW` 找窗口 → `SendMessageTimeoutW(WM_NULL, SMTO_ABORTIFHUNG, 1s)` 判响应：

| 结果 | 动作 |
| --- | --- |
| `Responsive` | restore + `SetForegroundWindow` + `FlashWindowEx`（前台激活可能被系统拒绝，闪烁兜底）→ `exit(0)` |
| `Hung` | MessageBox「无响应（PID x），结束它并继续？」→ 是：`TerminateProcess` → 重试 `instance::acquire` 一次 |
| `Missing` | MessageBox「还在运行或正在退出，界面没出现请去任务管理器」→ `exit(0)` |

**不误杀**：1 秒超时或 `SMTO_ABORTIFHUNG` 提前中止才判 `Hung`；`TerminateProcess` 之前必须用户点「是」。第二实例退出码 `0`（不是错误）；`exit(4)` 只给「`data/` 被占」。

**两层都没有残留问题** —— 句柄 / mutex 随进程销毁自动释放。`data/lock` 文件一直都在，它是锁的载体。

**日志必须先于 `data/lock`** —— 锁冲突是唯一「连 `run.log` 都没有」的启动失败，否则用户只看到「双击没反应」。

### 7.3 数据目录

**不能假设「程序同级目录可写」。**

| 场景 | 同级可写 |
|---|---|
| Windows 便携 exe | 可以 |
| Windows 装在 `Program Files` | **不行** |
| macOS `.app` 包内 | **不行**（只读，且破坏签名） |

**根目录 = 工作区，下面直接挂 `data/`、`logs/`、`output/`。**

| 场景 | 根目录 |
|---|---|
| Windows 便携 | `<exe 所在目录>` |
| Windows 安装版 | `%APPDATA%\link-video` |
| macOS | `~/Library/Application Support/link-video` |

Program Files 安装版的配置是 `%APPDATA%\link-video\data\config.json`。

**探测必须真的写文件**，不能看 `permissions().readonly()` —— Windows 上 ACL 拒绝时它仍是 false。

```
① 试 exe 同级 → 建 data/.writable-test
② 失败则试平台用户目录
③ 都失败 ⇒ 弹框说明原因与候选路径，退出
```

### 7.4 日志：结构化 + 白名单

**固定行格式：**

```
2026-12-01 04:12:33.123 INFO  a3f9c1e2 submit        model=SEED_MINI res=480P dur=5 cost=35
2026-12-01 04:12:35.001 INFO  a3f9c1e2 got_task_id   task_id=2127604932748652544
2026-12-01 04:16:41.882 WARN  a3f9c1e2 upstream_error http=500 body="Internal Server Error"
```

格式：`{时间} {级别} {短码|--------} {事件} {k=v 空格分隔}`

**只写允许写的字段**（白名单，不是黑名单）：

| 事件 | 允许的字段 |
|---|---|
| `submit` | `model` `res` `dur` `cost` |
| `got_task_id` | `task_id` |
| `state` | 状态名 |
| `upstream_error` | `http` `body`（截 200 字） |
| `retry` | `attempt` `next` |
| `download` | `bytes` `ms` |
| `upload` | `kind` `bytes` `ms` |
| `panic` | `worker` `msg` |

**提示词、素材路径、API Key、完整 URL 一律不进日志。**

黑名单永远漏 —— 提示词里带客户名、错误原文带完整 URL、诊断包一复制就发出去。

#### `body` 脱敏

```rust
static SECRET_PARAMS: OnceLock<Regex> = OnceLock::new();

fn secret_params() -> &'static Regex {
    SECRET_PARAMS.get_or_init(|| Regex::new(concat!(
        r"[?&](Signature|OSSAccessKeyId|Expires",
        r"|X-Amz-Signature|X-Amz-Credential|X-Amz-Security-Token",
        r"|token|access_token|api_key|apikey)=[^&\s\"]+"
    )).unwrap())
}
```

正则**只编译一次**（`OnceLock`），不每次调用重编译。

#### 日志串行

十个 worker 同时写会交错半行。

```rust
struct LogSink {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

impl LogSink {
    pub fn line(&self, level: Level, code: &str, event: &str, fields: &[(&str, &str)]) {
        let text = format_line(level, code, event, fields);   // 锁外格式化

        // 中毒不 panic —— 日志是旁路，任何失败都不许影响跑批
        let Ok(mut guard) = self.file.lock() else { return };

        // 句柄为空 ⇒ 重开（上次写失败过）
        if guard.is_none() {
            *guard = open_log(&self.path).ok();
        }
        let Some(f) = guard.as_mut() else { return };

        if f.write_all(text.as_bytes()).is_err() {
            *guard = None;   // 丢句柄，下一行重开
        }
    }
}
```

**两个修正：**

| 问题 | 修法 |
|---|---|
| 写失败后 `*guard = None`，但下次 `get()` 拿到同一个 `None`，**永远不再写** | 开头 `if guard.is_none() { 重开 }` |
| `lock().unwrap()` 中毒后每次 panic | `let Ok(...) else { return }` |

**日志是旁路，任何失败都不许影响跑批** —— 包括锁中毒。

**重开失败也不报错** —— 盘满了就是写不进去，每行重试一次开文件，开销可忽略。

**锁只保护「拼好的一整行 + 一次 `write_all`」**，轮转也在这把锁内。

8 MB 轮转成 `run.log.1`，只留一份历史。

### 7.5 内存与缓存

长跑几百条任务，内存只涨不落 = 迟早 OOM。三个源头，各自定上限。

#### 一、缩略图缓存：磁盘 LRU

`data/cache/thumbs/` 按需生成，**没有上限就会一直长**。素材库放 5000 张图，缓存就是 5000 个 jpg。

```rust
const THUMB_CACHE_MAX_BYTES: u64 = 500 * 1024 * 1024;   // 500 MB
const THUMB_CACHE_MAX_FILES: usize = 5000;
```

**淘汰规则：按 `atime` 最旧的先删**，直到总量和文件数都在限内。

| 触发时机 | 说明 |
|---|---|
| 每批缩略图生成完之后 | 检查一次总量（`thumbs_for` 末尾调一次 `evict`，不是每张一次 —— 5000 缓存时 200 张 = 100 万次 stat） |
| 启动时 | 扫一次目录 |
| 用户点「清空缓存」 | 全删 |

```rust
fn evict_thumbs(dir: &Path) -> io::Result<()> {
    let mut entries: Vec<(PathBuf, u64, SystemTime)> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.path(), m.len(), m.accessed().ok()?))
        })
        .collect();

    let total: u64 = entries.iter().map(|(_, s, _)| s).sum();
    if total <= THUMB_CACHE_MAX_BYTES && entries.len() <= THUMB_CACHE_MAX_FILES {
        return Ok(());
    }

    // 最旧的先删
    entries.sort_by_key(|(_, _, at)| *at);
    let mut cur = total;
    let mut count = entries.len();
    for (path, size, _) in entries {
        if cur <= THUMB_CACHE_MAX_BYTES && count <= THUMB_CACHE_MAX_FILES { break; }
        if fs::remove_file(&path).is_ok() { cur -= size; count -= 1; }
    }
    Ok(())
}
```

**500 MB / 5000 个** —— 一个缩略图约 100 KB，5000 个就是 500 MB，两个上限同时管。

**解码前先看像素数**：`width * height > 40_000_000` 直接不生成（返回 `None`，界面给占位图）。一个 20 MB 的 JPEG 可以解出 100 MP ≈ 400 MB 位图，没有这条线，缩略图自己就能把内存打爆。

**缩略图统一存 png**：没有质量参数要调，`<key>.png` 一把梭；key = `hash(源路径 + mtime + 字节数)`（`DefaultHasher`，缓存标识不是安全用途）。

**「清空缩略图缓存」清内容、保留目录**：下一次生成直接写进来，不用重建目录。

**为什么用 `atime` 不用 `mtime`：** 缩略图生成后不会被改（`mtime` 固定），只有被读过才更新 `atime`。用 `mtime` 淘汰会变成「按生成顺序删」，常用的和不常用的没有区别。

**Windows 上 `atime` 可能被禁用**（`NtfsDisableLastAccessUpdate` 默认开）。降级用 `mtime` —— 效果差一点，但不会坏。

#### 二、内存里的缩略图：不缓存

**界面显示的缩略图不进内存缓存。** 每次渲染 `<img src="file://...">` 由 WebView 自己管，退出面板就释放。

**为什么不在 Rust 侧缓存：** 一个 100 KB 的 jpg 解码成位图是 4 MB（1024×1024×4）。缓存 100 个就是 400 MB —— 而磁盘上的 jpg 才 10 MB。**缓存解码结果是最不划算的缓存。**

#### 三、base64 上传：串行 + 单条上限

已在 §5.3 定过：

| 措施 | 峰值 |
|---|---|
| 上传串行 | 同时只有 1 条在上传 |
| 单条合计 ≤ 150 MB | 逐张上传，峰值按最大单张，不按合计预算 |

**不做上传前可用内存预检**：上传逐张进行，峰值按最大单张算，不是合计 150 MB × 4；平台读数不可靠。OOM 由系统兜底并记录诊断。

#### 四、全局内存水位

内部只保留一个硬阈值：进程 RSS 达到阈值时暂停新任务提交，正在跑的继续。阈值不向用户展示、不可调，不做黄/红两档；PRD 不写具体数字。

进程 RSS 平台实现：

| 平台 | API |
|---|---|
| Windows | `GetProcessMemoryInfo` 的 `WorkingSetSize` |
| macOS | `task_info(mach_task_self(), MACH_TASK_BASIC_INFO)` 的 `resident_size` |

**为什么不自动重启或自动清理：** 用户可能正在看某个东西。自动动作会让「刚才还在的」突然消失。

#### 五、OOM 崩溃后的恢复

**OOM 和 `kill -9` 不属于 panic 路径** —— worker 监督（§12）管不到，`recover()` 只能靠落盘状态。

| 崩溃时这条在 | 落盘状态 | 重开后 |
|---|---|---|
| 上传中（还没建单） | `Submitting`，无 `task_id` | `recover` → `ResetToPending`，重传 |
| 建单请求已发出，响应没回来 | `Submitting`，无 `task_id` | 同上 —— **可能重复扣点**（§9.1 的已知窗口） |
| 拿到 `task_id` 但还没落盘 | `Submitting`，无 `task_id` | 同上 —— **可能重复扣点** |
| 拿到 `task_id` 且已落盘 | `Running` | `recover` → `Queue(Recheck)` |
| 轮询中 | `Running` | 同上 |
| 下载中 | `Running` | 同上，重新下载（`.part` 会被清） |
| 写记录时 | 上一个成功状态 | 那条状态重做 |

**能覆盖的和不能覆盖的：**

| 情况 | 能自动恢复 | 代价 |
|---|---|---|
| `submitting` 无 `task_id` | 是 | 可能重复扣点（窗口极小） |
| `running` | 是 | 无 |
| `download_failed` | 是 | 无 |
| **内存里的未落盘状态** | **否** | 最多丢一个攒批周期的状态（约 1 秒） |

**`durable` 的那几个边界（拿到 `task_id`、发布、删除）就是为了让 OOM 之后损失最小。**

#### 六、崩溃现场

OOM 被杀时来不及写任何东西。**能留的只有「最后一条日志」和「落盘状态」。**

日志里能看出崩溃前在做什么：

```
2026-12-01 04:12:33.123 INFO  a3f9c1e2 upload   kind=Image bytes=12582912 ms=3400
2026-12-01 04:12:36.500 INFO  a3f9c1e2 submit   model=SEED_MINI res=480P dur=5 cost=35
                                                                    ← 进程在这里被杀
```

重开后诊断信息里能看到：

```
上次运行异常结束（没有正常退出记录）
  最后一条日志：04:12:36 submit a3f9c1e2
  有 1 条任务停在「提交中」，已回退为「排队中」
  注意：这条任务可能已在服务端建单并扣点，重提会再扣一次
```

**怎么知道「上次异常结束」：**

```rust
// 启动时写一个标记，正常退出时删掉
fs::write(paths::running_marker(root), pid)?;

// 启动时检查
if paths::running_marker(root).exists() {
    // 上次没正常退出
    let last = read_running_marker(root);   // pid + 启动时间
    warn!("上次运行异常结束（pid={}）", last.pid);
}
```

正常退出流程最后一步 `fs::remove_file(marker)`。

**为什么不写「崩溃现场快照」：** OOM 时进程已经被内核杀掉，没有任何机会执行代码。要抓现场只能靠外部（`minidump`、`WER`），那是平台相关的一大套，收益不成比例。

**能做的都做了**：每条关键动作先写日志、花钱边界先 `durable` 落盘、启动时检查异常退出标记。

---

### 7.6 容量

| 数据 | 增长 | 能删吗 |
|---|---|---|
| `output/` | 每条 1–20 MB | **不能自动删** |
| `logs/<id>.json` | 每条约 2 KB | 可归档 |
| `logs/run.log` | 每天几 MB | 轮转留 1 份 |
| `data/cache/` | 缩略图 | 随时可删 |

**`output/` 永不自动删。** 用户的成品，程序没资格替他删。

`logs/` 超过 5000 个文件时界面提示归档（移到 `logs/archive/`，不删）。**不自动归档**。

---

### 7.7 `data/http-token` 权限

```rust
#[cfg(unix)]
fn write_token(path: &Path, token: &str) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = OpenOptions::new().write(true).create(true).truncate(true)
        .mode(0o600).open(path)?;
    f.write_all(token.as_bytes())
}
```

Windows 不设 ACL，**接受风险并写明**：token 继承父目录权限，工作区放共享目录时同机其他账户可能读到。


## 8. 平台差异

| 事项 | Windows | macOS |
|---|---|---|
| WebView2 | 需 Runtime | 不适用 |
| 视频首帧 | Media Foundation | AVFoundation |
| 路径上限 | 260（用 `\\?\` 绕开） | 1024 字节 |
| 签名 | 无 | ad-hoc |
| 单实例激活 | `SetForegroundWindow` | LaunchServices |

### 8.1 视频首帧不用 ffmpeg

引入 ffmpeg 要么带 50 MB 二进制，要么要求用户装 —— 都毁掉「单文件双击即用」。

```
Windows:  IMFSourceReader + MF_SOURCE_READER_FIRST_VIDEO_STREAM
macOS:    AVAssetImageGenerator
```

**Windows Media Foundation 默认解不了 webm（VP9）**，所以视频格式只收 mp4 / mov。解不出首帧时返回 `None`，界面显示通用占位图。

首帧存 `data/cache/thumbs/<内容哈希>.jpg`，按需生成，不预扫素材库。

### 8.2 WebView2 数据目录

`tauri.conf.json` 配 `dataDirectory`（相对路径）。不配的话所有副本共用同一份，第二份启动必然 `0x800700AA`。

`setup` 失败时 Tauri 直接 `panic!`，GUI 子系统下没有任何窗口能显示 ⇒ 必须装 panic hook 弹系统对话框 + 写 `run.log` + `exit(1)`。

### 8.3 `.env` 会跟着工作区走

工作区发给同事，`data/.env` 里的 API Key 一起发了。这是**已知行为**，不假装安全：

- 首次启动检测到 `data/.env` 存在但当前用户从未配置过，提示一次「这个工作区带着别人的 API Key，要不要清掉」
- 文档里写明

---

## 9. 本机 HTTP

```rust
const PORT: u16 = 17863;
const MAX_BODY: usize = 8 * 1024 * 1024;
```

- 只监听 `127.0.0.1`，不做 TLS
- 串行处理请求
- **不校验 Origin**（用户明确要求任何网页都能 POST）
- 端口占用 ⇒ 告警，不启动 HTTP，GUI 照常可用，**不换端口**
- token 在启动 `prepare` 生成 / 校验：`data/http-token` 是 32 位十六进制（Unix 0600）；不存在或为空 ⇒ 生成，非空但不合法或不可读 ⇒ **不启动 HTTP**，只写 `run.log`，不改写文件
- `ready=false` 时所有已知端点返回 `503 {error, ready:false}`，**先于鉴权**；`finish` 写完 `AppState` / `Runner` / `Service` 并完成恢复后才置 `true`
- `/tasks` 在 `create_drafts` 之前先跑 `preflight`；预检失败 400，一条记录都不写

### 9.1 端点

| 端点 | 方法 | 花钱 |
|---|---|---|
| `/state` | GET | 否 |
| `/tasks` | POST | **是** |
| `/drafts` | POST | 否 |

#### `POST /tasks`

请求体 `{ "tasks": [ {prompt, model, resolution, ratio, duration, images, voice} ] }`

成功 `200`：

```json
{
  "batchId": "b7d21f04",
  "ids": ["a3f9c1e2", "7b2e4d91"],
  "accepted": 2,
  "receivedAt": 1796097366428
}
```

失败 `400`，`error` 给人看，`problems` 给程序解析（字段与 `Problem` 完全一致）。

#### `POST /drafts`

请求体同上。成功 `200`：

```json
{ "ids": ["a3f9c1e2", "7b2e4d91"] }
```

#### `GET /state`

| 参数 | 作用 |
|---|---|
| `includeDrafts=1` | 含待发（默认不含） |

```json
{
  "counts": { "total": 5000, "running": 2, "queued": 0, "finished": 4998, "spentTotal": 1180, "ready": true },
  "tasks": [ ... ]
}
```

**`counts` 和 `tasks` 都来自同一份快照，数量对得上。**

**`POST /tasks` 的 `accepted` 表示「已受理发布」，不是「已逐条 durable 落盘」。** 预检通过、批次号分配后即返回，逐条迁移在后台发布线程（§5.2）；进度用 `/state` 的 `counts` 看。

**`READY` 为 false 时返回 503** —— 扫描完成前脚本会把半份数据当全部。

### 9.2 错误码

| 码 | 含义 |
|---|---|
| `400` | 请求体不合法，或参数不合法 |
| `401` | token 缺失或不对 |
| `404` | 没有这个端点 |
| `413` | 请求体超过 8 MB |
| `500` | 内部错误；有一类可重试：目录缓存未就绪时 `detail = "catalog_missing"`、`retryable = true` |
| `503` | 启动扫描未完成 |

---

## 10. 诊断

PRD 的「帮助 → 诊断信息」从三个地方聚合，**不 grep 日志文本**：

| 数据 | 来源 |
|---|---|
| 版本、平台、运行时长 | 进程启动时记下的常量 |
| 队列计数、状态分布、已花 | `QueueSnapshot` |
| 最近 5 条错误 | 扫记录里 `error.is_some()` 的最近 5 条 |
| 目录缓存时间 | `paths::catalog_cache(root)` 的 mtime |
| 日志路径与大小 | `paths::log(root)` 的 metadata |

---

## 11. 测试

### 11.1 四层

| 层 | 测什么 | 在哪 |
|---|---|---|
| 单元 | `validate` 纯函数、`Pricing` 三型、`slugify`、`verify`、`apply`、`recover`、`check_invariants` | `#[cfg(test)]` |
| 契约 | `view()` 字段集、`to_export()` 能被导入吃回、`/state` 形状 | `tests/*_contract.rs` |
| 回放 | 调度器 + 轮询机 + 协议层全跑 | `tests/golden_replay.rs` + `fixtures/` |
| 前端 | 纯逻辑 | `ui/tests/*.cjs` |

### 11.2 回放放在传输层

不在 `Ports` 层替换轮询 —— 那**就是**要验证的状态机本身。

在 `Transport`（最底层）回放，让真调度器 + 真轮询机 + 真协议层全部跑起来。

唯一例外是 `download`：它不走 `Transport` ⇒ 必须在端口层替换，否则会真联网。

### 11.3 三条纪律

1. **不联网、不写产物盘**
2. **带总超时** —— 轮询预算 500 次 + 墙钟看门狗 15 秒，否则写坏的规则会让测试挂住
3. **对账剥时间** —— 比对前归一化时间戳

### 11.4 fixture 手写，不录制

```
fixtures/01-basic/
├── prompts.jsonl          # 输入（手写）
├── upstream.json          # 脚本化上游响应（手写）
└── expected-state.jsonl   # 期望状态序列（手写）
```

手写麻烦，但**每一条断言都是人想清楚了的**。录制的黄金只证明「和上次一样」，不证明「对」。

### 11.5 故障注入

三条最关键的规则靠读代码相信是不够的：

| 规则 | 位置 |
|---|---|
| 写失败暂停队列 | §3.4 |
| worker panic 恢复 | §12 |
| 断电安全 | §7.1 |

```rust
#[cfg(feature = "fault-inject")]
pub mod fault {
    pub fn fail_write_after(n: usize);
    pub fn panic_worker_at(n: usize);
}
```

生产构建里 `fault` 模块不存在，**零运行时开销**。

```rust
#[test]
fn 写失败后暂停队列() {
    fault::fail_write_after(2);
    // 发布 5 条 → 断言前 2 条成功、第 3 条失败后暂停
}
```

### 11.6 探针

单测绿只证明「和上次一样」。

```bash
node scripts/probe.mjs \
  --file src-tauri/src/domain/status.rs \
  --find 'can_delete: true,' --replace 'can_delete: false,' \
  --run 'cd src-tauri && cargo test --lib domain::status' \
  --expect-exit 101 \
  --expect-out 'test result: FAILED'
```

注入 → 跑 → 精确断言 → **无条件还原**。四条保命机制：journal 兜底、注入点唯一、还原自校验、并发编辑守卫。

`cargo test` 失败退出码是 **101**，不是 1。

### 11.7 提交前自检

push 前人工跑：

```bash
cd src-tauri && cargo test
npm run build
```

仓库不设置 pre-push hook：ADR-0009 禁会绕路的阻断闸；事实检查只输出事实、不进门禁。

---

## 12. worker 监督

**panic 不能杀进程，也不能让记录卡在半路。**

实现是**固定 10 个 worker**（`runner.rs` 的 `MAX_WORKERS`），启动时一次建好、共用 `work_rx`；不为任务新建线程，也没有 `processing` 表 —— `Scheduler.in_flight` 只防重复派发，不记录「谁认领了哪条」。

每个作业在 `Runner::execute` 里包一层 `catch_unwind`：

```rust
let result = catch_unwind(AssertUnwindSafe(|| match job {
    Job::Submit => self.submit(&id, now),
    Job::Recheck => self.recheck(&id, now),
    Job::RecheckFinal => self.recheck_final(&id, now),
    Job::Redownload => self.redownload(&id, now),
}));
if let Err(panic) = result {
    self.recover_panic(&work, now, &panic);
}
self.clear_in_flight(&work.id);   // 成功、失败、panic 都要清，否则同一条永不再派
```

`recover_panic` 只看记录当前状态，不看「哪个 worker 认领了它」：

| 状态 | 回填 |
|---|---|
| `Submitting` 无 `task_id` | `Pending` + `ready_at = now + 1s` |
| `Submitting` 有 `task_id` | `Running`（磁盘不可达，纯内存防御） |
| `Running` / `Timeout` / `DownloadFailed` | 不改状态，`ready_at = now + poll_interval` |
| 其他 | 不动 |

日志 `category = "panic"`，带 `worker`（作业名）与 `msg`。

**release 必须 `panic = "unwind"`**（`Cargo.toml` 的 `[profile.release]`）：`panic = "abort"` 会让 `catch_unwind` 失效，worker panic 直接终止进程。dev/test 默认就是 unwind，所以单测看不出这个差别。

**不补 worker**：池子固定 10；panic 被 `catch_unwind` 吸收，线程本身只在 `recv_timeout` / `execute` 上循环，不会因为单条任务死掉。少一个 worker 只降并发，不影响正确性；不需要「补一个新 worker」的循环。

---

## 13. 打包

| 平台 | 命令 | 产出 |
|---|---|---|
| Windows | `npm run tauri build` | 按 `tauri.conf.json` 的 bundle 配置产出 |
| macOS | `npm run tauri build` | 按 `tauri.conf.json` 的 bundle 配置产出 |

### 13.1 用 Tauri CLI

`@tauri-apps/cli` 已在 `devDependencies`，`npm run tauri build` 是唯一打包入口；不另建 Makefile。前端资源编译期已嵌入。P6 若要固定产物名 / 签名，只改 `tauri.conf.json` 或增加 `package.json` script。

图标源图是 `src-tauri/icons/source.png`（不在 `public/`，否则会被 Vite 拷进 `dist`、多背 1.1 MB）。换图标后重跑 `npx tauri icon src-tauri/icons/source.png`。

**换图标后必须删 `src-tauri/target/<profile>/build/link-video-*/` 再打包**：`tauri-build` 把 `resource.rc`（含 `32512 ICON .../icon.ico`）缓存 在 build-script 的 `out/` 里，只改图标文件不会触发它重跑，`cargo clean -p link-video` 也不清这个目录；结果是 exe 内嵌图标仍是旧的。删目录后 `npm run tauri build` 才会重新编译资源。

### 13.2 改过 `src/` 必须重新构建 / 打包

前端是**编译期**嵌入的；`npm run build` 或 `npm run tauri build` 会重建 `dist/`。

### 13.3 供应链

| 项 | 决定 |
|---|---|
| `Cargo.lock` | **入库**（应用不是库） |
| `cargo audit` | 发布前跑一次，不是每次编译 |
| 构建位置 | **本机**（不做交叉编译） |
| 版本号 | `Cargo.toml` 是唯一源 |
| Windows 签名 | **不签**，接受 SmartScreen「未知发布者」 |

**不交叉编译**：Tauri 需要平台原生 WebView，交叉编译的产物跑不起来。

**不签名的后果**：首次运行看到「Windows 已保护你的电脑」，点「更多信息 → 仍要运行」。README 第一屏就写这条。

---

## 13.5 五个动作的落点

PRD 里有、TECH 里没写实现的动作，全在这里。

### 13.5.2 API Key 失效怎么暂停、怎么继续

```rust
enum RunState {
    Running,
    Paused(PauseReason),   // AuthFailed / StorageFailure / UserRequested
}

impl Scheduler {
    fn pause(&self, reason: PauseReason) {
        let mut core = self.core.lock().unwrap();
        if !matches!(core.run_state, RunState::Running) {
            return;                        // 重复暂停不重复发事件
        }
        core.run_state = RunState::Paused(reason.clone());
        drop(core);
        EVENTS.emit(Event::Paused(reason));
    }

    fn resume(&self) {
        let mut core = self.core.lock().unwrap();
        if matches!(core.run_state, RunState::Running) {
            return;
        }
        core.run_state = RunState::Running;
        drop(core);
        EVENTS.emit(Event::Resumed);
    }
}
```

`RunState` 活在 `Scheduler` 内存里，不落盘；重启默认 `Running`，key 仍无效会再次暂停。

调度循环每轮对每条待跑任务现查：

```rust
// 暂停只拦 Submit；Recheck / Redownload 照常跑（已扣过钱，停掉等于白花）
if work.job == Job::Submit && self.is_paused() {
    continue;
}
```

**触发暂停：** `classify()` 返回 `AuthFailed` 时。

**怎么继续：** 用户改了 API Key 并点「继续」⇒ `service::resume()` 调 `scheduler.resume()`。

**暂停期间在跑的怎么办：** 继续跑。它们已经扣过钱了，停掉等于白花。

### 13.5.3 限流累计 6 小时提醒

```rust
pub struct RateLimitTracker {
    total_wait_ms: u64,       // 累计限流等待
    last_alert_ms: u64,       // 上次提醒的时间
}
```

| 时机 | 动作 |
|---|---|
| 每次 `RateLimit` 退避 | `total_wait_ms += wait` |
| `total_wait_ms >= rate_limit_alert_hours * 3600_000` 且距上次提醒 > 1 小时 | 弹提醒，更新 `last_alert_ms` |
| 有任务成功完成 | **清零**（限流结束了） |

**`last_alert_ms` 是为了不重复弹** —— 卡在限流里 10 小时会弹 10 次，那是骚扰。

**不落盘** —— 重启后重新累计。限流是短期状态，跨重启累计没有意义。

### 13.5.4 「按旧目录找」

```rust
pub fn find_in_previous_dir(
    root: &Path,
    record: &TaskRecord,
    config: &Config,
) -> Result<Option<PathBuf>, Problem> {
    let Some(prev) = &config.previous_output_dir else { return Ok(None) };

    // 和当前输出目录同一条规则：绝对路径直接用，相对路径相对 root
    let old_dir = resolve_output(root, prev);
    for f in &record.files {
        let candidate = old_dir.join(&f.path);
        if candidate.exists() {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}
```

找到之后：

```rust
// 文件在旧目录 ⇒ 复制进新目录（不移动，用户的文件不该被搬走）
// output_dir 同样由 resolve_output(root, &config.output_dir) 得到
let new_abs = resolve_output(root, &config.output_dir).join(&f.path);
fs::create_dir_all(new_abs.parent().unwrap())?;
fs::copy(&old_abs, &new_abs)?;

write(root, &record.id, Change::Patch(RecordPatch {
    files_missing: Some(false),
    relocated_from: Some(f.path.clone()),
    ..Default::default()
}))?;
```

**复制，不移动** —— 旧目录里的文件是用户的东西，程序不该搬走。

### 13.5.5 三个服务动作

| 动作 | 实现 |
|---|---|
| **清空缩略图缓存** | 删 `paths::thumbs(root)` 下全部文件；`PRESENCE.clear()` |
| **重置为默认参数** | 纯前端动作 —— 读 `config.defaults` 填进编辑区，不落盘 |
| **存进素材库** | `fs::copy(产物路径, paths::library(root)/<内容哈希>.<ext>)` |

```rust
pub fn clear_thumb_cache(root: &Path) -> Result<(), Problem> {
    let dir = paths::thumbs(root);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(Problem::storage)?;
    }
    fs::create_dir_all(&dir).map_err(Problem::storage)?;
    PRESENCE.lock().unwrap().clear();
    Ok(())
}

pub fn send_to_library(root: &Path, source: &Path) -> Result<PathBuf, Problem> {
    let bytes = fs::read(source).map_err(Problem::storage)?;
    let hash = sha1_hex(&bytes)[..16].to_string();
    let ext = source.extension().unwrap_or_default();
    let dest = paths::library(root).join(format!("{hash}.{ext}"));
    if !dest.exists() {
        fs::write(&dest, &bytes).map_err(Problem::storage)?;
    }
    Ok(dest)
}
```

**素材库按内容哈希命名** —— 同一张图存两次只占一份。这也是「库就是目录、不建索引」能成立的原因：文件名本身就是去重键。

---

## 14. 关键模块边界

三个模块决定「钱对不对、数据丢不丢」，边界必须写死。

### 14.1 状态机

**管：**

| 职责 | 函数 |
|---|---|
| 状态的 12 个属性 | `row(status)` → `&StatusRow` |
| 槽位怎么算 | `slots_in_use(&[TaskRecord])` → `usize` |
| 启动时该做什么 | `recover(&TaskRecord)` → `Action` |
| 迁移是否合法 | `can_transition(from, to)` → `bool`（白名单，见 §2.4） |

**不管：**

| 不做 | 谁做 |
|---|---|
| 写盘 | `write()`（§3.1） |
| 发事件 | `write()` 内部 |
| 碰网络 | `submit` / `poll` |
| 改 `TaskRecord` 的其他字段 | 调用方构造 `RecordPatch` |
| 重试计数 | 调度器按 `ErrorClass` 决定（§5.3.1） |

**输入输出全是值**：`TaskStatus` → `&'static StatusRow`，`&[TaskRecord]` → `usize`。**零 IO，零锁，零全局状态。**

```rust
// 这样可以直接单测，不需要任何 mock
#[test]
fn timeout_占槽_running_也占槽() {
    assert!(row(TaskStatus::Timeout).holds_slot);
    assert!(row(TaskStatus::Running).holds_slot);
    assert!(!row(TaskStatus::Draft).holds_slot);
}
```

**边界红线：** 状态机不许知道「怎么提交」「怎么下载」。它只回答「这个状态占不占槽、下一步做什么」。

### 14.2 校验

**管：**

| 职责 | 函数 | 查价 |
|---|---|---|
| 素材准入 | `admit(images, &Model)` | 否 |
| 参数合法 | `collect(&Model, &Wish, &Catalog)` | 否 |
| 生成计划 | `plan(...)` → `Plan` | 否 |
| 算价 | `price(&Plan, &Catalog)` → `u32` | — |
| 花钱前全部闸门 | `preflight(...)` | **是（唯一一处）** |

**不管：**

| 不做 | 谁做 |
|---|---|
| 联网拉目录 | 启动时拉好，作为 `&Catalog` 传入 |
| 写盘 | `write()` |
| 创建任务 | `submit()` |
| 改记录 | 调用方 |
| 决定重试 | 调度器 |

**边界红线：`preflight` 是唯一的钱闸门。** GUI 的「发布」和 `POST /tasks` 都必须走它，不许任何一个入口自己拼校验。

```rust
// ✅ 两个入口都走这里
pub fn publish(...) -> Result<String, Vec<Problem>> {
    preflight(&records, catalog, &output_dir, now_ms())?;
    // ...
}
```

**为什么 `admit` 不收 `clock`：** 素材校验跟时间无关。签名里多一个用不上的参数，读的人会以为「这里跟时间有关」，然后去找那个不存在的关系。

**为什么 `collect` 不算价：** 入队阶段不该查价（还没到花钱的时候）。价格只在 `preflight` 算一次 —— 两个地方各算一次，迟早出现「入队说 35 点，发布说 70 点」。

### 14.3 `write`（原子写 + 恢复）

**管：**

| 职责 | 说明 |
|---|---|
| 唯一写入口 | 全程序只有它碰 `logs/*.json` |
| 原子性 | `write → sync → rename`（§7.1） |
| 持久化强度 | `durable_for(&change)` 一处判定 |
| 不变量检查 | 落盘前 `check_invariants()` |
| 更新内存快照 | `SNAPSHOT.upsert()` |
| 发事件 | `EVENTS.emit()` |

**不管：**

| 不做 | 谁做 |
|---|---|
| 业务判断（该不该改这个状态） | 调用方 |
| 网络请求 | `submit` / `poll` / `download` |
| 重试 | 调度器 |
| **产物文件** | `deliver`（`output/*.mp4` 不归 write 管） |
| 日志 | `run.log` 是旁路，不走 `write` |

**边界红线：`write` 只管 `logs/<id>.json`，不管 `output/*.mp4`。**

产物和记录是**两个独立的事实源**：

| 事实源 | 谁写 | 谁读 |
|---|---|---|
| `logs/<id>.json` | `write()` | `view()` / `recover()` |
| `output/*.mp4` | `deliver` | `view()` 的 `present` 字段 |

记录说「有过产物」，文件系统说「还在不在」—— **两者都对，各自负责自己的部分**（§2.16 的 `present` 就是在这里算的）。

**为什么不让 write 管产物：**
- 一个 20 MB 的 mp4 和一条 2 KB 的 json，原子性要求不同
- 记录写失败要暂停队列，产物写失败只要重下
- 混在一起，`write()` 就成了「什么都能写」的上帝函数

#### 崩溃恢复的边界

```rust
pub fn recover(r: &TaskRecord) -> Action {
    match r.status {
        Submitting if r.task_id.is_some() => Action::Queue(Job::Recheck),  // 不能 Idle
        Submitting => Action::ResetToPending,
        _ => match row(r.status).job {
            Some(j) => Action::Queue(j),
            None => Action::Idle,
        },
    }
}
```

**`recover` 只回答「这条记录下一步做什么」，不做动作。** 真正的迁移由调用方发 `write()`，`write()` 内部会用 `can_transition()` 校验 —— **非法迁移到不了磁盘**。

| 情况 | `recover` 返回 | 谁执行 |
|---|---|---|
| `submitting` + 有 `task_id` | `Queue(Recheck)` | 调度器 |
| `submitting` + 无 `task_id` | `ResetToPending` | 启动流程发 `write()` |
| `draft` / `pending` | `Queue(Submit)` | 调度器 |
| 终态 | `Idle` | — |

**`submitting` + 有 `task_id` 必须转 `Recheck`，不能 `Idle`** —— `submitting` 占槽，放着不动就是槽位永不释放。

### 14.4 模块调用方向

```
        ┌─────────────┐
        │   gui/http  │  入口
        └──────┬──────┘
               │
        ┌──────▼──────┐
        │   service   │  编排：发布、入队、设置
        └──────┬──────┘
               │
     ┌─────────┼─────────┐
     │         │         │
┌────▼────┐ ┌──▼────┐ ┌──▼──────┐
│validate │ │ write │ │  queue  │
└────┬────┘ └───┬───┘ └──┬──────┘
     │          │        │
     │      ┌───▼───┐    │
     │      │ paths │    │
     │      └───────┘    │
     │                   │
     │            ┌──────▼──────┐
     └───────────▶│ submit/poll │
                  │  /download  │
                  └──────┬──────┘
                         │
                  ┌──────▼──────┐
                  │  transport  │
                  └─────────────┘
```

**禁止的调用：**

| 禁止 | 为什么 |
|---|---|
| `validate` → `write` | 校验是纯函数，写盘是副作用 |
| `transport` → `write` | 网络层不许碰磁盘 |
| `deliver` → `write` | 下载完由调用方发 `write()`，不是下载函数自己写 |
| `gui` 直接调 `write` | 必须经 `service`，否则绕过 preflight |
| `http` 直接调 `write` | 同上 |
| 任何地方直接 `fs::write("logs/...")` | 路径只从 `paths::` 取，写只走 `write()` |

**唯一例外：`run.log`。** 它走 `log::line()`，不走 `write()` —— 日志是旁路，写失败不许影响跑批。

---

## 15. 不做的

| 不做 | 理由 |
|---|---|
| 异步运行时 | 并发 ≤ 10，全程等 API |
| 前端框架 | 无构建，改一行就跑 |
| 数据库 | JSONL 追加写 + 目录扫描够用 |
| ORM | 没有关系数据 |
| ffmpeg | 毁掉单文件分发 |
| 消息库 | 只有一个消费者，没有背压问题 |
| 信号量 | 槽位从状态派生，每轮重算即可 |
| 墓碑字段 | 「文件不存在」本身就是墓碑 |
| 跨文件事务 | 待发并进记录后只剩一个文件集合 |
| 自动更新 | 用户自己覆盖安装 |
| 兼容层 | 改不干净就重写那一片 |

---

## 16. 验证命令

```bash
cd src-tauri && cargo test   # 失败退出码 101
cd src-tauri && cargo check --all-targets
npm run typecheck            # tsc --noEmit
npm test                     # 前端只测纯函数
npm run build                # tsc + vite build
node scripts/scan.mjs        # 只出事实
node scripts/probe.mjs --file … --find … --run …   # 决定性检查，跑完自动还原
npm run tauri build          # 打包
```

**编译不是测试。** 全绿只证明「和上次一样」。

---

## 17. P4 界面核心（实现索引）

本节只钉 P4 新增/改变的契约；P1–P3 的规则仍以对应章节为准。

### 17.1 写入口（六个，不许加第七个）

`AppState`：`create_draft` / `create_drafts` / `patch` / `delete` / `reorder_drafts` / `copy_draft`。
`reorder_drafts` 只置换 `Draft` 自己的 seq（号池 = 现有 draft seq 升序，不碰 `Pending`、不推进 `next_seq`）；`copy_draft` 插在原条之后、从队尾往前每条 +1。两者共用 `write_locked(SeqScope::BatchChecked)` + 一次 `finish_batch`。第七个入口必须证明前六个做不到，并同提交改 `architecture.md` 的这条。

### 17.2 命令（36 条，全部 `snake_case`）

| 模块 | 命令 |
|---|---|
| `state` | `get_state` |
| `composer` | `inspect_assets` / `paste_image` / `quote` / `converge_params` / `create_tasks` / `preview_request` / `load_example` |
| `drafts` | `update_draft` / `copy_draft` / `reorder_drafts` / `apply_draft_params` / `delete_tasks` / `quote_publish` / `publish_drafts` |
| `tasks` | `retry_task` / `download_task` / `mark_task_lost` / `reveal_task` / `open_output_dir` |
| `settings` | `set_api_key` / `refresh_catalog` / `resume_queue` / `update_settings` |
| `library` | `list_library` / `library_thumbs` / `add_to_library` / `delete_library_item` / `save_task_to_library` / `clear_thumb_cache` |
| `presets` | `list_presets` / `save_preset` / `delete_preset` / `apply_preset` |
| `transfer` | `import_drafts` / `export_drafts` |

碰 fs / 网络 / opener 的命令体统一走 `commands::blocking`（`spawn_blocking`，返回契约不变）；`#[tauri::command(async)]` 只把函数丢给运行时 worker，阻塞调用照样占 worker，不许用。只有 `converge_params` / `resume_queue` 是纯内存同步。

`preview_request` 与提交共用 `create_body`，但它**要目录**（模型能力决定 `videoType` 与分辨率），所以离线时返回 `catalog_missing` —— 这是边界，不是 bug，不伪装成本地动作。

### 17.3 事件（一个 variant 一条通道）

`task:changed` / `task:deleted` / `task:bulk_changed` / `publish:progress` / `publish:done` / `queue:paused` / `queue:resumed` / `queue:storage_failed` / `net:online_changed`。
payload 按 plan §5.2 收窄；前端只当失效通知，收到即重拉 `get_state`。

### 17.4 五条派生真值

| 真值 | 唯一产出 | 消费者 |
|---|---|---|
| 动作 | `app::view::actions(record, output_dir, now)` | `view()` 与所有写命令复核；允许单字段读，禁止在 `app` / `commands` 组合 `can_*` |
| 发布进度 | `Runner::Core.publish`（`publish_progress()`） | `UiState.publish` + `publish:progress`；前端不累计 |
| 暂停原因 | `Runner::Core.run_state`（`pause_reason()`） | `UiState.paused` + `queue:paused` |
| 可达性 | `adapters::http::NetStatus`（唯一写者 `Http::observe`） | `UiState.online` + `net:online_changed` |
| 异常退出 | `finish` 在 `recover` 前数 `Submitting`，只由 `Service` 持有 | `UiState.abnormalExit` |

### 17.5 API Key

真源 `data/.env` 的 `LINKFOX_API_KEY`。`Http` 只存根、每次请求现读；唯一写入口 `write_api_key`（原子写、保留其它行、Unix 0600）；所有投影只出 `hasApiKey`。

### 17.6 播放

`<video>` 只吃 `asset://`；URL 由 `src/api/files.ts` 的 `assetUrl` 生成。静态 scope 写 `$APPDATA/**` 与 macOS 路径，真实输出根在 `setup` 里 `allow_directory`（覆盖便携 / 自定义目录）。

### 17.7 前端口径

- 任务中心 = `tasks` − `drafts` 的 id 集合；分组只读 `TaskView.stage`（Rust `StatusRow.stage` 一列，前端不自己归类），颜色只走 `toneOf`，文字用 `statusLabel`。
- 编辑区一份表单三种模式：新建 / 修改待发（`update_draft`）/ 批量改参数（`apply_draft_params`）/ 从任务载入（种子新建）。
- 待发顺序只来自 `get_state.drafts`；拖拽提交完整 id 列表（后端要求集合相等）。
