//! 任务持久化与内存快照。write / delete / write_many 是唯一写入口。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use serde::Deserialize;

use crate::adapters::clock::{Clock, RealClock};
use crate::adapters::fs::{long_path, remove_file_durable, write_atomic, write_atomic_durable};
use crate::adapters::log::{Level, LogSink};
use crate::app::config::ConfigStore;
use crate::app::events::Events;
use crate::domain::ids::is_valid_id;
use crate::domain::problem::Problem;
use crate::domain::record::{TaskRecord, check_invariants};
use crate::domain::spec::Spec;
use crate::domain::status::{TaskStatus, can_transition};

#[derive(Debug)]
pub enum Change {
    Create(TaskRecord),
    Patch(RecordPatch),
}

#[derive(Debug, Clone, Default)]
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
    pub files: Option<Vec<crate::domain::record::FileEntry>>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeqCheck {
    Disk,
    Prechecked,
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
    if let Some(value) = patch.files_missing {
        record.files_missing = value;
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

pub fn durable_for(change: &Change) -> bool {
    match change {
        Change::Create(record) => record.status != TaskStatus::Draft,
        Change::Patch(patch) => {
            patch.status == Some(TaskStatus::Running)
                || patch.task_id.is_some()
                || patch.batch_id.is_some()
        }
    }
}

pub struct Snapshot {
    inner: RwLock<Arc<Vec<TaskRecord>>>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            inner: RwLock::new(Arc::new(Vec::new())),
        }
    }
}

impl Snapshot {
    pub fn load(&self) -> Arc<Vec<TaskRecord>> {
        Arc::clone(&self.inner.read().unwrap_or_else(|error| error.into_inner()))
    }

    pub fn upsert(&self, record: TaskRecord) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        let records = Arc::make_mut(&mut guard);
        records.retain(|existing| existing.id != record.id);
        records.push(record);
        sort_records(records);
    }

    pub fn merge(&self, records: Vec<TaskRecord>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        let current = Arc::make_mut(&mut guard);
        for record in records {
            current.retain(|existing| existing.id != record.id);
            current.push(record);
        }
        sort_records(current);
    }

    pub fn remove(&self, id: &str) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        Arc::make_mut(&mut guard).retain(|record| record.id != id);
    }

    pub fn replace_all(&self, mut records: Vec<TaskRecord>) {
        sort_records(&mut records);
        *self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Arc::new(records);
    }
}

fn sort_records(records: &mut [TaskRecord]) {
    records.sort_by(|a, b| {
        (a.created_at, a.seq.unwrap_or(u32::MAX), &a.id).cmp(&(
            b.created_at,
            b.seq.unwrap_or(u32::MAX),
            &b.id,
        ))
    });
}

pub struct AppState {
    pub root: PathBuf,
    pub config: ConfigStore,
    pub snapshot: Snapshot,
    pub events: Events,
    pub log: LogSink,
    pub clock: Arc<dyn Clock>,
    write_lock: Mutex<()>,
}

impl AppState {
    pub fn new(
        root: PathBuf,
        config: ConfigStore,
        events: Events,
        log: LogSink,
        clock: Arc<dyn Clock>,
        records: Vec<TaskRecord>,
    ) -> Self {
        let now = clock.wall_ms();
        let mut good = Vec::new();
        for record in records {
            match check_invariants(&record, now) {
                Ok(()) => good.push(record),
                Err(problem) => log.line(
                    Level::Warn,
                    &record.id,
                    "invariant",
                    &[("msg", &problem.message)],
                ),
            }
        }
        let snapshot = Snapshot::default();
        snapshot.replace_all(good);

        Self {
            root,
            config,
            snapshot,
            events,
            log,
            clock,
            write_lock: Mutex::new(()),
        }
    }

    pub fn write(&self, id: &str, change: Change) -> Result<TaskRecord, Problem> {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.write_locked(
            id,
            change,
            EmitMode::Changed,
            SnapshotMode::Update,
            SeqCheck::Disk,
        )
    }

