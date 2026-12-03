//! 任务持久化与内存快照。唯一写入口是 `create_draft` / `create_drafts` / `patch` / `delete` /
//! `reorder_drafts` / `copy_draft` 这六个；id 与 seq 只在这里分配，调用方不自造身份，
//! 也不自己拼 `logs/` 路径（plan §0.5：第七个入口必须证明前六个做不到）。
//!
//! **锁纪律**：`write_lock` 是非重入 `Mutex`。一个写入口从头到尾只调一次 `self.lock()`，
//! 需要水位就在同一个 guard 上改；中途再 `self.lock()` 会把测试和线上一起挂死
//! （`copy_draft` 踩过：`let guard` 未释放 + 末尾再 lock）。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Deserialize;

use crate::adapters::clock::Clock;
use crate::adapters::fs::{long_path, remove_file_durable, write_atomic, write_atomic_durable};
use crate::adapters::log::{Level, LogSink};
use crate::app::config::ConfigStore;
use crate::app::events::Events;
use crate::app::snapshot::{Snapshot, sort_records};
use crate::domain::ids::{is_valid_id, new_id};
use crate::domain::problem::Problem;
use crate::domain::record::{CURRENT_SCHEMA_VERSION, TaskRecord, check_invariants};
use crate::domain::spec::Spec;
use crate::domain::status::{TaskStatus, can_transition, row};

/// 新建一条待发任务的输入。id / seq / 时间戳由 `AppState` 在锁内补齐，调用方不提供。
#[derive(Debug, Clone)]
pub struct DraftInput {
    pub prompt: String,
    pub model: String,
    pub resolution: String,
    pub ratio: Option<String>,
    pub duration: u32,
    pub voice: bool,
    pub images: Vec<Spec>,
    pub snapshot: crate::domain::record::TaskSnapshot,
}

/// 内部变更形状；不导出，调用方只能用 `create_draft` / `create_drafts` / `patch`。
#[derive(Debug)]
enum Change {
    Create(TaskRecord),
    Patch(RecordPatch),
}

#[derive(Debug, Clone, Default)]
pub struct RecordPatch {
    /// CAS 前置条件：只有当前状态等于它才写。`status` 非空时必须非空。
    pub expected_status: Option<TaskStatus>,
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
    pub files: Option<Vec<crate::domain::record::FileEntry>>,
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
    pub snapshot: Option<crate::domain::record::TaskSnapshot>,
    pub attempt: Option<crate::domain::record::Attempt>,
    pub clear: Vec<Clear>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    TaskId,
    Files,
    Seq,
    Error,
    Ratio,
    RelocatedFrom,
}

