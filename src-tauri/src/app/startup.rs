//! 启动顺序：root → prepare（mkdir / lock / log / 清 tmp / token / ready 标志）
//! → 本机 HTTP（ready=false）→ finish（装载 / 配置 / 目录 / AppState / Runner / Service）
//! → 恢复 → ready=true → runner.start。
//!
//! `Boot` 持有单实例锁与本机 HTTP 句柄直到进程退出；失败经 `BootFailure` 带到 `run()`。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::adapters::clock::{Clock, RealClock};
use crate::adapters::fs::{cleanup_orphan_tmp, cleanup_part_files, long_path};
use crate::adapters::http::{CatalogTransport, Http, LinkfoxTransport};
use crate::adapters::local_http::{HandlerSlot, LocalHttp};
use crate::adapters::lock::FileLock;
use crate::adapters::log::{Level, LogSink};
use crate::adapters::memory::OsMemory;
use crate::adapters::root::{choose_root, resolve_output};
use crate::app::catalog::CatalogStore;
use crate::app::config::ConfigStore;
use crate::app::events::{Event, EventSink, Events, NoopSink};
use crate::app::records::{self, AppState, BootLoad, SkippedRecord};
use crate::app::runner::Runner;
use crate::app::service::Service;
use crate::domain::problem::Problem;

/// 进程启动时刻：诊断里「运行 X 小时 Y 分」的唯一来源，会话态、不落盘。
static STARTED_AT: OnceLock<Instant> = OnceLock::new();

/// 只记一次：重复调用（测试里多次 boot）不会把时长重置。
fn mark_started() {
    let _ = STARTED_AT.set(Instant::now());
}

/// 已运行时长；没记过（极端早调用）返回 `None`，诊断写「未知」。
pub(crate) fn uptime() -> Option<Duration> {
    STARTED_AT.get().map(Instant::elapsed)
}

/// 启动前半段：目录、锁、日志、token、`ready=false`。HTTP 在它之后、`finish` 之前启动。
pub struct Prepared {
    pub root: PathBuf,
    pub log: LogSink,
    pub ready: Arc<AtomicBool>,
    /// token 生成/校验失败时仍出窗口，只是不启动 HTTP。
    pub token: Result<String, String>,
    _lock: FileLock,
}

/// 上次没有正常退出时的两个数：回退了几条、其中可能重复扣点的有几条（plan §0.12）。
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AbnormalExit {
    pub rolled_back: u32,
    pub may_double_charge: u32,
}

pub struct Boot {
    pub state: Arc<AppState>,
    pub(crate) root: PathBuf,
    /// 目录的持有者；后台刷新与 P4 都只经它读写。
    pub(crate) catalog: Arc<CatalogStore>,
    /// 启动时被跳过的记录。诊断的唯一载体，不再由别的模块二次扫描推导。
    pub skipped: Vec<SkippedRecord>,
    /// 后台执行者；线程自己持有 `Arc`。`lib.rs` 在窗口 `setup` 后用它安装通知通道。
    pub(crate) runner: Arc<Runner>,
    /// GUI 命令的唯一业务入口；`lib.rs` 交给 Tauri 管理。
    pub service: Arc<Service>,
    _http: Option<LocalHttp>,
    _lock: FileLock,
}

/// 可达性翻转 → `Event::OnlineChanged`。
///
/// `adapters` 只定义 `OnlineListener` 端口，不认识 `Event`（plan §0.7）；
/// 实现与装配都在这里，`adapters` 不反向依赖 `app`。
struct OnlineEvents(Events);

impl crate::adapters::http::OnlineListener for OnlineEvents {
    fn online_changed(&self, online: bool) {
        self.0.emit(Event::OnlineChanged { online });
    }
}

#[derive(Debug)]
pub struct BootFailure {
    pub step: &'static str,
    pub problem: Problem,
    pub exit_code: i32,
}

impl BootFailure {
    fn new(step: &'static str, problem: Problem, exit_code: i32) -> Self {
        Self {
            step,
            problem,
            exit_code,
        }
    }

    /// stderr 一行的固定文案；P6 再换系统对话框。
    pub fn report(&self) -> String {
        match self.problem.detail.as_deref() {
            Some(detail) if !detail.is_empty() => format!(
                "link-video 启动失败: {}: {} ({detail})",
                self.step, self.problem.message
            ),
            _ => format!(
                "link-video 启动失败: {}: {}",
                self.step, self.problem.message
            ),
        }
    }
}