    pub fn delete(&self, id: &str) -> Result<(), Problem> {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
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

    pub fn write_many(&self, records: Vec<TaskRecord>) -> Result<Vec<TaskRecord>, BulkWriteError> {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = self.clock.wall_ms();
        let mut records = records;

        if let Some(problem) = self.prepare_batch(&mut records, now) {
            return Err(BulkWriteError {
                written: Vec::new(),
                problem,
            });
        }

        let mut written = Vec::new();
        for record in records {
            let id = record.id.clone();
            match self.write_locked(
                &id,
                Change::Create(record),
                EmitMode::Suppress,
                SnapshotMode::Skip,
                SeqCheck::Prechecked,
            ) {
                Ok(record) => written.push(record),
                Err(problem) => {
                    if !written.is_empty() {
                        self.snapshot.merge(written.clone());
                        self.events.bulk_changed();
                    }
                    return Err(BulkWriteError { written, problem });
                }
            }
        }

        if !written.is_empty() {
            self.snapshot.merge(written.clone());
            self.events.bulk_changed();
        }
        Ok(written)
    }

    pub fn load_one(&self, id: &str) -> Result<TaskRecord, Problem> {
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
        let record: TaskRecord = serde_json::from_str(&text)
            .map_err(|error| Problem::invalid_at(now, format!("任务 JSON 无效: {error}")))?;
        check_invariants(&record, now)?;
        Ok(record)
    }

    pub fn load_all(&self) -> Result<Vec<TaskRecord>, Problem> {
        load_all(&self.root, &self.log)
    }

    fn write_locked(
        &self,
        id: &str,
        change: Change,
        emit: EmitMode,
        snapshot: SnapshotMode,
        seq_check: SeqCheck,
    ) -> Result<TaskRecord, Problem> {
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
                if record.seq.is_some() && seq_check == SeqCheck::Disk {
                    let disk = self.disk_seqs()?;
                    if seq_taken(&disk, Some(id), record.seq.unwrap()) {
                        return Err(Problem::internal_at(now, "seq 已存在"));
                    }
                }
                check_subjects(&record, now)?;
                check_invariants(&record, now)?;
                record
            }
            Change::Patch(patch) => {
                let sets_seq = patch.seq.is_some();
                let mut record = self.load_one(id)?;
                let from = record.status;
                apply(&mut record, patch, self.clock.as_ref());
                if sets_seq && seq_check == SeqCheck::Disk {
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
        Ok(record)
    }

    fn prepare_batch(&self, records: &mut Vec<TaskRecord>, now: u64) -> Option<Problem> {
        let disk = match self.disk_seqs() {
            Ok(records) => records,
            Err(problem) => return Some(problem),
        };
        let all_none = records.iter().all(|record| record.seq.is_none());
        let all_some = records.iter().all(|record| record.seq.is_some());
        if !all_none && !all_some {
            return Some(Problem::invalid_at(now, "seq 必须全空或全有值"));
        }

        if all_none {
            let start = disk
                .iter()
                .filter_map(|record| record.seq)
                .max()
                .map(|value| value.saturating_add(1))
                .unwrap_or(0);
            for (index, record) in records.iter_mut().enumerate() {
                record.seq = Some(start.saturating_add(index as u32));
            }
        } else {
            let mut seen = HashSet::new();
            for record in records.iter() {
                if !seen.insert(record.seq.unwrap()) {
                    return Some(Problem::invalid_at(now, "批次内 seq 重复"));
                }
            }
        }

        let mut ids = HashSet::new();
        for record in records.iter() {
            if record.status != TaskStatus::Draft {
                return Some(Problem::invalid_at(now, "write_many 只接受 Draft"));
            }
            if !is_valid_id(&record.id) {
                return Some(Problem::invalid_at(now, "id 非法"));
            }
            if !ids.insert(record.id.clone()) {
                return Some(Problem::invalid_at(now, "批次内 id 重复"));
            }
            if long_path(&record_path(&self.root, &record.id)).exists() {
                return Some(Problem::invalid_at(now, "id 已存在"));
            }
            if let Some(seq) = record.seq {
                if seq_taken(&disk, None, seq) {
                    return Some(Problem::invalid_at(now, "seq 已存在"));
                }
            }
            if let Err(problem) = check_subjects(record, now) {
                return Some(problem);
            }
            if let Err(problem) = check_invariants(record, now) {
                return Some(problem);
            }
        }
        None
    }

    fn disk_seqs(&self) -> Result<Vec<SeqEntry>, Problem> {
        let now = self.clock.wall_ms();
        let dir = long_path(&self.root.join("logs"));
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let entries = std::fs::read_dir(&dir).map_err(|error| {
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

pub fn record_path(root: &Path, id: &str) -> PathBuf {
    root.join("logs").join(format!("{id}.json"))
}

/// 启动恢复与运行期重读的唯一入口；坏文件跳过并记日志。
pub fn load_all(root: &Path, log: &LogSink) -> Result<Vec<TaskRecord>, Problem> {
    load_records(root, log, RealClock.wall_ms())
}

fn load_records(root: &Path, log: &LogSink, now: u64) -> Result<Vec<TaskRecord>, Problem> {
    let dir = long_path(&root.join("logs"));
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let entries = std::fs::read_dir(&dir)
        .map_err(|error| Problem::storage_at(now, "读取 logs 目录失败", Some(error.to_string())))?;
    let mut records = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            Problem::storage_at(now, "读取日志目录项失败", Some(error.to_string()))
        })?;
        let path = long_path(&entry.path());
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let code = short_code(&path);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                log.line(
                    Level::Warn,
                    code,
                    "read_failed",
                    &[("detail", &error.to_string())],
                );
                continue;
            }
        };
        let record: TaskRecord = match serde_json::from_str(&text) {
            Ok(record) => record,
            Err(error) => {
                log.line(
                    Level::Warn,
                    code,
                    "parse_failed",
                    &[("detail", &error.to_string())],
                );
                continue;
            }
        };
        match check_invariants(&record, now) {
            Ok(()) => records.push(record),
            Err(problem) => log.line(
                Level::Warn,
                &record.id,
                "invariant",
                &[("msg", &problem.message)],
            ),
        }
    }
    sort_records(&mut records);
    Ok(records)
}

/// 文件名就是记录 id；坏 JSON 也能从文件名拿到日志短码。
fn short_code(path: &Path) -> &str {
    path.file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| is_valid_id(value))
        .unwrap_or("")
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
    use crate::domain::record::TaskSnapshot;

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
            snapshot: None,
            created_at: 10,
            submitted_at: None,
            state_since_wall: 10,
            state_since_mono: Some(10),
            updated_at: 10,
        }
    }

    fn non_draft(status: TaskStatus) -> TaskRecord {
        let mut record = draft("b7d21f04");
        record.status = status;
        record.seq = None;
        record.snapshot = Some(snapshot());
        record.task_id = Some("2127604932748652544".into());
        record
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

    fn harness() -> Harness {
        let dir = TempDir::new("records");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let clock = Arc::new(FakeClock::new(1_000, 2_000));
        let events = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(AppState::new(
            dir.path().to_path_buf(),
            ConfigStore::load(dir.path()).unwrap(),
            Events::new(Arc::new(RecordingSink(events.clone()))),
            LogSink::new(dir.path().join("logs/run.log")),
            clock.clone(),
            vec![],
        ));
        Harness {
            _dir: dir,
            state,
            events,
        }
    }

    fn write_draft(h: &Harness, record: TaskRecord) -> TaskRecord {
        let id = record.id.clone();
        h.state.write(&id, Change::Create(record)).unwrap()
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
        let record = write_draft(&h, draft("a3f9c1e2"));
        let loaded = h.state.load_one("a3f9c1e2").unwrap();

        assert_eq!(record.id, loaded.id);
        assert_eq!(loaded.status, TaskStatus::Draft);
        assert!(loaded.snapshot.is_none());
        assert!(loaded.state_since_mono.is_none());
        assert!(record_path(&h.state.root, "a3f9c1e2").exists());
    }

    #[test]
    fn duplicate_id_rejected() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let error = h
            .state
            .write("a3f9c1e2", Change::Create(draft("a3f9c1e2")))
            .unwrap_err();
        assert!(error.message.contains("id"));
    }

    #[test]
    fn patch_clear_clears_fields() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let patch = RecordPatch {
            status: Some(TaskStatus::Pending),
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
        let record = h.state.write("a3f9c1e2", Change::Patch(patch)).unwrap();

        assert_eq!(record.status, TaskStatus::Pending);
        assert!(record.task_id.is_none());
        assert!(record.seq.is_none());
        assert!(record.ratio.is_none());
        assert!(record.error.is_none());
        assert!(record.files.is_empty());
    }

    #[test]
    fn write_rejects_illegal_transition() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let path = record_path(&h.state.root, "a3f9c1e2");
        let bytes = fs::read(&path).unwrap();
        let snapshot_before = snapshot_json(&h);
        let monos_before = snapshot_monos(&h);
        let events = h.events.lock().unwrap().len();

        let patch = RecordPatch {
            status: Some(TaskStatus::Done),
            ..Default::default()
        };
        assert!(h.state.write("a3f9c1e2", Change::Patch(patch)).is_err());

        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(snapshot_json(&h), snapshot_before);
        assert_eq!(snapshot_monos(&h), monos_before);
        assert_eq!(h.events.lock().unwrap().len(), events);
    }

    #[test]
    fn write_failed_emits_nothing() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let path = record_path(&h.state.root, "a3f9c1e2");
        let bytes = fs::read(&path).unwrap();
        let snapshot_before = snapshot_json(&h);
        let monos_before = snapshot_monos(&h);
        let events_before = h.events.lock().unwrap().len();

        assert!(
            h.state
                .write(
                    "a3f9c1e2",
                    Change::Patch(RecordPatch {
                        status: Some(TaskStatus::Done),
                        ..Default::default()
                    }),
                )
                .is_err()
        );
        assert_eq!(h.events.lock().unwrap().len(), events_before);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(snapshot_json(&h), snapshot_before);
        assert_eq!(snapshot_monos(&h), monos_before);

        let patch = RecordPatch {
            status: Some(TaskStatus::Pending),
            snapshot: Some(snapshot()),
            clear: vec![Clear::Seq],
            ..Default::default()
        };
        set_fail_mode(FailMode::BeforeRename);
        let result = h.state.write("a3f9c1e2", Change::Patch(patch));
        clear_fail_mode();

        assert!(result.is_err());
        assert_eq!(h.events.lock().unwrap().len(), events_before);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(snapshot_json(&h), snapshot_before);
        assert_eq!(snapshot_monos(&h), monos_before);

        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        let mut b = draft("b7d21f04");
        b.seq = None;
        set_fail_mode(FailMode::FailAfterWrites(1));
        let error = h.state.write_many(vec![a, b]).unwrap_err();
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
    fn write_rejects_id_mismatch() {
        let h = harness();
        let record = draft("b7d21f04");
        assert!(h.state.write("a3f9c1e2", Change::Create(record)).is_err());
    }

    #[test]
    fn write_rejects_duplicate_seq() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        assert!(
            h.state
                .write("b7d21f04", Change::Create(draft("b7d21f04")))
                .is_err()
        );
    }

    #[test]
    fn write_rejects_invalid_id_for_patch_delete() {
        let h = harness();
        assert!(h.state.delete("../x").is_err());
        assert!(
            h.state
                .write("../x", Change::Create(draft("../x")))
                .is_err()
        );
    }

    #[test]
    fn create_rejects_non_draft() {
        let h = harness();
        assert!(
            h.state
                .write("b7d21f04", Change::Create(non_draft(TaskStatus::Pending)))
                .is_err()
        );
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
                .write(
                    "a3f9c1e2",
                    Change::Patch(RecordPatch {
                        prompt: Some("新".into()),
                        ..Default::default()
                    }),
                )
                .is_err()
        );
    }

    #[test]
    fn write_rejects_transient_subject() {
        let h = harness();
        let mut record = draft("a3f9c1e2");
        record.error = Some(transient_problem());
        assert!(h.state.write("a3f9c1e2", Change::Create(record)).is_err());
    }

    #[test]
    fn retry_patch_is_atomic_and_clears_task_id() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        h.state
            .write(
                "a3f9c1e2",
                Change::Patch(RecordPatch {
                    status: Some(TaskStatus::Pending),
                    snapshot: Some(snapshot()),
                    clear: vec![Clear::Seq],
                    ..Default::default()
                }),
            )
            .unwrap();
        h.state
            .write(
                "a3f9c1e2",
                Change::Patch(RecordPatch {
                    status: Some(TaskStatus::Submitting),
                    ..Default::default()
                }),
            )
            .unwrap();
        h.state
            .write(
                "a3f9c1e2",
                Change::Patch(RecordPatch {
                    status: Some(TaskStatus::Failed),
                    task_id: Some("2127604932748652544".into()),
                    ..Default::default()
                }),
            )
            .unwrap();
        let record = h
            .state
            .write(
                "a3f9c1e2",
                Change::Patch(RecordPatch {
                    status: Some(TaskStatus::Pending),
                    clear: vec![Clear::TaskId, Clear::Files, Clear::Error],
                    attempt_count: Some(0),
                    upload_attempts: Some(0),
                    timeout_count: Some(0),
                    busy_retries: Some(0),
                    ready_at: Some(0),
                    ..Default::default()
                }),
            )
            .unwrap();

        assert_eq!(record.status, TaskStatus::Pending);
        assert!(record.task_id.is_none());
    }

    #[test]
    fn same_status_patch_does_not_reset_state_since() {
        let h = harness();
        let before = write_draft(&h, draft("a3f9c1e2"));
        let record = h
            .state
            .write(
                "a3f9c1e2",
                Change::Patch(RecordPatch {
                    prompt: Some("新".into()),
                    ..Default::default()
                }),
            )
            .unwrap();
        assert_eq!(record.state_since_wall, before.state_since_wall);
        assert!(record.state_since_mono.is_none());
    }

    #[test]
    fn snapshot_upsert_keeps_order() {
        let snapshot = Snapshot::default();
        let mut second = draft("b7d21f04");
        second.created_at = 2;
        let mut first = draft("a3f9c1e2");
        first.created_at = 1;
        snapshot.upsert(second);
        snapshot.upsert(first);

        let ids: Vec<_> = snapshot.load().iter().map(|r| r.id.clone()).collect();
        assert_eq!(ids, vec!["a3f9c1e2", "b7d21f04"]);
    }

    #[test]
    fn snapshot_upsert_replaces_when_seq_cleared() {
        let snapshot = Snapshot::default();
        snapshot.upsert(draft("a3f9c1e2"));
        let mut cleared = draft("a3f9c1e2");
        cleared.seq = None;
        snapshot.upsert(cleared);

        let records = snapshot.load();
        assert_eq!(records.len(), 1);
        assert!(records[0].seq.is_none());
    }

    #[test]
    fn snapshot_merge_keeps_order() {
        let snapshot = Snapshot::default();
        let mut first = draft("a3f9c1e2");
        first.created_at = 1;
        let mut second = draft("b7d21f04");
        second.created_at = 2;
        snapshot.merge(vec![second, first]);

        let ids: Vec<_> = snapshot.load().iter().map(|r| r.id.clone()).collect();
        assert_eq!(ids, vec!["a3f9c1e2", "b7d21f04"]);
    }

    #[test]
    fn snapshot_lock_poison_recovers() {
        let snapshot = Arc::new(Snapshot::default());
        let poison = Arc::clone(&snapshot);
        let _ = thread::spawn(move || {
            let _guard = poison.inner.write().unwrap();
            panic!("poison snapshot");
        })
        .join();

        snapshot.upsert(draft("a3f9c1e2"));
        assert_eq!(snapshot.load().len(), 1);
    }

    #[test]
    fn load_all_is_sorted_by_created_at_then_id() {
        let h = harness();
        let mut third = draft("c3f9c1e2");
        third.created_at = 3;
        third.seq = Some(2);
        let mut first = draft("a3f9c1e2");
        first.created_at = 1;
        first.seq = Some(0);
        let mut second = draft("b7d21f04");
        second.created_at = 2;
        second.seq = Some(1);
        write_draft(&h, third);
        write_draft(&h, first);
        write_draft(&h, second);

        let ids: Vec<_> = h
            .state
            .load_all()
            .unwrap()
            .iter()
            .map(|r| r.id.clone())
            .collect();
        assert_eq!(ids, vec!["a3f9c1e2", "b7d21f04", "c3f9c1e2"]);
    }

    #[test]
    fn load_all_preserves_batch_import_order_by_seq() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        a.created_at = 10;
        let mut b = draft("b7d21f04");
        b.seq = None;
        b.created_at = 10;
        h.state.write_many(vec![a, b]).unwrap();

        let records = h.state.load_all().unwrap();
        assert_eq!(records[0].id, "a3f9c1e2");
        assert_eq!(records[1].id, "b7d21f04");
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
        assert!(h.state.load_all().unwrap().is_empty());
    }

    #[test]
    fn non_draft_requires_snapshot() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let result = h.state.write(
            "a3f9c1e2",
            Change::Patch(RecordPatch {
                status: Some(TaskStatus::Pending),
                clear: vec![Clear::Seq],
                ..Default::default()
            }),
        );
        assert!(result.is_err());
    }

    #[test]
    fn write_many_fills_missing_seq_before_invariants() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        let mut b = draft("b7d21f04");
        b.seq = None;
        h.state.write_many(vec![a, b]).unwrap();

        let records = h.state.load_all().unwrap();
        assert_eq!(records[0].seq, Some(0));
        assert_eq!(records[1].seq, Some(1));
    }

    #[test]
    fn write_many_seq_starts_after_existing_max() {
        let h = harness();
        let mut existing = draft("a3f9c1e2");
        existing.seq = Some(5);
        write_draft(&h, existing);
        let mut a = draft("b7d21f04");
        a.seq = None;
        let mut b = draft("c3f9c1e2");
        b.seq = None;
        h.state.write_many(vec![a, b]).unwrap();

        let records = h.state.load_all().unwrap();
        assert_eq!(records[1].seq, Some(6));
        assert_eq!(records[2].seq, Some(7));
    }

    #[test]
    fn write_many_rejects_existing_seq() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let mut b = draft("b7d21f04");
        b.seq = Some(0);
        let error = h.state.write_many(vec![b]).unwrap_err();
        assert!(error.written.is_empty());
    }

    #[test]
    fn write_many_preserves_existing_seq_unique() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = Some(10);
        let mut b = draft("b7d21f04");
        b.seq = Some(20);
        h.state.write_many(vec![a, b]).unwrap();

        let records = h.state.load_all().unwrap();
        assert_eq!(records[0].seq, Some(10));
        assert_eq!(records[1].seq, Some(20));
    }

    #[test]
    fn write_many_rejects_mixed_seq() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        let b = draft("b7d21f04");
        let error = h.state.write_many(vec![a, b]).unwrap_err();
        assert!(error.written.is_empty());
    }

    #[test]
    fn write_many_rejects_duplicate_ids() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        let mut b = draft("a3f9c1e2");
        b.seq = None;
        let error = h.state.write_many(vec![a, b]).unwrap_err();
        assert!(error.written.is_empty());
    }

    #[test]
    fn write_many_rejects_existing_id_before_writing() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let mut b = draft("a3f9c1e2");
        b.seq = None;
        let error = h.state.write_many(vec![b]).unwrap_err();
        assert!(error.written.is_empty());
    }

    #[test]
    fn write_many_rejects_invalid_id() {
        let h = harness();
        let mut a = draft("../x");
        a.seq = None;
        let error = h.state.write_many(vec![a]).unwrap_err();
        assert!(error.written.is_empty());
    }

    #[test]
    fn write_many_seq_respects_invalid_record() {
        let h = harness();
        fs::write(
            record_path(&h.state.root, "a3f9c1e2"),
            br#"{"id":"a3f9c1e2","seq":0}"#,
        )
        .unwrap();

        let mut next = draft("b7d21f04");
        next.seq = None;
        h.state.write_many(vec![next]).unwrap();

        assert_eq!(h.state.load_one("b7d21f04").unwrap().seq, Some(1));
    }

    #[test]
    fn write_many_only_accepts_drafts() {
        let h = harness();
        let mut record = non_draft(TaskStatus::Pending);
        record.seq = None;
        let error = h.state.write_many(vec![record]).unwrap_err();
        assert!(error.written.is_empty());
    }

    #[test]
    fn write_many_rejects_transient_subject() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        a.error = Some(transient_problem());
        let error = h.state.write_many(vec![a]).unwrap_err();
        assert!(error.written.is_empty());
    }

    #[test]
    fn write_many_emits_one_bulk_changed() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        let mut b = draft("b7d21f04");
        b.seq = None;
        h.state.write_many(vec![a, b]).unwrap();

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
    fn write_many_snapshot_merge() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        let mut b = draft("b7d21f04");
        b.seq = None;
        h.state.write_many(vec![a, b]).unwrap();

        let ids: Vec<_> = h
            .state
            .snapshot
            .load()
            .iter()
            .map(|r| r.id.clone())
            .collect();
        assert_eq!(ids, vec!["a3f9c1e2", "b7d21f04"]);
    }

    #[test]
    fn write_many_partial_failure_keeps_written_drafts() {
        let h = harness();
        let mut a = draft("a3f9c1e2");
        a.seq = None;
        let mut b = draft("b7d21f04");
        b.seq = None;

        set_fail_mode(FailMode::FailAfterWrites(1));
        let error = h.state.write_many(vec![a, b]).unwrap_err();
        clear_fail_mode();

        assert_eq!(error.written.len(), 1);
        assert!(record_path(&h.state.root, "a3f9c1e2").exists());
        assert!(!record_path(&h.state.root, "b7d21f04").exists());
        assert_eq!(h.state.snapshot.load().len(), 1);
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

        state
            .write("a3f9c1e2", Change::Create(draft("a3f9c1e2")))
            .unwrap();
    }

    #[test]
    fn files_missing_is_false_on_draft() {
        let h = harness();
        let record = write_draft(&h, draft("a3f9c1e2"));
        assert!(!record.files_missing);
    }

    #[test]
    fn draft_snapshot_is_none() {
        let h = harness();
        let record = write_draft(&h, draft("a3f9c1e2"));
        assert!(record.snapshot.is_none());
    }

    #[test]
    fn delete_removes_file_snapshot_and_emits() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        h.state.delete("a3f9c1e2").unwrap();

        assert!(!record_path(&h.state.root, "a3f9c1e2").exists());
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
        write_draft(&h, draft("a3f9c1e2"));
        let guard = h.state.write_lock.lock().unwrap();
        let state = Arc::clone(&h.state);
        let handle = thread::spawn(move || state.delete("a3f9c1e2"));
        thread::sleep(Duration::from_millis(30));
        assert!(record_path(&h.state.root, "a3f9c1e2").exists());
        drop(guard);
        handle.join().unwrap().unwrap();
        assert!(!record_path(&h.state.root, "a3f9c1e2").exists());
    }

    #[test]
    fn delete_failure_keeps_file_snapshot_and_events() {
        let h = harness();
        write_draft(&h, draft("a3f9c1e2"));
        let before = h.state.snapshot.load().len();
        let events_before = h.events.lock().unwrap().len();

        set_fail_mode(FailMode::DeleteFile);
        let result = h.state.delete("a3f9c1e2");
        clear_fail_mode();

        assert!(result.is_err());
        assert!(record_path(&h.state.root, "a3f9c1e2").exists());
        assert_eq!(h.state.snapshot.load().len(), before);
        assert_eq!(h.events.lock().unwrap().len(), events_before);
    }

    #[test]
    fn durable_for_matrix() {
        let draft_record = draft("a3f9c1e2");
        assert!(!durable_for(&Change::Create(draft_record)));

        let non_draft_record = non_draft(TaskStatus::Pending);
        assert!(durable_for(&Change::Create(non_draft_record)));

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
    }
}