#[derive(Debug)]
pub struct BulkWriteError {
    pub written: Vec<TaskRecord>,
    pub problem: Problem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmitMode {
    Changed,
    Suppress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapshotMode {
    Update,
    Skip,
}

/// 写 `seq` 时怎么判唯一（plan §0.5）。
///
/// - `Global`：单条写，按全盘 `seq` 判「除自己外没人占」。
/// - `BatchChecked`：本批在锁内已整体算好不撞，写盘时不再查盘 ——
///   置换 seq 时先写的条目要拿的号，此刻还被另一条 draft 占着，逐条查必然误判。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeqScope {
    Global,
    BatchChecked,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeqEntry {
    id: String,
    #[serde(default)]
    seq: Option<u32>,
}

fn apply(record: &mut TaskRecord, patch: RecordPatch, clock: &dyn Clock) {
    let from = record.status;

    for clear in patch.clear {
        match clear {
            Clear::TaskId => record.task_id = None,
            Clear::Files => record.files.clear(),
            Clear::Seq => record.seq = None,
            Clear::Error => record.error = None,
            Clear::Ratio => record.ratio = None,
            Clear::RelocatedFrom => record.relocated_from = None,
        }
    }

    if let Some(value) = patch.status {
        record.status = value;
    }
    if let Some(value) = patch.batch_id {
        record.batch_id = Some(value);
    }
    if let Some(value) = patch.task_id {
        record.task_id = Some(value);
    }
    if let Some(value) = patch.prompt {
        record.prompt = value;
    }
    if let Some(value) = patch.model {
        record.model = value;
    }
    if let Some(value) = patch.resolution {
        record.resolution = value;
    }
    if let Some(value) = patch.ratio {
        record.ratio = Some(value);
    }
    if let Some(value) = patch.duration {
        record.duration = value;
    }
    if let Some(value) = patch.voice {
        record.voice = value;
    }
    if let Some(value) = patch.images {
        record.images = value;
    }
    if let Some(value) = patch.files {
        record.files = value;
    }
    if let Some(value) = patch.relocated_from {
        record.relocated_from = Some(value);
    }
    if let Some(value) = patch.lost {
        record.lost = value;
    }
    if let Some(value) = patch.error {
        record.error = Some(value);
    }
    if let Some(value) = patch.attempt_count {
        record.attempt_count = value;
    }
    if let Some(value) = patch.upload_attempts {
        record.upload_attempts = value;
    }
    if let Some(value) = patch.download_attempts {
        record.download_attempts = value;
    }
    if let Some(value) = patch.timeout_count {
        record.timeout_count = value;
    }
    if let Some(value) = patch.busy_retries {
        record.busy_retries = value;
    }
    if let Some(value) = patch.gone_count {
        record.gone_count = value;
    }
    if let Some(value) = patch.ready_at {
        record.ready_at = value;
    }
    if let Some(value) = patch.submitted_at {
        record.submitted_at = Some(value);
    }
    if let Some(value) = patch.seq {
        record.seq = Some(value);
    }
    if let Some(value) = patch.snapshot {
        record.snapshot = Some(value);
    }
    if let Some(attempt) = patch.attempt {
        record.attempts.push(attempt);
    }

    if record.status != from {
        record.state_since_wall = clock.wall_ms();
        record.state_since_mono = Some(clock.mono_ms());
    }
    record.updated_at = clock.wall_ms();
}

/// 写入是否需要 fsync；`Change` 私有，这个判据也不导出。
///
/// 判据是"不可逆结果必须持久，中间态重算即可"：终态、进入 `Running`（花钱边界）、
/// `task_id` / `batch_id`（上游与批次已经存在）都要 fsync；`Pending` / `Submitting` /
/// `Timeout` / `DownloadFailed` 这些能重来的中间态不 fsync。
fn durable_for(change: &Change) -> bool {
    match change {
        // `write_locked` 拒绝非 Draft 的 Create，所以这条分支只可能是 draft：
        // draft 不是花钱边界 —— 丢了重新导入即可。
        Change::Create(_) => false,
        Change::Patch(patch) => {
            let status_irreversible = patch
                .status
                .is_some_and(|status| status == TaskStatus::Running || row(status).terminal);
            status_irreversible || patch.task_id.is_some() || patch.batch_id.is_some()
        }
    }
}

/// 身份水位：只有持锁的写者能分配 id / seq。启动时从 `BootIndex` 装入，删除不回退。
#[derive(Debug, Default)]
struct Watermark {
    taken_ids: HashSet<String>,
    next_seq: u32,
}

pub struct AppState {
    /// 私有：路径只能经本模块的 helper 拼，外部不许绕过写入口自己写 `logs/`。
    root: PathBuf,
    pub config: ConfigStore,
    pub snapshot: Snapshot,
    pub events: Events,
    pub log: LogSink,
    pub clock: Arc<dyn Clock>,
    /// 写锁与身份水位是同一把锁：持锁才能分配 id / seq，也才能落盘。
    write_lock: Mutex<Watermark>,
}

impl AppState {
    /// 只接收装载器过滤好的记录与启动水位；这里不再跑不变量、不再二次过滤。
    pub fn new(
        root: PathBuf,
        config: ConfigStore,
        events: Events,
        log: LogSink,
        clock: Arc<dyn Clock>,
        records: Vec<TaskRecord>,
        index: BootIndex,
    ) -> Self {
        let snapshot = Snapshot::default();
        snapshot.replace_all(records);

        Self {
            root,
            config,
            snapshot,
            events,
            log,
            clock,
            write_lock: Mutex::new(Watermark {
                taken_ids: index.taken_ids,
                // 删除不回退水位；重启时从幸存的 `logs/` 重算，被删记录的 seq 才自然释放。
                next_seq: index.max_seq.map_or(0, |max| max.saturating_add(1)),
            }),
        }
    }

    /// 新建一条待发任务：id / seq 在锁内分配，写成功后水位才推进。
    pub fn create_draft(&self, input: DraftInput) -> Result<TaskRecord, Problem> {
        let mut guard = self.lock();
        // 水位到顶时宁可拒绝：`saturating_add` 会把水位卡在同一个值，再分配就撞 seq。
        if guard.next_seq == u32::MAX {
            return Err(Problem::internal_at(self.clock.wall_ms(), "seq 已用尽"));
        }
        let record = self.draft_record(input, &guard.taken_ids, &HashSet::new(), guard.next_seq);
        let id = record.id.clone();
        let written = self
            .write_locked(
                &id,
                Change::Create(record),
                EmitMode::Changed,
                SnapshotMode::Update,
                None,
                SeqScope::Global,
            )?
            .ok_or_else(|| Problem::internal_at(self.clock.wall_ms(), "Create 未产生记录"))?;
        guard.taken_ids.insert(id);
        guard.next_seq = guard.next_seq.saturating_add(1);
        Ok(written)
    }

    /// 批量新建待发任务：seq 从水位连续分配，写成功的才推进；中途失败返回已写部分。
    pub fn create_drafts(
        &self,
        inputs: Vec<DraftInput>,
    ) -> Result<Vec<TaskRecord>, BulkWriteError> {
        let mut guard = self.lock();
        // 整批要占的 seq 必须能表达，否则最后一条会溢出并撞上前一条。
        if u64::from(guard.next_seq) + inputs.len() as u64 > u64::from(u32::MAX) {
            return Err(BulkWriteError {
                written: Vec::new(),
                problem: Problem::internal_at(self.clock.wall_ms(), "seq 已用尽"),
            });
        }
        let mut planned = Vec::with_capacity(inputs.len());
        let mut reserved = HashSet::new();
        for input in inputs {
            let seq = guard.next_seq.saturating_add(planned.len() as u32);
            let record = self.draft_record(input, &guard.taken_ids, &reserved, seq);
            reserved.insert(record.id.clone());
            planned.push(record);
        }

        self.write_batch_prechecked(&mut guard, planned)
    }

    /// 就地更新一条已有记录：命中快照就不读盘，未命中才回退 `load_one`。
    ///
    /// `Ok(None)` 表示 `expected_status` 与当前状态不符，什么都没写。
    pub fn patch(&self, id: &str, patch: RecordPatch) -> Result<Option<TaskRecord>, Problem> {
        if patch.status.is_some() && patch.expected_status.is_none() {
            return Err(Problem::internal_at(
                self.clock.wall_ms(),
                "状态迁移必须带 expected_status",
            ));
        }
        let _guard = self.lock();
        // 命中只复制这一条记录（不是整表），再交给写门校验并落盘。
        let cached = self.snapshot.get(id).map(|record| record.as_ref().clone());
        self.write_locked(
            id,
            Change::Patch(patch),
            EmitMode::Changed,
            SnapshotMode::Update,
            cached,
            SeqScope::Global,
        )
    }

    /// 重排待发：`ids` 必须恰好是当前全部 `Draft`，只置换它们自己的 `seq`。
    ///
    /// 号池 = 现有 draft 的 seq 升序；旧集合 = 新集合 ⇒ 彼此不撞、不碰 `Pending`、
    /// 不推进 `next_seq`（那是「新记录取号」）。见 plan §0.5。
    pub fn reorder_drafts(&self, ids: &[String]) -> Result<(), Problem> {
        let now = self.clock.wall_ms();
        let _guard = self.lock();

        let mut current: Vec<Arc<TaskRecord>> = self
            .snapshot
            .load()
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .cloned()
            .collect();
        current.sort_by_key(|record| {
            (
                record.seq.unwrap_or(u32::MAX),
                record.created_at,
                record.id.clone(),
            )
        });

        if current.len() != ids.len() {
            return Err(Problem::invalid_at(
                now,
                format!("待发共 {} 条，传了 {} 条", current.len(), ids.len()),
            ));
        }
        let existing: HashSet<&str> = current.iter().map(|record| record.id.as_str()).collect();
        let mut seen = HashSet::new();
        for id in ids {
            if !seen.insert(id.as_str()) || !existing.contains(id.as_str()) {
                return Err(Problem::invalid_at(
                    now,
                    format!("{id} 不是当前待发，或重复出现"),
                ));
            }
        }

        let slots: Vec<u32> = current.iter().filter_map(|record| record.seq).collect();
        if slots.len() != current.len() {
            return Err(Problem::internal_at(now, "待发记录缺少 seq"));
        }

        let by_id: HashMap<&str, &Arc<TaskRecord>> = current
            .iter()
            .map(|record| (record.id.as_str(), record))
            .collect();

        let mut written = Vec::new();
        for (id, seq) in ids.iter().zip(slots) {
            let record = by_id[id.as_str()];
            if record.seq == Some(seq) {
                continue;
            }
            match self.write_locked(
                id,
                Change::Patch(RecordPatch {
                    seq: Some(seq),
                    expected_status: Some(TaskStatus::Draft),
                    ..Default::default()
                }),
                EmitMode::Suppress,
                SnapshotMode::Skip,
                Some(record.as_ref().clone()),
                SeqScope::BatchChecked,
            ) {
                Ok(Some(record)) => written.push(record),
                Ok(None) => {}
                Err(problem) => {
                    self.finish_batch(&written);
                    return Err(problem);
                }
            }
        }
        self.finish_batch(&written);
        Ok(())
    }

    /// 复制一条待发：内容与素材相同，位置紧邻原条之后。
    ///
    /// 号池是连号整数、没有空隙（`reorder_drafts` 保持这个性质），所以「原地插入」=
    /// 从原条开始整体后移一位，副本占原条腾出的位。从队尾往前写，每条只 +1，
    /// 新位恒大于自己占着的旧位，途中不会撞上还没搬的邻居。
    pub fn copy_draft(&self, id: &str) -> Result<TaskRecord, Problem> {
        let now = self.clock.wall_ms();
        // 复制不推进 `next_seq`：副本用的是原条腾出的那个位。
        // 整段只在这一处拿锁 —— 同一把 Mutex 非重入，中途再 lock 会死锁。
        let mut guard = self.lock();

        let source = match self.snapshot.get(id) {
            Some(record) => record.as_ref().clone(),
            None => self.load_one(id)?,
        };
        if source.status != TaskStatus::Draft {
            return Err(Problem::invalid_at(now, "只有待发能复制"));
        }

        let mut drafts: Vec<Arc<TaskRecord>> = self
            .snapshot
            .load()
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .cloned()
            .collect();
        drafts.sort_by_key(|record| {
            (
                record.seq.unwrap_or(u32::MAX),
                record.created_at,
                record.id.clone(),
            )
        });

        let position = drafts
            .iter()
            .position(|record| record.id == id)
            .ok_or_else(|| Problem::internal_at(now, "原条不在待发里"))?;

        let source_seq = drafts[position]
            .seq
            .ok_or_else(|| Problem::internal_at(now, "待发记录缺少 seq"))?;
        let mut written = Vec::new();
        // 只搬队列里原条**之后**的那几条：它们各 +1 后队尾正好腾出一个位，
        // 这个位就是副本的落点（原条自己不动，否则副本会排到它前面）。
        for index in ((position + 1)..drafts.len()).rev() {
            let record = &drafts[index];
            let current = record
                .seq
                .ok_or_else(|| Problem::internal_at(now, "待发记录缺少 seq"))?;
            let seq = current.saturating_add(1);
            match self.write_locked(
                &record.id,
                Change::Patch(RecordPatch {
                    seq: Some(seq),
                    expected_status: Some(TaskStatus::Draft),
                    ..Default::default()
                }),
                EmitMode::Suppress,
                SnapshotMode::Skip,
                Some(record.as_ref().clone()),
                SeqScope::BatchChecked,
            ) {
                Ok(Some(record)) => written.push(record),
                Ok(None) => {}
                Err(problem) => {
                    self.finish_batch(&written);
                    return Err(problem);
                }
            }
        }

        // 副本插在**原条之后、原条后一位之前**：原条自己搬到 `source_seq + 1`，
        // 队尾那位搬到「自己 + 1」并腾出原条的位 —— 这个位正是副本的落点。
        let mut copy = source;
        copy.id = loop {
            let candidate = new_id(&guard.taken_ids);
            if !written.iter().any(|record| record.id == candidate) {
                break candidate;
            }
        };
        // 副本落在原条与「原条原来后面那条」之间：`source_seq + 1`（那条已经 +1 让开了）。
        copy.seq = Some(source_seq.saturating_add(1));
        copy.created_at = now;
        copy.updated_at = now;
        copy.state_since_wall = now;
        copy.state_since_mono = Some(self.clock.mono_ms());
        copy.attempts.clear();
        copy.attempt_count = 0;
        copy.upload_attempts = 0;
        copy.download_attempts = 0;
        copy.timeout_count = 0;
        copy.busy_retries = 0;
        copy.gone_count = 0;
        copy.files.clear();
        copy.error = None;
        copy.lost = false;
        copy.submitted_at = None;
        copy.task_id = None;
        copy.batch_id = None;
        copy.ready_at = 0;
        copy.relocated_from = None;
        copy.files_missing = false;

        let copy_id = copy.id.clone();
        let stored = match self.write_locked(
            &copy_id,
            Change::Create(copy),
            EmitMode::Suppress,
            SnapshotMode::Skip,
            None,
            SeqScope::BatchChecked,
        ) {
            Ok(Some(record)) => record,
            Ok(None) => {
                self.finish_batch(&written);
                return Err(Problem::internal_at(now, "复制未产生记录"));
            }
            Err(problem) => {
                self.finish_batch(&written);
                return Err(problem);
            }
        };

        guard.taken_ids.insert(copy_id);
        written.push(stored.clone());
        self.finish_batch(&written);
        Ok(stored)
    }

    /// 删除不回退 `next_seq`，也不从 `taken_ids` 移除：进程内 id / seq 不复用。
    pub fn delete(&self, id: &str) -> Result<(), Problem> {
        let _guard = self.lock();
        let now = self.clock.wall_ms();
        if !is_valid_id(id) {
            return Err(Problem::invalid_at(now, "id 非法"));
        }
        let path = long_path(&record_path(&self.root, id));
        if !path.exists() {
            return Err(Problem::not_found_at(now, "任务不存在"));
        }
        remove_file_durable(&path)
            .map_err(|error| Problem::storage_at(now, "删除任务失败", Some(error.to_string())))?;
        self.snapshot.remove(id);
        self.events.deleted(id);
        Ok(())
    }

    /// 锁中毒继续用内部值：一个 panic 的写者不该让后续写入永久失败。
    fn lock(&self) -> std::sync::MutexGuard<'_, Watermark> {
        self.write_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// 把输入补齐成一条完整 Draft；id 避开进程内已占用与批内已预留，seq 由调用方给。
    fn draft_record(
        &self,
        input: DraftInput,
        taken: &HashSet<String>,
        reserved: &HashSet<String>,
        seq: u32,
    ) -> TaskRecord {
        let id = loop {
            let candidate = new_id(taken);
            if !reserved.contains(&candidate) {
                break candidate;
            }
        };
        let now = self.clock.wall_ms();
        TaskRecord {
            schema_version: CURRENT_SCHEMA_VERSION,
            id,
            batch_id: None,
            task_id: None,
            status: TaskStatus::Draft,
            seq: Some(seq),
            prompt: input.prompt,
            model: input.model,
            resolution: input.resolution,
            ratio: input.ratio,
            duration: input.duration,
            voice: input.voice,
            images: input.images,
            files: Vec::new(),
            files_missing: false,
            relocated_from: None,
            lost: false,
            error: None,
            attempts: Vec::new(),
            attempt_count: 0,
            upload_attempts: 0,
            download_attempts: 0,
            timeout_count: 0,
            busy_retries: 0,
            gone_count: 0,
            ready_at: 0,
            snapshot: Some(input.snapshot),
            created_at: now,
            submitted_at: None,
            state_since_wall: now,
            state_since_mono: Some(self.clock.mono_ms()),
            updated_at: now,
        }
    }

    /// 批次写入：只做内存预检（id / seq 唯一、主体与不变量），一次目录都不读。
    fn write_batch_prechecked(
        &self,
        guard: &mut Watermark,
        records: Vec<TaskRecord>,
    ) -> Result<Vec<TaskRecord>, BulkWriteError> {
        let now = self.clock.wall_ms();
        let mut ids = HashSet::new();
        let mut seqs = HashSet::new();
        for record in &records {
            if !ids.insert(record.id.clone()) {
                return Err(BulkWriteError {
                    written: Vec::new(),
                    problem: Problem::invalid_at(now, "批次内 id 重复"),
                });
            }
            let Some(seq) = record.seq else {
                return Err(BulkWriteError {
                    written: Vec::new(),
                    problem: Problem::invalid_at(now, "draft 必须有 seq"),
                });
            };
            if !seqs.insert(seq) {
                return Err(BulkWriteError {
                    written: Vec::new(),
                    problem: Problem::invalid_at(now, "批次内 seq 重复"),
                });
            }
            if let Err(problem) = check_subjects(record, now) {
                return Err(BulkWriteError {
                    written: Vec::new(),
                    problem,
                });
            }
            if let Err(problem) = check_invariants(record, now) {
                return Err(BulkWriteError {
                    written: Vec::new(),
                    problem,
                });
            }
        }

        let mut written = Vec::new();
        for record in records {
            let id = record.id.clone();
            match self.write_locked(
                &id,
                Change::Create(record),
                EmitMode::Suppress,
                SnapshotMode::Skip,
                None,
                SeqScope::Global,
            ) {
                Ok(Some(record)) => {
                    guard.taken_ids.insert(id);
                    guard.next_seq = guard.next_seq.saturating_add(1);
                    written.push(record);
                }
                Ok(None) => {
                    self.finish_batch(&written);
                    return Err(BulkWriteError {
                        written,
                        problem: Problem::internal_at(now, "Create 未产生记录"),
                    });
                }
                Err(problem) => {
                    self.finish_batch(&written);
                    return Err(BulkWriteError { written, problem });
                }
            }
        }
        self.finish_batch(&written);
        Ok(written)
    }

    /// 整批只合并一次快照、只发一次 `BulkChanged`。
    fn finish_batch(&self, written: &[TaskRecord]) {
        if written.is_empty() {
            return;
        }
        self.snapshot.merge(written.to_vec());
        self.events.bulk_changed();
    }

    pub fn load_one(&self, id: &str) -> Result<TaskRecord, Problem> {
        #[cfg(test)]
        LOAD_ONE_CALLS.with(|count| count.set(count.get() + 1));
        let now = self.clock.wall_ms();
        if !is_valid_id(id) {
            return Err(Problem::invalid_at(now, "id 非法"));
        }
        let path = long_path(&record_path(&self.root, id));
        let text = std::fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Problem::not_found_at(now, "任务不存在")
            } else {
                Problem::storage_at(now, "读取任务失败", Some(error.to_string()))
            }
        })?;
        let record = parse_record(&text).map_err(|(reason, detail)| match reason {
            SkipReason::UnsupportedSchema => {
                Problem::invalid_at(now, format!("任务 schema 版本不支持: {detail}"))
            }
            SkipReason::UnknownField => {
                Problem::invalid_at(now, format!("任务 JSON 含未知字段: {detail}"))
            }
            _ => Problem::invalid_at(now, format!("任务 JSON 无效: {detail}")),
        })?;
        check_invariants(&record, now)?;
        Ok(record)
    }

    /// 运行期重读：只返回报告 —— 不改快照、不装入也不改写启动水位、不写日志。
    /// 要拿报告刷新界面由调用方决定；这里不许偷偷替换快照。
    pub fn load_all(&self) -> Result<LoadReport, Problem> {
        load_report(&self.root, self.clock.wall_ms())
    }

    /// 落盘的唯一实作。Create 的 id / seq 由水位保证，不查盘；Patch 自带 seq 时才查盘。
    fn write_locked(
        &self,
        id: &str,
        change: Change,
        emit: EmitMode,
        snapshot: SnapshotMode,
        cached: Option<TaskRecord>,
        seq_scope: SeqScope,
    ) -> Result<Option<TaskRecord>, Problem> {
        let now = self.clock.wall_ms();
        if !is_valid_id(id) {
            return Err(Problem::invalid_at(now, "id 非法"));
        }
        let durable = durable_for(&change);

        let record = match change {
            Change::Create(record) => {
                if record.status != TaskStatus::Draft {
                    return Err(Problem::invalid_at(now, "Create 只接受 Draft"));
                }
                if record.id != id {
                    return Err(Problem::internal_at(now, "id 不一致"));
                }
                if long_path(&record_path(&self.root, id)).exists() {
                    return Err(Problem::internal_at(now, "id 已存在"));
                }
                check_subjects(&record, now)?;
                check_invariants(&record, now)?;
                record
            }
            Change::Patch(patch) => {
                let sets_seq = patch.seq.is_some();
                let mut record = match cached {
                    Some(record) => record,
                    None => self.load_one(id)?,
                };
                if let Some(expected) = patch.expected_status {
                    if record.status != expected {
                        return Ok(None);
                    }
                }
                let from = record.status;
                apply(&mut record, patch, self.clock.as_ref());
                if sets_seq && seq_scope == SeqScope::Global {
                    let disk = self.disk_seqs()?;
                    if seq_taken(&disk, Some(id), record.seq.unwrap()) {
                        return Err(Problem::internal_at(now, "seq 已存在"));
                    }
                }
                if record.status != from && !can_transition(from, record.status) {
                    return Err(Problem::internal_at(
                        now,
                        format!("非法迁移：{from:?} → {:?}", record.status),
                    ));
                }
                check_subjects(&record, now)?;
                check_invariants(&record, now)?;
                record
            }
        };

        self.save_record(&record, durable)?;
        if snapshot == SnapshotMode::Update {
            self.snapshot.upsert(record.clone());
        }
        if emit == EmitMode::Changed {
            self.events.changed(&record);
        }
        Ok(Some(record))
    }

    fn disk_seqs(&self) -> Result<Vec<SeqEntry>, Problem> {
        let now = self.clock.wall_ms();
        let dir = long_path(&self.root.join("logs"));
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let entries = read_dir(&dir).map_err(|error| {
            Problem::storage_at(now, "读取 logs 目录失败", Some(error.to_string()))
        })?;
        let mut result = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                Problem::storage_at(now, "读取日志目录项失败", Some(error.to_string()))
            })?;
            let path = long_path(&entry.path());
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(index) = serde_json::from_str::<SeqEntry>(&text) else {
                continue;
            };
            result.push(index);
        }
        Ok(result)
    }

    fn save_record(&self, record: &TaskRecord, durable: bool) -> Result<(), Problem> {
        let now = self.clock.wall_ms();
        let bytes = serde_json::to_vec(record)
            .map_err(|error| Problem::invalid_at(now, format!("记录序列化失败: {error}")))?;
        let path = long_path(&record_path(&self.root, &record.id));
        let result = if durable {
            write_atomic_durable(&path, &bytes)
        } else {
            write_atomic(&path, &bytes)
        };
        result.map_err(|error| Problem::storage_at(now, "写入任务失败", Some(error.to_string())))
    }
}