/// 生产入口：事件走 `NoopSink`（测试与早期启动用）；GUI 走 `boot_with_events`。
pub fn boot() -> Result<Boot, BootFailure> {
    boot_with_events(Arc::new(NoopSink))
}

/// 与 `boot` 相同，只是把事件 sink 从 `lib.rs` 注入进来（plan §0.14）。
pub fn boot_with_events(sink: Arc<dyn EventSink>) -> Result<Boot, BootFailure> {
    let candidates = root_candidates();
    let root = resolve_root(&candidates)?;

    let prepared = prepare(&root)?;
    // 先看上次留下的标记，再写本进程的标记：否则自己刚写的会被当成崩溃。
    let was_running = running_marker(&root).exists();
    if let Err(error) = write_running_marker(&root) {
        prepared.log.line(
            Level::Warn,
            "",
            "cleanup",
            &[("detail", &format!("写 data/.running 失败: {error}"))],
        );
    }
    let slot: HandlerSlot = Arc::new(OnceLock::new());
    let (http, http_problem) = match &prepared.token {
        Ok(token) => match LocalHttp::start(
            &prepared.root,
            token,
            Arc::clone(&prepared.ready),
            Arc::clone(&slot),
        ) {
            Ok(http) => (Some(http), None),
            Err(error) => {
                prepared.log.line(
                    Level::Warn,
                    "",
                    "cleanup",
                    &[("detail", &format!("本机 HTTP 未启动: {error}"))],
                );
                (None, Some(error.to_string()))
            }
        },
        // `prepare` 已经把原因写进 run.log；token 失败只是不启动 HTTP。
        Err(reason) => (None, Some(format!("token 不可用：{reason}"))),
    };

    finish(
        prepared,
        slot,
        http,
        http_problem,
        true,
        sink,
        was_running,
    )
}

/// 生产与测试共用 root 探测；失败列出全部候选路径，退出码 2。
pub fn resolve_root(candidates: &[PathBuf]) -> Result<PathBuf, BootFailure> {
    choose_root(candidates).map_err(|error| {
        let now = RealClock.wall_ms();
        let list = candidates
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        BootFailure::new(
            "root",
            Problem::storage_at(
                now,
                format!("没有可写的数据目录，候选: {list}"),
                Some(error.to_string()),
            ),
            2,
        )
    })
}

/// 测试入口：不探测 root、不读 env、不启动 HTTP / 线程，保持 P0 行为。
pub fn boot_at(root: &Path) -> Result<Boot, BootFailure> {
    mark_started();
    let prepared = prepare(root)?;
    // 测试入口只读不写：避免测试之间互相留下「上次异常退出」。
    let was_running = running_marker(root).exists();
    let slot: HandlerSlot = Arc::new(OnceLock::new());
    finish(
        prepared,
        slot,
        None,
        None,
        false,
        Arc::new(NoopSink),
        was_running,
    )
}

/// 测试入口：与 `boot_at` 相同，只多一个可观测的 sink。
pub fn boot_at_with_events(
    root: &Path,
    sink: Arc<dyn EventSink>,
) -> Result<Boot, BootFailure> {
    let prepared = prepare(root)?;
    let was_running = running_marker(root).exists();
    let slot: HandlerSlot = Arc::new(OnceLock::new());
    finish(prepared, slot, None, None, false, sink, was_running)
}

fn running_marker(root: &Path) -> PathBuf {
    root.join("data").join(".running")
}

/// 生产入口写；`boot_at` 不写（plan §0.12）。
fn write_running_marker(root: &Path) -> std::io::Result<()> {
    crate::adapters::fs::write_atomic(&running_marker(root), b"running\n")
}

/// 正常退出删；删失败只记 WARN，不影响退出。
pub fn clear_running_marker(root: &Path, log: &LogSink) {
    let path = running_marker(root);
    match std::fs::remove_file(crate::adapters::fs::long_path(&path)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => log.line(
            Level::Warn,
            "",
            "cleanup",
            &[("detail", &format!("删除 {} 失败: {error}", path.display()))],
        ),
    }
}

