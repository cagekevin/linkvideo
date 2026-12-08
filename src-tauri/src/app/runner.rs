//! 唯一后台执行者：发布线程分配批次号，执行线程跑 submit / recheck / download。
//!
//! 状态迁移全部走 `AppState::patch` 的 `expected_status`；认领、迁移、下载改名都不猜。
//! P2 只有一个发布线程和一个执行线程，作业串行。

use std::any::Any;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::adapters::fs::{long_path, rename_noreplace, replace_file};
use crate::adapters::http::{CreateTaskRequest, Fault, LinkfoxTransport, UpstreamError};
use crate::adapters::log::Level;
use crate::adapters::memory::MemoryProbe;
use crate::adapters::root::{date_label, date_subdir, resolve_output};
use crate::app::catalog::CatalogStore;
use crate::app::events::{Event, PauseReason};
use crate::app::notify::{self, NotifySink, RateLimitTracker};
use crate::app::records::{AppState, Clear, RecordPatch};
use crate::domain::ids::new_batch_id;
use crate::domain::naming;
use crate::domain::pricing::price;
use crate::domain::problem::{Problem, ProblemKind, Subject};
use crate::domain::record::{Attempt, AttemptStatus, FileEntry, TaskRecord, elapsed_since_state};
use crate::domain::spec::Source;
use crate::domain::status::{Job, TaskStatus, row};
use crate::domain::validate::{Plan, canonical_ratio};

const FIRST_POLL_MS: u64 = 60_000;

/// 固定的 worker 线程数：实际并发由 `Scheduler` 的槽位控制，改 `concurrency` 立刻生效。
const MAX_WORKERS: usize = 10;

/// 关窗口时等正在提交的最多 5 秒（PRD §9）；超时按 `submitting` 留待下次启动恢复。
const SUBMIT_GRACE: Duration = Duration::from_secs(5);

/// `Unresolved` 只由启动时的 `RecheckFinal` 查一轮：查完停在这里等下次启动。
const UNRESOLVED_PARKED: u64 = u64::MAX;

/// 连续几次 HTTP 404 才判「真的没了」（PRD §13）。
const GONE_LIMIT: u32 = 3;

/// 进程 RSS 硬阈值：达到后暂停新提交，已跑的继续（plan §5.6）。不展示、不可调。
const MEMORY_LIMIT_BYTES: u64 = 1_610_612_736; // 1.5 GiB

#[derive(Debug, Clone)]
struct Work {
    id: String,
    /// 派发那一刻 `row(status).job` 的快照，不是独立真相。
    job: Job,
}

struct PublishJob {
    ids: Vec<String>,
    ack: Sender<Result<String, Vec<Problem>>>,
}

/// 会话态，不落盘：重启后 key 可能已换，暂停必须重评（plan §5.2）。
#[derive(Debug, Clone, Default)]
enum RunState {
    #[default]
    Running,
    /// 原因留一份：P4 挂载晚于暂停时，靠它补展示；P3 只经 `Event::Paused` 发出。
    Paused(PauseReason),
}

/// 发布进度：唯一真源在 `Core`，`UiState.publish` 与 `publish:*` 事件都从它派生。
///
/// 会话态、不落盘：重启后没有「这一批」的概念（plan §0.16）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishState {
    pub batch_id: String,
    pub done: u32,
    pub total: u32,
}

#[derive(Default)]
struct Core {
    /// 本进程内在飞的 id → 这次派的活。
    ///
    /// 两个用途，别只当第一个：① 防重复派发；② `Job::Submit` 在飞时就算占一个并发槽 ——
    /// 记录要等 worker 认领才变 `submitting`，只看快照会漏算已派发的那批，于是每轮再派一批
    /// （plan 11 §1）。不是「下次什么时候跑」，那是 `ready_at`。
    in_flight: HashMap<String, Job>,
    /// 上次 `Submit` 认领时刻，供 `submit_interval_ms` 用；重启归零。
    last_submit_at: u64,
    run_state: RunState,
    shutdown: bool,
    /// 限流累计等待与上次提醒；会话态，不落盘（plan §0.5.2）。
    rate_limit: RateLimitTracker,
    /// 上一轮队列是否非空闲：完成通知只在「忙 → 闲」那一轮发一次。
    was_busy: bool,
    /// 当前批次的发布进度；`process_publish` 是唯一写者（plan §0.16）。
    publish: Option<PublishState>,
}

/// 这一轮该跑的：`row(status).job` 有值、`ready_at <= now`、不在 `in_flight`。
///
/// 排序 `(priority, seq [None 在后], created_at, id)`：同档按发布顺序（plan §0.5.1）。
/// 只做选路，不做槽位与提交间隔判断 —— 那是派发阶段的事。
fn select_due(records: &[Arc<TaskRecord>], in_flight: &HashMap<String, Job>, now: u64) -> Vec<Work> {
    let mut due: Vec<(u32, u32, u64, String, Job)> = records
        .iter()
        .filter_map(|record| {
            let row = row(record.status);
            let job = row.job?;
            if record.ready_at > now || in_flight.contains_key(&record.id) {
                return None;
            }
            Some((
                row.priority,
                record.seq.unwrap_or(u32::MAX),
                record.created_at,
                record.id.clone(),
                job,
            ))
        })
        .collect();

    due.sort_by(|a, b| (a.0, a.1, a.2, &a.3).cmp(&(b.0, b.1, b.2, &b.3)));
    due.into_iter()
        .map(|(_, _, _, id, job)| Work { id, job })
        .collect()
}

/// 已占用的并发槽 = 在途 Submit 条数 + 快照里占槽但不在途的条数。
///
/// 不能只数快照：`pending` 的 `can_delete` 是 true，用户删掉一条「已派发、还在上传」的记录后，
/// 它从快照消失但请求还在跑 —— 只看快照会立刻腾出一格，再派一条就真超发了（plan 11 §2）。
///
/// 也不能两项直接相加：worker 认领后会立刻把记录改成 `submitting`，那条记录两边都命中，
/// 相加会把并发白白压小。所以快照那侧要排掉在途的 Submit。
///
/// 只数 `Job::Submit`：`Recheck` / `RecheckFinal` / `Redownload` 不占槽（PRD §9）。
fn occupied_slots(records: &[Arc<TaskRecord>], in_flight: &HashMap<String, Job>) -> usize {
    let in_flight_submits = in_flight
        .values()
        .filter(|job| **job == Job::Submit)
        .count();
    let snapshot_only = records
        .iter()
        .filter(|record| {
            row(record.status).holds_slot && in_flight.get(&record.id) != Some(&Job::Submit)
        })
        .count();
    in_flight_submits + snapshot_only
}

pub struct Runner {
    state: Arc<AppState>,
    catalog: Arc<CatalogStore>,
    transport: Arc<dyn LinkfoxTransport>,
    root: PathBuf,
    core: Arc<Mutex<Core>>,
    /// 与 `core` 配对：`in_flight` 清空时唤醒 `wait_idle`。
    idle: Arc<Condvar>,
    /// 上传逐张、进程内串行：`uploadByBase64` 峰值 ≈ 4N。
    upload_lock: Mutex<()>,
    memory: Arc<dyn MemoryProbe>,
    /// 上一轮是否因 RSS 暂停；只在翻转时记一次日志。
    memory_limited: AtomicBool,
    /// 上一轮是否读不到 RSS；只在第一次失败时记 WARN，避免每 100 ms 刷屏。
    memory_failing: AtomicBool,
    publish_tx: Sender<PublishJob>,
    publish_rx: Mutex<Option<Receiver<PublishJob>>>,
    work_tx: Sender<Work>,
    work_rx: Mutex<Option<Receiver<Work>>>,
    started: AtomicBool,
    /// worker 池是否在消费：没有时 `dispatch` 同步执行，保证测试确定性。
    workers_started: AtomicBool,
    /// 系统通知通道：`boot` 时还没有 `AppHandle`，窗口 `setup` 后由 `lib.rs` 晚绑定。
    notify: RwLock<Option<Arc<dyn NotifySink>>>,
}

impl Runner {
    pub(crate) fn new(
        state: Arc<AppState>,
        catalog: Arc<CatalogStore>,
        transport: Arc<dyn LinkfoxTransport>,
        memory: Arc<dyn MemoryProbe>,
        root: PathBuf,
    ) -> Arc<Self> {
        let (publish_tx, publish_rx) = mpsc::channel();
        let (work_tx, work_rx) = mpsc::channel();
        Arc::new(Self {
            state,
            catalog,
            transport,
            root,
            core: Arc::new(Mutex::new(Core::default())),
            idle: Arc::new(Condvar::new()),
            upload_lock: Mutex::new(()),
            memory,
            memory_limited: AtomicBool::new(false),
            memory_failing: AtomicBool::new(false),
            publish_tx,
            publish_rx: Mutex::new(Some(publish_rx)),
            work_tx,
            work_rx: Mutex::new(Some(work_rx)),
            started: AtomicBool::new(false),
            workers_started: AtomicBool::new(false),
            notify: RwLock::new(None),
        })
    }

    pub fn start(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }

        self.start_workers();