fn seq_taken(records: &[SeqEntry], except_id: Option<&str>, seq: u32) -> bool {
    records
        .iter()
        .any(|record| record.seq == Some(seq) && Some(record.id.as_str()) != except_id)
}

fn check_subjects(record: &TaskRecord, now: u64) -> Result<(), Problem> {
    fn check(problem: &Problem, id: &str, now: u64) -> Result<(), Problem> {
        match &problem.subject {
            None => Ok(()),
            Some(crate::domain::problem::Subject::Task(subject_id)) if subject_id == id => Ok(()),
            Some(_) => Err(Problem::internal_at(
                now,
                "记录里的 Problem.subject 必须是 None 或当前 task id",
            )),
        }
    }

    if let Some(problem) = &record.error {
        check(problem, &record.id, now)?;
    }
    for attempt in &record.attempts {
        if let Some(problem) = &attempt.error {
            check(problem, &record.id, now)?;
        }
    }
    Ok(())
}

fn record_path(root: &Path, id: &str) -> PathBuf {
    root.join("logs").join(format!("{id}.json"))
}

/// 读 `logs/` 目录的唯一 helper；测试用它证明创建路径不扫盘。
fn read_dir(dir: &Path) -> std::io::Result<std::fs::ReadDir> {
    #[cfg(test)]
    READ_DIR_CALLS.with(|count| count.set(count.get() + 1));
    std::fs::read_dir(dir)
}

