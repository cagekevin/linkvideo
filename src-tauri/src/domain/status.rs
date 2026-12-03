//! 任务状态与 11 行状态表。wire、槽位、终态、job 只从 TABLE 取；动作由 `actions()` 从事实算。

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::domain::record::TaskRecord;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskStatus {
    Draft,
    Pending,
    Submitting,
    Running,
    Timeout,
    Unresolved,
    DownloadFailed,
    Done,
    NoArtifact,
    Failed,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Submit,
    Recheck,
    RecheckFinal,
    Redownload,
}

/// 任务中心的分组：`counts` 的四个数与前端筛选同读它（plan 09 §0.3）。
///
/// 不能从 `holds_slot` / `terminal` 推出来：`unresolved` 与 `download_failed` 两列都不是，
/// 但它们属于「已结束」。所以它是表里的一列，不是一条规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Draft,
    Queued,
    Running,
    Finished,
}

impl Stage {
    pub fn wire(self) -> &'static str {
        match self {
            Stage::Draft => "draft",
            Stage::Queued => "queued",
            Stage::Running => "running",
            Stage::Finished => "finished",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StatusRow {
    pub status: TaskStatus,
    pub wire: &'static str,
    pub label: &'static str,
    pub holds_slot: bool,
    pub terminal: bool,
    pub stage: Stage,
    pub job: Option<Job>,
    pub priority: u32,
}

/// 用户能点什么。它是派生真相，不进状态表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

fn expects_video(status: TaskStatus) -> bool {
    matches!(
        status,
        TaskStatus::Done
            | TaskStatus::DownloadFailed
            | TaskStatus::NoArtifact
            | TaskStatus::Failed
            | TaskStatus::Expired
    )
}

/// 动作只由事实决定：本地文件在不在、有没有 `task_id`、是不是终态、是不是待发。
/// `files_present` 由调用方一次算好传进来，`domain` 不碰文件系统。
pub fn actions(record: &TaskRecord, files_present: bool, _now: u64) -> Actions {
    let draft = record.status == TaskStatus::Draft;
    let missing_video = expects_video(record.status) && !files_present;
    let has_file = files_present && record.status == TaskStatus::Done;

    Actions {
        can_edit: draft,
        // 与 `slots_in_use()` 同一个判据：占着并发位的记录不许删，否则本地立刻再取一条，
        // 上游那条却还在跑、还在扣点。删除资格只看状态，不看文件在不在。
        can_delete: !row(record.status).holds_slot,
        can_load_into_editor: has_file,
        can_play: has_file,
        can_open_folder: has_file,
        can_save_to_library: has_file,
        can_download: missing_video && record.task_id.is_some(),
        can_retry: missing_video,
        can_mark_lost: missing_video,
    }
}

/// 11 个状态的唯一属性表。加载顺序、界面、接口、日志都从这里取。
pub const TABLE: [StatusRow; 11] = [
    StatusRow {
        status: TaskStatus::Draft,
        wire: "draft",
        label: "待发",
        holds_slot: false,
        terminal: false,
        stage: Stage::Draft,
        job: None,
        priority: 0,
    },
    StatusRow {
        status: TaskStatus::Pending,
        wire: "pending",
        label: "排队中",
        holds_slot: false,
        terminal: false,
        stage: Stage::Queued,
        job: Some(Job::Submit),
        priority: 2,
    },
    StatusRow {
        status: TaskStatus::Submitting,
        wire: "submitting",
        label: "提交中",
        holds_slot: true,
        terminal: false,
        stage: Stage::Running,
        job: None,
        priority: 99,
    },
    StatusRow {
        status: TaskStatus::Running,
        wire: "running",
        label: "生成中",
        holds_slot: true,
        terminal: false,
        stage: Stage::Running,
        job: Some(Job::Recheck),
        priority: 1,
    },
    StatusRow {
        status: TaskStatus::Timeout,
        wire: "timeout",
        label: "超时",
        holds_slot: true,
        terminal: false,
        stage: Stage::Running,
        job: Some(Job::Recheck),
        priority: 0,
    },
    StatusRow {
        status: TaskStatus::Unresolved,
        wire: "unresolved",
        label: "未解决",
        holds_slot: false,
        terminal: false,
        // 不占槽、也不是终态，但「这一轮已经结束」—— 只能由这一列说清。
        stage: Stage::Finished,
        job: Some(Job::RecheckFinal),
        priority: 3,
    },
    StatusRow {
        status: TaskStatus::DownloadFailed,
        wire: "download_failed",
        label: "下载失败",
        holds_slot: false,
        terminal: false,
        stage: Stage::Finished,
        job: Some(Job::Redownload),
        priority: 4,
    },
    StatusRow {
        status: TaskStatus::Done,
        wire: "done",
        label: "已完成",
        holds_slot: false,
        terminal: true,
        stage: Stage::Finished,
        job: None,
        priority: 99,
    },
    StatusRow {
        status: TaskStatus::NoArtifact,
        wire: "no_artifact",
        label: "无产物",
        holds_slot: false,
        terminal: true,
        stage: Stage::Finished,
        job: None,
        priority: 99,
    },
    StatusRow {
        status: TaskStatus::Failed,
        wire: "failed",
        label: "失败",
        holds_slot: false,
        terminal: true,
        stage: Stage::Finished,
        job: None,
        priority: 99,
    },
    StatusRow {
        status: TaskStatus::Expired,
        wire: "expired",
        label: "已失效",
        holds_slot: false,
        terminal: true,
        stage: Stage::Finished,
        job: None,
        priority: 99,
    },
];

pub fn row(status: TaskStatus) -> &'static StatusRow {
    TABLE
        .iter()
        .find(|r| r.status == status)
        .expect("状态表漏了这个状态")
}

/// 分组唯一读法：查表的一列，不写第二套 if/else。
pub fn stage(status: TaskStatus) -> Stage {
    row(status).stage
}

impl TaskStatus {
    /// 唯一 wire 来源：状态表。
    pub fn wire(self) -> &'static str {
        row(self).wire
    }
}