        let publisher = Arc::clone(self);
        let receiver = self
            .publish_rx
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        // 不保留句柄：关窗口只等 `submitting` 落盘，不等这些线程。
        let _ = thread::spawn(move || {
            let Some(receiver) = receiver else {
                return;
            };
            loop {
                match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(job) => {
                        let _ = publisher.process_publish(job.ids, Some(job.ack));
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if publisher.is_shutdown() {
                            break;
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        let scheduler = Arc::clone(self);
        let _ = thread::spawn(move || {
            while !scheduler.is_shutdown() {
                let now = scheduler.state.clock.wall_ms();
                scheduler.run_due(now);
                thread::sleep(Duration::from_millis(100));
            }
        });
    }

    /// 只起 worker 池：测试要确定性，自己驱动 `run_due` 并用 `wait_idle` 等完成。
    pub(crate) fn start_workers(self: &Arc<Self>) {
        let receiver = self
            .work_rx
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let Some(receiver) = receiver else {
            return;
        };
        self.workers_started.store(true, Ordering::SeqCst);
        let receiver = Arc::new(Mutex::new(receiver));
        for _ in 0..MAX_WORKERS {
            let worker = Arc::clone(self);
            let rx = Arc::clone(&receiver);
            // 不保留句柄：正在下载/查询的 worker 可能跑几十秒，关窗口不能等它。
            let _ = thread::spawn(move || {
                loop {
                    let work = {
                        let rx = rx.lock().unwrap_or_else(|error| error.into_inner());
                        rx.recv_timeout(Duration::from_millis(100))
                    };
                    match work {
                        Ok(work) => worker.execute(work),
                        Err(RecvTimeoutError::Timeout) => {
                            if worker.is_shutdown() {
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
        }
    }

    /// 关窗口：先停新提交，再等正在 `submitting` 的最多 5 秒（plan §5.11）。
    ///
    /// **不 join 任何线程**：下载 / 查询可能跑几十秒，join 会把「最多等 5 秒」变成无限等。
    /// 返回后进程退出，线程被结束；记录只做原子写，残留 `.tmp` / `.part` 由下次启动清理。
    pub fn shutdown(&self) {
        self.shutdown_with_grace(SUBMIT_GRACE);
    }

    /// grace 可注入：测试用毫秒级，生产用 5 秒。重复调用直接返回。
    pub(crate) fn shutdown_with_grace(&self, grace: Duration) {
        if self.is_shutdown() {
            return;
        }
        {
            let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
            core.shutdown = true;
        }

        let deadline = Instant::now() + grace;
        while self.has_submitting() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        if self.has_submitting() {
            self.state.log.line(
                Level::Warn,
                "",
                "cleanup",
                &[("detail", "关窗口时提交未落盘，下次启动按 submitting 恢复")],
            );
        }
    }

    fn has_submitting(&self) -> bool {
        self.state
            .snapshot
            .load()
            .iter()
            .any(|record| record.status == TaskStatus::Submitting)
    }

    fn is_shutdown(&self) -> bool {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .shutdown
    }

    /// 读一次 RSS：返回「本轮是否因内存暂停新提交」。
    ///
    /// 读不到时**不暂停**（读数故障不能把队列永久卡死），只在第一次失败时记 WARN。
    fn memory_gate(&self) -> bool {
        let Some(rss) = self.memory.rss_bytes() else {
            if !self.memory_failing.swap(true, Ordering::SeqCst) {
                self.state.log.line(
                    Level::Warn,
                    "",
                    "memory",
                    &[("detail", "RSS 读取失败，本轮不因内存暂停")],
                );
            }
            self.memory_limited.store(false, Ordering::SeqCst);
            return false;
        };

        self.memory_failing.store(false, Ordering::SeqCst);
        let limited = rss >= MEMORY_LIMIT_BYTES;
        let previous = self.memory_limited.swap(limited, Ordering::SeqCst);
        if previous != limited {
            self.state.log.line(
                if limited { Level::Warn } else { Level::Info },
                "",
                "memory",
                &[(
                    "detail",
                    &format!(
                        "RSS {} MB，{}新提交",
                        rss / 1_048_576,
                        if limited { "暂停" } else { "恢复" }
                    ),
                )],
            );
        }
        limited
    }

    /// 窗口 `setup` 后由 `lib.rs` 安装系统通知；`boot` 阶段还没有 `AppHandle`。
    pub fn set_notify_sink(&self, sink: Arc<dyn NotifySink>) {
        let mut slot = self.notify.write().unwrap_or_else(|error| error.into_inner());
        *slot = Some(sink);
    }

    /// 一轮结束后判一次：本进程里队列从「忙」转到「闲」，给最近一批发一条。
    ///
    /// 启动时就空闲不算跑完，不发 —— 否则第一次打开会补发上一批的历史通知。
    fn notify_if_finished(&self) {
        let records = self.state.snapshot.load();
        if !notify::queue_idle(&records) {
            self.core
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .was_busy = true;
            return;
        }

        let transitioned = {
            let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
            let was_busy = core.was_busy;
            core.was_busy = false;
            was_busy
        };
        if !transitioned {
            return;
        }

        let Some(batch) = notify::latest_batch(&records) else {
            return;
        };
        let config = self.state.config.get();
        if config.last_notified_batch.as_deref() == Some(batch.batch_id.as_str()) {
            return;
        }

        // 只剩 unresolved / download_failed 时是 0/0，发出去只是噪音；仍记账，避免以后补发。
        if config.notify_on_finish && batch.done + batch.failed > 0 {
            self.send_notification(&notify::completion_body(batch.done, batch.failed));
        }
        self.mark_notified(&batch.batch_id);
    }

    /// 发送失败（含权限被拒绝）只记 WARN：不重试、不二次请求（plan §5.5）。
    fn send_notification(&self, body: &str) {
        let sink = self
            .notify
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        let Some(sink) = sink else {
            self.state.log.line(
                Level::Warn,
                "",
                "notify",
                &[("detail", "通知通道未安装，跳过发送")],
            );
            return;
        };
        if let Err(error) = sink.notify(notify::TITLE, body) {
            self.state.log.line(
                Level::Warn,
                "",
                "notify",
                &[("detail", &format!("通知发送失败: {error}")), ("body", body)],
            );
        }
    }

    /// 写 `last_notified_batch`；写失败只记 WARN，不阻断任务、不暂停（plan §5.5）。
    fn mark_notified(&self, batch_id: &str) {
        if let Err(problem) = notify::record_batch(&self.state.config, batch_id) {
            self.state.log.line(
                Level::Warn,
                "",
                "notify",
                &[("detail", &format!("记录通知批次失败: {}", problem.message))],
            );
        }
    }

    /// 每次 `RateLimit` 退避累计一次；达阈值且距上次提醒 >1 小时发一条（plan §0.5.2）。
    fn note_rate_limit_wait(&self, wait_ms: u64, now: u64) {
        let hours = self.state.config.get().rate_limit_alert_hours;
        let total = {
            let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
            core.rate_limit.record_wait(wait_ms);
            if !core.rate_limit.take_alert(now, hours) {
                return;
            }
            core.rate_limit.total_wait_ms()
        };
        self.send_notification(&notify::rate_limit_body(total));
    }

    /// 任一任务转 `Done`：限流结束了，累计清零。
    fn reset_rate_limit(&self) {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .rate_limit
            .reset();
    }

    fn is_paused(&self) -> bool {
        matches!(
            self.core
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .run_state,
            RunState::Paused(_)
        )
    }

    /// 当前批次进度：`UiState.publish` 读这里，界面不自己累计事件（plan §0.16）。
    pub fn publish_progress(&self) -> Option<PublishState> {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .publish
            .clone()
    }

    /// 暂停原因：挂载晚于 `queue:paused` 时，界面靠它补横幅。
    pub fn pause_reason(&self) -> Option<PauseReason> {
        let core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        match &core.run_state {
            RunState::Running => None,
            RunState::Paused(reason) => Some(reason.clone()),
        }
    }

    /// 受理即写进度（`done = 0`），让 `publish()` 同步返回后 `ui_state` 立刻读得到。
    fn begin_publish(&self, batch_id: &str, total: u32) {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .publish = Some(PublishState {
            batch_id: batch_id.to_string(),
            done: 0,
            total,
        });
    }

    /// 迁移成功一条：`done += 1`，返回新值；批次已收尾时返回 `None`。
    fn bump_publish_done(&self) -> Option<u32> {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        let state = core.publish.as_mut()?;
        state.done = state.done.saturating_add(1);
        Some(state.done)
    }

    fn finish_publish(&self) {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .publish = None;
    }

    /// 暂停只停新提交；`Recheck` 不受影响（plan §5.2）。重复暂停不重复发事件。
    fn pause(&self, reason: PauseReason) {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        if !matches!(core.run_state, RunState::Running) {
            return;
        }
        core.run_state = RunState::Paused(reason.clone());
        drop(core);
        self.state.events.emit(Event::Paused { reason });
    }

    /// P4 的「继续」；P3 只有单测调用。不落盘 —— 重启等价于重新评估。
    pub fn resume(&self) {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        if matches!(core.run_state, RunState::Running) {
            return;
        }
        core.run_state = RunState::Running;
        drop(core);
        self.state.events.emit(Event::Resumed);
    }

    fn mark_in_flight(&self, id: &str, job: Job) {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .in_flight
            .insert(id.to_string(), job);
    }

    fn clear_in_flight(&self, id: &str) {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        core.in_flight.remove(id);
        if core.in_flight.is_empty() {
            self.idle.notify_all();
        }
    }

    fn last_submit_at(&self) -> u64 {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .last_submit_at
    }

    fn set_last_submit_at(&self, at: u64) {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .last_submit_at = at;
    }

    /// 发布只分配 `batchId` 并投递发布线程；逐条 `draft → pending` 在后台。
    ///
    /// 返回 `Err` 时什么都没写：列表里有不存在的记录、或状态不是 `draft`。
    pub fn publish(&self, ids: Vec<String>) -> Result<String, Vec<Problem>> {
        if ids.is_empty() {
            return Err(vec![Problem::internal_at(
                self.state.clock.wall_ms(),
                "发布列表为空",
            )]);
        }

        if !self.started.load(Ordering::SeqCst) {
            return self.process_publish(ids, None);
        }

        let (ack, receiver) = mpsc::channel();
        self.publish_tx.send(PublishJob { ids, ack }).map_err(|_| {
            vec![Problem::internal_at(
                self.state.clock.wall_ms(),
                "发布线程已退出",
            )]
        })?;
        receiver.recv().map_err(|_| {
            vec![Problem::internal_at(
                self.state.clock.wall_ms(),
                "发布线程没有回批次号",
            )]
        })?
    }

    /// 纯驱动入口：测试用 FakeClock 推进后直接调用，不 sleep。
    ///
    /// 每轮从快照算 due，不维护到期表；`ready_at` 是「下次什么时候」的唯一来源。
    pub(crate) fn run_due(&self, now: u64) {
        if self.is_shutdown() {
            return;
        }

        // 本轮读一次 RSS：超阈值就不认领新 `pending`，已跑的继续。
        let memory_limited = self.memory_gate();

        let records = self.state.snapshot.load();
        let config = self.state.config.get();
        // 槽位与 due 用同一份 in_flight 快照，免得两者之间派发进来一条。
        let (mut slots, due) = {
            let core = self.core.lock().unwrap_or_else(|error| error.into_inner());
            (
                occupied_slots(records.as_slice(), &core.in_flight),
                select_due(records.as_slice(), &core.in_flight, now),
            )
        };

        for work in due {
            if self.is_shutdown() {
                break;
            }
            match work.job {
                Job::Submit => {
                    // 每条现查：同一轮里前一条 401 触发的暂停必须立刻生效。
                    if self.is_paused() || memory_limited {
                        continue;
                    }
                    if slots >= config.concurrency {
                        continue;
                    }
                    if now.saturating_sub(self.last_submit_at()) < config.submit_interval_ms {
                        continue;
                    }
                    slots += 1;
                    self.set_last_submit_at(now);
                    self.dispatch(work);
                }
                Job::Recheck => {
                    self.dispatch(work);
                }
                Job::RecheckFinal | Job::Redownload => {
                    self.dispatch(work);
                }
            }
        }

        // 放在派发之后：worker 同步执行时，本轮完成的记录已经在快照里。
        self.notify_if_finished();
    }

    /// 派发：未启动 worker 时同步执行（测试确定性），启动后交给线程池。
    fn dispatch(&self, work: Work) {
        self.mark_in_flight(&work.id, work.job);
        if !self.workers_started.load(Ordering::SeqCst) {
            self.execute(work);
            return;
        }
        let id = work.id.clone();
        if self.work_tx.send(work).is_err() {
            self.clear_in_flight(&id);
        }
    }

    fn execute(&self, work: Work) {
        let now = self.state.clock.wall_ms();
        let id = work.id.clone();
        let job = work.job;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job {
            Job::Submit => self.submit(&id, now),
            Job::Recheck => self.recheck(&id, now),
            Job::RecheckFinal => self.recheck_final(&id, now),
            Job::Redownload => self.redownload(&id, now),
        }));
        if let Err(panic) = result {
            self.recover_panic(&work, now, &panic);
        }
        self.clear_in_flight(&work.id);
    }

    /// worker panic 回填（plan §5.8）：不让记录停在半路，也不重启进程。
    fn recover_panic(&self, work: &Work, now: u64, panic: &Box<dyn Any + Send>) {
        let message = if let Some(text) = panic.downcast_ref::<&str>() {
            (*text).to_string()
        } else if let Some(text) = panic.downcast_ref::<String>() {
            text.clone()
        } else {
            "未知 panic".to_string()
        };
        self.state.log.line(
            Level::Warn,
            &work.id,
            "panic",
            &[("worker", job_name(work.job)), ("msg", &message)],
        );

        let Some(record) = self.load(&work.id) else {
            return;
        };
        // `submitting + task_id` 与 `recover` 一样只是内存防御：写入口不会产生这个形状。
        let patch = match record.status {
            TaskStatus::Submitting if record.task_id.is_some() => RecordPatch {
                status: Some(TaskStatus::Running),
                expected_status: Some(TaskStatus::Submitting),
                ..Default::default()
            },
            TaskStatus::Submitting => RecordPatch {
                status: Some(TaskStatus::Pending),
                expected_status: Some(TaskStatus::Submitting),
                ready_at: Some(now + transient_backoff(1)),
                ..Default::default()
            },
            TaskStatus::Running | TaskStatus::Timeout | TaskStatus::DownloadFailed => RecordPatch {
                ready_at: Some(now + poll_interval(&record)),
                ..Default::default()
            },
            _ => return,
        };
        self.patch(&work.id, patch);
    }

    /// 测试用：等本轮派发的全部完成（`in_flight` 清空）。
    #[cfg(test)]
    pub(crate) fn wait_idle(&self) {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        while !core.in_flight.is_empty() {
            core = self
                .idle
                .wait(core)
                .unwrap_or_else(|error| error.into_inner());
        }
    }

    /// 启动恢复：`finish` 在 `ready=true` 之前同步调用。
    ///
    /// 只做「停在半路」的两条迁移；`pending` / `running` 不排程 —— `run_due` 每轮从快照算。
    ///
    /// 磁盘上只可能出现「`submitting` 无 `task_id`」：建单成功是 `running + task_id` 一次写入，
    /// 而「`submitting` + `task_id`」会被 `check_invariants` 判不合法、装载时跳过。
    /// 那个分支只为内存态兜底，重启路径不会走到。
    pub(crate) fn recover(&self, records: &[Arc<TaskRecord>], now: u64) {
        for record in records {
            match record.status {
                TaskStatus::Submitting if record.task_id.is_some() => {
                    let patch = RecordPatch {
                        status: Some(TaskStatus::Running),
                        expected_status: Some(TaskStatus::Submitting),
                        ..Default::default()
                    };
                    self.patch(&record.id, patch);
                }
                TaskStatus::Submitting => {
                    let patch = RecordPatch {
                        status: Some(TaskStatus::Pending),
                        expected_status: Some(TaskStatus::Submitting),
                        ..Default::default()
                    };
                    self.patch(&record.id, patch);
                }
                TaskStatus::Unresolved => {
                    // 每次启动查一轮：把上次停下的 `u64::MAX` 拉回现在。
                    let patch = RecordPatch {
                        ready_at: Some(now),
                        ..Default::default()
                    };
                    self.patch(&record.id, patch);
                }
                _ => {}
            }
        }
    }

    fn process_publish(
        &self,
        ids: Vec<String>,
        ack: Option<Sender<Result<String, Vec<Problem>>>>,
    ) -> Result<String, Vec<Problem>> {
        let mut problems = Vec::new();
        for (index, id) in ids.iter().enumerate() {
            match self.load(id) {
                Some(record) if record.status == TaskStatus::Draft => {}
                Some(record) => problems.push(draft_order_problem(
                    index,
                    format!("这条不是待发状态（当前 {:?}），不能发布", record.status),
                    self.state.clock.wall_ms(),
                )),
                None => problems.push(draft_order_problem(
                    index,
                    "记录不存在或读不出来，不能发布",
                    self.state.clock.wall_ms(),
                )),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }

        let batch_id = new_batch_id();
        let total = ids.len() as u32;
        // 先写进度再 ack：调用方拿到 batchId 时 `ui_state.publish` 已经是 `0/n`（plan §0.16）。
        self.begin_publish(&batch_id, total);
        if let Some(ack) = ack {
            if ack.send(Ok(batch_id.clone())).is_err() {
                // 调用方已经走了；不迁移，避免没人知道这批已开始。
                self.finish_publish();
                return Ok(batch_id);
            }
        }

        for id in ids {
            let patch = RecordPatch {
                status: Some(TaskStatus::Pending),
                expected_status: Some(TaskStatus::Draft),
                batch_id: Some(batch_id.clone()),
                // 保留 `seq`：PRD §7 要求发布顺序 = 提交顺序，重启后 `recover` 靠它重建（plan §0.5.1）。
                ..Default::default()
            };
            // 走 `self.patch`：落盘失败时它已经记日志并 `pause(StorageFailure)`；
            // 这里只补一条 `StorageFailed` 事件，让界面知道「已受理」之后真的停了（plan §5.9）。
            match self.patch(&id, patch) {
                Some(_) => {
                    // 不投内存队列：`run_due` 每轮从快照按 `ready_at` 算 due。
                    // `done` 从 `Core.publish` 取，跳过的条目不会让进度跳号（plan §0.16）。
                    if let Some(done) = self.bump_publish_done() {
                        self.state.events.emit(Event::PublishProgress {
                            batch_id: batch_id.clone(),
                            done,
                            total,
                        });
                    }
                }
                None => {
                    // `None` 有两种来源：CAS 落空（已被别人迁走）与写盘失败（`patch` 已暂停）。
                    // 只有后者要上报失败；用「当前状态是否仍是 draft」区分。
                    let still_draft = self
                        .load(&id)
                        .is_some_and(|record| record.status == TaskStatus::Draft);
                    if !still_draft {
                        continue;
                    }
                    self.state.events.emit(Event::StorageFailed {
                        problem: Problem::storage_at(
                            self.state.clock.wall_ms(),
                            "发布时写入任务失败，这条及之后仍是待发",
                            None,
                        ),
                    });
                    break;
                }
            }
        }
        self.state.events.emit(Event::PublishDone {
            batch_id: batch_id.clone(),
        });
        self.finish_publish();
        Ok(batch_id)
    }

    fn submit(&self, id: &str, now: u64) {
        let patch = RecordPatch {
            status: Some(TaskStatus::Submitting),
            expected_status: Some(TaskStatus::Pending),
            // 认领即离开队列：`seq` 只活在 draft / pending（plan §0.5.1）。
            clear: vec![Clear::Seq],
            ..Default::default()
        };
        let Some(record) = self.patch(id, patch) else {
            return;
        };

        if let Err(problem) = verify_before_upload(&record, now) {
            self.fail_submitting(id, &problem, now);
            return;
        }

        let Some(catalog) = self.catalog.snapshot().catalog else {
            self.fail_submitting(id, &Problem::internal_at(now, "目录不可用，不能提交"), now);
            return;
        };

        // 上传逐张、进程内串行：拿不到锁就等，不重新入队。
        let _upload_guard = self
            .upload_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut urls = Vec::with_capacity(record.images.len());
        for spec in &record.images {
            match &spec.source {
                Source::Url(url) => urls.push(url.clone()),
                Source::Local(path) => {
                    let bytes = match std::fs::read(path) {
                        Ok(bytes) => bytes,
                        Err(error) => {
                            self.fail_submitting(
                                id,
                                &Problem::storage_at(
                                    now,
                                    format!("读取素材失败 {}", path.display()),
                                    Some(error.to_string()),
                                ),
                                now,
                            );
                            return;
                        }
                    };
                    let file_name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("image");
                    match self.transport.upload(file_name, &bytes) {
                        Ok(url) => urls.push(url),
                        Err(error) => {
                            self.handle_submit_failure(
                                id,
                                &record,
                                error,
                                now,
                                FailureStage::Upload,
                            );
                            return;
                        }
                    }
                }
            }
        }

        // 素材传完就放锁：建单不占上传带宽，不该被串行化。
        drop(_upload_guard);

        let Some(model) = catalog.entries.iter().find_map(|entry| match entry {
            crate::domain::catalog::ModelEntry::Available(model) if model.code == record.model => {
                Some(model)
            }
            _ => None,
        }) else {
            self.fail_submitting(
                id,
                &Problem::invalid_at(now, format!("模型 {} 不在目录里", record.model)),
                now,
            );
            return;
        };

        let plan = Plan {
            model: model.clone(),
            resolution: record.resolution.clone(),
            ratio: canonical_ratio(model, record.ratio.as_deref()),
            duration: record.duration,
            prompt: record.prompt.clone(),
            voice: record.voice,
        };
        let points = match price(&plan, &catalog, now) {
            Ok(points) => points,
            Err(mut problems) => {
                let problem = problems.remove(0);
                self.fail_submitting(id, &problem, now);
                return;
            }
        };

        let request = CreateTaskRequest {
            api_code: model.api_code.clone(),
            prompt: record.prompt.clone(),
            resolution: record.resolution.clone(),
            ratio: canonical_ratio(model, record.ratio.as_deref()),
            duration: record.duration,
            voice: record.voice,
            image_urls: urls,
        };

        match self.transport.create_task(&request) {
            Ok(result) => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Running),
                    expected_status: Some(TaskStatus::Submitting),
                    task_id: Some(result.task_id.clone()),
                    submitted_at: Some(now),
                    ready_at: Some(now + FIRST_POLL_MS),
                    clear: vec![Clear::Error],
                    attempt: Some(Attempt {
                        at: now,
                        task_id: Some(result.task_id),
                        status: AttemptStatus::Accepted,
                        error: None,
                        points: Some(points),
                    }),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
            Err(error) => self.handle_submit_failure(id, &record, error, now, FailureStage::Submit),
        }
    }

    fn handle_submit_failure(
        &self,
        id: &str,
        record: &TaskRecord,
        error: UpstreamError,
        now: u64,
        stage: FailureStage,
    ) {
        self.log_upstream(id, &error);
        let class = classify(&error);
        let problem = self.problem(id, &error, class, now);

        if stage == FailureStage::Upload {
            self.handle_upload_failure(id, record, class, problem, now);
            return;
        }

        match class {
            Class::AuthFailed => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Submitting),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem.clone())),
                    ..Default::default()
                };
                self.patch(id, patch);
                self.pause(PauseReason::AuthFailed { problem });
            }
            Class::Concurrency => {
                let wait = concurrency_backoff(record.busy_retries);
                let patch = RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Submitting),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries.saturating_add(1)),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
            Class::RateLimit => {
                let wait = rate_limit_backoff(record.busy_retries);
                let patch = RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Submitting),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries.saturating_add(1)),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                if self.patch(id, patch).is_some() {
                    self.note_rate_limit_wait(wait, now);
                }
            }
            Class::Transient => {
                let n = record.attempt_count.saturating_add(1);
                let max = max_attempts(record);
                let next = if n >= max {
                    TaskStatus::Failed
                } else {
                    TaskStatus::Pending
                };
                let wait = transient_backoff(n);
                let patch = RecordPatch {
                    status: Some(next),
                    expected_status: Some(TaskStatus::Submitting),
                    attempt_count: Some(n),
                    ready_at: Some(now + wait),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
            Class::Hard => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Failed),
                    expected_status: Some(TaskStatus::Submitting),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
        }
    }

    fn handle_upload_failure(
        &self,
        id: &str,
        record: &TaskRecord,
        class: Class,
        problem: Problem,
        now: u64,
    ) {
        match class {
            Class::AuthFailed => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Submitting),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem.clone())),
                    ..Default::default()
                };
                self.patch(id, patch);
                self.pause(PauseReason::AuthFailed { problem });
            }
            Class::RateLimit => {
                let wait = rate_limit_backoff(record.busy_retries);
                let patch = RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Submitting),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries.saturating_add(1)),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                if self.patch(id, patch).is_some() {
                    self.note_rate_limit_wait(wait, now);
                }
            }
            Class::Transient => {
                let n = record.upload_attempts.saturating_add(1);
                let next = if n >= max_attempts(record) {
                    TaskStatus::Failed
                } else {
                    TaskStatus::Pending
                };
                let wait = transient_backoff(n);
                let patch = RecordPatch {
                    status: Some(next),
                    expected_status: Some(TaskStatus::Submitting),
                    upload_attempts: Some(n),
                    ready_at: Some(now + wait),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
            // 上传阶段的 402/409 是硬错误；429 已单独走退避。
            Class::Concurrency | Class::Hard => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Failed),
                    expected_status: Some(TaskStatus::Submitting),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
        }
    }

    fn recheck(&self, id: &str, now: u64) {
        let Some(record) = self.load(id) else {
            return;
        };
        let Some(task_id) = record.task_id.clone() else {
            return;
        };

        // 上限已达标时无条件转 `Unresolved`：`mark_timeout` 的第二次写入可能失败（写盘 / CAS），
        // 不能只依赖那一次 —— 否则记录会永远停在 `Timeout` 轮询。
        if record.status == TaskStatus::Timeout && record.timeout_count >= max_timeouts(&record) {
            let patch = RecordPatch {
                status: Some(TaskStatus::Unresolved),
                expected_status: Some(TaskStatus::Timeout),
                ready_at: Some(UNRESOLVED_PARKED),
                ..Default::default()
            };
            self.patch(id, patch);
            return;
        }

        // 超时判定只对 `Running`：`Timeout` 已计过一次，下次查回 1/2 会翻回 `Running` 重新计时。
        if record.status == TaskStatus::Running {
            let mono = self.state.clock.mono_ms();
            if elapsed_since_state(&record, now, mono) >= task_timeout_ms(&record) {
                self.mark_timeout(&record, now);
                return;
            }
        }

        if !matches!(record.status, TaskStatus::Running | TaskStatus::Timeout) {
            return;
        }

        match self.transport.query_task(&task_id) {
            Ok(result) => match result.status {
                1 | 2 => {
                    // 查回正常：`gone_count` 清零（PRD §13「正常状态清零」）；
                    // `Timeout` 顺带翻回 `Running`，超时从零再计。
                    let mut patch = RecordPatch {
                        expected_status: Some(record.status),
                        ready_at: Some(now + poll_interval(&record)),
                        ..Default::default()
                    };
                    if record.gone_count > 0 {
                        patch.gone_count = Some(0);
                    }
                    if record.status == TaskStatus::Timeout {
                        patch.status = Some(TaskStatus::Running);
                        patch.expected_status = Some(TaskStatus::Timeout);
                    }
                    self.patch(id, patch);
                }
                4 => {
                    let message = result
                        .error_msg
                        .clone()
                        .unwrap_or_else(|| "上游任务失败".to_string());
                    let problem = Problem {
                        kind: ProblemKind::Upstream4xx,
                        message,
                        detail: Some(result.raw.clone()),
                        retryable: false,
                        field: None,
                        allowed: Vec::new(),
                        subject: Some(Subject::Task(id.to_string())),
                        at: now,
                    };
                    let patch = RecordPatch {
                        status: Some(TaskStatus::Failed),
                        // `recheck` 也服务 `Timeout`：写死 `Running` 会让 CAS 落空，记录永远停在 `Timeout`
                        // 并被每轮重新选中（status.rs 白名单里 `Timeout → Failed` 本就有）。
                        expected_status: Some(record.status),
                        error: Some(problem),
                        ..Default::default()
                    };
                    self.patch(id, patch);
                }
                3 => {
                    let url = result
                        .results
                        .iter()
                        .find(|row| row.status == 1)
                        .and_then(|row| row.url.clone());
                    match url {
                        Some(url) => self.download(id, &record, &url, now),
                        None => {
                            let problem = Problem {
                                kind: ProblemKind::NoArtifact,
                                message: "上游说成功，但没返回可下载的视频".into(),
                                detail: Some(result.raw.clone()),
                                retryable: false,
                                field: None,
                                allowed: Vec::new(),
                                subject: Some(Subject::Task(id.to_string())),
                                at: now,
                            };
                            let patch = RecordPatch {
                                status: Some(TaskStatus::NoArtifact),
                                expected_status: Some(record.status),
                                error: Some(problem),
                                ..Default::default()
                            };
                            self.patch(id, patch);
                        }
                    }
                }
                unknown => {
                    self.state.log.line(
                        Level::Warn,
                        id,
                        "state",
                        &[("state", &format!("unknown:{unknown}"))],
                    );
                    self.patch(
                        id,
                        RecordPatch {
                            expected_status: Some(record.status),
                            ready_at: Some(now + poll_interval(&record)),
                            ..Default::default()
                        },
                    );
                }
            },
            Err(error) => self.handle_query_failure(id, &record, error, now),
        }
    }

    /// `Running` 跑满一轮超时：先落 `Timeout`，次数到上限再落 `Unresolved` 并释放槽位。
    fn mark_timeout(&self, record: &TaskRecord, now: u64) {
        let count = record.timeout_count.saturating_add(1);
        let patch = RecordPatch {
            status: Some(TaskStatus::Timeout),
            expected_status: Some(TaskStatus::Running),
            timeout_count: Some(count),
            ready_at: Some(now + poll_interval(record)),
            ..Default::default()
        };
        if self.patch(&record.id, patch).is_none() {
            return;
        }

        if count >= max_timeouts(record) {
            let patch = RecordPatch {
                status: Some(TaskStatus::Unresolved),
                expected_status: Some(TaskStatus::Timeout),
                // 停在这里等下次启动的 `RecheckFinal`，不在本轮再被选中。
                ready_at: Some(UNRESOLVED_PARKED),
                ..Default::default()
            };
            self.patch(&record.id, patch);
        }
    }

    /// 启动时对 `Unresolved` 查一次就落终态，**不转 `Running`、不进正常轮询**。
    fn recheck_final(&self, id: &str, now: u64) {
        let Some(record) = self.load(id) else {
            return;
        };
        if record.status != TaskStatus::Unresolved {
            return;
        }
        let Some(task_id) = record.task_id.clone() else {
            return;
        };

        match self.transport.query_task(&task_id) {
            Ok(result) => match result.status {
                1 | 2 => self.park_unresolved(id, true),
                3 => {
                    let url = result
                        .results
                        .iter()
                        .find(|row| row.status == 1)
                        .and_then(|row| row.url.clone());
                    match url {
                        Some(url) => self.download(id, &record, &url, now),
                        None => {
                            let problem = Problem {
                                kind: ProblemKind::NoArtifact,
                                message: "上游说成功，但没返回可下载的视频".into(),
                                detail: Some(result.raw.clone()),
                                retryable: false,
                                field: None,
                                allowed: Vec::new(),
                                subject: Some(Subject::Task(id.to_string())),
                                at: now,
                            };
                            self.patch(
                                id,
                                RecordPatch {
                                    status: Some(TaskStatus::NoArtifact),
                                    expected_status: Some(TaskStatus::Unresolved),
                                    error: Some(problem),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
                4 => {
                    let message = result
                        .error_msg
                        .clone()
                        .unwrap_or_else(|| "上游任务失败".to_string());
                    let problem = Problem {
                        kind: ProblemKind::Upstream4xx,
                        message,
                        detail: Some(result.raw.clone()),
                        retryable: false,
                        field: None,
                        allowed: Vec::new(),
                        subject: Some(Subject::Task(id.to_string())),
                        at: now,
                    };
                    self.patch(
                        id,
                        RecordPatch {
                            status: Some(TaskStatus::Failed),
                            expected_status: Some(TaskStatus::Unresolved),
                            error: Some(problem),
                            ..Default::default()
                        },
                    );
                }
                unknown => {
                    self.state.log.line(
                        Level::Warn,
                        id,
                        "state",
                        &[("state", &format!("unknown:{unknown}"))],
                    );
                    // 未知状态既不是「存在」也不是「不存在」，不清零。
                    self.park_unresolved(id, false);
                }
            },
            Err(error) => {
                if error.fault == Fault::Status && error.http_status == 404 {
                    self.log_upstream(id, &error);
                    self.gone_once(id, &record, &error, now, UNRESOLVED_PARKED);
                } else {
                    // 网络 / 5xx / 401：不判死，等下次启动再查一轮；计数不变。
                    self.log_upstream(id, &error);
                    self.park_unresolved(id, false);
                }
            }
        }
    }

    /// 404 计数：满 `GONE_LIMIT` 次转 `Expired`，否则保持当前状态并按 `park_at` 重摆。
    fn gone_once(
        &self,
        id: &str,
        record: &TaskRecord,
        error: &UpstreamError,
        now: u64,
        park_at: u64,
    ) {
        let count = record.gone_count.saturating_add(1);
        let problem = self.problem(id, error, Class::Hard, now);
        let patch = if count >= GONE_LIMIT {
            RecordPatch {
                status: Some(TaskStatus::Expired),
                expected_status: Some(record.status),
                gone_count: Some(count),
                error: Some(problem),
                ..Default::default()
            }
        } else {
            RecordPatch {
                expected_status: Some(record.status),
                gone_count: Some(count),
                error: Some(problem),
                ready_at: Some(park_at),
                ..Default::default()
            }
        };
        self.patch(id, patch);
    }

    /// 停泊到下次启动。`reset_gone` 用于「查回正常」：任务还在，404 计数必须归零。
    fn park_unresolved(&self, id: &str, reset_gone: bool) {
        let mut patch = RecordPatch {
            ready_at: Some(UNRESOLVED_PARKED),
            ..Default::default()
        };
        if reset_gone {
            patch.gone_count = Some(0);
        }
        self.patch(id, patch);
    }

    fn handle_query_failure(&self, id: &str, record: &TaskRecord, error: UpstreamError, now: u64) {
        // 404 是「不存在」的唯一信号：连续 3 次才判失效，其余按轮询节奏继续（PRD §13）。
        if error.fault == Fault::Status && error.http_status == 404 {
            self.log_upstream(id, &error);
            self.gone_once(id, record, &error, now, now + poll_interval(record));
            return;
        }

        self.log_upstream(id, &error);
        let class = classify(&error);
        let problem = self.problem(id, &error, class, now);

        match class {
            Class::AuthFailed => {
                // 已 running 的查询继续（plan §5.2）：按正常轮询间隔重摆，不在查询侧卡住。
                // `expected_status` 一律取当前状态：`recheck` 也跑 `Timeout`，写死 `Running` 会让 CAS 落空。
                let patch = RecordPatch {
                    expected_status: Some(record.status),
                    ready_at: Some(now + poll_interval(record)),
                    error: Some(problem.clone()),
                    ..Default::default()
                };
                self.patch(id, patch);
                self.pause(PauseReason::AuthFailed { problem });
            }
            Class::Concurrency => {
                let wait = concurrency_backoff(record.busy_retries);
                let patch = RecordPatch {
                    expected_status: Some(record.status),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries.saturating_add(1)),
                    error: Some(problem),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
            Class::RateLimit => {
                let wait = rate_limit_backoff(record.busy_retries);
                let patch = RecordPatch {
                    expected_status: Some(record.status),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries.saturating_add(1)),
                    error: Some(problem),
                    ..Default::default()
                };
                if self.patch(id, patch).is_some() {
                    self.note_rate_limit_wait(wait, now);
                }
            }
            Class::Transient => {
                let n = record.attempt_count.saturating_add(1);
                let max = max_attempts(record);
                let wait = transient_backoff(n);
                let patch = if n >= max {
                    RecordPatch {
                        status: Some(TaskStatus::Failed),
                        expected_status: Some(record.status),
                        attempt_count: Some(n),
                        error: Some(problem.clone()),
                        attempt: Some(failed_attempt(now, problem)),
                        ..Default::default()
                    }
                } else {
                    RecordPatch {
                        expected_status: Some(record.status),
                        attempt_count: Some(n),
                        ready_at: Some(now + wait),
                        error: Some(problem.clone()),
                        attempt: Some(failed_attempt(now, problem)),
                        ..Default::default()
                    }
                };
                self.patch(id, patch);
            }
            Class::Hard => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Failed),
                    expected_status: Some(record.status),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
        }
    }

    /// 落盘段：只把产物写到输出目录，返回要写进记录的 `FileEntry`。
    ///
    /// 失败策略由调用方决定：worker 走 `fail_download`，手动下载只返回问题（plan §0.11）。
    fn fetch_artifact(
        &self,
        id: &str,
        record: &TaskRecord,
        url: &str,
        now: u64,
    ) -> Result<FileEntry, Problem> {
        let config = self.state.config.get();
        let output = resolve_output(&self.root, &config.output_dir);
        let date = date_label(now);
        let dir = if config.date_subdir {
            date_subdir(&output, &date)
        } else {
            output.clone()
        };

        if let Err(error) = std::fs::create_dir_all(long_path(&dir)) {
            return Err(Problem::storage_at(
                now,
                format!("创建输出目录失败 {}", dir.display()),
                Some(error.to_string()),
            ));
        }

        let internal = naming::internal_name(&record.id);
        let part = dir.join(format!("{internal}.part"));
        let bytes = match self.transport.download(url, &part) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.log_upstream(id, &error);
                return Err(self.problem(id, &error, classify(&error), now));
            }
        };

        let internal_path = dir.join(&internal);
        if let Err(error) = replace_file(&part, &internal_path) {
            return Err(Problem::storage_at(
                now,
                format!("重命名 .part 失败 {}", internal_path.display()),
                Some(error.to_string()),
            ));
        }

        let display = naming::display_name(&record.prompt, &record.id, &config, &date, now)?;
        let desired = dir.join(&display);
        let final_path = if desired == internal_path {
            // `IdOnly` 的显示名就是内部名：已经在这个路径上，不能再 rename 出 `_r1`。
            internal_path.clone()
        } else {
            rename_to_available(&internal_path, &desired, now).map_err(|error| {
                Problem::storage_at(
                    now,
                    format!("改显示名失败 {}", desired.display()),
                    Some(error.to_string()),
                )
            })?
        };

        let relative = final_path
            .strip_prefix(&output)
            .unwrap_or(&final_path)
            .to_string_lossy()
            .to_string();
        let name = final_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&display)
            .to_string();

        Ok(FileEntry {
            path: relative,
            name,
            bytes,
        })
    }

    fn download(&self, id: &str, record: &TaskRecord, url: &str, now: u64) {
        match self.fetch_artifact(id, record, url, now) {
            Ok(entry) => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Done),
                    // 从 `Running` / `Timeout` / `Unresolved` 都可能进来。
                    expected_status: Some(record.status),
                    // 成功也算一次尝试：PRD 卡片上的 `(2/3)` 直接用它。
                    download_attempts: Some(record.download_attempts.saturating_add(1)),
                    files: Some(vec![entry]),
                    clear: vec![Clear::Error],
                    ..Default::default()
                };
                if self.patch(id, patch).is_some() {
                    // 有产物落地即说明限流结束，累计等待清零（plan §0.5.2）。
                    self.reset_rate_limit();
                } else {
                    // 文件已经在；记录没写上时重启会重下并落 `_r1`，不覆盖、不丢数据。
                    self.state.log.line(
                        Level::Warn,
                        id,
                        "storage",
                        &[("detail", "产物已落地但写记录失败")],
                    );
                }
            }
            Err(problem) => self.fail_download(id, &record, now, problem),
        }
    }

    /// 手动下载（PRD §11）：成功才写 `Done`，失败只返回问题，不改状态、不写 `error`（plan §0.11）。
    pub fn download_now(&self, id: &str) -> Result<(), Problem> {
        let now = self.state.clock.wall_ms();
        let record = self
            .load(id)
            .ok_or_else(|| Problem::not_found_at(now, "任务不存在或读不出来"))?;
        let task_id = record
            .task_id
            .clone()
            .ok_or_else(|| Problem::invalid_at(now, "这条还没有上游任务号，不能下载"))?;

        let result = match self.transport.query_task(&task_id) {
            Ok(result) => result,
            Err(error) => {
                self.log_upstream(id, &error);
                return Err(self.problem(id, &error, classify(&error), now));
            }
        };

        match result.status {
            3 => {
                let url = result
                    .results
                    .iter()
                    .find(|row| row.status == 1)
                    .and_then(|row| row.url.clone());
                let Some(url) = url else {
                    return Err(Problem {
                        kind: ProblemKind::NoArtifact,
                        message: "上游说成功，但没返回可下载的视频".into(),
                        detail: Some(result.raw.clone()),
                        retryable: false,
                        field: None,
                        allowed: Vec::new(),
                        subject: Some(Subject::Task(id.to_string())),
                        at: now,
                    });
                };

                let entry = self.fetch_artifact(id, &record, &url, now)?;
                let patch = RecordPatch {
                    status: Some(TaskStatus::Done),
                    expected_status: Some(record.status),
                    download_attempts: Some(record.download_attempts.saturating_add(1)),
                    files: Some(vec![entry]),
                    clear: vec![Clear::Error],
                    ..Default::default()
                };
                return match self.patch(id, patch) {
                    Some(_) => {
                        self.reset_rate_limit();
                        Ok(())
                    }
                    None => Err(Problem::storage_at(
                        now,
                        "产物已落地，但记录状态已经变了",
                        None,
                    )),
                };
            }
            4 => {
                let message = result
                    .error_msg
                    .clone()
                    .unwrap_or_else(|| "上游任务失败".to_string());
                Err(Problem {
                    kind: ProblemKind::Upstream4xx,
                    message,
                    detail: Some(result.raw.clone()),
                    retryable: false,
                    field: None,
                    allowed: Vec::new(),
                    subject: Some(Subject::Task(id.to_string())),
                    at: now,
                })
            }
            // 1/2：任务还在跑，不改状态，等它结束再点。
            _ => Err(Problem::invalid_at(now, "上游还在跑，等它结束再下载")),
        }
    }

    fn fail_submitting(&self, id: &str, problem: &Problem, now: u64) {
        let patch = RecordPatch {
            status: Some(TaskStatus::Failed),
            expected_status: Some(TaskStatus::Submitting),
            error: Some(problem.clone()),
            attempt: Some(failed_attempt(now, problem.clone())),
            ..Default::default()
        };
        self.patch(id, patch);
    }

    /// 下载失败：`download_attempts + 1`；没到上限按退避重投，到上限停泊等 P4 手动触发。
    fn fail_download(&self, id: &str, record: &TaskRecord, now: u64, problem: Problem) {
        let attempt = record.download_attempts.saturating_add(1);
        let retries = download_retries(record);
        let patch = RecordPatch {
            status: Some(TaskStatus::DownloadFailed),
            // 从 `Running` / `Timeout` / `Unresolved` 都可能进来。
            expected_status: Some(record.status),
            download_attempts: Some(attempt),
            error: Some(problem),
            ready_at: Some(if attempt < retries {
                now + download_backoff(attempt)
            } else {
                UNRESOLVED_PARKED
            }),
            ..Default::default()
        };
        self.patch(id, patch);
    }

    /// `DownloadFailed` 的重查重下：先拿新 URL，再走同一条下载逻辑。
    fn redownload(&self, id: &str, now: u64) {
        let Some(record) = self.load(id) else {
            return;
        };
        if record.status != TaskStatus::DownloadFailed {
            return;
        }
        let Some(task_id) = record.task_id.clone() else {
            return;
        };
        // 双保险：`fail_download` 已把到上限的记录停泊，这里再挡一次手工改 `ready_at`。
        if record.download_attempts >= download_retries(&record) {
            self.park_download(id);
            return;
        }

        match self.transport.query_task(&task_id) {
            Ok(result) => match result.status {
                3 => {
                    let url = result
                        .results
                        .iter()
                        .find(|row| row.status == 1)
                        .and_then(|row| row.url.clone());
                    match url {
                        Some(url) => self.download(id, &record, &url, now),
                        None => {
                            let problem = Problem {
                                kind: ProblemKind::NoArtifact,
                                message: "上游说成功，但没返回可下载的视频".into(),
                                detail: Some(result.raw.clone()),
                                retryable: false,
                                field: None,
                                allowed: Vec::new(),
                                subject: Some(Subject::Task(id.to_string())),
                                at: now,
                            };
                            self.fail_download(id, &record, now, problem);
                        }
                    }
                }
                4 => {
                    let message = result
                        .error_msg
                        .clone()
                        .unwrap_or_else(|| "上游任务失败".to_string());
                    let problem = Problem {
                        kind: ProblemKind::Upstream4xx,
                        message,
                        detail: Some(result.raw.clone()),
                        retryable: false,
                        field: None,
                        allowed: Vec::new(),
                        subject: Some(Subject::Task(id.to_string())),
                        at: now,
                    };
                    self.fail_download(id, &record, now, problem);
                }
                // 1/2：任务还在跑（产物丢了但任务又活了），按轮询间隔再查，不算一次下载尝试。
                _ => {
                    self.patch(
                        id,
                        RecordPatch {
                            expected_status: Some(TaskStatus::DownloadFailed),
                            ready_at: Some(now + poll_interval(&record)),
                            ..Default::default()
                        },
                    );
                }
            },
            Err(error) => {
                self.log_upstream(id, &error);
                if error.fault == Fault::Status && error.http_status == 404 {
                    // 任务没了但拿不到产物：保持 `DownloadFailed`，不复用 `Expired`
                    // （白名单没有这条迁移），等用户重试。
                    self.state
                        .log
                        .line(Level::Warn, id, "state", &[("state", "download_gone")]);
                }
                self.park_download(id);
            }
        }
    }

    fn park_download(&self, id: &str) {
        let patch = RecordPatch {
            ready_at: Some(UNRESOLVED_PARKED),
            ..Default::default()
        };
        self.patch(id, patch);
    }

    fn patch(&self, id: &str, patch: RecordPatch) -> Option<TaskRecord> {
        match self.state.patch(id, patch) {
            Ok(record) => record,
            Err(problem) => {
                self.log_problem(id, &problem);
                // 存储失败 ⇒ 暂停新提交，已跑的继续（plan §5.2）。
                self.pause(PauseReason::StorageFailure { problem });
                None
            }
        }
    }

    fn load(&self, id: &str) -> Option<TaskRecord> {
        self.state
            .snapshot
            .get(id)
            .map(|record| record.as_ref().clone())
            .or_else(|| self.state.load_one(id).ok())
    }

    fn problem(&self, id: &str, error: &UpstreamError, class: Class, now: u64) -> Problem {
        let kind = match (&error.fault, error.http_status) {
            (Fault::MissingKey, _) | (Fault::Status, 401 | 403) => ProblemKind::Auth,
            (Fault::Timeout, _) | (Fault::Connect, _) => ProblemKind::Network,
            (Fault::Status, code) if (500..=599).contains(&code) => ProblemKind::Upstream5xx,
            _ => ProblemKind::Upstream4xx,
        };
        Problem {
            kind,
            message: error.message.clone(),
            detail: Some(if error.raw.is_empty() {
                error.message.clone()
            } else {
                error.raw.clone()
            }),
            retryable: matches!(
                class,
                Class::Transient | Class::RateLimit | Class::Concurrency
            ),
            field: None,
            allowed: Vec::new(),
            subject: Some(Subject::Task(id.to_string())),
            at: now,
        }
    }

    fn log_problem(&self, id: &str, problem: &Problem) {
        self.state
            .log
            .line(Level::Warn, id, "storage", &[("detail", &problem.message)]);
    }

    fn log_upstream(&self, id: &str, error: &UpstreamError) {
        let status = error.http_status.to_string();
        let body = if error.raw.is_empty() {
            error.message.clone()
        } else {
            error.raw.clone()
        };
        self.state.log.line(
            Level::Warn,
            id,
            "upstream_error",
            &[("http", &status), ("body", &body)],
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    RateLimit,
    Concurrency,
    AuthFailed,
    Transient,
    Hard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureStage {
    Upload,
    Submit,
}

fn classify(error: &UpstreamError) -> Class {
    match error.fault {
        Fault::MissingKey => Class::AuthFailed,
        Fault::Timeout | Fault::Connect => Class::Transient,
        Fault::Business | Fault::Protocol => Class::Hard,
        Fault::Status => match error.http_status {
            401 | 403 => Class::AuthFailed,
            402 | 409 => Class::Concurrency,
            429 => Class::RateLimit,
            400 | 404 => Class::Hard,
            500..=599 | 0 => Class::Transient,
            _ => Class::Hard,
        },
    }
}

fn job_name(job: Job) -> &'static str {
    match job {
        Job::Submit => "submit",
        Job::Recheck => "recheck",
        Job::RecheckFinal => "recheck_final",
        Job::Redownload => "redownload",
    }
}

fn draft_order_problem(index: usize, message: impl Into<String>, now: u64) -> Problem {
    let mut problem = Problem::invalid_at(now, message);
    problem.subject = Some(Subject::DraftOrder(index));
    problem
}

fn failed_attempt(now: u64, problem: Problem) -> Attempt {
    Attempt {
        at: now,
        task_id: None,
        status: AttemptStatus::Failed,
        error: Some(problem),
        points: None,
    }
}

fn verify_before_upload(record: &TaskRecord, now: u64) -> Result<(), Problem> {
    if record.images.is_empty() {
        return Err(Problem::invalid_at(now, "没有素材，不能提交"));
    }
    for spec in &record.images {
        let Source::Local(path) = &spec.source else {
            continue;
        };
        let metadata = std::fs::metadata(path).map_err(|error| {
            Problem::storage_at(
                now,
                format!("素材文件不存在 {}", path.display()),
                Some(error.to_string()),
            )
        })?;
        if !metadata.is_file() {
            return Err(Problem::invalid_at(
                now,
                format!("{} 不是文件", path.display()),
            ));
        }
        if let Some(size) = spec.size_at_admit {
            if metadata.len() != size {
                return Err(Problem::invalid_at(
                    now,
                    format!("素材大小变了 {}", path.display()),
                ));
            }
        }
    }
    Ok(())
}

fn max_attempts(record: &TaskRecord) -> u32 {
    record
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.max_attempts.max(1))
        .unwrap_or(1)
}