/// 前半段：只做不会失败的启动骨架；token 失败不阻断 GUI。
pub fn prepare(root: &Path) -> Result<Prepared, BootFailure> {
    let now = RealClock.wall_ms();
    let data_dir = root.join("data");
    let logs_dir = root.join("logs");

    for dir in [&data_dir, &logs_dir] {
        std::fs::create_dir_all(long_path(dir)).map_err(|error| {
            BootFailure::new(
                "mkdir",
                Problem::storage_at(
                    now,
                    format!("创建目录失败: {}", dir.display()),
                    Some(error.to_string()),
                ),
                3,
            )
        })?;
    }

    // 日志先于锁：锁冲突是唯一「连 run.log 都没有」的启动失败（plan 10 §0.3 ②）。
    let log_path = logs_dir.join("run.log");
    let log = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(long_path(&log_path))
    {
        Ok(_) => LogSink::new(log_path),
        Err(error) => {
            eprintln!(
                "link-video: 无法打开日志文件 {}（继续运行）: {error}",
                log_path.display()
            );
            LogSink::disabled()
        }
    };

    let lock_path = long_path(&data_dir.join("lock"));
    let lock = match FileLock::acquire(&lock_path) {
        Ok(lock) => lock,
        Err(error) => {
            log.line(
                Level::Warn,
                "",
                "startup",
                &[("detail", "数据目录被另一个进程占用，本次退出")],
            );
            return Err(BootFailure::new(
                "lock",
                Problem::storage_at(now, "数据目录被另一个进程占用", Some(error.to_string())),
                4,
            ));
        }
    };

    for (path, error) in cleanup_orphan_tmp(root) {
        log.line(
            Level::Warn,
            "",
            "cleanup",
            &[(
                "detail",
                &format!("删除临时文件失败 {}: {error}", path.display()),
            )],
        );
    }

    let token = match load_or_create_token(root) {
        Ok(token) => Ok(token),
        Err(error) => {
            log.line(
                Level::Warn,
                "",
                "cleanup",
                &[("detail", &format!("本机 HTTP 未启动: {error}"))],
            );
            Err(error)
        }
    };

    Ok(Prepared {
        root: root.to_path_buf(),
        log,
        ready: Arc::new(AtomicBool::new(false)),
        token,
        _lock: lock,
    })
}

/// 后半段：装载、配置、目录、AppState、Runner、Service、恢复。`ready` 只在这里置一次。
#[allow(clippy::too_many_arguments)]
fn finish(
    prepared: Prepared,
    slot: HandlerSlot,
    http: Option<LocalHttp>,
    http_problem: Option<String>,
    start_runner: bool,
    sink: Arc<dyn EventSink>,
    was_running: bool,
) -> Result<Boot, BootFailure> {
    let Prepared {
        root,
        log,
        ready,
        token: _token,
        _lock,
    } = prepared;
    let now = RealClock.wall_ms();

    let BootLoad { report, index } = records::load_boot(&root, now)
        .map_err(|problem| BootFailure::new("load_all", problem, 6))?;
    // 跳过清单只在启动处写一次日志；装载器与运行期重读都不写。
    records::log_skipped(&log, &report.skipped);

    // 必须在 `recover` 之前数：`recover` 会把它们改掉（plan §0.12）。
    // 磁盘上「`submitting` + `task_id`」不合法（装载已跳过），所以两个数相等。
    // 0 条没有可报告的重复扣点风险，不产出横幅（PRD §程序被强制关掉会怎样）。
    let submitting = report
        .records
        .iter()
        .filter(|record| record.status == crate::domain::status::TaskStatus::Submitting)
        .count() as u32;
    let abnormal_exit = was_running.then_some(()).and_then(|()| {
        (submitting > 0).then_some(AbnormalExit {
            rolled_back: submitting,
            may_double_charge: submitting,
        })
    });

    let config =
        ConfigStore::load(&root).map_err(|problem| BootFailure::new("config", problem, 7))?;

    // 锁已持有、本进程还没开始下载：删掉上次崩溃或强退留下的半成品。
    cleanup_outputs(&root, &config, &log);

    let model_list = crate::app::model_list::ModelListStore::load(&root)
        .map_err(|problem| BootFailure::new("models", problem, 5))?;

    // 先建发射器与网络状态，再让任何请求开跑：listener 只在启动时装一次（plan §0.7）。
    let events = Events::new(sink);
    let http_client = Arc::new(Http::new(&root));
    let net = http_client.net_status();
    net.set_listener(Arc::new(OnlineEvents(events.clone())));
    let catalog_transport: Arc<dyn CatalogTransport> = http_client.clone();
    let linkfox: Arc<dyn LinkfoxTransport> = http_client;
    let catalog = Arc::new(CatalogStore::new(
        &root,
        catalog_transport,
        Arc::new(RealClock),
        model_list.models(),
    ));

    let state = Arc::new(AppState::new(
        root.clone(),
        config,
        events,
        log.clone(),
        Arc::new(RealClock),
        report.records,
        index,
    ));
    let runner = Runner::new(
        Arc::clone(&state),
        Arc::clone(&catalog),
        linkfox,
        Arc::new(OsMemory),
        root.clone(),
    );
    let service = Service::new(
        Arc::clone(&state),
        Arc::clone(&catalog),
        Arc::clone(&runner),
        root.clone(),
        Arc::clone(&ready),
        net,
        abnormal_exit,
    );
    service.set_local_http(
        http.is_some(),
        http_problem.unwrap_or_else(|| "本机 HTTP 未启动".to_string()),
    );
    let handler: Arc<dyn crate::adapters::local_http::Handler> = service.clone();
    if slot.set(handler).is_err() {
        log.line(
            Level::Warn,
            "",
            "cleanup",
            &[("detail", "本机 HTTP handler 已被设置")],
        );
    }

    let records = state.snapshot.load();
    runner.recover(records.as_slice(), now);

    // 粘贴图清理：只删「没被任何记录引用」且超过 7 天的。快照已在手，纯 fs 删除。
    let referenced = crate::app::paste::referenced_names(records.as_slice());
    let (paste_removed, paste_kept) = crate::app::paste::gc(&root, &referenced, now);
    if paste_removed > 0 {
        log.line(
            Level::Info,
            "",
            "cleanup",
            &[
                ("detail", "paste gc"),
                ("removed", &paste_removed.to_string()),
                ("kept", &paste_kept.to_string()),
            ],
        );
    }

    // 缩略图缓存启动清一次：只按容量淘汰，不阻塞 ready（目录扫描是毫秒级）。
    let thumb_dir = crate::adapters::root::thumbs(&root);
    crate::app::thumbs::evict(&thumb_dir);

    ready.store(true, Ordering::SeqCst);
    if start_runner {
        runner.start();
    }

    Ok(Boot {
        state,
        root,
        catalog,
        skipped: report.skipped,
        runner,
        service,
        _http: http,
        _lock,
    })
}

