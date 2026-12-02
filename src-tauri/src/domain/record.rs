//! 一条任务的持久形状。恢复读取与落盘使用同一个 serde 形状。
//!
//! 持久类型一律 `deny_unknown_fields`：v1 的未知字段是错误，不是可忽略的扩展。
//! 新增、改名或删除任何持久字段，都必须同时 bump `CURRENT_SCHEMA_VERSION`。

use serde::{Deserialize, Serialize};

use crate::domain::problem::Problem;
use crate::domain::spec::Spec;
use crate::domain::status::TaskStatus;

/// 持久记录的唯一版本号；探针先读它，未来版本直接拒，不进严格解析。
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// P0 落盘的记录没有这个字段，缺省按当前版本读。
fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskRecord {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub id: String,
    pub batch_id: Option<String>,
    pub task_id: Option<String>,
    pub status: TaskStatus,
    pub seq: Option<u32>,

    pub prompt: String,
    pub model: String,
    pub resolution: String,
    pub ratio: Option<String>,
    pub duration: u32,
    pub voice: bool,
    pub images: Vec<Spec>,

    pub files: Vec<FileEntry>,
    /// v1 遗留字段：P2 起不再写、不再读；文件在不在由 `view` 的 `stat` 裁决。
    /// 删除它要 bump `CURRENT_SCHEMA_VERSION` 并提供 v1→v2 迁移，P2 只记债。
    pub files_missing: bool,
    pub relocated_from: Option<String>,
    pub lost: bool,

    pub error: Option<Problem>,
    pub attempts: Vec<Attempt>,
    pub attempt_count: u32,
    pub upload_attempts: u32,
    pub download_attempts: u32,
    pub timeout_count: u32,
    pub busy_retries: u32,
    pub gone_count: u32,
    pub ready_at: u64,

    pub snapshot: Option<TaskSnapshot>,

    pub created_at: u64,
    pub submitted_at: Option<u64>,
    pub state_since_wall: u64,
    #[serde(skip)]
    pub state_since_mono: Option<u64>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    pub at: u64,
    pub task_id: Option<String>,
    pub status: AttemptStatus,
    pub error: Option<Problem>,
    pub points: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Submitting,
    Accepted,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskSnapshot {
    pub task_timeout_min: u32,
    pub max_timeouts: u32,
    pub poll_interval_sec: u32,
    pub max_attempts: u32,
    pub max_busy_retries: u32,
    pub download_retries: u32,
    pub concurrency: usize,
    pub taken_at: u64,
}

impl TaskSnapshot {
    /// 入队那一刻把设置固化进这条记录；之后改设置不影响它。
    pub fn from(config: &crate::domain::config::Config, now: u64) -> Self {
        Self {
            task_timeout_min: config.task_timeout_min,
            max_timeouts: config.max_timeouts,
            poll_interval_sec: config.poll_interval_sec,
            max_attempts: config.max_attempts,
            max_busy_retries: config.max_busy_retries,
            download_retries: config.download_retries,
            concurrency: config.concurrency,
            taken_at: now,
        }
    }
}

/// 一条记录在当前状态里已经持续多久（毫秒）。
///
/// 单调钟只在同一次进程启动内有意义：有 `state_since_mono` 就用它做差，重启后为 `None`
/// 时退回墙钟。一律 `saturating_sub`，墙钟回拨返回 0，不返回负数。
/// 调用方若发现 `now_wall < state_since_wall` 且 `state_since_mono.is_none()`，
/// 应记一条 WARN —— 那是墙钟被回拨过，读数只能当下限用。
pub fn elapsed_since_state(record: &TaskRecord, now_wall: u64, now_mono: u64) -> u64 {
    match record.state_since_mono {
        Some(mono) => now_mono.saturating_sub(mono),
        None => now_wall.saturating_sub(record.state_since_wall),
    }
}

/// 每个状态的额外约束；`now` 由调用方的 Clock 传入。
pub fn check_invariants(record: &TaskRecord, now: u64) -> Result<(), Problem> {
    let err = |message: &str| Err(Problem::internal_at(now, message));

    if record.snapshot.is_none() {
        return err("记录必须有 snapshot");
    }

    match record.status {
        TaskStatus::Draft => {
            if record.task_id.is_some() {
                return err("draft 不该有 task_id");
            }
            if record.batch_id.is_some() {
                return err("draft 不该有 batch_id");
            }
            if record.seq.is_none() {
                return err("draft 必须有 seq");
            }
        }
        TaskStatus::Pending => {
            if record.task_id.is_some() {
                return err("pending 不该有 task_id");
            }
            // `seq` 放行：PRD §7 要求「发布顺序 = 提交顺序」，重启后靠它重建（plan §0.5.1）。
        }
        TaskStatus::Submitting => {
            if record.task_id.is_some() {
                return err("submitting 不该有 task_id");
            }
        }
        TaskStatus::Running | TaskStatus::Unresolved | TaskStatus::DownloadFailed => {
            if record.task_id.is_none() {
                return err("该状态必须有 task_id");
            }
        }
        TaskStatus::Timeout => {
            if record.task_id.is_none() {
                return err("timeout 必须有 task_id");
            }
            if record.timeout_count < 1 {
                return err("timeout 的 timeout_count 必须 >= 1");
            }
        }
        TaskStatus::Expired => {
            if record.task_id.is_none() {
                return err("expired 必须有 task_id");
            }
        }
        TaskStatus::Done => {
            if record.files.is_empty() && !record.lost {
                return err("done 必须有产物");
            }
        }
        TaskStatus::NoArtifact => {
            if !record.files.is_empty() {
                return err("no_artifact 不该有产物");
            }
        }
        TaskStatus::Failed => {}
    }

    // `seq` 只活在还没开始跑的两档：`draft`（待发顺序）与 `pending`（队内顺序）。
    // 认领成 `submitting` 时必须清掉，否则看板顺序与调度顺序会分叉。
    if record.seq.is_some() && !matches!(record.status, TaskStatus::Draft | TaskStatus::Pending) {
        return err("submitting 及之后不该有 seq");
    }

    // 记录自洽：调度按 `attempt_count` 判上限，账本按 `attempts` 求和，两边必须是同一件事。
    // 不是相等：上传失败 / AuthFailed / Hard / Concurrency / RateLimit 只追加 `attempts`，
    // 只有 Transient 增加 `attempt_count`；重试会重置 `attempt_count` 而保留 `attempts`。
    if u64::from(record.attempt_count) > record.attempts.len() as u64 {
        return err("attempt_count 不能大于 attempts 长度");
    }
    if record.created_at > record.updated_at {
        return err("created_at 不能晚于 updated_at");
    }
    if record.state_since_wall > record.updated_at {
        return err("state_since_wall 不能晚于 updated_at");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn draft() -> TaskRecord {
        TaskRecord {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: "a3f9c1e2".into(),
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
            created_at: 1,
            submitted_at: None,
            state_since_wall: 1,
            state_since_mono: Some(2),
            updated_at: 1,
        }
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

    fn non_draft(status: TaskStatus) -> TaskRecord {
        let mut record = draft();
        record.status = status;
        record.seq = None;
        record.snapshot = Some(snapshot());
        record.task_id = Some("2127604932748652544".into());
        record
    }

    #[test]
    fn snapshot_from_copies_config_fields() {
        let config = crate::domain::config::Config {
            task_timeout_min: 7,
            max_timeouts: 2,
            poll_interval_sec: 30,
            max_attempts: 5,
            max_busy_retries: 9,
            download_retries: 4,
            concurrency: 3,
            ..Default::default()
        };

        let snapshot = TaskSnapshot::from(&config, 123);

        assert_eq!(snapshot.task_timeout_min, 7);
        assert_eq!(snapshot.max_timeouts, 2);
        assert_eq!(snapshot.poll_interval_sec, 30);
        assert_eq!(snapshot.max_attempts, 5);
        assert_eq!(snapshot.max_busy_retries, 9);
        assert_eq!(snapshot.download_retries, 4);
        assert_eq!(snapshot.concurrency, 3);
        assert_eq!(snapshot.taken_at, 123);
    }

    #[test]
    fn invariants_per_status() {
        let now = 42;

        assert!(check_invariants(&draft(), now).is_ok());

        let mut missing_seq = draft();
        missing_seq.seq = None;
        let problem = check_invariants(&missing_seq, now).unwrap_err();
        assert_eq!(problem.at, now);
        assert!(problem.message.contains("seq"));

        let mut draft_without_snapshot = draft();
        draft_without_snapshot.snapshot = None;
        assert!(check_invariants(&draft_without_snapshot, now).is_err());

        let mut pending = non_draft(TaskStatus::Pending);
        pending.task_id = None;
        assert!(check_invariants(&pending, now).is_ok());
        pending.task_id = Some("2127604932748652544".into());
        assert!(check_invariants(&pending, now).is_err());
        pending.task_id = None;
        // pending 放行 seq（plan §0.5.1）：新发布带 seq，存量可无。
        pending.seq = Some(1);
        assert!(check_invariants(&pending, now).is_ok());
        pending.seq = None;
        assert!(check_invariants(&pending, now).is_ok());

        let mut submitting = non_draft(TaskStatus::Submitting);
        submitting.task_id = None;
        assert!(check_invariants(&submitting, now).is_ok());
        submitting.task_id = Some("2127604932748652544".into());
        assert!(check_invariants(&submitting, now).is_err());

        for status in [
            TaskStatus::Running,
            TaskStatus::Unresolved,
            TaskStatus::DownloadFailed,
        ] {
            let mut record = non_draft(status);
            assert!(check_invariants(&record, now).is_ok());
            record.task_id = None;
            assert!(check_invariants(&record, now).is_err());
            record.task_id = Some("2127604932748652544".into());
            record.snapshot = None;
            assert!(check_invariants(&record, now).is_err());
        }

        let mut timeout = non_draft(TaskStatus::Timeout);
        timeout.timeout_count = 0;
        assert!(check_invariants(&timeout, now).is_err());
        timeout.timeout_count = 1;
        assert!(check_invariants(&timeout, now).is_ok());
        timeout.task_id = None;
        assert!(check_invariants(&timeout, now).is_err());

        let mut expired = non_draft(TaskStatus::Expired);
        assert!(check_invariants(&expired, now).is_ok());
        expired.task_id = None;
        assert!(check_invariants(&expired, now).is_err());

        let mut done = non_draft(TaskStatus::Done);
        assert!(check_invariants(&done, now).is_err());
        done.lost = true;
        assert!(check_invariants(&done, now).is_ok());
        done.lost = false;
        done.files.push(FileEntry {
            path: "2026-12-01/a3f9c1e2.mp4".into(),
            name: "a3f9c1e2.mp4".into(),
            bytes: 1,
        });
        assert!(check_invariants(&done, now).is_ok());

        let mut no_artifact = non_draft(TaskStatus::NoArtifact);
        assert!(check_invariants(&no_artifact, now).is_ok());
        no_artifact.files = done.files.clone();
        assert!(check_invariants(&no_artifact, now).is_err());

        assert!(check_invariants(&non_draft(TaskStatus::Failed), now).is_ok());
    }

    #[test]
    fn seq_belongs_to_unstarted_statuses_only() {
        let now = 42;

        // pending：有 seq 合法，无 seq 也合法（P2 存量）。
        let mut pending = non_draft(TaskStatus::Pending);
        pending.task_id = None;
        pending.seq = Some(3);
        assert!(check_invariants(&pending, now).is_ok());

        // 已开始跑的状态一律不许带 seq：认领时没清掉就是写入口漏了。
        for status in [
            TaskStatus::Submitting,
            TaskStatus::Running,
            TaskStatus::Timeout,
            TaskStatus::Unresolved,
            TaskStatus::DownloadFailed,
            TaskStatus::NoArtifact,
            TaskStatus::Failed,
            TaskStatus::Expired,
        ] {
            let mut record = non_draft(status);
            if status == TaskStatus::Submitting {
                // submitting 不该有 task_id，non_draft 会给它补一个。
                record.task_id = None;
            }
            if status == TaskStatus::Timeout {
                record.timeout_count = 1;
            }
            assert!(
                check_invariants(&record, now).is_ok(),
                "{status:?} 基线应合法"
            );
            record.seq = Some(5);
            let problem = check_invariants(&record, now).unwrap_err();
            assert!(
                problem.message.contains("seq"),
                "{status:?} 带 seq 应被拒，实际: {}",
                problem.message
            );
        }

        // done 需要产物或 lost 才合法，单独构造。
        let mut done = non_draft(TaskStatus::Done);
        done.lost = true;
        assert!(check_invariants(&done, now).is_ok());
        done.seq = Some(5);
        assert!(check_invariants(&done, now).is_err());
    }

    fn attempt(at: u64) -> Attempt {
        Attempt {
            at,
            task_id: None,
            status: AttemptStatus::Accepted,
            error: None,
            points: None,
        }
    }

    #[test]
    fn elapsed_uses_mono_within_process() {
        let mut record = draft();
        record.state_since_mono = Some(1_000);
        record.state_since_wall = 5;

        // 进程内只认单调钟：墙钟差 9994 被忽略。
        assert_eq!(elapsed_since_state(&record, 9_999, 1_500), 500);
    }

    #[test]
    fn elapsed_falls_back_to_wall_after_restart() {
        let mut record = draft();
        record.state_since_mono = None;
        record.state_since_wall = 1_000;

        assert_eq!(elapsed_since_state(&record, 1_750, 42), 750);
    }

    #[test]
    fn elapsed_clamps_on_clock_rollback() {
        let mut record = draft();
        record.state_since_mono = None;
        record.state_since_wall = 2_000;

        assert_eq!(elapsed_since_state(&record, 1_500, 0), 0);
    }

    #[test]
    fn invariants_attempt_count_not_above_attempts() {
        let now = 42;

        let mut record = draft();
        record.attempt_count = 2;
        let problem = check_invariants(&record, now).unwrap_err();
        assert!(problem.message.contains("attempt_count"));

        record.attempts = vec![attempt(1), attempt(2)];
        assert!(check_invariants(&record, now).is_ok());

        // 上传失败只追加 attempts、不加 attempt_count：2 次尝试、1 次计数合法。
        record.attempt_count = 1;
        assert!(check_invariants(&record, now).is_ok());
    }

    #[test]
    fn invariants_timestamps_ordered() {
        let now = 42;

        let mut late_created = draft();
        late_created.created_at = late_created.updated_at + 1;
        let problem = check_invariants(&late_created, now).unwrap_err();
        assert!(problem.message.contains("created_at"));

        let mut late_state = draft();
        late_state.state_since_wall = late_state.updated_at + 1;
        let problem = check_invariants(&late_state, now).unwrap_err();
        assert!(problem.message.contains("state_since_wall"));
    }

    #[test]
    fn record_missing_schema_version_defaults_to_v1() {
        let mut value = serde_json::to_value(draft()).unwrap();
        value.as_object_mut().unwrap().remove("schemaVersion");

        let record: TaskRecord = serde_json::from_value(value).unwrap();

        assert_eq!(record.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(serde_json::to_value(record).unwrap()["schemaVersion"], 1);
    }

    #[test]
    fn record_serde_camel_case_and_status_wire() {
        let value = serde_json::to_value(draft()).unwrap();

        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["id"], "a3f9c1e2");
        assert_eq!(value["batchId"], Value::Null);
        assert_eq!(value["taskId"], Value::Null);
        assert_eq!(value["status"], "draft");
        assert_eq!(value["stateSinceWall"], 1);
        assert_eq!(value["filesMissing"], false);
        assert!(value["snapshot"].is_object());
        assert!(value.get("stateSinceMono").is_none());
    }

    #[test]
    fn record_snapshot_is_present_for_draft() {
        let value = serde_json::to_value(draft()).unwrap();
        assert!(value["snapshot"].is_object());
    }
}