#[cfg(test)]
std::thread_local! {
    static READ_DIR_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn read_dir_calls() -> usize {
    READ_DIR_CALLS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn reset_read_dir_calls() {
    READ_DIR_CALLS.with(|count| count.set(0));
}

#[cfg(test)]
std::thread_local! {
    /// 与 `FailMode` 同性质：只为证明 Patch 命中快照时没有读盘。
    static LOAD_ONE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn load_one_calls() -> usize {
    LOAD_ONE_CALLS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn reset_load_one_calls() {
    LOAD_ONE_CALLS.with(|count| count.set(0));
}

/// 一条被跳过的记录。诊断的唯一形状：文件留在原地，不补默认、不重写。
#[derive(Debug, Clone)]
pub struct SkippedRecord {
    /// 从文件名取；文件名不是合法 id 时为 None。
    pub id: Option<String>,
    pub path: PathBuf,
    pub reason: SkipReason,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    ReadFailed,
    ParseFailed,
    UnknownField,
    UnsupportedSchema,
    Invariant,
}

impl SkipReason {
    /// 日志事件名，只落在既有白名单里，不新增字段。
    fn event(self) -> &'static str {
        match self {
            Self::ReadFailed => "read_failed",
            Self::ParseFailed | Self::UnknownField | Self::UnsupportedSchema => "parse_failed",
            Self::Invariant => "invariant",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::ReadFailed => "read_failed",
            Self::ParseFailed => "parse_failed",
            Self::UnknownField => "unknown_field",
            Self::UnsupportedSchema => "unsupported_schema",
            Self::Invariant => "invariant",
        }
    }
}

/// 一次装载的结论：好记录 + 跳过清单。启动与运行期重读共用这一个形状。
#[derive(Debug, Default)]
pub struct LoadReport {
    pub records: Vec<TaskRecord>,
    pub skipped: Vec<SkippedRecord>,
}

/// 启动水位：只由 `load_boot` 产出并装入 `AppState`；运行期重读不携带、不改写它。
#[derive(Debug, Default)]
pub struct BootIndex {
    /// 不做 `is_valid_id` 之外的存在性判断：坏 JSON 的合法文件名也占位。
    pub taken_ids: HashSet<String>,
    pub max_seq: Option<u32>,
}

pub struct BootLoad {
    pub report: LoadReport,
    pub index: BootIndex,
}

/// 启动装载：好记录、跳过清单、水位由同一次目录遍历产出。只出报告，不写日志。
pub(crate) fn load_boot(root: &Path, now: u64) -> Result<BootLoad, Problem> {
    let (report, index) = scan_logs(root, now)?;
    Ok(BootLoad { report, index })
}

/// 运行期重读：只给 `AppState::load_all` 用，不产出也不改写水位、不写日志。
fn load_report(root: &Path, now: u64) -> Result<LoadReport, Problem> {
    Ok(scan_logs(root, now)?.0)
}

/// 唯一过滤点：读路径与 `load_one` 共用 `parse_record`，这里只把失败收成 `SkippedRecord`。
fn scan_logs(root: &Path, now: u64) -> Result<(LoadReport, BootIndex), Problem> {
    let dir = long_path(&root.join("logs"));
    let mut report = LoadReport::default();
    let mut index = BootIndex::default();
    if !dir.exists() {
        return Ok((report, index));
    }

    let entries = read_dir(&dir)
        .map_err(|error| Problem::storage_at(now, "读取 logs 目录失败", Some(error.to_string())))?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            Problem::storage_at(now, "读取日志目录项失败", Some(error.to_string()))
        })?;
        let path = long_path(&entry.path());
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let id = file_id(&path);
        if let Some(id) = &id {
            index.taken_ids.insert(id.clone());
        }

        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                report.skipped.push(SkippedRecord {
                    id,
                    path,
                    reason: SkipReason::ReadFailed,
                    detail: error.to_string(),
                });
                continue;
            }
        };
        let record = match parse_record(&text) {
            Ok(record) => record,
            Err((reason, detail)) => {
                report.skipped.push(SkippedRecord {
                    id,
                    path,
                    reason,
                    detail,
                });
                continue;
            }
        };
        // 解析得出 seq 就抬水位；即使随后不变量失败，这个 seq 也已被占用。
        if let Some(seq) = record.seq {
            index.max_seq = Some(index.max_seq.map_or(seq, |max| max.max(seq)));
        }
        match check_invariants(&record, now) {
            Ok(()) => report.records.push(record),
            Err(problem) => report.skipped.push(SkippedRecord {
                id,
                path,
                reason: SkipReason::Invariant,
                detail: problem.message,
            }),
        }
    }

    sort_records(&mut report.records);
    Ok((report, index))
}