impl Serialize for TaskStatus {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.wire())
    }
}

impl<'de> Deserialize<'de> for TaskStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        use serde::de::Error as _;

        let value = String::deserialize(deserializer)?;
        TABLE
            .iter()
            .find(|r| r.wire == value)
            .map(|r| r.status)
            .ok_or_else(|| D::Error::custom(format!("未知状态码: {value}")))
    }
}

/// 迁移白名单；不在表里的迁移一律拒绝。
pub fn can_transition(from: TaskStatus, to: TaskStatus) -> bool {
    use TaskStatus::*;

    const LEGAL: &[(TaskStatus, TaskStatus)] = &[
        (Draft, Pending),
        (Pending, Submitting),
        (Submitting, Running),
        (Submitting, Pending),
        (Submitting, Failed),
        (Running, Done),
        (Running, DownloadFailed),
        (Running, NoArtifact),
        (Running, Failed),
        (Running, Timeout),
        (Running, Expired),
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
        (DownloadFailed, Done),
        (Failed, Pending),
        (Expired, Pending),
        (NoArtifact, Pending),
        // P4 手动动作（plan §0.4 / §0.11）：重试把终态拉回队列，补下载把「上游后来给了产物」写成完成。
        (Done, Pending),
        (DownloadFailed, Pending),
        (NoArtifact, Done),
        (Failed, Done),
        (Expired, Done),
    ];

    LEGAL.contains(&(from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [TaskStatus; 11] = [
        TaskStatus::Draft,
        TaskStatus::Pending,
        TaskStatus::Submitting,
        TaskStatus::Running,
        TaskStatus::Timeout,
        TaskStatus::Unresolved,
        TaskStatus::DownloadFailed,
        TaskStatus::Done,
        TaskStatus::NoArtifact,
        TaskStatus::Failed,
        TaskStatus::Expired,
    ];

    #[test]
    fn status_table_11_rows() {
        assert_eq!(TABLE.len(), 11);
        for status in ALL {
            let r = row(status);
            assert_eq!(r.status, status);
            assert_eq!(
                serde_json::to_string(&status).unwrap(),
                format!("\"{}\"", r.wire)
            );
        }
        assert_eq!(TABLE.iter().filter(|r| r.holds_slot).count(), 3);
        assert_eq!(TABLE.iter().filter(|r| r.terminal).count(), 4);
    }

    #[test]
    fn stage_mapping_covers_all_eleven() {
        // 11 行逐一断言：分组只由表里这一列说了算（plan 09 §0.3）。
        assert_eq!(stage(TaskStatus::Draft).wire(), "draft");
        assert_eq!(stage(TaskStatus::Pending).wire(), "queued");
        assert_eq!(stage(TaskStatus::Submitting).wire(), "running");
        assert_eq!(stage(TaskStatus::Running).wire(), "running");
        assert_eq!(stage(TaskStatus::Timeout).wire(), "running");
        // 不占槽、也不是终态，但这一轮已经结束 —— 只有这一列说得出。
        assert_eq!(stage(TaskStatus::Unresolved).wire(), "finished");
        assert_eq!(stage(TaskStatus::DownloadFailed).wire(), "finished");
        assert_eq!(stage(TaskStatus::Done).wire(), "finished");
        assert_eq!(stage(TaskStatus::NoArtifact).wire(), "finished");
        assert_eq!(stage(TaskStatus::Failed).wire(), "finished");
        assert_eq!(stage(TaskStatus::Expired).wire(), "finished");
    }

    #[test]
    fn can_transition_whitelist() {
        assert!(can_transition(TaskStatus::Draft, TaskStatus::Pending));
        assert!(can_transition(TaskStatus::Submitting, TaskStatus::Running));
        assert!(can_transition(TaskStatus::Timeout, TaskStatus::Unresolved));
        assert!(can_transition(TaskStatus::Expired, TaskStatus::Pending));
        // 手动重试：Done / DownloadFailed 也能回队列（PRD §11「重试不按状态做例外」）。
        assert!(can_transition(TaskStatus::Done, TaskStatus::Pending));
        assert!(can_transition(
            TaskStatus::DownloadFailed,
            TaskStatus::Pending
        ));
        // 手动补下载：上游后来真给了产物。
        assert!(can_transition(TaskStatus::NoArtifact, TaskStatus::Done));
        assert!(can_transition(TaskStatus::Failed, TaskStatus::Done));
        assert!(can_transition(TaskStatus::Expired, TaskStatus::Done));
        assert!(!can_transition(TaskStatus::Done, TaskStatus::Running));
        assert!(!can_transition(TaskStatus::Draft, TaskStatus::Done));
        assert!(!can_transition(TaskStatus::Pending, TaskStatus::Running));
    }

    #[test]
    fn task_status_wires_are_snake_case() {
        assert_eq!(TaskStatus::Draft.wire(), "draft");
        assert_eq!(TaskStatus::DownloadFailed.wire(), "download_failed");
        assert_eq!(TaskStatus::NoArtifact.wire(), "no_artifact");
        assert_eq!(
            serde_json::to_string(&TaskStatus::DownloadFailed).unwrap(),
            "\"download_failed\""
        );
        assert_eq!(
            serde_json::from_str::<TaskStatus>("\"no_artifact\"").unwrap(),
            TaskStatus::NoArtifact
        );
        assert!(serde_json::from_str::<TaskStatus>("\"downloadFailed\"").is_err());
    }

    fn record(status: TaskStatus, task_id: Option<&str>) -> TaskRecord {
        let mut record: TaskRecord =
            serde_json::from_str(include_str!("../../tests/fixtures/record.json")).unwrap();
        record.status = status;
        record.task_id = task_id.map(str::to_string);
        record
    }

    #[test]
    fn actions_come_from_facts_not_status() {
        let with_file = actions(
            &record(TaskStatus::Done, Some("2127604932748652544")),
            true,
            0,
        );
        assert!(with_file.can_play);
        assert!(with_file.can_open_folder);
        assert!(with_file.can_save_to_library);
        assert!(with_file.can_load_into_editor);
        assert!(with_file.can_delete);
        assert!(!with_file.can_download);
        assert!(!with_file.can_retry);
        assert!(!with_file.can_mark_lost);

        let missing_file = actions(
            &record(TaskStatus::Done, Some("2127604932748652544")),
            false,
            0,
        );
        assert!(missing_file.can_download);
        assert!(missing_file.can_retry);
        assert!(missing_file.can_mark_lost);
        assert!(!missing_file.can_play);

        let failed_without_task = actions(&record(TaskStatus::Failed, None), false, 0);
        assert!(
            failed_without_task.can_retry,
            "重试按参数重发，不需要 task_id"
        );
        assert!(
            !failed_without_task.can_download,
            "没有 task_id 就不能补下载"
        );

        let draft = actions(&record(TaskStatus::Draft, None), false, 0);
        assert!(draft.can_edit);
        assert!(!draft.can_retry);
        assert!(!draft.can_download);

        let running = actions(
            &record(TaskStatus::Running, Some("2127604932748652544")),
            false,
            0,
        );
        assert!(!running.can_retry, "还在生成中不提供重试");
        assert!(!running.can_download, "还没到产物阶段不提供下载");
    }

    #[test]
    fn delete_is_blocked_exactly_by_holds_slot() {
        for status in ALL {
            let allowed = actions(&record(status, None), false, 0).can_delete;
            assert_eq!(
                allowed,
                !row(status).holds_slot,
                "{} 的删除资格必须与 holds_slot 一致",
                status.wire()
            );
        }

        let blocked: Vec<&str> = ALL
            .iter()
            .filter(|status| row(**status).holds_slot)
            .map(|status| status.wire())
            .collect();
        assert_eq!(blocked, vec!["submitting", "running", "timeout"]);
    }
}
