//! 任务状态与 11 行状态表。wire、能力布尔、槽位都只从 TABLE 取。

use serde::{Deserialize, Deserializer, Serialize, Serializer};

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

#[derive(Debug, Clone, Copy)]
pub struct StatusRow {
    pub status: TaskStatus,
    pub wire: &'static str,
    pub label: &'static str,
    pub holds_slot: bool,
    pub terminal: bool,
    pub job: Option<Job>,
    pub priority: u32,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_retry: bool,
    pub can_redownload: bool,
    pub can_load_into_editor: bool,
    pub can_play: bool,
    pub can_relocate: bool,
    pub can_mark_lost: bool,
}

/// 11 个状态的唯一属性表。加载顺序、界面、接口、日志都从这里取。
pub const TABLE: [StatusRow; 11] = [
    StatusRow {
        status: TaskStatus::Draft,
        wire: "draft",
        label: "待发",
        holds_slot: false,
        terminal: false,
        job: None,
        priority: 0,
        can_edit: true,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: false,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Pending,
        wire: "pending",
        label: "排队中",
        holds_slot: false,
        terminal: false,
        job: Some(Job::Submit),
        priority: 2,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: false,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Submitting,
        wire: "submitting",
        label: "提交中",
        holds_slot: true,
        terminal: false,
        job: None,
        priority: 99,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: false,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Running,
        wire: "running",
        label: "生成中",
        holds_slot: true,
        terminal: false,
        job: Some(Job::Recheck),
        priority: 1,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: false,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Timeout,
        wire: "timeout",
        label: "超时",
        holds_slot: true,
        terminal: false,
        job: Some(Job::Recheck),
        priority: 0,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: false,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Unresolved,
        wire: "unresolved",
        label: "未解决",
        holds_slot: false,
        terminal: false,
        job: Some(Job::RecheckFinal),
        priority: 3,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: false,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::DownloadFailed,
        wire: "download_failed",
        label: "下载失败",
        holds_slot: false,
        terminal: false,
        job: Some(Job::Redownload),
        priority: 4,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: true,
        can_load_into_editor: false,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Done,
        wire: "done",
        label: "已完成",
        holds_slot: false,
        terminal: true,
        job: None,
        priority: 99,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: true,
        can_load_into_editor: true,
        can_play: true,
        can_relocate: true,
        can_mark_lost: true,
    },
    StatusRow {
        status: TaskStatus::NoArtifact,
        wire: "no_artifact",
        label: "无产物",
        holds_slot: false,
        terminal: true,
        job: None,
        priority: 99,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: true,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Failed,
        wire: "failed",
        label: "失败",
        holds_slot: false,
        terminal: true,
        job: None,
        priority: 99,
        can_edit: false,
        can_delete: true,
        can_retry: true,
        can_redownload: false,
        can_load_into_editor: true,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
    StatusRow {
        status: TaskStatus::Expired,
        wire: "expired",
        label: "已失效",
        holds_slot: false,
        terminal: true,
        job: None,
        priority: 99,
        can_edit: false,
        can_delete: true,
        can_retry: false,
        can_redownload: false,
        can_load_into_editor: true,
        can_play: false,
        can_relocate: false,
        can_mark_lost: false,
    },
];

pub fn row(status: TaskStatus) -> &'static StatusRow {
    TABLE
        .iter()
        .find(|r| r.status == status)
        .expect("状态表漏了这个状态")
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
    fn can_transition_whitelist() {
        assert!(can_transition(TaskStatus::Draft, TaskStatus::Pending));
        assert!(can_transition(TaskStatus::Submitting, TaskStatus::Running));
        assert!(can_transition(TaskStatus::Timeout, TaskStatus::Unresolved));
        assert!(can_transition(TaskStatus::Expired, TaskStatus::Pending));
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
}
