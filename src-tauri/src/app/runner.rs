//! 唯一后台执行者：发布线程分配批次号，执行线程跑 submit / recheck / download。
//!
//! 状态迁移全部走 `AppState::patch` 的 `expected_status`；认领、迁移、下载改名都不猜。
//! P2 只有一个发布线程和一个执行线程，作业串行。

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::adapters::fs::{long_path, rename_noreplace, replace_file};
use crate::adapters::http::{CreateTaskRequest, Fault, LinkfoxTransport, UpstreamError};
use crate::adapters::log::Level;
use crate::adapters::root::{date_label, date_subdir, resolve_output};
use crate::app::catalog::CatalogStore;
use crate::app::events::Event;
use crate::app::records::{AppState, Clear, RecordPatch};
use crate::domain::ids::new_batch_id;
use crate::domain::naming;
use crate::domain::pricing::price;
use crate::domain::problem::{Problem, ProblemKind, Subject};
use crate::domain::record::{Attempt, AttemptStatus, FileEntry, TaskRecord};
use crate::domain::spec::Source;
use crate::domain::status::TaskStatus;
use crate::domain::validate::{Plan, canonical_ratio};

const FIRST_POLL_MS: u64 = 60_000;

#[derive(Debug, Clone)]
enum Work {
    Submit { id: String },
    Recheck(String),
}

impl Work {
    fn id(&self) -> &str {
        match self {
            Self::Submit { id } => id,
            Self::Recheck(id) => id,
        }
    }
}

struct PublishJob {
    ids: Vec<String>,
    ack: Sender<Result<String, Vec<Problem>>>,
}

#[derive(Default)]
struct Core {
    work: VecDeque<Work>,
    queued: HashSet<String>,
    submit_at: HashMap<String, u64>,
    recheck_at: HashMap<String, u64>,
    shutdown: bool,
}

pub struct Runner {
    state: Arc<AppState>,
    catalog: Arc<CatalogStore>,
    transport: Arc<dyn LinkfoxTransport>,
    root: PathBuf,
    core: Arc<Mutex<Core>>,
    publish_tx: Sender<PublishJob>,
    publish_rx: Mutex<Option<Receiver<PublishJob>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    started: AtomicBool,
}

impl Runner {
    pub(crate) fn new(
        state: Arc<AppState>,
        catalog: Arc<CatalogStore>,
        transport: Arc<dyn LinkfoxTransport>,
        root: PathBuf,
    ) -> Arc<Self> {
        let (publish_tx, publish_rx) = mpsc::channel();
        Arc::new(Self {
            state,
            catalog,
            transport,
            root,
            core: Arc::new(Mutex::new(Core::default())),
            publish_tx,
            publish_rx: Mutex::new(Some(publish_rx)),
            threads: Mutex::new(Vec::new()),
            started: AtomicBool::new(false),
        })
    }

    pub fn start(self: &Arc<Self>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }

        let publisher = Arc::clone(self);
        let receiver = self
            .publish_rx
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let publish_thread = thread::spawn(move || {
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

        let executor = Arc::clone(self);
        let exec_thread = thread::spawn(move || {
            while !executor.is_shutdown() {
                let now = executor.state.clock.wall_ms();
                executor.run_due(now);
                thread::sleep(Duration::from_millis(100));
            }
        });

        *self
            .threads
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = vec![publish_thread, exec_thread];
    }

    pub fn shutdown(&self) {
        {
            let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
            core.shutdown = true;
        }
        let mut threads = self
            .threads
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for handle in threads.drain(..) {
            let _ = handle.join();
        }
    }

    fn is_shutdown(&self) -> bool {
        self.core
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .shutdown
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

    /// 恢复流程用：`pending` 投 `Submit`，`running` 投 `Recheck`。
    pub fn enqueue_recheck(&self, id: &str) {
        let now = self.state.clock.wall_ms();
        let at = self
            .load(id)
            .map(|record| record.ready_at.max(now))
            .unwrap_or(now);
        self.schedule_recheck(id, at);
    }

    /// 纯驱动入口：测试用 FakeClock 推进后直接调用，不 sleep。
    pub(crate) fn run_due(&self, now: u64) {
        let due = {
            let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());

            let submits: Vec<String> = core
                .submit_at
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for id in submits {
                core.submit_at.remove(&id);
                if core.queued.insert(id.clone()) {
                    core.work.push_back(Work::Submit { id });
                }
            }

            let rechecks: Vec<String> = core
                .recheck_at
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for id in rechecks {
                core.recheck_at.remove(&id);
                if core.queued.insert(id.clone()) {
                    core.work.push_back(Work::Recheck(id));
                }
            }

            let mut due = Vec::new();
            while let Some(work) = core.work.pop_front() {
                core.queued.remove(work.id());
                due.push(work);
            }
            due
        };

        for work in due {
            match work {
                Work::Submit { id } => self.submit(&id, now),
                Work::Recheck(id) => self.recheck(&id, now),
            }
        }
    }

    /// 启动恢复：`finish` 在 `ready=true` 之前同步调用。
    pub(crate) fn recover(&self, records: &[Arc<TaskRecord>], now: u64) {
        for record in records {
            match record.status {
                TaskStatus::Submitting if record.task_id.is_some() => {
                    let patch = RecordPatch {
                        status: Some(TaskStatus::Running),
                        expected_status: Some(TaskStatus::Submitting),
                        ..Default::default()
                    };
                    if self.patch(&record.id, patch).is_some() {
                        self.schedule_recheck(&record.id, record.ready_at.max(now));
                    }
                }
                TaskStatus::Submitting => {
                    let patch = RecordPatch {
                        status: Some(TaskStatus::Pending),
                        expected_status: Some(TaskStatus::Submitting),
                        ..Default::default()
                    };
                    if self.patch(&record.id, patch).is_some() {
                        self.schedule_submit(&record.id, record.ready_at.max(now));
                    }
                }
                TaskStatus::Pending => {
                    self.schedule_submit(&record.id, record.ready_at.max(now));
                }
                TaskStatus::Running => {
                    self.schedule_recheck(&record.id, record.ready_at.max(now));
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
        if let Some(ack) = ack {
            if ack.send(Ok(batch_id.clone())).is_err() {
                // 调用方已经走了；不迁移，避免没人知道这批已开始。
                return Ok(batch_id);
            }
        }

        let total = ids.len() as u32;
        for (index, id) in ids.into_iter().enumerate() {
            let patch = RecordPatch {
                status: Some(TaskStatus::Pending),
                expected_status: Some(TaskStatus::Draft),
                batch_id: Some(batch_id.clone()),
                clear: vec![Clear::Seq],
                ..Default::default()
            };
            match self.state.patch(&id, patch) {
                Ok(Some(_)) => {
                    self.push_work(Work::Submit { id });
                    self.state.events.emit(Event::PublishProgress {
                        batch_id: batch_id.clone(),
                        done: index as u32 + 1,
                        total,
                    });
                }
                Ok(None) => {}
                Err(problem) => {
                    self.log_problem(&id, &problem);
                    break;
                }
            }
        }
        self.state.events.emit(Event::PublishDone {
            batch_id: batch_id.clone(),
        });
        Ok(batch_id)
    }

    fn submit(&self, id: &str, now: u64) {
        let patch = RecordPatch {
            status: Some(TaskStatus::Submitting),
            expected_status: Some(TaskStatus::Pending),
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
                if self.patch(id, patch).is_some() {
                    self.schedule_recheck(id, now + FIRST_POLL_MS);
                }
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
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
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
                if self.patch(id, patch).is_some() {
                    self.schedule_submit(id, now + wait);
                }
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
                    self.schedule_submit(id, now + wait);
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
                if self.patch(id, patch).is_some() && next == TaskStatus::Pending {
                    self.schedule_submit(id, now + wait);
                }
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
                    self.schedule_submit(id, now + wait);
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
                if self.patch(id, patch).is_some() && next == TaskStatus::Pending {
                    self.schedule_submit(id, now + wait);
                }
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
        if record.status != TaskStatus::Running {
            return;
        }
        let Some(task_id) = record.task_id.clone() else {
            return;
        };

        match self.transport.query_task(&task_id) {
            Ok(result) => match result.status {
                1 | 2 => self.schedule_recheck(id, now + poll_interval(&record)),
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
                        alternatives: Vec::new(),
                        subject: Some(Subject::Task(id.to_string())),
                        at: now,
                    };
                    let patch = RecordPatch {
                        status: Some(TaskStatus::Failed),
                        expected_status: Some(TaskStatus::Running),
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
                                alternatives: Vec::new(),
                                subject: Some(Subject::Task(id.to_string())),
                                at: now,
                            };
                            let patch = RecordPatch {
                                status: Some(TaskStatus::NoArtifact),
                                expected_status: Some(TaskStatus::Running),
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
                    self.schedule_recheck(id, now + poll_interval(&record));
                }
            },
            Err(error) => self.handle_query_failure(id, &record, error, now),
        }
    }

    fn handle_query_failure(&self, id: &str, record: &TaskRecord, error: UpstreamError, now: u64) {
        // 404 不是判死：P2 不生产 expired，保持 running + WARN，按轮询节奏继续。
        if error.fault == Fault::Status && error.http_status == 404 {
            self.log_upstream(id, &error);
            let problem = self.problem(id, &error, Class::Hard, now);
            let patch = RecordPatch {
                expected_status: Some(TaskStatus::Running),
                error: Some(problem),
                ..Default::default()
            };
            self.patch(id, patch);
            self.schedule_recheck(id, now + poll_interval(record));
            return;
        }

        self.log_upstream(id, &error);
        let class = classify(&error);
        let problem = self.problem(id, &error, class, now);

        match class {
            Class::AuthFailed => {
                let patch = RecordPatch {
                    expected_status: Some(TaskStatus::Running),
                    error: Some(problem),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
            Class::Concurrency => {
                let wait = concurrency_backoff(record.busy_retries);
                let patch = RecordPatch {
                    expected_status: Some(TaskStatus::Running),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries.saturating_add(1)),
                    error: Some(problem),
                    ..Default::default()
                };
                if self.patch(id, patch).is_some() {
                    self.schedule_recheck(id, now + wait);
                }
            }
            Class::RateLimit => {
                let wait = rate_limit_backoff(record.busy_retries);
                let patch = RecordPatch {
                    expected_status: Some(TaskStatus::Running),
                    ready_at: Some(now + wait),
                    busy_retries: Some(record.busy_retries.saturating_add(1)),
                    error: Some(problem),
                    ..Default::default()
                };
                if self.patch(id, patch).is_some() {
                    self.schedule_recheck(id, now + wait);
                }
            }
            Class::Transient => {
                let n = record.attempt_count.saturating_add(1);
                let max = max_attempts(record);
                let wait = transient_backoff(n);
                let patch = if n >= max {
                    RecordPatch {
                        status: Some(TaskStatus::Failed),
                        expected_status: Some(TaskStatus::Running),
                        attempt_count: Some(n),
                        error: Some(problem.clone()),
                        attempt: Some(failed_attempt(now, problem)),
                        ..Default::default()
                    }
                } else {
                    RecordPatch {
                        expected_status: Some(TaskStatus::Running),
                        attempt_count: Some(n),
                        ready_at: Some(now + wait),
                        error: Some(problem.clone()),
                        attempt: Some(failed_attempt(now, problem)),
                        ..Default::default()
                    }
                };
                if self.patch(id, patch).is_some() && n < max {
                    self.schedule_recheck(id, now + wait);
                }
            }
            Class::Hard => {
                let patch = RecordPatch {
                    status: Some(TaskStatus::Failed),
                    expected_status: Some(TaskStatus::Running),
                    error: Some(problem.clone()),
                    attempt: Some(failed_attempt(now, problem)),
                    ..Default::default()
                };
                self.patch(id, patch);
            }
        }
    }

    fn download(&self, id: &str, record: &TaskRecord, url: &str, now: u64) {
        let config = self.state.config.get();
        let output = resolve_output(&self.root, &config.output_dir);
        let date = date_label(now);
        let dir = if config.date_subdir {
            date_subdir(&output, &date)
        } else {
            output.clone()
        };

        if let Err(error) = std::fs::create_dir_all(long_path(&dir)) {
            self.fail_download(
                id,
                Problem::storage_at(
                    now,
                    format!("创建输出目录失败 {}", dir.display()),
                    Some(error.to_string()),
                ),
            );
            return;
        }

        let internal = naming::internal_name(&record.id);
        let part = dir.join(format!("{internal}.part"));
        let bytes = match self.transport.download(url, &part) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.log_upstream(id, &error);
                let problem = self.problem(id, &error, classify(&error), now);
                self.fail_download(id, problem);
                return;
            }
        };

        let internal_path = dir.join(&internal);
        if let Err(error) = replace_file(&part, &internal_path) {
            self.fail_download(
                id,
                Problem::storage_at(
                    now,
                    format!("重命名 .part 失败 {}", internal_path.display()),
                    Some(error.to_string()),
                ),
            );
            return;
        }

        let display = match naming::display_name(&record.prompt, &record.id, &config, &date, now) {
            Ok(name) => name,
            Err(problem) => {
                self.fail_download(id, problem);
                return;
            }
        };
        let desired = dir.join(&display);
        let final_path = if desired == internal_path {
            // `IdOnly` 的显示名就是内部名：已经在这个路径上，不能再 rename 出 `_r1`。
            internal_path.clone()
        } else {
            match rename_to_available(&internal_path, &desired, now) {
                Ok(path) => path,
                Err(error) => {
                    self.fail_download(
                        id,
                        Problem::storage_at(
                            now,
                            format!("改显示名失败 {}", desired.display()),
                            Some(error.to_string()),
                        ),
                    );
                    return;
                }
            }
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

        let patch = RecordPatch {
            status: Some(TaskStatus::Done),
            expected_status: Some(TaskStatus::Running),
            files: Some(vec![FileEntry {
                path: relative,
                name,
                bytes,
            }]),
            clear: vec![Clear::Error],
            ..Default::default()
        };
        if self.patch(id, patch).is_none() {
            // 文件已经在；记录没写上时重启会重下并落 `_r1`，不覆盖、不丢数据。
            self.state.log.line(
                Level::Warn,
                id,
                "storage",
                &[("detail", "产物已落地但写记录失败")],
            );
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

    fn fail_download(&self, id: &str, problem: Problem) {
        let patch = RecordPatch {
            status: Some(TaskStatus::DownloadFailed),
            expected_status: Some(TaskStatus::Running),
            error: Some(problem),
            ..Default::default()
        };
        self.patch(id, patch);
    }

    fn patch(&self, id: &str, patch: RecordPatch) -> Option<TaskRecord> {
        match self.state.patch(id, patch) {
            Ok(record) => record,
            Err(problem) => {
                self.log_problem(id, &problem);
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

    fn push_work(&self, work: Work) {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        if core.queued.insert(work.id().to_string()) {
            core.work.push_back(work);
        }
    }

    fn schedule_submit(&self, id: &str, at: u64) {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        if !core.queued.contains(id) {
            core.submit_at
                .entry(id.to_string())
                .and_modify(|current| *current = (*current).min(at))
                .or_insert(at);
        }
    }

    fn schedule_recheck(&self, id: &str, at: u64) {
        let mut core = self.core.lock().unwrap_or_else(|error| error.into_inner());
        if !core.queued.contains(id) {
            core.recheck_at
                .entry(id.to_string())
                .and_modify(|current| *current = (*current).min(at))
                .or_insert(at);
        }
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
            alternatives: Vec::new(),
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
        upload_results: Mutex<VecDeque<Result<String, UpstreamError>>>,
        create_results: Mutex<VecDeque<Result<CreateTaskResult, UpstreamError>>>,
        queries: Mutex<VecDeque<Result<QueryTaskResult, UpstreamError>>>,
    }

    impl FakeTransport {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                creates: Mutex::new(0),
                upload_results: Mutex::new(VecDeque::new()),
                create_results: Mutex::new(VecDeque::new()),
                queries: Mutex::new(VecDeque::new()),
            })
        }

        fn push_upload(&self, result: Result<String, UpstreamError>) {
            self.upload_results.lock().unwrap().push_back(result);
        }

        fn push_query(&self, result: Result<QueryTaskResult, UpstreamError>) {
            self.queries.lock().unwrap().push_back(result);
        }

        fn push_create(&self, result: Result<CreateTaskResult, UpstreamError>) {
            self.create_results.lock().unwrap().push_back(result);
        }

        fn creates(&self) -> u32 {
            *self.creates.lock().unwrap()
        }
    }

    impl LinkfoxTransport for FakeTransport {
        fn upload(&self, _file_name: &str, _bytes: &[u8]) -> Result<String, UpstreamError> {
            if let Some(result) = self.upload_results.lock().unwrap().pop_front() {
                return result;
            }
            Ok("https://uploaded/a.png".into())
        }

        fn create_task(
            &self,
            _request: &CreateTaskRequest,
        ) -> Result<CreateTaskResult, UpstreamError> {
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
            let bytes = [
                0, 0, 0, 0x18, b'f', b't', b'y', b'p', 0, 0, 0, 0, 0, 0, 0, 0,
            ];
            fs::write(part, bytes).unwrap();
            Ok(bytes.len() as u64)
        }
    }

    struct Harness {
        _dir: TempDir,
        state: Arc<AppState>,
        runner: Arc<Runner>,
        transport: Arc<FakeTransport>,
        catalog: Arc<CatalogStore>,
        clock: Arc<FakeClock>,
    }

    fn harness() -> Harness {
        let dir = TempDir::new("runner");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let image = dir.path().join("a.png");
        fs::write(&image, PNG).unwrap();

        let clock = Arc::new(FakeClock::new(1_000, 1_000));
        let log = LogSink::disabled();
        let catalog = Arc::new(CatalogStore::new(
            dir.path(),
            Arc::new(FakeCatalog),
            clock.clone(),
            &["SEED_MINI".into()],
        ));
        catalog.refresh(&["SEED_MINI".into()], true, &log).unwrap();

        let state = Arc::new(AppState::new(
            dir.path().to_path_buf(),
            ConfigStore::load(dir.path()).unwrap(),
            Events::noop(),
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
        let runner = Runner::new(
            Arc::clone(&state),
            Arc::clone(&catalog),
            transport.clone(),
            dir.path().to_path_buf(),
        );

        Harness {
            _dir: dir,
            state,
            runner,
            transport,
            catalog,
            clock,
        }
    }

    fn only_draft(state: &AppState) -> String {
        state.snapshot.load()[0].id.clone()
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
    fn query_auth_failure_keeps_running_without_requeue() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Err(upstream(403, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Running);

        // 没有预设查询结果；若被重投会 panic。
        h.runner.run_due(100_000);
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Running);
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
    fn query_404_keeps_running_and_does_not_touch_gone_count() {
        let h = harness();
        let id = only_draft(&h.state);
        h.runner.publish(vec![id.clone()]).unwrap();
        h.runner.run_due(1_000);

        h.transport.push_query(Err(upstream(404, Fault::Status)));
        h.clock.set_wall_ms(61_000);
        h.runner.run_due(61_000);

        let record = h.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Running);
        assert_eq!(record.gone_count, 0);
        assert!(record.error.is_some());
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
            h._dir.path().to_path_buf(),
        );

        let records = state.snapshot.load();
        runner.recover(records.as_slice(), 1_000);
        runner.run_due(1_000);

        assert_eq!(transport.creates(), 0, "有 task_id 的记录重启不得重提");
        assert_eq!(state.load_one(&id).unwrap().status, TaskStatus::Running);
    }
}
