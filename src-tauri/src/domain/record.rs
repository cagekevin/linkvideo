//! 一条任务的持久形状。恢复读取与落盘使用同一个 serde 形状。

use serde::{Deserialize, Serialize};

use crate::domain::problem::Problem;
use crate::domain::spec::Spec;
use crate::domain::status::TaskStatus;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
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
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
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
#[serde(rename_all = "camelCase")]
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

/// 每个状态的额外约束；`now` 由调用方的 Clock 传入。
pub fn check_invariants(record: &TaskRecord, now: u64) -> Result<(), Problem> {
    let err = |message: &str| Err(Problem::internal_at(now, message));

    if record.status == TaskStatus::Draft {
        if record.snapshot.is_some() {
            return err("draft 不该有 snapshot");
        }
    } else if record.snapshot.is_none() {
        return err("非 draft 必须有 snapshot");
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
            if record.seq.is_some() {
                return err("pending 不该有 seq");
            }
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

    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn draft() -> TaskRecord {
        TaskRecord {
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
            snapshot: None,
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
    fn invariants_per_status() {
        let now = 42;

        assert!(check_invariants(&draft(), now).is_ok());

        let mut missing_seq = draft();
        missing_seq.seq = None;
        let problem = check_invariants(&missing_seq, now).unwrap_err();
        assert_eq!(problem.at, now);
        assert!(problem.message.contains("seq"));

        let mut draft_with_snapshot = draft();
        draft_with_snapshot.snapshot = Some(snapshot());
        assert!(check_invariants(&draft_with_snapshot, now).is_err());

        let mut pending = non_draft(TaskStatus::Pending);
        pending.task_id = None;
        assert!(check_invariants(&pending, now).is_ok());
        pending.task_id = Some("2127604932748652544".into());
        assert!(check_invariants(&pending, now).is_err());
        pending.task_id = None;
        pending.seq = Some(1);
        assert!(check_invariants(&pending, now).is_err());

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
    fn record_serde_camel_case_and_status_wire() {
        let value = serde_json::to_value(draft()).unwrap();

        assert_eq!(value["id"], "a3f9c1e2");
        assert_eq!(value["batchId"], Value::Null);
        assert_eq!(value["taskId"], Value::Null);
        assert_eq!(value["status"], "draft");
        assert_eq!(value["stateSinceWall"], 1);
        assert_eq!(value["filesMissing"], false);
        assert_eq!(value["snapshot"], Value::Null);
        assert!(value.get("stateSinceMono").is_none());
    }

    #[test]
    fn record_snapshot_is_null_for_draft() {
        let value = serde_json::to_value(draft()).unwrap();
        assert_eq!(value["snapshot"], Value::Null);
    }
}