/// 启动处把跳过清单逐条写进 `run.log`；装载器只出报告，重读不重复写。
pub fn log_skipped(log: &LogSink, skipped: &[SkippedRecord]) {
    for record in skipped {
        let code = record.id.as_deref().unwrap_or("");
        match record.reason {
            SkipReason::Invariant => {
                log.line(Level::Warn, code, "invariant", &[("msg", &record.detail)])
            }
            reason => {
                let detail = format!("{}: {}", reason.as_str(), record.detail);
                log.line(Level::Warn, code, reason.event(), &[("detail", &detail)]);
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionProbe {
    schema_version: Option<u32>,
}

/// 唯一解析入口：探针先读版本，不支持的范围在严格解析之前就被拒。
fn parse_record(text: &str) -> Result<TaskRecord, (SkipReason, String)> {
    let probe: VersionProbe =
        serde_json::from_str(text).map_err(|error| (SkipReason::ParseFailed, error.to_string()))?;
    let version = probe.schema_version.unwrap_or(CURRENT_SCHEMA_VERSION);
    // 0 不是任何已发布的版本；允许它落进 v1 严格解析等于把坏版本号洗成合法记录。
    if version == 0 || version > CURRENT_SCHEMA_VERSION {
        return Err((
            SkipReason::UnsupportedSchema,
            format!("schemaVersion {version} 不在支持范围 1..={CURRENT_SCHEMA_VERSION}"),
        ));
    }
    serde_json::from_str(text).map_err(|error| {
        let detail = error.to_string();
        // serde_json 不区分“未知字段”和“缺字段”（同为 Data 类），只能看固定文案。
        let reason = if detail.contains("unknown field") {
            SkipReason::UnknownField
        } else {
            SkipReason::ParseFailed
        };
        (reason, detail)
    })
}

/// 文件名就是记录 id；坏 JSON 也能从文件名拿到日志短码。
fn file_id(path: &Path) -> Option<String> {
    path.file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| is_valid_id(value))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use crate::adapters::clock::FakeClock;
    use crate::adapters::fs::{FailMode, clear_fail_mode, set_fail_mode};
    use crate::adapters::log::LogSink;
    use crate::adapters::test_support::TempDir;
    use crate::app::config::ConfigStore;
    use crate::app::events::{Event, EventSink, Events};
    use crate::domain::problem::{Problem, ProblemKind, Subject};
    use crate::domain::record::{FileEntry, TaskSnapshot};

    use super::*;

    struct RecordingSink(Arc<Mutex<Vec<Event>>>);

    impl EventSink for RecordingSink {
        fn send(&self, event: Event) {
            self.0.lock().unwrap().push(event);
        }
    }

    struct Harness {
        _dir: TempDir,
        state: Arc<AppState>,
        events: Arc<Mutex<Vec<Event>>>,
    }

    fn snapshot() -> TaskSnapshot {
        TaskSnapshot {
            task_timeout_min: 20,
            max_timeouts: 3,
            poll_interval_sec: 10,
            max_attempts: 3,
            max_busy_retries: 1000,
            download_retries: 3,
            concurrency: 2,
            taken_at: 1,
        }
    }

    fn draft(id: &str) -> TaskRecord {
        TaskRecord {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: id.into(),
            batch_id: None,
            task_id: None,
            status: TaskStatus::Draft,
            seq: Some(0),
            prompt: "测试".into(),
            model: "GEMINI_OMNI_FLASH_1_1".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: vec![],
            files: vec![],
            files_missing: false,
            relocated_from: None,
            lost: false,
            error: None,
            attempts: vec![],
            attempt_count: 0,
            upload_attempts: 0,
            download_attempts: 0,
            timeout_count: 0,
            busy_retries: 0,
            gone_count: 0,
            ready_at: 0,
            snapshot: Some(snapshot()),
            created_at: 10,
            submitted_at: None,
            state_since_wall: 10,
            state_since_mono: Some(10),
            updated_at: 10,
        }
    }

    fn transient_problem() -> Problem {
        Problem {
            kind: ProblemKind::Invalid,
            message: "待发顺序无效".into(),
            detail: None,
            retryable: false,
            field: None,
            allowed: vec![],
            alternatives: vec![],
            subject: Some(Subject::DraftOrder(3)),
            at: 1,
        }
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
            snapshot: snapshot(),
        }
    }

    /// 真实启动路径：先装载 `logs/`，再用水位重建 `AppState`。
    fn boot_state(dir: &Path) -> (Arc<AppState>, Arc<Mutex<Vec<Event>>>) {
        let log = LogSink::new(dir.join("logs/run.log"));
        let BootLoad { report, index } = load_boot(dir, 1_000).unwrap();
        log_skipped(&log, &report.skipped);
        let events = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(AppState::new(
            dir.to_path_buf(),
            ConfigStore::load(dir).unwrap(),
            Events::new(Arc::new(RecordingSink(events.clone()))),
            log,
            Arc::new(FakeClock::new(1_000, 2_000)),
            report.records,
            index,
        ));
        reset_read_dir_calls();
        (state, events)
    }

    fn harness_at(dir: TempDir) -> Harness {
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let (state, events) = boot_state(dir.path());
        Harness {
            _dir: dir,
            state,
            events,
        }
    }

    fn harness() -> Harness {
        harness_at(TempDir::new("records"))
    }

    /// 读水位：与写者共用同一把锁，读到的是某一刻的一致快照。
    fn watermark(h: &Harness) -> (HashSet<String>, u32) {
        let guard = h.state.lock();
        (guard.taken_ids.clone(), guard.next_seq)
    }

    fn snapshot_json(h: &Harness) -> serde_json::Value {
        serde_json::to_value(&*h.state.snapshot.load()).unwrap()
    }

    fn snapshot_monos(h: &Harness) -> Vec<Option<u64>> {
        h.state
            .snapshot
            .load()
            .iter()
            .map(|record| record.state_since_mono)
            .collect()
    }

    #[test]
    fn create_draft_round_trips() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        let loaded = h.state.load_one(&record.id).unwrap();

        assert_eq!(record.id, loaded.id);
        assert_eq!(loaded.status, TaskStatus::Draft);
        assert_eq!(loaded.seq, Some(0));
        assert!(
            h.events
                .lock()
                .unwrap()
                .iter()
                .any(|event| matches!(event, Event::Changed { .. })),
            "创建成功后应发一次 Changed"
        );
        assert!(loaded.snapshot.is_some());
        assert!(loaded.state_since_mono.is_none());
        assert!(record_path(&h.state.root, &record.id).exists());
    }

    #[test]
    fn create_draft_allocates_valid_id_and_seq() {
        let h = harness();
        let (taken_before, next_before) = watermark(&h);
        assert_eq!(next_before, 0);

        let record = h.state.create_draft(input()).unwrap();

        assert!(is_valid_id(&record.id), "id 不合规: {}", record.id);
        assert!(
            !taken_before.contains(&record.id),
            "新 id 不得是启动时已占用的 id"
        );
        assert!(watermark(&h).0.contains(&record.id), "创建后 id 必须占位");
        assert_eq!(record.seq, Some(0), "seq 应等于启动水位");
        assert_eq!(watermark(&h).1, 1);
    }

    #[test]
    fn create_draft_uses_startup_seq_watermark() {
        let dir = TempDir::new("records-watermark");
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let mut existing = draft("a3f9c1e2");
        existing.seq = Some(5);
        write_value(
            &dir.path().join("logs/a3f9c1e2.json"),
            &serde_json::to_value(&existing).unwrap(),
        );

        let h = harness_at(dir);
        assert_eq!(watermark(&h).1, 6);

        let calls_before = read_dir_calls();
        let record = h.state.create_draft(input()).unwrap();

        assert_eq!(record.seq, Some(6), "seq 应接着启动算出的 max_seq + 1");
        assert_eq!(
            read_dir_calls(),
            calls_before,
            "创建路径不得读 logs/ 目录，否则省下的扫盘会被原样加回来"
        );
    }

    #[test]
    fn patch_clear_clears_fields() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        let patch = RecordPatch {
            status: Some(TaskStatus::Pending),
            expected_status: Some(TaskStatus::Draft),
            snapshot: Some(snapshot()),
            clear: vec![
                Clear::TaskId,
                Clear::Files,
                Clear::Seq,
                Clear::Error,
                Clear::Ratio,
                Clear::RelocatedFrom,
            ],
            ..Default::default()
        };
        let record = h
            .state
            .patch(&record.id, patch)
            .unwrap()
            .expect("Draft → Pending 应命中");

        assert_eq!(record.status, TaskStatus::Pending);
        assert!(record.task_id.is_none());
        assert!(record.seq.is_none());
        assert!(record.ratio.is_none());
        assert!(record.error.is_none());
        assert!(record.files.is_empty());
    }

    #[test]
    fn patch_requires_expected_status_for_transition() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        let path = record_path(&h.state.root, &record.id);
        let bytes = fs::read(&path).unwrap();

        let result = h.state.patch(
            &record.id,
            RecordPatch {
                status: Some(TaskStatus::Pending),
                ..Default::default()
            },
        );

        assert!(result.is_err(), "状态迁移没带 expected_status 必须拒绝");
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn patch_cas_miss_writes_nothing() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        let path = record_path(&h.state.root, &record.id);
        let bytes = fs::read(&path).unwrap();
        let events_before = h.events.lock().unwrap().len();

        let missed = h
            .state
            .patch(
                &record.id,
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Running),
                    ..Default::default()
                },
            )
            .unwrap();

        assert!(missed.is_none(), "前置状态不符应返回 None");
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(h.events.lock().unwrap().len(), events_before);

        let hit = h
            .state
            .patch(
                &record.id,
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Draft),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(hit.is_some(), "前置状态相符应写入");
    }

    #[test]
    fn write_rejects_illegal_transition() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        let path = record_path(&h.state.root, &record.id);
        let bytes = fs::read(&path).unwrap();
        let snapshot_before = snapshot_json(&h);
        let monos_before = snapshot_monos(&h);
        let events = h.events.lock().unwrap().len();

        let patch = RecordPatch {
            status: Some(TaskStatus::Done),
            expected_status: Some(TaskStatus::Draft),
            ..Default::default()
        };
        assert!(h.state.patch(&record.id, patch).is_err());

        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(snapshot_json(&h), snapshot_before);
        assert_eq!(snapshot_monos(&h), monos_before);
        assert_eq!(h.events.lock().unwrap().len(), events);
    }

    #[test]
    fn write_failed_emits_nothing() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        let path = record_path(&h.state.root, &record.id);
        let bytes = fs::read(&path).unwrap();
        let snapshot_before = snapshot_json(&h);
        let monos_before = snapshot_monos(&h);
        let events_before = h.events.lock().unwrap().len();

        assert!(
            h.state
                .patch(
                    &record.id,
                    RecordPatch {
                        status: Some(TaskStatus::Done),
                        expected_status: Some(TaskStatus::Draft),
                        ..Default::default()
                    },
                )
                .is_err()
        );
        assert_eq!(h.events.lock().unwrap().len(), events_before);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(snapshot_json(&h), snapshot_before);
        assert_eq!(snapshot_monos(&h), monos_before);

        let patch = RecordPatch {
            status: Some(TaskStatus::Pending),
            expected_status: Some(TaskStatus::Draft),
            snapshot: Some(snapshot()),
            clear: vec![Clear::Seq],
            ..Default::default()
        };
        set_fail_mode(FailMode::BeforeRename);
        let result = h.state.patch(&record.id, patch);
        clear_fail_mode();

        assert!(result.is_err());
        assert_eq!(h.events.lock().unwrap().len(), events_before);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(snapshot_json(&h), snapshot_before);
        assert_eq!(snapshot_monos(&h), monos_before);

        let h = harness();
        set_fail_mode(FailMode::FailAfterWrites(1));
        let error = h.state.create_drafts(vec![input(), input()]).unwrap_err();
        clear_fail_mode();

        assert_eq!(error.written.len(), 1);
        let events = h.events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::BulkChanged))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Changed { .. }))
                .count(),
            0
        );
    }

    #[test]
    fn delete_rejects_invalid_id() {
        let h = harness();
        assert!(h.state.delete("../x").is_err());
    }

    #[test]
    fn write_uses_checked_load_one() {
        let h = harness();
        let mut invalid = draft("a3f9c1e2");
        invalid.seq = None;
        fs::write(
            record_path(&h.state.root, "a3f9c1e2"),
            serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();

        assert!(h.state.load_one("a3f9c1e2").is_err());
        assert!(
            h.state
                .patch(
                    "a3f9c1e2",
                    RecordPatch {
                        prompt: Some("新".into()),
                        ..Default::default()
                    },
                )
                .is_err()
        );
    }

    #[test]
    fn write_rejects_inconsistent_record() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        let path = record_path(&h.state.root, &record.id);
        let bytes = fs::read(&path).unwrap();
        let events_before = h.events.lock().unwrap().len();

        // attempt_count 涨到 2，但 attempts 仍为空：记录自洽失败。
        let result = h.state.patch(
            &record.id,
            RecordPatch {
                attempt_count: Some(2),
                ..Default::default()
            },
        );

        let error = result.unwrap_err();
        assert!(error.message.contains("attempt_count"), "{}", error.message);
        assert_eq!(fs::read(&path).unwrap(), bytes, "自洽失败不得改文件");
        assert!(
            h.state
                .snapshot
                .load()
                .iter()
                .all(|record| record.attempt_count == 0),
            "自洽失败不得改快照"
        );
        assert_eq!(
            h.events.lock().unwrap().len(),
            events_before,
            "自洽失败不得发事件"
        );
    }

    #[test]
    fn load_all_reports_inconsistent_record() {
        let dir = logs_dir("records-inconsistent");
        let mut value = serde_json::to_value(draft("a3f9c1e2")).unwrap();
        value["attemptCount"] = serde_json::json!(2);
        write_value(&dir.path().join("logs/a3f9c1e2.json"), &value);

        let report = load_report(dir.path(), 1_000).unwrap();

        assert!(report.records.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].reason, SkipReason::Invariant);
        assert!(
            report.skipped[0].detail.contains("attempt_count"),
            "跳过原因应指向不变量字段，实际: {}",
            report.skipped[0].detail
        );
    }

    #[test]
    fn write_rejects_transient_subject() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();

        let result = h.state.patch(
            &record.id,
            RecordPatch {
                error: Some(transient_problem()),
                ..Default::default()
            },
        );

        assert!(result.is_err(), "Problem.subject 是 DraftOrder 时不得落盘");
    }

    #[test]
    fn retry_patch_is_atomic_and_clears_task_id() {
        let h = harness();
        let id = h.state.create_draft(input()).unwrap().id;
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Draft),
                    snapshot: Some(snapshot()),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Draft → Pending 应命中");
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    expected_status: Some(TaskStatus::Pending),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Pending → Submitting 应命中");
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Failed),
                    expected_status: Some(TaskStatus::Submitting),
                    task_id: Some("2127604932748652544".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Submitting → Failed 应命中");
        let record = h
            .state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Failed),
                    clear: vec![Clear::TaskId, Clear::Files, Clear::Error],
                    attempt_count: Some(0),
                    upload_attempts: Some(0),
                    timeout_count: Some(0),
                    busy_retries: Some(0),
                    ready_at: Some(0),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Failed → Pending 应命中");

        assert_eq!(record.status, TaskStatus::Pending);
        assert!(record.task_id.is_none());
    }

    #[test]
    fn same_status_patch_does_not_reset_state_since() {
        let h = harness();
        let before = h.state.create_draft(input()).unwrap();
        let record = h
            .state
            .patch(
                &before.id,
                RecordPatch {
                    prompt: Some("新".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("无条件改提示词应命中");
        assert_eq!(record.state_since_wall, before.state_since_wall);
        // 命中快照后 patch 不再读盘，进程内单调钟起点必须原样保留；
        // 之前断言 None 是"每次都从磁盘读回"的副作用，不是契约。
        assert_eq!(record.state_since_mono, before.state_since_mono);
        assert!(record.state_since_mono.is_some());
    }

    #[test]
    fn load_all_is_sorted_by_created_at_then_id() {
        let h = harness();
        // 直接落盘三条不同 created_at 的记录，验读路径的排序，不经过创建入口。
        let mut third = draft("c3f9c1e2");
        third.created_at = 3;
        third.seq = Some(2);
        let mut first = draft("a3f9c1e2");
        first.created_at = 1;
        first.seq = Some(0);
        let mut second = draft("b7d21f04");
        second.created_at = 2;
        second.seq = Some(1);
        for record in [third, first, second] {
            fs::write(
                record_path(&h.state.root, &record.id),
                serde_json::to_vec(&record).unwrap(),
            )
            .unwrap();
        }

        let ids: Vec<_> = h
            .state
            .load_all()
            .unwrap()
            .records
            .iter()
            .map(|r| r.id.clone())
            .collect();
        assert_eq!(ids, vec!["a3f9c1e2", "b7d21f04", "c3f9c1e2"]);
    }

    #[test]
    fn load_all_preserves_batch_import_order_by_seq() {
        let h = harness();
        let written = h.state.create_drafts(vec![input(), input()]).unwrap();
        assert_eq!(written[0].seq, Some(0));
        assert_eq!(written[1].seq, Some(1));

        let records = h.state.load_all().unwrap().records;
        assert_eq!(records[0].id, written[0].id);
        assert_eq!(records[1].id, written[1].id);
    }

    #[test]
    fn load_one_rejects_invariant_violation() {
        let h = harness();
        let mut invalid = draft("a3f9c1e2");
        invalid.seq = None;
        fs::write(
            record_path(&h.state.root, "a3f9c1e2"),
            serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();

        assert!(h.state.load_one("a3f9c1e2").is_err());
        assert!(h.state.load_all().unwrap().records.is_empty());
    }

    fn logs_dir(name: &str) -> TempDir {
        let dir = TempDir::new(name);
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        dir
    }

    fn write_value(path: &Path, value: &serde_json::Value) -> Vec<u8> {
        let bytes = serde_json::to_vec(value).unwrap();
        fs::write(path, &bytes).unwrap();
        bytes
    }

    #[test]
    fn record_future_schema_version_is_skipped_before_strict_parse() {
        let dir = logs_dir("records-future-schema");
        let mut value = serde_json::to_value(draft("a3f9c1e2")).unwrap();
        value["schemaVersion"] = serde_json::json!(CURRENT_SCHEMA_VERSION + 1);
        // 这条未来记录还带未知字段：若先走 v1 严格解析，会报 unknown_field 而不是版本。
        value["surprise"] = serde_json::json!(true);
        write_value(&dir.path().join("logs/a3f9c1e2.json"), &value);

        let boot = load_boot(dir.path(), 1_000).unwrap();

        assert!(boot.report.records.is_empty());
        assert_eq!(boot.report.skipped.len(), 1);
        assert_eq!(boot.report.skipped[0].reason, SkipReason::UnsupportedSchema);
        assert!(
            boot.report.skipped[0].detail.contains("schemaVersion"),
            "跳过原因应带版本，实际: {}",
            boot.report.skipped[0].detail
        );
    }

    #[test]
    fn record_schema_version_zero_is_skipped() {
        let dir = logs_dir("records-schema-zero");
        let mut value = serde_json::to_value(draft("a3f9c1e2")).unwrap();
        value["schemaVersion"] = serde_json::json!(0);
        write_value(&dir.path().join("logs/a3f9c1e2.json"), &value);

        let report = load_report(dir.path(), 1_000).unwrap();

        assert!(
            report.records.is_empty(),
            "schemaVersion 0 不是已发布版本，不得被当成 v1 收下"
        );
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].reason, SkipReason::UnsupportedSchema);
    }

    #[test]
    fn runtime_load_reports_without_logging() {
        let h = harness();
        fs::write(record_path(&h.state.root, "a3f9c1e2"), b"{not json").unwrap();

        let report = h.state.load_all().unwrap();

        assert_eq!(report.skipped.len(), 1);
        let log_path = h.state.root.join("logs/run.log");
        let text = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(
            text.is_empty(),
            "运行期重读只返回报告，不得重复写日志，实际: {text}"
        );
    }

    #[test]
    fn record_v1_unknown_field_is_skipped() {
        let dir = logs_dir("records-unknown-field");
        let mut value = serde_json::to_value(draft("a3f9c1e2")).unwrap();
        value["surprise"] = serde_json::json!(true);
        write_value(&dir.path().join("logs/a3f9c1e2.json"), &value);

        let report = load_report(dir.path(), 1_000).unwrap();

        assert!(report.records.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].reason, SkipReason::UnknownField);
        assert!(
            report.skipped[0].detail.contains("surprise"),
            "跳过原因应带字段名，实际: {}",
            report.skipped[0].detail
        );
    }

    #[test]
    fn record_v1_nested_unknown_field_is_skipped() {
        let base = serde_json::to_value(draft("a3f9c1e2")).unwrap();
        assert!(
            parse_record(&base.to_string()).is_ok(),
            "基准记录必须能解析，否则这条测试证明不了嵌套严格"
        );

        let cases = [
            (
                "spec",
                serde_json::json!([{
                    "source": { "type": "url", "url": "https://example.com/x.png" },
                    "kind": "image",
                    "sizeAtAdmit": null,
                    "surprise": true
                }]),
            ),
            (
                "source",
                serde_json::json!([{
                    "source": { "type": "url", "url": "https://example.com/x.png", "surprise": true },
                    "kind": "image",
                    "sizeAtAdmit": null
                }]),
            ),
            (
                "fileEntry",
                serde_json::json!([{ "path": "p", "name": "n", "bytes": 1, "surprise": true }]),
            ),
            (
                "attempt",
                serde_json::json!([{
                    "at": 1,
                    "taskId": null,
                    "status": "accepted",
                    "error": null,
                    "points": 1,
                    "surprise": true
                }]),
            ),
            (
                "snapshot",
                serde_json::json!({
                    "taskTimeoutMin": 20,
                    "maxTimeouts": 3,
                    "pollIntervalSec": 10,
                    "maxAttempts": 3,
                    "maxBusyRetries": 1000,
                    "downloadRetries": 3,
                    "concurrency": 2,
                    "takenAt": 1,
                    "surprise": true
                }),
            ),
            (
                "problem",
                serde_json::json!({
                    "kind": "invalid",
                    "message": "x",
                    "detail": null,
                    "retryable": false,
                    "field": null,
                    "allowed": [],
                    "alternatives": [],
                    "subject": null,
                    "at": 1,
                    "surprise": true
                }),
            ),
        ];

        for (label, nested) in cases {
            let mut value = serde_json::to_value(draft("a3f9c1e2")).unwrap();
            let field = match label {
                "spec" | "source" => "images",
                "fileEntry" => "files",
                "attempt" => "attempts",
                "snapshot" => "snapshot",
                "problem" => "error",
                other => panic!("未知用例: {other}"),
            };
            value[field] = nested;

            let (reason, detail) = parse_record(&value.to_string()).unwrap_err();
            assert_eq!(
                reason,
                SkipReason::UnknownField,
                "{label} 的嵌套未知字段应报 unknown_field，实际: {detail}"
            );
        }
    }

    #[test]
    fn load_report_lists_missing_field_record() {
        let dir = logs_dir("records-missing-field");
        let mut value = serde_json::to_value(draft("a3f9c1e2")).unwrap();
        value.as_object_mut().unwrap().remove("prompt");
        let path = dir.path().join("logs/a3f9c1e2.json");
        write_value(&path, &value);

        let report = load_report(dir.path(), 1_000).unwrap();

        assert!(report.records.is_empty());
        assert_eq!(report.skipped.len(), 1);
        let skipped = &report.skipped[0];
        assert_eq!(skipped.id.as_deref(), Some("a3f9c1e2"));
        assert_eq!(skipped.path, path);
        assert_eq!(skipped.reason, SkipReason::ParseFailed);
        assert!(
            skipped.detail.contains("prompt"),
            "跳过原因应指向缺失字段，实际: {}",
            skipped.detail
        );
    }

    #[test]
    fn load_report_preserves_skipped_file() {
        let dir = logs_dir("records-preserve-skipped");
        let mut value = serde_json::to_value(draft("a3f9c1e2")).unwrap();
        value["surprise"] = serde_json::json!(true);
        let path = dir.path().join("logs/a3f9c1e2.json");
        let bytes = write_value(&path, &value);

        let report = load_report(dir.path(), 1_000).unwrap();

        assert_eq!(report.skipped.len(), 1);
        assert!(path.exists(), "被跳过的文件必须留在原路径");
        assert_eq!(
            fs::read(&path).unwrap(),
            bytes,
            "跳过时不得补默认或重写文件"
        );
    }

    #[test]
    fn boot_index_includes_ids_and_max_seq() {
        let dir = logs_dir("records-boot-index");
        let mut existing = draft("a3f9c1e2");
        existing.seq = Some(5);
        write_value(
            &dir.path().join("logs/a3f9c1e2.json"),
            &serde_json::to_value(&existing).unwrap(),
        );
        // 坏 JSON 但文件名合法：id 仍占位。
        fs::write(dir.path().join("logs/d4d4d4d4.json"), b"{not json").unwrap();

        let boot = load_boot(dir.path(), 1_000).unwrap();

        assert_eq!(boot.report.records.len(), 1);
        assert_eq!(boot.report.skipped.len(), 1);
        assert!(boot.index.taken_ids.contains("a3f9c1e2"));
        assert!(
            boot.index.taken_ids.contains("d4d4d4d4"),
            "坏 JSON 的合法文件名也必须占位: {:?}",
            boot.index.taken_ids
        );
        assert_eq!(boot.index.max_seq, Some(5));
    }

    #[test]
    fn record_without_snapshot_is_rejected() {
        let h = harness();
        let mut invalid = draft("a3f9c1e2");
        invalid.snapshot = None;
        fs::write(
            record_path(&h.state.root, "a3f9c1e2"),
            serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();

        assert!(h.state.load_one("a3f9c1e2").is_err());
    }

    #[test]
    fn create_drafts_allocates_ids_and_seqs_in_order() {
        let h = harness();
        let calls_before = read_dir_calls();

        let written = h
            .state
            .create_drafts(vec![input(), input(), input()])
            .unwrap();

        let mut ids = HashSet::new();
        for (index, record) in written.iter().enumerate() {
            assert!(is_valid_id(&record.id), "id 不合规: {}", record.id);
            assert!(ids.insert(record.id.clone()), "批内 id 重复");
            assert_eq!(record.seq, Some(index as u32), "seq 应按输入顺序递增");
        }
        assert_eq!(watermark(&h).1, 3);
        assert_eq!(read_dir_calls(), calls_before, "批量创建不得读 logs/ 目录");
    }

    #[test]
    fn concurrent_create_drafts_get_unique_seqs() {
        let h = harness();
        let mut handles = Vec::new();
        for _ in 0..2 {
            let state = Arc::clone(&h.state);
            handles.push(thread::spawn(move || {
                state.create_drafts(vec![input(), input(), input()])
            }));
        }
        let mut all = Vec::new();
        for handle in handles {
            all.extend(handle.join().unwrap().unwrap());
        }

        let seqs: HashSet<_> = all.iter().filter_map(|record| record.seq).collect();
        assert_eq!(seqs.len(), 6, "并发创建不得拿到同一个 seq");
        let files = fs::read_dir(h.state.root.join("logs"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().and_then(|v| v.to_str()) == Some("json"))
            .count();
        assert_eq!(files, 6, "文件数应与记录数一致");
        assert_eq!(h.state.snapshot.load().len(), 6);
    }

    #[test]
    fn delete_does_not_rewind_seq_watermark() {
        let h = harness();
        let first = h.state.create_draft(input()).unwrap();
        let second = h.state.create_draft(input()).unwrap();
        assert_eq!(second.seq, Some(1));

        h.state.delete(&second.id).unwrap();
        let third = h.state.create_draft(input()).unwrap();

        assert_eq!(third.seq, Some(2), "删除不回退水位，进程内不复用 seq");
        assert_ne!(third.id, first.id);
    }

    #[test]
    fn delete_keeps_id_occupied_in_process() {
        let dir = TempDir::new("records-deleted-id");
        fs::create_dir_all(dir.path().join("logs")).unwrap();

        let (first, _events) = boot_state(dir.path());
        let record = first.create_draft(input()).unwrap();
        first.delete(&record.id).unwrap();
        assert!(
            first.lock().taken_ids.contains(&record.id),
            "进程内被删的 id 仍算已占用"
        );
        drop(first);

        let (second, _events) = boot_state(dir.path());
        assert!(
            !second.lock().taken_ids.contains(&record.id),
            "重启从幸存 logs 重算后才释放被删 id"
        );
    }

    #[test]
    fn restart_recomputes_seq_watermark() {
        let dir = TempDir::new("records-restart-seq");
        fs::create_dir_all(dir.path().join("logs")).unwrap();

        let (first, _events) = boot_state(dir.path());
        let written = first
            .create_drafts(vec![input(), input(), input()])
            .unwrap();
        assert_eq!(
            written.iter().filter_map(|r| r.seq).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        first.delete(&written[2].id).unwrap();
        drop(first);

        let (second, _events) = boot_state(dir.path());
        let record = second.create_draft(input()).unwrap();

        assert_eq!(
            record.seq,
            Some(2),
            "重启后从幸存 logs 重算 max_seq + 1，被删且无记录的 seq 可重新分配"
        );
    }

    #[test]
    fn runtime_load_report_does_not_mutate_boot_index() {
        let dir = TempDir::new("records-runtime-index");
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let mut existing = draft("a3f9c1e2");
        existing.seq = Some(5);
        write_value(
            &dir.path().join("logs/a3f9c1e2.json"),
            &serde_json::to_value(&existing).unwrap(),
        );

        let h = harness_at(dir);
        let (taken_before, next_before) = watermark(&h);

        fs::write(record_path(&h.state.root, "d4d4d4d4"), b"{not json").unwrap();
        let report = h.state.load_all().unwrap();

        assert_eq!(report.skipped.len(), 1);
        assert_eq!(
            watermark(&h),
            (taken_before, next_before),
            "运行期重读不得安装或改写水位"
        );
    }

    #[test]
    fn delete_removes_file_snapshot_and_emits() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        h.state.delete(&record.id).unwrap();

        assert!(!record_path(&h.state.root, &record.id).exists());
        assert!(h.state.snapshot.load().is_empty());
        assert!(
            h.events
                .lock()
                .unwrap()
                .iter()
                .any(|event| matches!(event, Event::Deleted { .. }))
        );
    }

    #[test]
    fn delete_can_remove_invariant_invalid_record() {
        let h = harness();
        let mut invalid = draft("a3f9c1e2");
        invalid.seq = None;
        fs::write(
            record_path(&h.state.root, "a3f9c1e2"),
            serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();

        h.state.delete("a3f9c1e2").unwrap();
        assert!(!record_path(&h.state.root, "a3f9c1e2").exists());
    }

    #[test]
    fn delete_removes_unparseable_json() {
        let h = harness();
        fs::write(record_path(&h.state.root, "a3f9c1e2"), b"{bad").unwrap();

        h.state.delete("a3f9c1e2").unwrap();
        assert!(!record_path(&h.state.root, "a3f9c1e2").exists());
    }

    #[test]
    fn delete_serializes_with_write() {
        let h = harness();
        let id = h.state.create_draft(input()).unwrap().id;
        let guard = h.state.write_lock.lock().unwrap();
        let state = Arc::clone(&h.state);
        let delete_id = id.clone();
        let handle = thread::spawn(move || state.delete(&delete_id));
        thread::sleep(Duration::from_millis(30));
        assert!(record_path(&h.state.root, &id).exists());
        drop(guard);
        handle.join().unwrap().unwrap();
        assert!(!record_path(&h.state.root, &id).exists());
    }

    #[test]
    fn delete_failure_keeps_file_snapshot_and_events() {
        let h = harness();
        let id = h.state.create_draft(input()).unwrap().id;
        let before = h.state.snapshot.load().len();
        let events_before = h.events.lock().unwrap().len();

        set_fail_mode(FailMode::DeleteFile);
        let result = h.state.delete(&id);
        clear_fail_mode();

        assert!(result.is_err());
        assert!(record_path(&h.state.root, &id).exists());
        assert_eq!(h.state.snapshot.load().len(), before);
        assert_eq!(h.events.lock().unwrap().len(), events_before);
    }

    #[test]
    fn create_drafts_emits_one_bulk_changed() {
        let h = harness();
        h.state.create_drafts(vec![input(), input()]).unwrap();

        let events = h.events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::BulkChanged))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Changed { .. }))
                .count(),
            0
        );
    }

    #[test]
    fn create_drafts_merges_snapshot_once() {
        let h = harness();
        let written = h.state.create_drafts(vec![input(), input()]).unwrap();

        let ids: Vec<_> = h
            .state
            .snapshot
            .load()
            .iter()
            .map(|r| r.id.clone())
            .collect();
        assert_eq!(ids, vec![written[0].id.clone(), written[1].id.clone()]);
    }

    #[test]
    fn create_drafts_partial_failure_keeps_written_drafts() {
        let h = harness();
        set_fail_mode(FailMode::FailAfterWrites(1));
        let error = h.state.create_drafts(vec![input(), input()]).unwrap_err();
        clear_fail_mode();

        assert_eq!(error.written.len(), 1);
        assert!(record_path(&h.state.root, &error.written[0].id).exists());
        assert_eq!(h.state.snapshot.load().len(), 1);
        assert_eq!(watermark(&h).1, 1, "水位停在已写部分之后，失败那条不占 seq");
        assert!(watermark(&h).0.contains(&error.written[0].id));
    }

    #[test]
    fn write_lock_poison_recovers() {
        let h = harness();
        let state = Arc::clone(&h.state);
        let poison = Arc::clone(&h.state);
        let _ = thread::spawn(move || {
            let _guard = poison.write_lock.lock().unwrap();
            panic!("poison write lock");
        })
        .join();

        state.create_draft(input()).unwrap();
    }

    #[test]
    fn files_missing_is_false_on_draft() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        assert!(!record.files_missing);
    }

    #[test]
    fn draft_snapshot_is_some() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        assert!(record.snapshot.is_some());
    }

    #[test]
    fn patch_rejects_duplicate_seq() {
        let h = harness();
        let first = h.state.create_draft(input()).unwrap();
        let second = h.state.create_draft(input()).unwrap();
        assert_eq!(first.seq, Some(0));
        assert_eq!(second.seq, Some(1));

        // patch 自带 seq 是唯一还留在盘上的查重路径。
        let result = h.state.patch(
            &second.id,
            RecordPatch {
                seq: Some(0),
                ..Default::default()
            },
        );

        assert!(result.is_err(), "seq 撞车必须拒绝");
        assert_eq!(h.state.load_one(&second.id).unwrap().seq, Some(1));
    }

    #[test]
    fn patch_uses_snapshot_hit_without_load_one() {
        let h = harness();
        let record = h.state.create_draft(input()).unwrap();
        reset_load_one_calls();

        let patched = h
            .state
            .patch(
                &record.id,
                RecordPatch {
                    prompt: Some("新提示词".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("无条件改提示词应命中");

        assert_eq!(patched.prompt, "新提示词");
        assert_eq!(load_one_calls(), 0, "命中快照的 Patch 不该读盘");
    }

    #[test]
    fn patch_falls_back_to_load_one_on_cache_miss() {
        let h = harness();
        // 磁盘上有坏记录、快照里没有：Patch 必须回退 load_one 并拒绝。
        fs::write(record_path(&h.state.root, "a3f9c1e2"), b"{not json").unwrap();
        reset_load_one_calls();

        let result = h.state.patch(
            "a3f9c1e2",
            RecordPatch {
                prompt: Some("新".into()),
                ..Default::default()
            },
        );

        assert!(result.is_err());
        assert_eq!(load_one_calls(), 1, "未命中时必须走 load_one");
    }

    #[test]
    fn create_draft_refuses_when_seq_exhausted() {
        let dir = TempDir::new("records-seq-exhausted");
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let mut existing = draft("a3f9c1e2");
        existing.seq = Some(u32::MAX);
        write_value(
            &dir.path().join("logs/a3f9c1e2.json"),
            &serde_json::to_value(&existing).unwrap(),
        );

        let h = harness_at(dir);
        assert_eq!(watermark(&h).1, u32::MAX);

        let error = h.state.create_draft(input()).unwrap_err();
        assert!(error.message.contains("seq"), "{}", error.message);
        assert_eq!(watermark(&h).1, u32::MAX, "失败的那次不得推进水位");

        let bulk = h.state.create_drafts(vec![input()]).unwrap_err();
        assert!(bulk.written.is_empty());
        assert_eq!(watermark(&h).1, u32::MAX);
    }

    #[test]
    fn durable_for_matrix() {
        let draft_record = draft("a3f9c1e2");
        assert!(!durable_for(&Change::Create(draft_record)));

        assert!(durable_for(&Change::Patch(RecordPatch {
            status: Some(TaskStatus::Running),
            ..Default::default()
        })));
        assert!(durable_for(&Change::Patch(RecordPatch {
            task_id: Some("2127604932748652544".into()),
            ..Default::default()
        })));
        assert!(durable_for(&Change::Patch(RecordPatch {
            batch_id: Some("b7d21f04".into()),
            ..Default::default()
        })));

        // 终态必须 durable，中间态不 durable —— 判据取自状态表，不手写状态名。
        for status in [
            TaskStatus::Done,
            TaskStatus::NoArtifact,
            TaskStatus::Failed,
            TaskStatus::Expired,
        ] {
            assert!(row(status).terminal, "{status:?} 应是终态");
            assert!(
                durable_for(&Change::Patch(RecordPatch {
                    status: Some(status),
                    ..Default::default()
                })),
                "{status:?} 是终态，必须 fsync"
            );
        }
        for status in [
            TaskStatus::Pending,
            TaskStatus::Submitting,
            TaskStatus::Timeout,
            TaskStatus::DownloadFailed,
        ] {
            assert!(!row(status).terminal, "{status:?} 不该是终态");
            assert!(
                !durable_for(&Change::Patch(RecordPatch {
                    status: Some(status),
                    ..Default::default()
                })),
                "{status:?} 是中间态，不该 fsync"
            );
        }
    }

    #[test]
    fn done_patch_uses_durable_write() {
        let h = harness();
        let id = h.state.create_draft(input()).unwrap().id;
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Draft),
                    snapshot: Some(snapshot()),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Draft → Pending 应命中");
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    expected_status: Some(TaskStatus::Pending),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Pending → Submitting 应命中");
        h.state
            .patch(
                &id,
                RecordPatch {
                    status: Some(TaskStatus::Running),
                    expected_status: Some(TaskStatus::Submitting),
                    task_id: Some("2127604932748652544".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Submitting → Running 应命中");

        let path = record_path(&h.state.root, &id);
        let bytes = fs::read(&path).unwrap();

        // 只让 durable 写失败：Done 是终态必须 fsync，所以这次 patch 失败且不落盘；
        // Timeout 是中间态，走非 durable 写，注入对它无效。
        set_fail_mode(FailMode::BeforeSync);
        let done = h.state.patch(
            &id,
            RecordPatch {
                status: Some(TaskStatus::Done),
                expected_status: Some(TaskStatus::Running),
                files: Some(vec![FileEntry {
                    path: "2026-12-02/x.mp4".into(),
                    name: "x.mp4".into(),
                    bytes: 1,
                }]),
                ..Default::default()
            },
        );
        assert!(done.is_err(), "终态必须走 durable 写");
        assert_eq!(fs::read(&path).unwrap(), bytes, "durable 写失败不得落盘");

        let timeout = h.state.patch(
            &id,
            RecordPatch {
                status: Some(TaskStatus::Timeout),
                expected_status: Some(TaskStatus::Running),
                timeout_count: Some(1),
                ..Default::default()
            },
        );
        clear_fail_mode();

        assert!(timeout.is_ok(), "中间态不 fsync，不该被注入影响");
        assert_eq!(h.state.load_one(&id).unwrap().status, TaskStatus::Timeout);
    }
}

#[cfg(test)]
mod reorder_tests {
    use std::fs;

    use super::*;
    use crate::adapters::fs::FailMode;
    use crate::adapters::test_support::TempDir;
    use crate::app::events::{Event, EventSink};

    fn harness() -> (TempDir, Arc<AppState>) {
        let dir = TempDir::new("records-reorder");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let log = LogSink::new(dir.path().join("logs/run.log"));
        let BootLoad { report, index } = load_boot(dir.path(), 1_000).unwrap();
        let events: Arc<Mutex<Vec<Event>>> = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(AppState::new(
            dir.path().to_path_buf(),
            crate::app::config::ConfigStore::load(dir.path()).unwrap(),
            Events::new(Arc::new(RecordingSink(events))),
            log,
            Arc::new(crate::adapters::clock::FakeClock::new(1_000, 2_000)),
            report.records,
            index,
        ));
        (dir, state)
    }

    struct RecordingSink(Arc<Mutex<Vec<Event>>>);

    impl EventSink for RecordingSink {
        fn send(&self, event: Event) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn input(prompt: &str) -> DraftInput {
        DraftInput {
            prompt: prompt.into(),
            model: "SEED_MINI".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: Vec::new(),
            snapshot: crate::domain::record::TaskSnapshot {
                task_timeout_min: 20,
                max_timeouts: 3,
                poll_interval_sec: 10,
                max_attempts: 3,
                max_busy_retries: 1000,
                download_retries: 3,
                concurrency: 2,
                taken_at: 1,
            },
        }
    }

    fn seed(state: &AppState, count: usize) -> Vec<String> {
        (0..count)
            .map(|index| state.create_draft(input(&format!("p{index}"))).unwrap().id)
            .collect()
    }

    fn order(state: &AppState) -> Vec<String> {
        let mut rows: Vec<(String, u32)> = state
            .snapshot
            .load()
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .map(|record| (record.id.clone(), record.seq.unwrap()))
            .collect();
        rows.sort_by_key(|(_, seq)| *seq);
        rows.into_iter().map(|(id, _)| id).collect()
    }

    fn next_seq(state: &AppState) -> u32 {
        state.lock().next_seq
    }

    #[test]
    fn reorder_permutes_only_draft_seqs() {
        let (_dir, state) = harness();
        let ids = seed(&state, 3);
        let before = next_seq(&state);

        let reversed: Vec<String> = ids.iter().rev().cloned().collect();
        state.reorder_drafts(&reversed).unwrap();

        assert_eq!(order(&state), reversed);
        assert_eq!(next_seq(&state), before, "重排不产生新记录");
        let seqs: Vec<Option<u32>> = state.snapshot.load().iter().map(|r| r.seq).collect();
        assert_eq!(seqs, vec![Some(0), Some(1), Some(2)], "seq 集合不变，只换人");
    }

    #[test]
    fn reorder_rejects_incomplete_duplicate_or_foreign() {
        let (_dir, state) = harness();
        let ids = seed(&state, 2);
        let before = order(&state);

        assert!(state.reorder_drafts(&ids[..1]).is_err(), "少传必须拒");
        assert!(
            state.reorder_drafts(&[ids[0].clone(), "a3f9c1e2".into()]).is_err(),
            "含非待发必须拒"
        );
        assert!(
            state.reorder_drafts(&[ids[0].clone(), ids[0].clone()]).is_err(),
            "重复必须拒"
        );
        assert_eq!(order(&state), before, "拒绝时一字节不写");
    }

    #[test]
    fn reorder_does_not_borrow_pending_seq() {
        let (_dir, state) = harness();
        let ids = seed(&state, 2);
        state
            .patch(
                &ids[0],
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Draft),
                    ..Default::default()
                },
            )
            .unwrap();

        state.reorder_drafts(&[ids[1].clone()]).unwrap();

        let pending = state.load_one(&ids[0]).unwrap();
        assert_eq!(pending.seq, Some(0), "Pending 占着的号不许被抢");
        assert_eq!(state.load_one(&ids[1]).unwrap().seq, Some(1));
    }

    #[test]
    fn reorder_partial_failure_keeps_every_record() {
        let (_dir, state) = harness();
        let ids = seed(&state, 3);
        let reversed: Vec<String> = ids.iter().rev().cloned().collect();

        crate::adapters::fs::set_fail_mode(FailMode::FailAfterWrites(1));
        let result = state.reorder_drafts(&reversed);
        crate::adapters::fs::clear_fail_mode();

        assert!(result.is_err(), "写失败必须报出来");
        assert!(state.load_all().unwrap().skipped.is_empty(), "装载器不跳记录");
        assert_eq!(state.snapshot.load().len(), 3);
    }

    #[test]
    fn copy_lands_right_after_source() {
        let (_dir, state) = harness();
        let ids = seed(&state, 3);

        let copy = state.copy_draft(&ids[0]).unwrap();

        assert_eq!(
            order(&state),
            vec![ids[0].clone(), copy.id.clone(), ids[1].clone(), ids[2].clone()],
            "副本紧邻原条，其余顺移"
        );
        assert_eq!(copy.status, TaskStatus::Draft);
        assert!(copy.attempts.is_empty());
        assert!(copy.files.is_empty());
        assert_eq!(copy.prompt, state.load_one(&ids[0]).unwrap().prompt);
    }

    #[test]
    fn copy_of_last_draft_goes_to_tail() {
        let (_dir, state) = harness();
        let ids = seed(&state, 2);

        let copy = state.copy_draft(&ids[1]).unwrap();

        assert_eq!(
            order(&state),
            vec![ids[0].clone(), ids[1].clone(), copy.id.clone()]
        );
    }

    #[test]
    fn copy_of_non_draft_is_rejected() {
        let (_dir, state) = harness();
        let ids = seed(&state, 1);
        state
            .patch(
                &ids[0],
                RecordPatch {
                    status: Some(TaskStatus::Pending),
                    expected_status: Some(TaskStatus::Draft),
                    ..Default::default()
                },
            )
            .unwrap();

        assert!(state.copy_draft(&ids[0]).is_err());
    }
}