fn max_timeouts(record: &TaskRecord) -> u32 {
    record
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.max_timeouts.max(1))
        .unwrap_or(3)
}

fn download_retries(record: &TaskRecord) -> u32 {
    record
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.download_retries)
        .unwrap_or(3)
}

/// 下载退避比查询慢：失败通常是网络或上游产物问题，密集重试没有意义。
fn download_backoff(attempt: u32) -> u64 {
    match attempt {
        0 | 1 => 5_000,
        2 => 30_000,
        _ => 120_000,
    }
}

fn task_timeout_ms(record: &TaskRecord) -> u64 {
    record
        .snapshot
        .as_ref()
        .map(|snapshot| u64::from(snapshot.task_timeout_min) * 60_000)
        .unwrap_or(20 * 60_000)
        .max(1_000)
}

fn poll_interval(record: &TaskRecord) -> u64 {
    record
        .snapshot
        .as_ref()
        .map(|snapshot| u64::from(snapshot.poll_interval_sec) * 1_000)
        .unwrap_or(10_000)
        .max(1_000)
}

fn transient_backoff(attempt: u32) -> u64 {
    match attempt {
        0 | 1 => 1_000,
        2 => 2_000,
        _ => 4_000,
    }
}

fn concurrency_backoff(retries: u32) -> u64 {
    const WAITS: [u64; 5] = [5, 10, 20, 40, 60];
    WAITS
        .get(retries as usize)
        .copied()
        .unwrap_or(60)
        .saturating_mul(1_000)
}