/// 当前输出目录与 `previousOutputDir` 各扫一遍；删除失败只记 WARN，不阻断启动。
fn cleanup_outputs(root: &Path, config: &ConfigStore, log: &LogSink) {
    let config = config.get();
    let mut outputs = vec![resolve_output(root, &config.output_dir)];
    if let Some(previous) = config.previous_output_dir.as_deref() {
        let dir = resolve_output(root, previous);
        if !outputs.contains(&dir) {
            outputs.push(dir);
        }
    }

    for dir in outputs {
        for (path, error) in cleanup_part_files(&dir) {
            log.line(
                Level::Warn,
                "",
                "cleanup",
                &[(
                    "detail",
                    &format!("删除残留 .part 失败 {}: {error}", path.display()),
                )],
            );
        }
    }
}

fn load_or_create_token(root: &Path) -> Result<String, String> {
    let path = root.join("data").join("http-token");
    match std::fs::read_to_string(long_path(&path)) {
        Ok(text) => {
            let token = text.trim();
            if token.is_empty() {
                return write_token(&path);
            }
            if is_token(token) {
                Ok(token.to_string())
            } else {
                Err("data/http-token 不是 32 位十六进制".into())
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => write_token(&path),
        Err(error) => Err(format!("读取 data/http-token 失败: {error}")),
    }
}

fn write_token(path: &Path) -> Result<String, String> {
    let token = format!("{:032x}", rand::random::<u128>());
    let path = long_path(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| format!("写入 data/http-token 失败: {error}"))?;
    file.write_all(token.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("写入 data/http-token 失败: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(token)
}

fn is_token(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn root_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
    {
        candidates.push(exe_dir);
    }

    if let Some(dir) = platform_data_dir() {
        if !candidates.contains(&dir) {
            candidates.push(dir);
        }
    }

    candidates
}

fn platform_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|value| PathBuf::from(value).join("link-video"))
    }

    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|value| PathBuf::from(value).join("Library/Application Support/link-video"))
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Mutex;

    use super::*;
    use crate::adapters::test_support::TempDir;
    use crate::app::records::{Clear, DraftInput, RecordPatch, SkipReason};
    use crate::domain::catalog::default_local_models;

    struct RecordingSink(Arc<Mutex<Vec<Event>>>);

    impl EventSink for RecordingSink {
        fn send(&self, event: Event) {
            self.0.lock().unwrap().push(event);
        }
    }

    #[test]
    fn boot_at_with_events_wires_sink_into_state() {
        let dir = TempDir::new("startup-sink");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let boot =
            boot_at_with_events(dir.path(), Arc::new(RecordingSink(Arc::clone(&seen)))).unwrap();

        boot.state.create_draft(input()).unwrap();

        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .any(|event| matches!(event, Event::Changed { .. })),
            "sink 必须从 boot 起就接在 AppState 上"
        );
    }
    use crate::domain::record::TaskRecord;
    use crate::domain::status::TaskStatus;

    #[test]
    fn abnormal_exit_counts_submitting_before_recover() {
        let dir = TempDir::new("startup-abnormal");
        let first = boot_at(dir.path()).unwrap();
        let id = first.state.create_draft(input()).unwrap().id;
        first
            .state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Draft),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Draft → Pending");
        first
            .state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    expected_status: Some(TaskStatus::Pending),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Pending → Submitting");
        drop(first);

        // 模拟上次崩溃留下的标记。
        std::fs::write(dir.path().join("data/.running"), b"running\n").unwrap();
        let boot = boot_at(dir.path()).unwrap();

        let state = boot.service.ui_state().expect("ui_state");
        assert_eq!(
            state["abnormalExit"]["rolledBack"], 1,
            "回退条数 = recover 前的 submitting"
        );
        assert_eq!(state["abnormalExit"]["mayDoubleCharge"], 1);
        assert_eq!(
            boot.state.load_one(&id).unwrap().status,
            TaskStatus::Pending,
            "recover 已把它拉回排队中"
        );
    }

    #[test]
    fn abnormal_exit_with_zero_submitting_reports_nothing() {
        let dir = TempDir::new("startup-abnormal-zero");
        // 上次留下标记，但没有任务停在「提交中」：没有可报告的重复扣点风险。
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data/.running"), b"running\n").unwrap();
        let boot = boot_at(dir.path()).unwrap();

        assert!(
            boot.service.ui_state().unwrap()["abnormalExit"].is_null(),
            "0 条停在提交中时不显示异常退出横幅"
        );
    }

    #[test]
    fn clean_boot_reports_nothing_and_boot_at_does_not_write_marker() {
        let dir = TempDir::new("startup-clean");

        let boot = boot_at(dir.path()).unwrap();

        assert!(
            boot.service.ui_state().unwrap()["abnormalExit"].is_null(),
            "干净启动没有异常退出横幅"
        );
        assert!(
            !dir.path().join("data/.running").exists(),
            "测试入口不写标记，避免互相污染"
        );
    }

    #[test]
    fn clear_running_marker_is_idempotent() {
        let dir = TempDir::new("startup-marker");
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data/.running"), b"x").unwrap();
        let log = LogSink::disabled();

        clear_running_marker(dir.path(), &log);
        assert!(!dir.path().join("data/.running").exists());

        clear_running_marker(dir.path(), &log);
    }

    fn input() -> DraftInput {
        DraftInput {
            prompt: "测试".into(),
            model: "GEMINI_OMNI_FLASH_1_1".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: vec![],
            snapshot: crate::domain::record::TaskSnapshot::from(
                &crate::domain::config::Config::default(),
                1,
            ),
        }
    }

    fn draft(id: &str, seq: u32) -> TaskRecord {
        TaskRecord {
            schema_version: crate::domain::record::CURRENT_SCHEMA_VERSION,
            id: id.into(),
            batch_id: None,
            task_id: None,
            status: TaskStatus::Draft,
            seq: Some(seq),
            prompt: "测试".into(),
            model: "GEMINI_OMNI_FLASH_1_1".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: vec![],
            files: vec![],
            error: None,
            attempts: vec![],
            attempt_count: 0,
            upload_attempts: 0,
            download_attempts: 0,
            timeout_count: 0,
            busy_retries: 0,
            gone_count: 0,
            ready_at: 0,
            snapshot: Some(crate::domain::record::TaskSnapshot::from(
                &crate::domain::config::Config::default(),
                10,
            )),
            created_at: 10,
            submitted_at: None,
            state_since_wall: 10,
            state_since_mono: None,
            updated_at: 10,
        }
    }

    fn write_record(root: &Path, record: &TaskRecord) {
        fs::create_dir_all(root.join("logs")).unwrap();
        let bytes = serde_json::to_vec(record).unwrap();
        fs::write(root.join("logs").join(format!("{}.json", record.id)), bytes).unwrap();
    }

    /// 锁冲突必须留痕：这是唯一「连 run.log 都没有」的启动失败（plan 10 §0.3 ②）。
    #[test]
    fn lock_conflict_writes_log_before_exit() {
        let dir = TempDir::new("boot-lock-conflict");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let held = FileLock::acquire(&dir.path().join("data").join("lock")).unwrap();

        let failure = match prepare(dir.path()) {
            Ok(_) => panic!("锁被占时必须失败"),
            Err(failure) => failure,
        };

        assert_eq!((failure.step, failure.exit_code), ("lock", 4));
        let log = fs::read_to_string(dir.path().join("logs/run.log")).unwrap();
        assert!(
            log.contains("数据目录被另一个进程占用"),
            "锁冲突必须留痕，实际: {log}"
        );
        drop(held);
    }

    #[test]
    fn prepare_generates_and_reuses_http_token() {
        let dir = TempDir::new("boot-token");
        let first = prepare(dir.path()).unwrap();
        let token = first.token.as_ref().unwrap().clone();
        assert_eq!(token.len(), 32);
        assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
        drop(first);

        let second = prepare(dir.path()).unwrap();
        assert_eq!(second.token.as_ref().unwrap(), &token);
        drop(second);

        fs::remove_file(dir.path().join("data/http-token")).unwrap();
        let third = prepare(dir.path()).unwrap();
        assert_ne!(third.token.as_ref().unwrap(), &token);
    }

    #[test]
    fn invalid_token_does_not_block_boot() {
        let dir = TempDir::new("boot-token-invalid");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(dir.path().join("data/http-token"), b"not-a-token").unwrap();

        let boot = boot_at(dir.path()).unwrap();

        assert_eq!(boot.state.snapshot.load().len(), 0);
        let log = fs::read_to_string(dir.path().join("logs/run.log")).unwrap();
        assert!(log.contains("本机 HTTP 未启动"), "实际: {log}");
    }

    #[test]
    fn restart_reads_all_records() {
        let dir = TempDir::new("boot-restart");

        let first = boot_at(dir.path()).unwrap();
        first.state.create_draft(input()).unwrap();
        first.state.create_draft(input()).unwrap();
        assert_eq!(first.state.snapshot.load().len(), 2);
        drop(first);

        let second = boot_at(dir.path()).unwrap();
        let records = second.state.load_all().unwrap().records;
        assert_eq!(records.len(), 2);
        assert!(
            records
                .iter()
                .all(|record| record.state_since_mono.is_none())
        );
        assert_eq!(second.state.snapshot.load().len(), 2);
    }

    #[test]
    fn bad_model_list_blocks_boot() {
        let dir = TempDir::new("boot-models-bad");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(
            dir.path().join("data/models.json"),
            br#"{"schemaVersion":99,"models":[]}"#,
        )
        .unwrap();

        let failure = boot_at(dir.path()).err().unwrap();

        assert_eq!((failure.step, failure.exit_code), ("models", 5));
        assert!(failure.report().contains("schemaVersion"));
    }

    #[test]
    fn local_model_list_drives_catalog() {
        let dir = TempDir::new("boot-models-local");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        let mut list = default_local_models();
        list.models.retain(|model| model.code == "AIGC_MINIMAX_H3");
        fs::write(
            dir.path().join("data/models.json"),
            serde_json::to_vec(&list).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("data/cache")).unwrap();
        let cache = serde_json::json!({
            "schemaVersion": 1,
            "fetchedAt": 1_000,
            "body": include_str!("../../tests/fixtures/catalog/live-2026-12-02.json"),
        });
        fs::write(
            dir.path().join("data/cache/catalog.json"),
            serde_json::to_vec(&cache).unwrap(),
        )
        .unwrap();

        let boot = boot_at(dir.path()).unwrap();
        let catalog = boot.catalog.snapshot().catalog.expect("目录应载入");
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(catalog.entries[0].code(), "AIGC_MINIMAX_H3");
    }

    #[test]
    fn startup_cleans_orphan_tmp_in_logs_and_data() {
        let dir = TempDir::new("boot-clean-tmp");
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(dir.path().join("logs/orphan.tmp"), b"x").unwrap();
        fs::write(dir.path().join("data/orphan.tmp"), b"x").unwrap();
        write_record(dir.path(), &draft("a3f9c1e2", 0));

        let boot = boot_at(dir.path()).unwrap();

        assert!(!dir.path().join("logs/orphan.tmp").exists());
        assert!(!dir.path().join("data/orphan.tmp").exists());
        assert!(dir.path().join("logs/a3f9c1e2.json").exists());
        assert_eq!(boot.state.snapshot.load().len(), 1);
    }

    #[test]
    fn startup_cleans_orphan_part_files_in_both_output_dirs() {
        let dir = TempDir::new("boot-clean-part");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(
            dir.path().join("data/config.json"),
            br#"{"outputDir":"output","previousOutputDir":"old"}"#,
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("output/2026-12-02")).unwrap();
        fs::write(
            dir.path().join("output/2026-12-02/a3f9c1e2.mp4.part"),
            b"x",
        )
        .unwrap();
        fs::write(dir.path().join("output/2026-12-02/a3f9c1e2.mp4"), b"x").unwrap();
        fs::write(dir.path().join("output/b7d21f04.mp4.part"), b"x").unwrap();
        fs::create_dir_all(dir.path().join("old/2026-12-01")).unwrap();
        fs::write(dir.path().join("old/2026-12-01/c3c3c3c3.mp4.part"), b"x").unwrap();

        let boot = boot_at(dir.path()).unwrap();

        assert!(!dir.path().join("output/2026-12-02/a3f9c1e2.mp4.part").exists());
        assert!(!dir.path().join("output/b7d21f04.mp4.part").exists());
        assert!(!dir.path().join("old/2026-12-01/c3c3c3c3.mp4.part").exists());
        assert!(
            dir.path().join("output/2026-12-02/a3f9c1e2.mp4").exists(),
            "只删 .part，不碰正式产物"
        );
        assert!(boot.state.snapshot.load().is_empty());
    }

    #[test]
    fn bad_record_skipped_and_logged() {
        let dir = TempDir::new("boot-bad-json");
        write_record(dir.path(), &draft("a3f9c1e2", 0));
        fs::write(dir.path().join("logs/d4d4d4d4.json"), b"{not json").unwrap();

        let boot = boot_at(dir.path()).unwrap();

        assert_eq!(boot.state.snapshot.load().len(), 1);
        let log = fs::read_to_string(dir.path().join("logs/run.log")).unwrap();
        let reason = serde_json::from_str::<TaskRecord>("{not json")
            .unwrap_err()
            .to_string();
        assert!(
            log.contains("d4d4d4d4"),
            "日志应带文件 id 短码，实际: {log}"
        );
        assert!(log.contains("parse_failed"));
        assert!(log.contains(&reason), "日志应带解析原因，实际: {log}");
    }

    #[test]
    fn boot_skips_invariant_invalid_record() {
        let dir = TempDir::new("boot-invariant");
        let mut invalid = draft("c3c3c3c3", 0);
        invalid.seq = None;
        write_record(dir.path(), &invalid);

        let boot = boot_at(dir.path()).unwrap();

        assert!(boot.state.snapshot.load().is_empty());
        assert_eq!(boot.skipped.len(), 1);
        assert_eq!(boot.skipped[0].reason, SkipReason::Invariant);
        assert_eq!(boot.skipped[0].id.as_deref(), Some("c3c3c3c3"));
        let log = fs::read_to_string(dir.path().join("logs/run.log")).unwrap();
        assert!(log.contains("invariant"));
        assert!(log.contains("msg="), "日志应带原因字段，实际: {log}");
        assert!(log.contains("seq"), "日志应带 seq 原因，实际: {log}");
    }

    #[test]
    fn old_record_missing_required_field_is_skipped() {
        let dir = TempDir::new("boot-old-record");
        fs::create_dir_all(dir.path().join("logs")).unwrap();

        let mut value = serde_json::to_value(draft("a3f9c1e2", 0)).unwrap();
        value.as_object_mut().unwrap().remove("prompt");
        let bytes = serde_json::to_vec(&value).unwrap();
        let path = dir.path().join("logs/a3f9c1e2.json");
        fs::write(&path, &bytes).unwrap();

        let boot = boot_at(dir.path()).unwrap();

        assert!(boot.state.snapshot.load().is_empty());
        assert_eq!(boot.skipped.len(), 1);
        assert_eq!(boot.skipped[0].reason, SkipReason::ParseFailed);
        assert_eq!(boot.skipped[0].id.as_deref(), Some("a3f9c1e2"));
        assert_eq!(
            fs::read(&path).unwrap(),
            bytes,
            "跳过时不得补默认或重写文件"
        );
        let log = fs::read_to_string(dir.path().join("logs/run.log")).unwrap();
        let reason = serde_json::from_slice::<TaskRecord>(&bytes)
            .unwrap_err()
            .to_string();
        assert!(log.contains("parse_failed"));
        assert!(
            log.contains("a3f9c1e2"),
            "日志应带文件 id 短码，实际: {log}"
        );
        assert!(log.contains(&reason), "日志应带缺失字段原因，实际: {log}");
    }

    #[test]
    fn startup_logs_skipped_record_with_reason() {
        let dir = TempDir::new("boot-log-reason");
        fs::create_dir_all(dir.path().join("logs")).unwrap();

        // 未来版本：探针先判 unsupported_schema，不进 v1 严格解析。
        let mut future = serde_json::to_value(draft("a3f9c1e2", 0)).unwrap();
        future["schemaVersion"] = serde_json::json!(99);
        fs::write(
            dir.path().join("logs/a3f9c1e2.json"),
            serde_json::to_vec(&future).unwrap(),
        )
        .unwrap();

        // v1 顶层未知字段：严格解析判 unknown_field。
        let mut unknown = serde_json::to_value(draft("b7d21f04", 1)).unwrap();
        unknown["surprise"] = serde_json::json!(true);
        fs::write(
            dir.path().join("logs/b7d21f04.json"),
            serde_json::to_vec(&unknown).unwrap(),
        )
        .unwrap();

        let boot = boot_at(dir.path()).unwrap();

        assert!(boot.state.snapshot.load().is_empty());
        let reasons: Vec<_> = boot
            .skipped
            .iter()
            .map(|skipped| (skipped.id.clone(), skipped.reason))
            .collect();
        assert!(
            reasons.contains(&(Some("a3f9c1e2".into()), SkipReason::UnsupportedSchema)),
            "未来版本应以 unsupported_schema 跳过，实际: {reasons:?}"
        );
        assert!(
            reasons.contains(&(Some("b7d21f04".into()), SkipReason::UnknownField)),
            "未知字段应以 unknown_field 跳过，实际: {reasons:?}"
        );

        let log = fs::read_to_string(dir.path().join("logs/run.log")).unwrap();
        assert!(
            log.contains("a3f9c1e2"),
            "日志应带文件 id 短码，实际: {log}"
        );
        assert!(
            log.contains("unsupported_schema"),
            "日志应带版本原因，实际: {log}"
        );
        assert!(
            log.contains("unknown_field"),
            "日志应带字段原因，实际: {log}"
        );
        assert!(log.contains("surprise"), "日志应带未知字段名，实际: {log}");
    }

    #[test]
    fn boot_failure_maps_exit_codes() {
        // root: 两个候选都不可用。
        let first = TempDir::new("boot-root-a");
        let second = TempDir::new("boot-root-b");
        let a = first.path().join("file");
        let b = second.path().join("file");
        fs::write(&a, b"x").unwrap();
        fs::write(&b, b"x").unwrap();
        let failure = resolve_root(&[a.clone(), b.clone()]).unwrap_err();
        assert_eq!(failure.step, "root");
        assert_eq!(failure.exit_code, 2);
        let report = failure.report();
        assert!(report.starts_with("link-video 启动失败: root:"));
        assert!(report.contains(&a.display().to_string()));

        // mkdir: data 被普通文件占住。
        let dir = TempDir::new("boot-mkdir");
        fs::write(dir.path().join("data"), b"x").unwrap();
        let failure = boot_at(dir.path()).err().unwrap();
        assert_eq!((failure.step, failure.exit_code), ("mkdir", 3));
        assert!(failure.report().contains("data"));

        // lock: 先持锁再启动。
        let dir = TempDir::new("boot-lock");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        let _held = FileLock::acquire(&dir.path().join("data/lock")).unwrap();
        let failure = boot_at(dir.path()).err().unwrap();
        assert_eq!((failure.step, failure.exit_code), ("lock", 4));
        // 文案改了：锁管的是「这个 data/ 被占」，不是「已有实例」（实例由 `adapters::instance` 判）。
        assert!(failure.report().contains("数据目录被另一个进程占用"));
        drop(_held);

        // load_all: logs 目录不可读。root 不受 chmod 000 限制，跳过该分支。
        #[cfg(unix)]
        if unsafe { libc::geteuid() } != 0 {
            use std::os::unix::fs::PermissionsExt;

            let dir = TempDir::new("boot-load-all");
            fs::create_dir_all(dir.path().join("data")).unwrap();
            let logs = dir.path().join("logs");
            fs::create_dir_all(&logs).unwrap();
            fs::set_permissions(&logs, fs::Permissions::from_mode(0o000)).unwrap();
            let failure = boot_at(dir.path()).err().unwrap();
            fs::set_permissions(&logs, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!((failure.step, failure.exit_code), ("load_all", 6));
            assert!(failure.report().contains("logs"));
        }

        // config: 越界值不静默重置。
        let dir = TempDir::new("boot-config");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(dir.path().join("data/config.json"), br#"{"concurrency":0}"#).unwrap();
        let failure = boot_at(dir.path()).err().unwrap();
        assert_eq!((failure.step, failure.exit_code), ("config", 7));
        assert!(failure.report().contains("concurrency"));
    }
}