fn rate_limit_backoff(retries: u32) -> u64 {
    const WAITS: [u64; 5] = [60, 120, 240, 480, 900];
    WAITS
        .get(retries as usize)
        .copied()
        .unwrap_or(900)
        .saturating_mul(1_000)
}

fn rename_to_available(from: &Path, desired: &Path, now: u64) -> std::io::Result<PathBuf> {
    match rename_noreplace(from, desired) {
        Ok(()) => return Ok(desired.to_path_buf()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }

    let name = desired
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| std::io::Error::other("目标文件名不是 UTF-8"))?;
    let dir = desired.parent().unwrap_or(Path::new("."));

    for n in 1..=999 {
        let candidate = dir.join(naming::retry_name(name, n));
        match rename_noreplace(from, &candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }

    let stem = name.strip_suffix(".mp4").unwrap_or(name);
    let candidate = dir.join(format!("{stem}_r{now}.mp4"));
    rename_noreplace(from, &candidate)?;
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    use super::*;
    use crate::adapters::clock::FakeClock;
    use crate::adapters::http::{
        CatalogTransport, CreateTaskResult, Fault, HttpError, QueryResult, QueryTaskResult,
        UpstreamError,
    };
    use crate::adapters::log::LogSink;
    use crate::adapters::test_support::TempDir;
    use crate::app::catalog::CatalogStore;
    use crate::app::config::ConfigStore;
    use crate::app::events::Events;
    use crate::app::records::{BootIndex, BootLoad, DraftInput};
    use crate::domain::record::TaskSnapshot;
    use crate::domain::spec::{MediaKind, Spec};

    const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    const TASK_ID: &str = "2127604932748652544";

    struct FakeCatalog;

    impl CatalogTransport for FakeCatalog {
        fn fetch_catalog(&self) -> Result<String, HttpError> {
            Ok(serde_json::json!({
                "code": 200,
                "data": [{
                    "code": "SEED_MINI",
                    "apiCode": "api-mini",
                    "name": "Seedance 2.0 mini",
                    "supportedResolutions": ["720P"],
                    "supportedRatios": ["9:16"],
                    "supportedDurations": ["5"],
                    "refImageCount": 9,
                    "supportVoice": true,
                    "pricing": { "720P": { "5": 70 } }
                }]
            })
            .to_string())
        }
    }

    struct FakeTransport {
        creates: Mutex<u32>,
        uploading: AtomicUsize,
        max_uploading: AtomicUsize,
        panic_on_create: AtomicBool,
        upload_results: Mutex<VecDeque<Result<String, UpstreamError>>>,
        create_results: Mutex<VecDeque<Result<CreateTaskResult, UpstreamError>>>,
        download_results: Mutex<VecDeque<Result<u64, UpstreamError>>>,
        queries: Mutex<VecDeque<Result<QueryTaskResult, UpstreamError>>>,
        /// 模拟一次慢下载，用来验证关窗口不等下载。
        download_delay_ms: AtomicU64,
        downloading: AtomicBool,
        /// 建单闸门：`true` 时所有 `create_task` 卡住，用来让 Submit 留在在途状态。
        create_hold: Mutex<bool>,
        create_cv: Condvar,
        /// 同时在 `create_task` 里的条数与峰值：并发是否超发的直接证据。
        submitting: AtomicUsize,
        max_submitting: AtomicUsize,
    }

    impl FakeTransport {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                creates: Mutex::new(0),
                uploading: AtomicUsize::new(0),
                max_uploading: AtomicUsize::new(0),
                panic_on_create: AtomicBool::new(false),
                upload_results: Mutex::new(VecDeque::new()),
                create_results: Mutex::new(VecDeque::new()),
                download_results: Mutex::new(VecDeque::new()),
                queries: Mutex::new(VecDeque::new()),
                download_delay_ms: AtomicU64::new(0),
                downloading: AtomicBool::new(false),
                create_hold: Mutex::new(false),
                create_cv: Condvar::new(),
                submitting: AtomicUsize::new(0),
                max_submitting: AtomicUsize::new(0),
            })
        }

        fn push_upload(&self, result: Result<String, UpstreamError>) {
            self.upload_results.lock().unwrap().push_back(result);
        }

        fn push_query(&self, result: Result<QueryTaskResult, UpstreamError>) {
            self.queries.lock().unwrap().push_back(result);
        }

        fn push_download(&self, result: Result<u64, UpstreamError>) {
            self.download_results.lock().unwrap().push_back(result);
        }

        fn push_create(&self, result: Result<CreateTaskResult, UpstreamError>) {
            self.create_results.lock().unwrap().push_back(result);
        }

        fn creates(&self) -> u32 {
            *self.creates.lock().unwrap()
        }

        fn queries_len(&self) -> usize {
            self.queries.lock().unwrap().len()
        }

        fn max_uploading(&self) -> usize {
            self.max_uploading.load(Ordering::SeqCst)
        }

        fn set_download_delay(&self, ms: u64) {
            self.download_delay_ms.store(ms, Ordering::SeqCst);
        }

        fn is_downloading(&self) -> bool {
            self.downloading.load(Ordering::SeqCst)
        }

        /// 放闸/关闸：`true` 时新来的 `create_task` 全部卡住。
        fn hold_create(&self, hold: bool) {
            let mut current = self.create_hold.lock().unwrap();
            *current = hold;
            if !hold {
                self.create_cv.notify_all();
            }
        }

        fn max_submitting(&self) -> usize {
            self.max_submitting.load(Ordering::SeqCst)
        }
    }

    /// 让「同时在 `create_task`」的计数在所有出口都减回去，包括提前 return。
    struct SubmittingGuard<'a>(&'a AtomicUsize);

    impl Drop for SubmittingGuard<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl LinkfoxTransport for FakeTransport {
        fn upload(&self, _file_name: &str, _bytes: &[u8]) -> Result<String, UpstreamError> {
            let current = self.uploading.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_uploading.fetch_max(current, Ordering::SeqCst);
            // 让并发窗口足够长，锁失效时才能被观察到。
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.uploading.fetch_sub(1, Ordering::SeqCst);

            if let Some(result) = self.upload_results.lock().unwrap().pop_front() {
                return result;
            }
            Ok("https://uploaded/a.png".into())
        }

        fn create_task(
            &self,
            _request: &CreateTaskRequest,
        ) -> Result<CreateTaskResult, UpstreamError> {
            if self.panic_on_create.load(Ordering::SeqCst) {
                panic!("模拟 worker panic");
            }
            let current = self.submitting.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_submitting.fetch_max(current, Ordering::SeqCst);
            let _in_create = SubmittingGuard(&self.submitting);
            {
                let mut hold = self.create_hold.lock().unwrap();
                while *hold {
                    hold = self.create_cv.wait(hold).unwrap();
                }
            }
            *self.creates.lock().unwrap() += 1;
            if let Some(result) = self.create_results.lock().unwrap().pop_front() {
                return result;
            }
            Ok(CreateTaskResult {
                task_id: TASK_ID.into(),
                raw: "{}".into(),
            })
        }

        fn query_task(&self, _id: &str) -> Result<QueryTaskResult, UpstreamError> {
            self.queries
                .lock()
                .unwrap()
                .pop_front()
                .expect("没有预设查询结果")
        }

        fn download(&self, _url: &str, part: &Path) -> Result<u64, UpstreamError> {
            self.downloading.store(true, Ordering::SeqCst);
            let delay = self.download_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
            let result = if let Some(result) = self.download_results.lock().unwrap().pop_front() {
                result
            } else {
                let bytes = [
                    0, 0, 0, 0x18, b'f', b't', b'y', b'p', 0, 0, 0, 0, 0, 0, 0, 0,
                ];
                fs::write(part, bytes).unwrap();
                Ok(bytes.len() as u64)
            };
            self.downloading.store(false, Ordering::SeqCst);
            result
        }
    }

    /// `0` = 读不到；正数 = 报告的 RSS。
    struct FakeMemory(AtomicU64);

    impl FakeMemory {
        fn new(rss: u64) -> Arc<Self> {
            Arc::new(Self(AtomicU64::new(rss)))
        }

        fn set(&self, rss: u64) {
            self.0.store(rss, Ordering::SeqCst);
        }
    }

    impl MemoryProbe for FakeMemory {
        fn rss_bytes(&self) -> Option<u64> {
            let rss = self.0.load(Ordering::SeqCst);
            if rss == 0 { None } else { Some(rss) }
        }
    }

    /// 测试通知通道：记录实际发出的正文，也能模拟「权限被拒绝」。
    #[derive(Default)]
    struct RecordingNotifier {
        attempts: AtomicUsize,
        calls: Mutex<Vec<(String, String)>>,
        fail: AtomicBool,
    }

    impl RecordingNotifier {
        fn new() -> Arc<Self> {
            Arc::new(Self::default())
        }

        fn reject(&self) {
            self.fail.store(true, Ordering::SeqCst);
        }

        fn attempts(&self) -> usize {
            self.attempts.load(Ordering::SeqCst)
        }

        fn calls(&self) -> Vec<(String, String)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl NotifySink for RecordingNotifier {
        fn notify(&self, title: &str, body: &str) -> Result<(), String> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            if self.fail.load(Ordering::SeqCst) {
                return Err("permission denied".into());
            }
            self.calls
                .lock()
                .unwrap()
                .push((title.to_string(), body.to_string()));
            Ok(())
        }
    }

    /// 只记录事件的 sink：验证 `StorageFailed` / `PublishDone` 确实发出。
    struct VecSink(Arc<Mutex<Vec<Event>>>);

    impl crate::app::events::EventSink for VecSink {
        fn send(&self, event: Event) {
            self.0.lock().unwrap().push(event);
        }
    }

    struct Harness {
        _dir: TempDir,
        state: Arc<AppState>,
        runner: Arc<Runner>,
        transport: Arc<FakeTransport>,
        catalog: Arc<CatalogStore>,
        clock: Arc<FakeClock>,
        memory: Arc<FakeMemory>,
        notify: Arc<RecordingNotifier>,
        events: Arc<Mutex<Vec<Event>>>,
    }

    fn harness() -> Harness {
        let dir = TempDir::new("runner");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let image = dir.path().join("a.png");
        fs::write(&image, PNG).unwrap();

        let clock = Arc::new(FakeClock::new(1_000, 1_000));
        let log = LogSink::disabled();
        let local_models: Vec<crate::domain::catalog::LocalModel> = crate::domain::catalog::default_local_models()
            .models
            .into_iter()
            .filter(|model| model.code == "SEED_MINI")
            .collect();
        let catalog = Arc::new(CatalogStore::new(
            dir.path(),
            Arc::new(FakeCatalog),
            clock.clone(),
            &local_models,
        ));
        catalog.refresh(true, &log).unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(AppState::new(
            dir.path().to_path_buf(),
            ConfigStore::load(dir.path()).unwrap(),
            Events::new(Arc::new(VecSink(Arc::clone(&events)))),
            log,
            clock.clone(),
            Vec::new(),
            BootIndex::default(),
        ));
        state
            .create_draft(DraftInput {
                prompt: "镜头推进".into(),
                model: "SEED_MINI".into(),
                resolution: "720P".into(),
                ratio: Some("9:16".into()),
                duration: 5,
                voice: false,
                images: vec![Spec {
                    source: Source::Local(image),
                    kind: MediaKind::Image,
                    size_at_admit: Some(PNG.len() as u64),
                }],
                snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
            })
            .unwrap();

        let transport = FakeTransport::new();
        let memory = FakeMemory::new(0);
        let notify = RecordingNotifier::new();
        let runner = Runner::new(
            Arc::clone(&state),
            Arc::clone(&catalog),
            transport.clone(),
            memory.clone(),
            dir.path().to_path_buf(),
        );
        runner.set_notify_sink(notify.clone());

        Harness {
            _dir: dir,
            state,
            runner,
            transport,
            catalog,
            clock,
            memory,
            notify,
            events,
        }
    }

    fn only_draft(state: &AppState) -> String {
        state.snapshot.load()[0].id.clone()
    }

    #[test]
    fn publish_progress_starts_at_zero_and_clears_after_batch() {
        let h = harness();
        let id = only_draft(&h.state);

        h.runner.begin_publish("b7d21f04", 3);
        let started = h.runner.publish_progress().expect("受理后立刻可读");
        assert_eq!(started.done, 0);
        assert_eq!(started.total, 3);
        assert_eq!(started.batch_id, "b7d21f04");
        h.runner.bump_publish_done();
        assert_eq!(h.runner.publish_progress().unwrap().done, 1);
        h.runner.finish_publish();
        assert!(h.runner.publish_progress().is_none());

        h.runner.publish(vec![id]).unwrap();
        assert!(h.runner.publish_progress().is_none(), "批次结束必须清空");
        let events = h.events.lock().unwrap();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::PublishProgress { done: 1, total: 1, .. })),
            "进程内的 done 与事件同源"
        );
    }

    #[test]
    fn pause_reason_is_readable_after_pause() {
        let h = harness();
        assert!(h.runner.pause_reason().is_none());
        h.runner.pause(PauseReason::UserRequested);
        assert!(matches!(
            h.runner.pause_reason(),
            Some(PauseReason::UserRequested)
        ));
        h.runner.resume();
        assert!(h.runner.pause_reason().is_none());
    }

    fn running_result() -> QueryTaskResult {
        QueryTaskResult {
            status: 1,
            error_msg: None,
            results: Vec::new(),
            raw: "{\"status\":1}".into(),
        }
    }

    fn done_result() -> QueryTaskResult {
        QueryTaskResult {
            status: 3,
            error_msg: None,
            results: vec![QueryResult {
                status: 1,
                url: Some("https://example.com/out.mp4".into()),
            }],
            raw: "{\"status\":3}".into(),
        }
    }

    fn upstream(status: u16, fault: Fault) -> UpstreamError {
        UpstreamError {
            http_status: status,
            code: None,
            message: format!("HTTP {status}"),
            raw: String::new(),
            fault,
        }
    }

    fn rec(
        id: &str,
        status: TaskStatus,
        seq: Option<u32>,
        created_at: u64,
        ready_at: u64,
    ) -> Arc<TaskRecord> {
        Arc::new(TaskRecord {
            schema_version: crate::domain::record::CURRENT_SCHEMA_VERSION,
            id: id.into(),
            batch_id: None,
            task_id: Some(TASK_ID.into()),
            status,
            seq,
            prompt: "p".into(),
            model: "SEED_MINI".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: Vec::new(),
            files: Vec::new(),
            error: None,
            attempts: Vec::new(),
            attempt_count: 0,
            upload_attempts: 0,
            download_attempts: 0,
            timeout_count: 1,
            busy_retries: 0,
            gone_count: 0,
            ready_at,
            snapshot: Some(TaskSnapshot::from(
                &crate::domain::config::Config::default(),
                1,
            )),
            created_at,
            submitted_at: None,
            state_since_wall: created_at,
            state_since_mono: None,
            updated_at: created_at,
        })
    }

    #[test]
    fn select_due_orders_by_priority_then_seq() {
        let records = vec![
            rec("p1", TaskStatus::Pending, Some(0), 100, 0),
            rec("r1", TaskStatus::Running, None, 100, 0),
            rec("t1", TaskStatus::Timeout, None, 100, 0),
            rec("u1", TaskStatus::Unresolved, None, 100, 0),
            rec("d1", TaskStatus::DownloadFailed, None, 100, 0),
            rec("p2", TaskStatus::Pending, Some(1), 100, 0),
        ];

        let ids: Vec<String> = select_due(&records, &HashMap::new(), 0)
            .into_iter()
            .map(|work| work.id)
            .collect();

        assert_eq!(
            ids,
            vec!["t1", "r1", "p1", "p2", "u1", "d1"],
            "priority 0/1/2/3/4；同档 pending 按 seq"
        );
    }

    #[test]
    fn select_due_skips_in_flight_and_not_ready() {
        let records = vec![
            rec("a", TaskStatus::Running, None, 100, 0),
            rec("b", TaskStatus::Running, None, 100, 5_000),
        ];
        let mut in_flight = HashMap::new();
        in_flight.insert("a".to_string(), Job::Recheck);

        assert!(
            select_due(&records, &in_flight, 1_000).is_empty(),
            "在飞的与没到期的都不派"
        );

        let due = select_due(&records, &HashMap::new(), 1_000);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, "a");
    }

    #[test]
    fn concurrency_cap_limits_claims_per_round() {
        let h = harness();

        // 显式把上限压到 2，不依赖默认值：这条验的是「槽位闸门生效」。
        let mut config = h.state.config.get().as_ref().clone();
        config.concurrency = 2;
        h.state.config.save(config).unwrap();

        let image = h._dir.path().join("a.png");
        for index in 0..2 {
            h.state
                .create_draft(DraftInput {
                    prompt: format!("第 {index} 条"),
                    model: "SEED_MINI".into(),
                    resolution: "720P".into(),
                    ratio: Some("9:16".into()),
                    duration: 5,
                    voice: false,
                    images: vec![Spec {
                        source: Source::Local(image.clone()),
                        kind: MediaKind::Image,
                        size_at_admit: Some(PNG.len() as u64),
                    }],
                    snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
                })
                .unwrap();
        }
        let ids: Vec<String> = h
            .state
            .snapshot
            .load()
            .iter()
            .map(|record| record.id.clone())
            .collect();
        assert_eq!(ids.len(), 3);
        h.runner.publish(ids).unwrap();

        h.runner.run_due(1_000);

        let records = h.state.snapshot.load();
        let running = records
            .iter()
            .filter(|record| row(record.status).holds_slot)
            .count();
        let pending = records
            .iter()
            .filter(|record| record.status == TaskStatus::Pending)
            .count();
        assert_eq!(running, 2, "并发上限 2：一轮只能认领两条");
        assert_eq!(pending, 1);
    }

    #[test]
    fn running_past_timeout_becomes_timeout() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Running);

        h.clock.advance_mono_ms(20 * 60_000);
        h.runner.run_due(61_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Timeout);
        assert_eq!(record.timeout_count, 1);
    }

    #[test]
    fn timeout_returns_to_running_restarts_the_clock() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.clock.advance_mono_ms(20 * 60_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Timeout);

        // 查回 1/2：翻回 Running，计时归零。
        h.transport.push_query(Ok(running_result()));
        h.runner.run_due(71_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Running);

        // 只再跑 10 分钟：不满一轮，不得再判超时。
        h.clock.advance_mono_ms(10 * 60_000);
        h.transport.push_query(Ok(running_result()));
        h.runner.run_due(81_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(
            record.status,
            TaskStatus::Running,
            "翻回 Running 后要重新计时"
        );
        assert_eq!(record.timeout_count, 1, "不得因为旧计时立刻再超时");
    }

    #[test]
    fn timeout_at_limit_converts_without_waiting_for_a_new_round() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        // 模拟 `mark_timeout` 第二次写入失败：记录停在 Timeout 且次数已到上限。
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Timeout),
                    expected_status: Some(TaskStatus::Running),
                    timeout_count: Some(3),
                    ready_at: Some(61_000),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");

        h.runner.run_due(61_000);

        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Unresolved,
            "次数已达上限的 Timeout 必须立刻转 Unresolved，不能只依赖上一次写入"
        );
    }

    #[test]
    fn three_timeouts_become_unresolved_and_free_slot() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        let mut wall = 1_000;
        for round in 1..=3 {
            h.clock.advance_mono_ms(20 * 60_000);
            wall += 100_000;
            h.clock.set_wall_ms(wall);
            h.runner.run_due(wall);

            let record = h.state.load_one(&id).unwrap();
            if round < 3 {
                assert_eq!(record.status, TaskStatus::Timeout);
                assert_eq!(record.timeout_count, round);

                // 查回 1/2：Timeout → Running，超时从零再计。
                h.transport.push_query(Ok(running_result()));
                wall += 100_000;
                h.clock.set_wall_ms(wall);
                h.runner.run_due(wall);
                assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Running);
            } else {
                assert_eq!(record.status, TaskStatus::Unresolved);
                assert_eq!(record.timeout_count, 3);
            }
        }

        let slots = h
            .state
            .snapshot
            .load()
            .iter()
            .filter(|record| row(record.status).holds_slot)
            .count();
        assert_eq!(slots, 0, "unresolved 必须释放槽位");
    }

    fn unresolved_harness() -> (Harness, String) {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Timeout),
                    expected_status: Some(TaskStatus::Running),
                    timeout_count: Some(3),
                    ready_at: Some(u64::MAX),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Unresolved),
                    expected_status: Some(TaskStatus::Timeout),
                    ready_at: Some(u64::MAX),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");
        (h, id)
    }

    #[test]
    fn recheck_final_without_url_marks_no_artifact() {
        let (h, id) = unresolved_harness();
        h.transport.push_query(Ok(QueryTaskResult {
            status: 3,
            error_msg: None,
            results: Vec::new(),
            raw: "{\"status\":3}".into(),
        }));

        let records = h.state.snapshot.load();
        h.runner.recover(records.as_slice(), 2_000);
        h.runner.run_due(2_000);

        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::NoArtifact
        );
    }

    #[test]
    fn recheck_final_downloads_when_url_present() {
        let (h, id) = unresolved_harness();
        h.transport.push_query(Ok(done_result()));

        let records = h.state.snapshot.load();
        h.runner.recover(records.as_slice(), 2_000);
        h.runner.run_due(2_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Done);
        assert_eq!(record.files.len(), 1);
        let path = h._dir.path().join("output").join(&record.files[0].path);
        assert!(path.exists(), "产物应落在 {}", path.display());
    }

    #[test]
    fn recheck_final_failure_marks_failed() {
        let (h, id) = unresolved_harness();
        h.transport.push_query(Ok(QueryTaskResult {
            status: 4,
            error_msg: Some("内容审核未过".into()),
            results: Vec::new(),
            raw: "{\"status\":4}".into(),
        }));

        let records = h.state.snapshot.load();
        h.runner.recover(records.as_slice(), 2_000);
        h.runner.run_due(2_000);

        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Failed);
    }

    #[test]
    fn recheck_final_network_error_parks_until_next_boot() {
        let (h, id) = unresolved_harness();
        h.transport.push_query(Err(upstream(500, Fault::Status)));

        let records = h.state.snapshot.load();
        h.runner.recover(records.as_slice(), 2_000);
        h.runner.run_due(2_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Unresolved);
        assert_eq!(record.ready_at, u64::MAX, "查不出结果就停到下次启动");
    }

    #[test]
    fn recheck_final_three_404_marks_expired() {
        let (h, id) = unresolved_harness();

        for round in 1..=GONE_LIMIT {
            h.transport.push_query(Err(upstream(404, Fault::Status)));
            let records = h.state.snapshot.load();
            h.runner.recover(records.as_slice(), 2_000);
            h.runner.run_due(2_000);

            let record = h.state.load_one(&id).unwrap();
            if round < GONE_LIMIT {
                assert_eq!(record.status, TaskStatus::Unresolved);
                assert_eq!(record.gone_count, round);
                assert_eq!(record.ready_at, u64::MAX, "没满次数就停泊");
            } else {
                assert_eq!(record.status, TaskStatus::Expired);
                assert_eq!(record.gone_count, GONE_LIMIT);
            }
        }
    }

    #[test]
    fn upload_never_overlaps_across_workers() {
        let h = harness();

        // 把并发调到上限 10：验证 10 个 worker 同时抢锁。
        let mut config = h.state.config.get().as_ref().clone();
        config.concurrency = 10;
        h.state.config.save(config).unwrap();

        h.runner.start_workers();

        let image = h._dir.path().join("a.png");
        // harness 已有 1 条，再补 9 条，凑满并发上限。
        for index in 0..9 {
            h.state
                .create_draft(DraftInput {
                    prompt: format!("第 {index} 条"),
                    model: "SEED_MINI".into(),
                    resolution: "720P".into(),
                    ratio: Some("9:16".into()),
                    duration: 5,
                    voice: false,
                    images: vec![Spec {
                        source: Source::Local(image.clone()),
                        kind: MediaKind::Image,
                        size_at_admit: Some(PNG.len() as u64),
                    }],
                    snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
                })
                .unwrap();
        }

        let ids: Vec<String> = h
            .state
            .snapshot
            .load()
            .iter()
            .map(|record| record.id.clone())
            .collect();
        assert_eq!(ids.len(), 10);
        h.runner.publish(ids).unwrap();

        h.runner.run_due(1_000);
        h.runner.wait_idle();
        h.runner.shutdown();

        assert_eq!(
            h.transport.max_uploading(),
            1,
            "并发 10 条时必须串行上传：峰值内存 ≈ 4N"
        );
        let running = h
            .state
            .snapshot
            .load()
            .iter()
            .filter(|record| row(record.status).holds_slot)
            .count();
        assert_eq!(running, 10, "十条都要跑到已提交");
    }

    #[test]
    fn shutdown_waits_for_submitting_then_gives_up() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    expected_status: Some(TaskStatus::Pending),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");

        let started = std::time::Instant::now();
        h.runner.shutdown_with_grace(Duration::from_millis(50));
        let elapsed = started.elapsed();

        assert!(
            elapsed >= Duration::from_millis(50),
            "必须等满 grace，实际 {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(2),
            "不能无限等，实际 {elapsed:?}"
        );
        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Submitting,
            "等不到就留在 submitting，下次启动恢复"
        );
    }

    #[test]
    fn shutdown_does_not_wait_for_download() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(done_result()));
        h.transport.set_download_delay(300);
        h.runner.start_workers();
        h.runner.run_due(61_000);

        while !h.transport.is_downloading() {
            std::thread::sleep(Duration::from_millis(1));
        }

        let started = Instant::now();
        h.runner.shutdown_with_grace(Duration::from_millis(20));
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(150),
            "关窗口不得等下载，实际 {elapsed:?}"
        );

        // 收尾：等 detached worker 跑完，别让它在 TempDir 删除后再写盘。
        while h.transport.is_downloading() {
            std::thread::sleep(Duration::from_millis(5));
        }
        h.runner.wait_idle();
    }

    #[test]
    fn shutdown_stops_new_dispatch() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.shutdown_with_grace(Duration::from_millis(10));
        h.runner.run_due(1_000);

        assert_eq!(h.transport.creates(), 0, "关窗口后不得再派发提交");
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);
    }

    #[test]
    fn worker_panic_returns_submitting_to_pending() {
        let h = harness();
        h.transport.panic_on_create.store(true, Ordering::SeqCst);
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.start_workers();
        h.runner.run_due(1_000);
        h.runner.wait_idle();
        h.runner.shutdown();

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(
            record.status,
            TaskStatus::Pending,
            "panic 后回 pending，不占死槽"
        );
        assert!(record.ready_at > 1_000, "回 pending 要带退避时间");
    }

    #[test]
    fn submit_cas_miss_does_not_create_task() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();

        // 模拟「另一个 worker 已经认领」：先手动推到 submitting。
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    expected_status: Some(TaskStatus::Pending),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");

        h.runner.submit(&id, 1_000);

        assert_eq!(h.transport.creates(), 0, "CAS 落空不得建单");
        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Submitting,
            "落空不得改记录"
        );
    }

    #[test]
    fn publish_keeps_seq_and_claim_clears_it() {
        let h = harness();
        let id = only_draft(&h.state);
        let seq = h.state.load_one(&id).unwrap().seq;
        assert!(seq.is_some(), "draft 必须有 seq");

        h.runner.publish(vec![id.clone()]).unwrap();
        let pending = h.state.load_one(&id).unwrap();
        assert_eq!(pending.status, TaskStatus::Pending);
        assert_eq!(pending.seq, seq, "发布不得清 seq：重启后要靠它恢复提交顺序");

        h.runner.run_due(1_000);
        let after = h.state.load_one(&id).unwrap();
        assert_eq!(after.seq, None, "认领成 submitting 时必须清 seq");
        assert_ne!(after.status, TaskStatus::Pending);
    }

    #[test]
    fn publish_rejects_non_draft_without_touching_it() {
        let h = harness();
        let id = only_draft(&h.state);
        let first_batch = h.runner.publish(vec![id.clone()]).unwrap();
        let batch_before = h.state.load_one(&id).unwrap().batch_id;

        let problems = h.runner.publish(vec![id.clone()]).unwrap_err();

        assert_eq!(problems[0].subject, Some(Subject::DraftOrder(0)));
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);
        assert_eq!(h.state.load_one(&id).unwrap().batch_id, batch_before);
        assert_eq!(batch_before.as_deref(), Some(first_batch.as_str()));
    }

    #[test]
    fn single_task_reaches_done() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);
        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Running);
        assert_eq!(record.task_id.as_deref(), Some(TASK_ID));
        assert_eq!(record.attempts.len(), 1);
        assert_eq!(record.attempts[0].points, Some(70));

        h.transport.push_query(Ok(running_result()));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Running);

        h.transport.push_query(Ok(done_result()));
        h.clock.set_wall_ms(71_000);
        h.runner.run_due(71_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Done);
        assert_eq!(record.files.len(), 1);
        assert!(record.files[0].name.starts_with("镜头推进_"));
        assert!(record.files[0].name.ends_with(".mp4"));
        let path = h._dir.path().join("output").join(&record.files[0].path);
        assert!(path.exists(), "产物应落在 {}", path.display());
    }

    #[test]
    fn submit_auth_failure_leaves_pending_without_requeue() {
        let h = harness();
        let id = only_draft(&h.state);
        h.transport.push_create(Err(upstream(401, Fault::Status)));
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);
        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Pending);
        assert_eq!(record.task_id, None);
        assert!(record.error.is_some());
        assert_eq!(record.attempts.len(), 1);

        h.runner.run_due(1_000);
        assert_eq!(h.transport.creates(), 1, "Auth 不得自动重投");
    }

    #[test]
    fn submit_transient_fails_at_max_attempts() {
        let h = harness();
        let id = only_draft(&h.state);
        for _ in 0..3 {
            h.transport.push_create(Err(upstream(500, Fault::Status)));
        }
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);
        h.runner.run_due(2_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);
        h.runner.run_due(4_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Failed);
        assert_eq!(record.attempt_count, 3);
        assert_eq!(record.attempts.len(), 3);
    }

    #[test]
    fn upload_transient_counts_upload_attempts_not_attempt_count() {
        let h = harness();
        let id = only_draft(&h.state);
        h.transport.push_upload(Err(upstream(500, Fault::Status)));
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);
        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Pending);
        assert_eq!(record.upload_attempts, 1);
        assert_eq!(record.attempt_count, 0);
        assert_eq!(record.attempts.len(), 1);
    }

    #[test]
    fn upload_concurrency_is_hard_failed() {
        let h = harness();
        let id = only_draft(&h.state);
        h.transport.push_upload(Err(upstream(409, Fault::Status)));
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);

        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Failed);
    }

    #[test]
    fn upload_auth_leaves_pending_without_requeue() {
        let h = harness();
        let id = only_draft(&h.state);
        h.transport.push_upload(Err(upstream(403, Fault::Status)));
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);
        h.runner.run_due(1_000);
        assert_eq!(h.transport.creates(), 0);
    }

    #[test]
    fn submit_concurrency_keeps_pending_with_ready_at() {
        let h = harness();
        let id = only_draft(&h.state);
        h.transport.push_create(Err(upstream(409, Fault::Status)));
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);
        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Pending);
        assert!(record.ready_at > 1_000);
        assert_eq!(record.busy_retries, 1);
    }

    #[test]
    fn query_auth_failure_pauses_new_submit_but_keeps_polling() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        // 再放一条 pending，用来观察「暂停是否拦住新提交」。
        let image = h._dir.path().join("a.png");
        let pending = h
            .state
            .create_draft(DraftInput {
                prompt: "第二条".into(),
                model: "SEED_MINI".into(),
                resolution: "720P".into(),
                ratio: Some("9:16".into()),
                duration: 5,
                voice: false,
                images: vec![Spec {
                    source: Source::Local(image),
                    kind: MediaKind::Image,
                    size_at_admit: Some(PNG.len() as u64),
                }],
                snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
            })
            .unwrap()
            .id;
        h.runner.publish(vec![pending.clone()]).unwrap();

        h.transport.push_query(Err(upstream(403, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Running);
        assert!(h.runner.is_paused(), "403 应暂停新提交");

        // 暂停期间：pending 不动，running 继续查。
        h.transport.push_query(Ok(running_result()));
        h.clock.set_wall_ms(71_000);
        h.runner.run_due(71_000);

        assert_eq!(
            h.state.load_one(&pending).unwrap().status,
            TaskStatus::Pending,
            "暂停期间不得认领新提交"
        );
        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Running,
            "已 running 的查询继续"
        );
        assert_eq!(h.transport.queries_len(), 0, "running 那条应被再次查询");

        // resume 后 pending 继续排队。
        h.runner.resume();
        h.runner.run_due(72_000);
        assert_ne!(
            h.state.load_one(&pending).unwrap().status,
            TaskStatus::Pending,
            "resume 后应继续提交"
        );
    }

    #[test]
    fn submit_auth_failure_pauses_and_resume_continues() {
        let h = harness();
        let id = only_draft(&h.state);
        h.transport.push_create(Err(upstream(401, Fault::Status)));
        h.runner.publish(vec![id.clone()]).unwrap();

        h.runner.run_due(1_000);
        assert!(h.runner.is_paused());
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);

        h.runner.run_due(1_000);
        assert_eq!(h.transport.creates(), 1, "暂停期间不得重投");

        h.runner.resume();
        h.runner.run_due(2_000);
        assert_eq!(h.transport.creates(), 2, "resume 后继续提交");
    }

    #[test]
    fn query_status_4_marks_failed() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(QueryTaskResult {
            status: 4,
            error_msg: Some("内容审核未过".into()),
            results: Vec::new(),
            raw: "{\"status\":4}".into(),
        }));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Failed);
        assert!(record.error.unwrap().message.contains("内容审核"));
    }

    #[test]
    fn query_status_3_without_url_is_no_artifact() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(QueryTaskResult {
            status: 3,
            error_msg: None,
            results: Vec::new(),
            raw: "{\"status\":3}".into(),
        }));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::NoArtifact
        );
    }

    #[test]
    fn query_404_counts_but_keeps_running() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Err(upstream(404, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Running, "一次 404 不判死");
        assert_eq!(record.gone_count, 1);
        assert!(record.error.is_some());
    }

    #[test]
    fn query_404_three_times_marks_expired() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        let mut wall = 1_000;
        for round in 1..=GONE_LIMIT {
            h.transport.push_query(Err(upstream(404, Fault::Status)));
            wall += 100_000;
            h.clock.set_wall_ms(wall);
            h.runner.run_due(wall);

            let record = h.state.load_one(&id).unwrap();
            assert_eq!(record.gone_count, round);
            if round < GONE_LIMIT {
                assert_eq!(record.status, TaskStatus::Running);
            } else {
                assert_eq!(record.status, TaskStatus::Expired);
            }
        }
    }

    #[test]
    fn memory_limit_blocks_new_submit_and_recovers() {
        let h = harness();
        h.memory.set(MEMORY_LIMIT_BYTES + 1);

        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);
        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Pending,
            "RSS 超阈值不得认领新提交"
        );

        h.memory.set(MEMORY_LIMIT_BYTES / 2);
        h.runner.run_due(2_000);
        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Running,
            "回落到阈值以下应自动恢复"
        );
    }

    #[test]
    fn memory_probe_failure_does_not_block_submit() {
        let h = harness();
        // FakeMemory(0) = 读不到。
        assert!(h.memory.rss_bytes().is_none());

        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Running,
            "读数失败不能把队列卡死"
        );
    }

    #[test]
    fn download_failure_counts_and_schedules_retry() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::DownloadFailed);
        assert_eq!(record.download_attempts, 1, "失败也算一次尝试");
        assert!(record.ready_at > 61_000, "没到上限要退避重投");
    }

    #[test]
    fn download_now_failure_keeps_state_and_counts() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);
        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        let before = h.state.load_one(&id).unwrap();
        assert_eq!(before.status, TaskStatus::DownloadFailed);

        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        let result = h.runner.download_now(&id);

        assert!(result.is_err(), "下载失败要返回问题");
        let after = h.state.load_one(&id).unwrap();
        assert_eq!(after.status, TaskStatus::DownloadFailed, "失败不改状态");
        assert_eq!(
            after.download_attempts, before.download_attempts,
            "失败不计数"
        );
        assert_eq!(
            after.error.as_ref().map(|problem| problem.message.clone()),
            before.error.as_ref().map(|problem| problem.message.clone()),
            "失败不写 error"
        );
    }

    #[test]
    fn download_now_success_writes_done_and_counts_once() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);
        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        let attempts = h.state.load_one(&id).unwrap().download_attempts;

        // 不预设下载结果：让 FakeTransport 走默认分支，真的把文件写到 .part。
        h.transport.push_query(Ok(done_result()));
        h.runner.download_now(&id).unwrap();

        let after = h.state.load_one(&id).unwrap();
        assert_eq!(after.status, TaskStatus::Done);
        assert_eq!(after.files.len(), 1, "成功才写产物");
        assert_eq!(after.download_attempts, attempts + 1, "成功也算一次");
    }

    #[test]
    fn redownload_success_marks_done_and_counts_attempts() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().download_attempts, 1);

        // 退避到点：重查 URL → 重下成功。
        h.transport.push_query(Ok(done_result()));
        h.clock.set_wall_ms(66_000);
        h.runner.run_due(66_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Done);
        assert_eq!(record.download_attempts, 2, "成功也计一次");
        assert_eq!(record.files.len(), 1);
    }

    #[test]
    fn redownload_while_task_still_running_polls_without_counting() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().download_attempts, 1);

        // 重下时查回 1/2：任务又活了，按轮询间隔再查，不消耗重试预算。
        h.transport.push_query(Ok(running_result()));
        h.clock.set_wall_ms(66_000);
        h.runner.run_due(66_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::DownloadFailed);
        assert_eq!(record.download_attempts, 1, "没下载就不算一次尝试");
        assert!(
            record.ready_at > 66_000 && record.ready_at < u64::MAX,
            "要继续查"
        );
    }

    #[test]
    fn redownload_404_parks_without_expiring() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        // 重下时上游说任务不存在：保持 DownloadFailed，不复用 Expired（白名单没有这条）。
        h.transport.push_query(Err(upstream(404, Fault::Status)));
        h.clock.set_wall_ms(66_000);
        h.runner.run_due(66_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::DownloadFailed);
        assert_eq!(record.ready_at, u64::MAX, "停泊等用户重试");
        assert_eq!(record.download_attempts, 1, "没下载就不计尝试");
    }

    #[test]
    fn redownload_stops_at_limit_and_parks() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        let mut wall = 61_000;
        for _ in 0..3 {
            h.transport.push_query(Ok(done_result()));
            h.transport.push_download(Err(upstream(500, Fault::Status)));
            h.clock.set_wall_ms(wall);
            h.runner.run_due(wall);
            wall += 200_000;
        }

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::DownloadFailed);
        assert_eq!(record.download_attempts, 3);
        assert_eq!(record.ready_at, u64::MAX, "到上限停泊，不再自动重下");

        h.clock.set_wall_ms(wall + 1_000_000);
        h.runner.run_due(wall + 1_000_000);
        assert_eq!(h.transport.queries_len(), 0, "停泊后不得再投");
    }

    #[test]
    fn recheck_final_normal_status_resets_gone_count() {
        let (h, id) = unresolved_harness();

        // 先累积两次 404。
        for _ in 0..2 {
            h.transport.push_query(Err(upstream(404, Fault::Status)));
            let records = h.state.snapshot.load();
            h.runner.recover(records.as_slice(), 2_000);
            h.runner.run_due(2_000);
        }
        assert_eq!(h.state.load_one(&id).unwrap().gone_count, 2);

        // 查回 1/2：任务还在，计数必须归零，不能带着历史再吃一次 404 就判死。
        h.transport.push_query(Ok(running_result()));
        let records = h.state.snapshot.load();
        h.runner.recover(records.as_slice(), 2_000);
        h.runner.run_due(2_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Unresolved);
        assert_eq!(record.gone_count, 0, "查回正常必须清零");
    }

    #[test]
    /// 进过 `Timeout` 的记录也必须能被查询结果推走：
    /// 写死 `expected_status = Running` 时 CAS 全落空，记录会停在 `Timeout` 被每轮重选。
    fn timeout_record_with_failed_status_becomes_failed() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.clock.advance_mono_ms(20 * 60_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Timeout);

        h.transport.push_query(Ok(QueryTaskResult {
            status: 4,
            error_msg: Some("上游明确失败".into()),
            results: Vec::new(),
            raw: "{\"status\":4}".into(),
        }));
        h.runner.run_due(71_000);

        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::Failed,
            "Timeout 下 status=4 必须到 Failed"
        );
    }

    #[test]
    fn timeout_record_without_url_becomes_no_artifact() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.clock.advance_mono_ms(20 * 60_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Timeout);

        h.transport.push_query(Ok(QueryTaskResult {
            status: 3,
            error_msg: None,
            results: Vec::new(),
            raw: "{\"status\":3}".into(),
        }));
        h.runner.run_due(71_000);

        assert_eq!(
            h.state.load_one(&id).unwrap().status,
            TaskStatus::NoArtifact,
            "Timeout 下「成功但无 url」必须到 NoArtifact"
        );
    }

    #[test]
    fn timeout_record_with_5xx_rearms_ready_at() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.clock.advance_mono_ms(20 * 60_000);
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Timeout);
        assert_eq!(h.state.load_one(&id).unwrap().ready_at, 71_000);

        // 到点再查一次：CAS 命中，`ready_at` 必须推到下一次轮询，
        // 不能停在 71_000 让 `select_due` 每 100 ms 重新选中它。
        // `run_due` 的 `now` 参数与写盘用的 clock 必须同一个值，否则记录里会记成别的时刻。
        h.clock.set_wall_ms(71_000);
        h.transport.push_query(Err(upstream(500, Fault::Status)));
        h.runner.run_due(71_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Timeout, "5xx 不改状态");
        assert_eq!(record.attempt_count, 1, "5xx 要计入 attempt_count");
        // 5xx 走 `transient_backoff(1)` = 1 秒，不是 `poll_interval`；
        // 关键是必须严格晚于 now —— 停在 71_000 才会被每 100 ms 重选。
        assert_eq!(
            record.ready_at, 72_000,
            "再次失败必须把 ready_at 往后推"
        );
    }

    /// 在途 Submit 必须占槽（plan 11 §1）：worker 还没认领时记录仍是 `pending`，
    /// 只数快照就会每轮再派一批。
    #[test]
    fn occupied_slots_counts_in_flight_submits() {
        let records = vec![
            rec("a", TaskStatus::Pending, Some(0), 100, 0),
            rec("b", TaskStatus::Pending, Some(1), 100, 0),
            rec("c", TaskStatus::Running, None, 100, 0),
        ];

        let mut in_flight = HashMap::new();
        in_flight.insert("a".to_string(), Job::Submit);
        assert_eq!(
            occupied_slots(&records, &in_flight),
            2,
            "1 条在途 Submit + 1 条 running"
        );

        // 同一条既在跑又在途：只算一次，不能把并发白白压小。
        in_flight.insert("c".to_string(), Job::Submit);
        assert_eq!(occupied_slots(&records, &in_flight), 2);

        // 记录被删掉（不在快照里）但请求还在跑：仍然占一格。
        in_flight.clear();
        in_flight.insert("gone".to_string(), Job::Submit);
        assert_eq!(
            occupied_slots(&records, &in_flight),
            2,
            "在途 1 + running 1，删掉的记录不许腾出槽位"
        );

        // 非 Submit 的活不占槽（PRD §9）。
        in_flight.clear();
        in_flight.insert("a".to_string(), Job::Recheck);
        assert_eq!(
            occupied_slots(&records, &in_flight),
            1,
            "只有 running 占槽"
        );
    }

    /// 真 worker 池 + 建单闸门：闸门关着时在途 Submit 不得越过并发，放闸后全部跑完不卡死。
    #[test]
    fn submit_never_exceeds_concurrency_with_workers_running() {
        const CONCURRENCY: usize = 3;
        const TOTAL: usize = 20;

        let h = harness();
        let mut config = (*h.state.config.get()).clone();
        config.concurrency = CONCURRENCY;
        config.submit_interval_ms = 0;
        h.state.config.save(config).unwrap();

        let image = h._dir.path().join("a.png");
        for index in 1..TOTAL {
            h.state
                .create_draft(DraftInput {
                    prompt: format!("第 {index} 条"),
                    model: "SEED_MINI".into(),
                    resolution: "720P".into(),
                    ratio: Some("9:16".into()),
                    duration: 5,
                    voice: false,
                    images: vec![Spec {
                        source: Source::Local(image.clone()),
                        kind: MediaKind::Image,
                        size_at_admit: Some(PNG.len() as u64),
                    }],
                    snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
                })
                .unwrap();
        }
        let ids: Vec<String> = h
            .state
            .snapshot
            .load()
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .map(|record| record.id.clone())
            .collect();
        assert_eq!(ids.len(), TOTAL);
        for index in 0..TOTAL {
            h.transport.push_create(Ok(CreateTaskResult {
                task_id: format!("task-{index}"),
                raw: "{}".into(),
            }));
        }

        h.transport.hold_create(true);
        h.runner.start_workers();
        h.runner.publish(ids).unwrap();

        let mut wall = 1_000u64;
        let mut saw_backlog = false;
        for _ in 0..10 {
            wall += 100;
            h.clock.set_wall_ms(wall);
            h.runner.run_due(wall);
            // 给 worker 认领的时间；闸门关着，它们会停在 create_task 里。
            std::thread::sleep(Duration::from_millis(30));

            let in_flight_submit = {
                let core = h.runner.core.lock().unwrap();
                core.in_flight
                    .values()
                    .filter(|job| **job == Job::Submit)
                    .count()
            };
            assert!(
                in_flight_submit <= CONCURRENCY,
                "在途 Submit {in_flight_submit} 条，超过并发 {CONCURRENCY}"
            );

            let snapshot = h.state.snapshot.load();
            let submitting = snapshot
                .iter()
                .filter(|record| record.status == TaskStatus::Submitting)
                .count();
            let holding = snapshot
                .iter()
                .filter(|record| row(record.status).holds_slot)
                .count();
            assert!(
                submitting <= CONCURRENCY,
                "同时提交中 {submitting} 条，超过并发"
            );
            assert!(holding <= CONCURRENCY, "占槽 {holding} 条，超过并发");
            saw_backlog |= submitting > 0;
        }
        assert!(saw_backlog, "闸门期间必须有 Submit 卡在途，否则这条用例没测到东西");
        assert_eq!(
            h.transport.creates(),
            0,
            "闸门关着时一条都不该建成，否则说明闸门没生效"
        );

        // 放闸：剩下的必须接着派发，TOTAL 条全部建单，全程不超发。
        // 每条建成后要「跑完」才还槽位，所以每轮把当前 Running 的查询结果喂成 done。
        h.transport.hold_create(false);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            wall += 61_000;
            h.clock.set_wall_ms(wall);
            let running: Vec<String> = h
                .state
                .snapshot
                .load()
                .iter()
                .filter(|record| record.status == TaskStatus::Running)
                .map(|record| record.id.clone())
                .collect();
            for _ in &running {
                h.transport.push_query(Ok(done_result()));
            }
            h.runner.run_due(wall);
            std::thread::sleep(Duration::from_millis(30));

            let snapshot = h.state.snapshot.load();
            let holding = snapshot
                .iter()
                .filter(|record| row(record.status).holds_slot)
                .count();
            assert!(holding <= CONCURRENCY, "放闸后占槽 {holding} 条，超过并发");

            let done = snapshot
                .iter()
                .filter(|record| record.status == TaskStatus::Done)
                .count();
            if done == TOTAL {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "10 秒内没跑完，可能卡死：已完成 {done}/{TOTAL}"
            );
        }

        assert!(
            h.transport.max_submitting() <= CONCURRENCY,
            "同时在创建任务 {} 条，超过并发",
            h.transport.max_submitting()
        );
        assert_eq!(
            h.transport.creates() as usize,
            TOTAL,
            "TOTAL 条都要提交，且每条只提交一次"
        );
    }

    /// 删掉一条「已派发、还在上传」的 `pending`：槽位不许因此腾出来（plan 11 §2）。
    #[test]
    fn deleting_an_in_flight_pending_does_not_free_the_slot() {
        const CONCURRENCY: usize = 3;

        let h = harness();
        let mut config = (*h.state.config.get()).clone();
        config.concurrency = CONCURRENCY;
        config.submit_interval_ms = 0;
        h.state.config.save(config).unwrap();

        let image = h._dir.path().join("a.png");
        for index in 1..4 {
            h.state
                .create_draft(DraftInput {
                    prompt: format!("第 {index} 条"),
                    model: "SEED_MINI".into(),
                    resolution: "720P".into(),
                    ratio: Some("9:16".into()),
                    duration: 5,
                    voice: false,
                    images: vec![Spec {
                        source: Source::Local(image.clone()),
                        kind: MediaKind::Image,
                        size_at_admit: Some(PNG.len() as u64),
                    }],
                    snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
                })
                .unwrap();
        }
        let ids: Vec<String> = h
            .state
            .snapshot
            .load()
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .map(|record| record.id.clone())
            .collect();
        assert_eq!(ids.len(), 4);

        h.transport.hold_create(true);
        h.runner.start_workers();
        h.runner.publish(ids).unwrap();

        // 第一轮派满 3 条；等 worker 认领并把记录改成 `submitting`。
        h.clock.set_wall_ms(1_100);
        h.runner.run_due(1_100);
        std::thread::sleep(Duration::from_millis(150));

        let in_flight: Vec<String> = {
            let core = h.runner.core.lock().unwrap();
            core.in_flight.keys().cloned().collect()
        };
        assert_eq!(in_flight.len(), CONCURRENCY, "这一轮应该正好派满");

        // 删掉其中一条：它在快照里还在 `pending`（can_delete = true），但请求还在跑。
        h.state.delete(&in_flight[0]).unwrap();
        assert_eq!(
            h.state
                .snapshot
                .load()
                .iter()
                .filter(|record| record.id == in_flight[0])
                .count(),
            0,
            "记录必须真的从快照消失，否则这条用例测不到东西"
        );

        // 再跑一轮：旧算法只看快照会以为空了 1 格并补派一条。
        h.clock.set_wall_ms(1_200);
        h.runner.run_due(1_200);
        std::thread::sleep(Duration::from_millis(50));

        let submits = {
            let core = h.runner.core.lock().unwrap();
            core.in_flight
                .values()
                .filter(|job| **job == Job::Submit)
                .count()
        };
        assert_eq!(
            submits, CONCURRENCY,
            "删掉在途记录后不许补派，实际在途 {submits} 条"
        );
    }

    #[test]
    fn publish_write_failure_emits_storage_failed_and_stops() {
        let h = harness();
        let image = h._dir.path().join("a.png");
        for index in 0..2 {
            h.state
                .create_draft(DraftInput {
                    prompt: format!("第 {index} 条"),
                    model: "SEED_MINI".into(),
                    resolution: "720P".into(),
                    ratio: Some("9:16".into()),
                    duration: 5,
                    voice: false,
                    images: vec![Spec {
                        source: Source::Local(image.clone()),
                        kind: MediaKind::Image,
                        size_at_admit: Some(PNG.len() as u64),
                    }],
                    snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
                })
                .unwrap();
        }
        let ids: Vec<String> = h
            .state
            .snapshot
            .load()
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .map(|record| record.id.clone())
            .collect();
        assert_eq!(ids.len(), 3);

        crate::adapters::fs::set_fail_mode(crate::adapters::fs::FailMode::BeforeRename);
        let result = h.runner.publish(ids.clone());
        crate::adapters::fs::clear_fail_mode();

        assert!(result.is_ok(), "已受理发布仍回 batchId");
        let records = h.state.snapshot.load();
        let still_draft = records
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .count();
        assert_eq!(still_draft, 3, "首条写失败即停，后面几条不许动");

        let events = h.events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::StorageFailed { .. }))
                .count(),
            1,
            "写失败必须发一条 StorageFailed"
        );
        assert!(
            events.iter().any(|event| matches!(event, Event::PublishDone { .. })),
            "失败后仍要发 PublishDone 收尾"
        );
    }

    #[test]
    fn timeout_status_also_counts_404_to_expired() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.clock.advance_mono_ms(20 * 60_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Timeout);

        let mut wall = 61_000;
        for round in 1..=GONE_LIMIT {
            h.transport.push_query(Err(upstream(404, Fault::Status)));
            wall += 100_000;
            h.clock.set_wall_ms(wall);
            h.runner.run_due(wall);

            let record = h.state.load_one(&id).unwrap();
            assert_eq!(record.gone_count, round);
            if round == GONE_LIMIT {
                assert_eq!(record.status, TaskStatus::Expired, "Timeout 也要能判失效");
            }
        }
    }

    #[test]
    fn query_404_counter_resets_on_normal_status() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Err(upstream(404, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().gone_count, 1);

        // 查回正常：计数清零，不累积到失效。
        h.transport.push_query(Ok(running_result()));
        h.clock.set_wall_ms(71_000);
        h.runner.run_due(71_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Running);
        assert_eq!(record.gone_count, 0, "正常响应必须清零");
    }

    #[test]
    fn recover_with_task_id_only_rechecks() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        let BootLoad { report, index } =
            crate::app::records::load_boot(h._dir.path(), 1_000).unwrap();
        let state = Arc::new(AppState::new(
            h._dir.path().to_path_buf(),
            ConfigStore::load(h._dir.path()).unwrap(),
            Events::noop(),
            LogSink::disabled(),
            h.clock.clone(),
            report.records,
            index,
        ));
        let transport = FakeTransport::new();
        transport.push_query(Ok(running_result()));
        let runner = Runner::new(
            Arc::clone(&state),
            Arc::clone(&h.catalog),
            transport.clone(),
            FakeMemory::new(0),
            h._dir.path().to_path_buf(),
        );

        let records = state.snapshot.load();
        runner.recover(records.as_slice(), 1_000);
        runner.run_due(1_000);

        assert_eq!(transport.creates(), 0, "有 task_id 的记录重启不得重提");
        assert_eq!(state.load_one(&id).unwrap().status, TaskStatus::Running);
    }

    /// 模拟重启：按磁盘重读记录，新建 `AppState` + `Runner`，并走一次 `recover`。
    fn restart(
        h: &Harness,
        transport: Arc<FakeTransport>,
        now: u64,
    ) -> (Arc<AppState>, Arc<Runner>) {
        let BootLoad { report, index } =
            crate::app::records::load_boot(h._dir.path(), now).unwrap();
        let state = Arc::new(AppState::new(
            h._dir.path().to_path_buf(),
            ConfigStore::load(h._dir.path()).unwrap(),
            Events::noop(),
            LogSink::disabled(),
            h.clock.clone(),
            report.records,
            index,
        ));
        let runner = Runner::new(
            Arc::clone(&state),
            Arc::clone(&h.catalog),
            transport,
            FakeMemory::new(0),
            h._dir.path().to_path_buf(),
        );
        let records = state.snapshot.load();
        runner.recover(records.as_slice(), now);
        (state, runner)
    }

    #[test]
    fn restart_submitting_without_task_id_returns_to_pending_and_resubmits() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        // 认领后、建单前崩溃：磁盘停在 submitting，没有 task_id。
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    expected_status: Some(TaskStatus::Pending),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");

        let transport = FakeTransport::new();
        let (state, runner) = restart(&h, transport.clone(), 2_000);

        assert_eq!(
            state.load_one(&id).unwrap().status,
            TaskStatus::Pending,
            "没有 task_id 只能回到排队"
        );

        runner.run_due(2_000);
        assert_eq!(transport.creates(), 1, "必须重新提交");
        assert_eq!(state.load_one(&id).unwrap().status, TaskStatus::Running);
    }

    #[test]
    fn restart_keeps_pending_queue_and_publish_order() {
        let h = harness();
        let image = h._dir.path().join("a.png");
        for index in 0..2 {
            h.state
                .create_draft(DraftInput {
                    prompt: format!("第 {index} 条"),
                    model: "SEED_MINI".into(),
                    resolution: "720P".into(),
                    ratio: Some("9:16".into()),
                    duration: 5,
                    voice: false,
                    images: vec![Spec {
                        source: Source::Local(image.clone()),
                        kind: MediaKind::Image,
                        size_at_admit: Some(PNG.len() as u64),
                    }],
                    snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
                })
                .unwrap();
        }
        let ids: Vec<String> = h
            .state
            .snapshot
            .load()
            .iter()
            .map(|record| record.id.clone())
            .collect();
        assert_eq!(ids.len(), 3);
        h.runner.publish(ids).unwrap();

        let transport = FakeTransport::new();
        let (state, runner) = restart(&h, transport.clone(), 2_000);

        let seqs: Vec<Option<u32>> = state
            .snapshot
            .load()
            .iter()
            .filter(|record| record.status == TaskStatus::Pending)
            .map(|record| record.seq)
            .collect();
        assert_eq!(seqs, vec![Some(0), Some(1), Some(2)], "重启后保留发布顺序");

        runner.run_due(2_000);
        assert_eq!(transport.creates(), 3, "pending 重启后继续排队提交");
    }

    #[test]
    fn restart_unresolved_runs_one_final_recheck() {
        let (h, id) = unresolved_harness();
        let transport = FakeTransport::new();
        transport.push_query(Ok(done_result()));

        let (state, runner) = restart(&h, transport.clone(), 2_000);
        runner.run_due(2_000);

        let record = state.load_one(&id).unwrap();
        assert_eq!(
            record.status,
            TaskStatus::Done,
            "重启后 unresolved 只查一轮就落终态"
        );
        assert_eq!(transport.queries_len(), 0, "查完不再继续轮询");
        assert_eq!(transport.creates(), 0, "有 task_id 绝不重提");
    }

    #[test]
    fn restart_download_failed_retries_redownload() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Ok(done_result()));
        h.transport.push_download(Err(upstream(500, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        let failed = h.state.load_one(&id).unwrap();
        assert_eq!(failed.status, TaskStatus::DownloadFailed);
        let retry_at = failed.ready_at;
        assert!(retry_at > 61_000, "失败要退避");

        let transport = FakeTransport::new();
        transport.push_query(Ok(done_result()));
        let (state, runner) = restart(&h, transport.clone(), retry_at);
        runner.run_due(retry_at);

        let record = state.load_one(&id).unwrap();
        assert_eq!(
            record.status,
            TaskStatus::Done,
            "download_failed 重启后要重查重下"
        );
        assert_eq!(record.download_attempts, 2, "重下成功也算一次尝试");
    }

    /// 跑完一条：发布 → 提交 → 查回成功 → 下载落地。
    fn run_one_to_done(h: &Harness, id: &str) {
        h.runner.publish(vec![id.to_string()]).unwrap();
        h.runner.run_due(1_000);
        h.transport.push_query(Ok(done_result()));
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(id).unwrap().status, TaskStatus::Done);
    }

    #[test]
    fn finished_batch_notifies_once_and_records_batch() {
        let h = harness();
        let id = only_draft(&h.state);
        run_one_to_done(&h, &id);

        let calls = h.notify.calls();
        assert_eq!(calls.len(), 1, "队列从忙转闲必须发一条");
        assert_eq!(calls[0].0, "link-video");
        assert_eq!(calls[0].1, "1 条已完成 · 0 条失败");

        let batch = h.state.load_one(&id).unwrap().batch_id.unwrap();
        assert_eq!(
            h.state.config.get().last_notified_batch.as_deref(),
            Some(batch.as_str())
        );

        h.runner.run_due(62_000);
        assert_eq!(h.notify.calls().len(), 1, "同一批不重复通知");
    }

    #[test]
    fn batch_already_notified_is_not_repeated() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        let batch = h.state.load_one(&id).unwrap().batch_id.unwrap();

        // 模拟「上一进程已经发过这一批」。
        let mut config = (*h.state.config.get()).clone();
        config.last_notified_batch = Some(batch);
        h.state.config.save(config).unwrap();

        h.runner.run_due(1_000);
        h.transport.push_query(Ok(done_result()));
        h.runner.run_due(61_000);

        assert!(h.notify.calls().is_empty(), "同一批已通知过就不再发");
    }

    #[test]
    fn notify_off_still_records_batch_to_avoid_backfill() {
        let h = harness();
        let mut config = (*h.state.config.get()).clone();
        config.notify_on_finish = false;
        h.state.config.save(config).unwrap();

        let id = only_draft(&h.state);
        run_one_to_done(&h, &id);

        assert!(h.notify.attempts() == 0, "开关关闭不得发通知");
        assert_eq!(
            h.state.config.get().last_notified_batch.as_deref(),
            h.state.load_one(&id).unwrap().batch_id.as_deref(),
            "开关关闭也要记账，避免以后打开开关补发旧通知"
        );
    }

    #[test]
    fn notify_rejection_is_not_retried_and_still_records_batch() {
        let h = harness();
        h.notify.reject();

        let id = only_draft(&h.state);
        run_one_to_done(&h, &id);

        assert_eq!(h.notify.attempts(), 1, "权限被拒绝只尝试一次");
        assert_eq!(
            h.state.config.get().last_notified_batch.as_deref(),
            h.state.load_one(&id).unwrap().batch_id.as_deref(),
            "发送失败也要记账，避免每次空闲都撞权限"
        );

        h.runner.run_due(62_000);
        assert_eq!(h.notify.attempts(), 1, "不重试");
    }

    #[test]
    fn idle_at_startup_does_not_notify_historical_batch() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        // 模拟「上一进程已跑完、本进程刚启动」：本进程没见过队列忙。
        // 迁移逐条走白名单，不绕过状态机。
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    expected_status: Some(TaskStatus::Pending),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Running),
                    expected_status: Some(TaskStatus::Submitting),
                    task_id: Some(TASK_ID.into()),
                    submitted_at: Some(1_000),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Done),
                    expected_status: Some(TaskStatus::Running),
                    files: Some(vec![FileEntry {
                        path: "2026-12-03/done.mp4".into(),
                        name: "done.mp4".into(),
                        bytes: 1,
                    }]),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("CAS 应命中");

        h.runner.run_due(1_000);

        assert!(h.notify.calls().is_empty(), "启动时就空闲不算跑完");
        assert!(h.state.config.get().last_notified_batch.is_none());
    }

    #[test]
    fn rate_limit_backoff_counts_toward_alert_total() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();

        h.transport.push_create(Err(upstream(429, Fault::Status)));
        h.runner.run_due(1_000);

        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);
        let total = h
            .runner
            .core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .rate_limit
            .total_wait_ms();
        assert_eq!(total, 60_000, "429 退避 60 秒必须计入累计等待");
    }

    #[test]
    fn rate_limit_alert_fires_at_threshold_within_an_hour_once() {
        let h = harness();
        let mut config = (*h.state.config.get()).clone();
        config.rate_limit_alert_hours = 1;
        h.state.config.save(config).unwrap();

        h.runner.note_rate_limit_wait(900_000, 10_000);
        assert!(h.notify.calls().is_empty(), "未达阈值不发");

        h.runner.note_rate_limit_wait(2_700_000, 10_000);
        let calls = h.notify.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].1.contains("上游限流"), "{}", calls[0].1);

        h.runner.note_rate_limit_wait(900_000, 10_000);
        assert_eq!(h.notify.calls().len(), 1, "1 小时内不重复提醒");

        h.runner.note_rate_limit_wait(900_000, 3_710_001);
        assert_eq!(h.notify.calls().len(), 2, "超过 1 小时再提醒一次");
    }

    #[test]
    fn done_clears_rate_limit_accumulation() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();

        // 第一次提交 429：累计 60 秒，退避到 61 秒。
        h.transport.push_create(Err(upstream(429, Fault::Status)));
        h.runner.run_due(1_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Pending);

        // 退避到点后提交成功，再查回成功并落地。
        h.runner.run_due(61_000);
        h.transport.push_query(Ok(done_result()));
        h.runner.run_due(121_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Done);

        let total = h
            .runner
            .core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .rate_limit
            .total_wait_ms();
        assert_eq!(total, 0, "有任务 Done 后限流累计清零");
    }
}
