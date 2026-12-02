//! 通知判定：只读快照与 `Config`，不读 `logs/`，不改任务状态，不依赖 Tauri。
//!
//! 判定与发送分开：这里只算「该不该发、发什么」；`NotifySink` 由 `lib.rs` 用系统通知实现。
//! `last_notified_batch` 的唯一写者是 `record_batch`；`Runner` 只负责取快照、调用与记 WARN。

use std::sync::Arc;

use crate::app::config::ConfigStore;
use crate::domain::problem::Problem;
use crate::domain::record::TaskRecord;
use crate::domain::status::TaskStatus;

pub const TITLE: &str = "link-video";

/// 系统通知端口。实现方只负责把 `(title, body)` 交给操作系统，不做去重。
pub trait NotifySink: Send + Sync {
    fn notify(&self, title: &str, body: &str) -> Result<(), String>;
}

/// 一条批次的通知内容：只报数字（PRD §提醒）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchSummary {
    pub batch_id: String,
    pub done: u32,
    pub failed: u32,
}

/// 队列空闲：没有 `pending / submitting / running / timeout`（plan §5.5）。
///
/// `draft` 不排队；`unresolved / download_failed` 不占槽、还在看板，也不挡空闲。
pub fn queue_idle(records: &[Arc<TaskRecord>]) -> bool {
    !records.iter().any(|record| {
        matches!(
            record.status,
            TaskStatus::Pending
                | TaskStatus::Submitting
                | TaskStatus::Running
                | TaskStatus::Timeout
        )
    })
}

/// 最近一批：按记录 `updated_at` 取最新，`created_at`、`id` 兜底。
///
/// 多批同时空闲时只报最近一批（plan §5.5 的已知取舍）；`batch_id` 为空的（未发布）不参选。
/// 计数口径：`done` 计「已完成」，`failed` 计 `failed / no_artifact / expired`；
/// `unresolved / download_failed` 不进正文。
pub fn latest_batch(records: &[Arc<TaskRecord>]) -> Option<BatchSummary> {
    let newest = records
        .iter()
        .filter(|record| record.batch_id.is_some())
        .max_by(|a, b| {
            (a.updated_at, a.created_at, &a.id).cmp(&(b.updated_at, b.created_at, &b.id))
        })?;
    let batch_id = newest.batch_id.clone()?;

    let mut done = 0u32;
    let mut failed = 0u32;
    for record in records {
        if record.batch_id.as_deref() != Some(batch_id.as_str()) {
            continue;
        }
        match record.status {
            TaskStatus::Done => done = done.saturating_add(1),
            TaskStatus::Failed | TaskStatus::NoArtifact | TaskStatus::Expired => {
                failed = failed.saturating_add(1)
            }
            _ => {}
        }
    }

    Some(BatchSummary {
        batch_id,
        done,
        failed,
    })
}

/// 正文只报数字，例如「12 条已完成 · 1 条失败」。
pub fn completion_body(done: u32, failed: u32) -> String {
    format!("{done} 条已完成 · {failed} 条失败")
}

/// 限流累计等待（plan §0.5.2）。会话态：不落盘，重启归零。
#[derive(Debug, Clone, Default)]
pub struct RateLimitTracker {
    total_wait_ms: u64,
    /// `0` = 本进程从未提醒过；不用 `Option`，形状与 plan §4.2 一致。
    last_alert_ms: u64,
}

impl RateLimitTracker {
    pub fn record_wait(&mut self, wait_ms: u64) {
        self.total_wait_ms = self.total_wait_ms.saturating_add(wait_ms);
    }

    /// 任一任务转 `Done`：限流结束了，累计清零；`last_alert_ms` 保留，避免立刻再报。
    pub fn reset(&mut self) {
        self.total_wait_ms = 0;
    }

    pub fn total_wait_ms(&self) -> u64 {
        self.total_wait_ms
    }

    /// 达阈值且距上次提醒超过 1 小时才提醒；提醒时打点，随后 1 小时内不再提醒。
    pub fn take_alert(&mut self, now: u64, threshold_hours: u32) -> bool {
        let threshold = u64::from(threshold_hours).saturating_mul(3_600_000);
        if self.total_wait_ms < threshold {
            return false;
        }
        if self.last_alert_ms != 0 && now.saturating_sub(self.last_alert_ms) <= 3_600_000 {
            return false;
        }
        self.last_alert_ms = now;
        true
    }
}

/// `last_notified_batch` 的唯一写者：同一批不重复写盘。
///
/// 写失败由调用方记 WARN，不回写任务、不暂停队列（plan §5.5）。
pub fn record_batch(config: &ConfigStore, batch_id: &str) -> Result<(), Problem> {
    let current = config.get();
    if current.last_notified_batch.as_deref() == Some(batch_id) {
        return Ok(());
    }
    let mut next = (*current).clone();
    next.last_notified_batch = Some(batch_id.to_string());
    config.save(next)
}

pub fn rate_limit_body(total_wait_ms: u64) -> String {
    let hours = (total_wait_ms / 3_600_000).max(1);
    format!("上游限流已累计等待约 {hours} 小时，队列仍在继续")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::record::CURRENT_SCHEMA_VERSION;

    fn record(batch: Option<&str>, status: TaskStatus, updated_at: u64) -> Arc<TaskRecord> {
        Arc::new(TaskRecord {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: format!("{batch:?}-{updated_at}"),
            batch_id: batch.map(str::to_string),
            task_id: Some("2127604932748652544".into()),
            status,
            seq: None,
            prompt: "p".into(),
            model: "SEED_MINI".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: Vec::new(),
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
            snapshot: None,
            created_at: updated_at,
            submitted_at: None,
            state_since_wall: updated_at,
            state_since_mono: None,
            updated_at,
        })
    }

    #[test]
    fn queue_idle_ignores_draft_and_parked_states() {
        let idle = [
            record(Some("b1"), TaskStatus::Draft, 1),
            record(Some("b1"), TaskStatus::Done, 2),
            record(Some("b1"), TaskStatus::Unresolved, 3),
            record(Some("b1"), TaskStatus::DownloadFailed, 4),
            record(Some("b1"), TaskStatus::Failed, 5),
        ];
        assert!(queue_idle(&idle));

        for busy in [
            TaskStatus::Pending,
            TaskStatus::Submitting,
            TaskStatus::Running,
            TaskStatus::Timeout,
        ] {
            let mut records = idle.to_vec();
            records.push(record(Some("b1"), busy, 6));
            assert!(!queue_idle(&records), "{busy:?} 必须挡住空闲");
        }
    }

    #[test]
    fn latest_batch_counts_done_and_hard_failures_only() {
        let records = [
            record(Some("old"), TaskStatus::Done, 10),
            record(Some("old"), TaskStatus::Done, 11),
            record(Some("new"), TaskStatus::Done, 20),
            record(Some("new"), TaskStatus::Failed, 21),
            record(Some("new"), TaskStatus::NoArtifact, 22),
            record(Some("new"), TaskStatus::Expired, 23),
            record(Some("new"), TaskStatus::Unresolved, 24),
            record(Some("new"), TaskStatus::DownloadFailed, 25),
            // 未发布记录更新，但不参选。
            record(None, TaskStatus::Draft, 99),
        ];

        let batch = latest_batch(&records).unwrap();
        assert_eq!(batch.batch_id, "new");
        assert_eq!(batch.done, 1);
        assert_eq!(batch.failed, 3, "failed / no_artifact / expired 计入失败");
        assert_eq!(
            completion_body(batch.done, batch.failed),
            "1 条已完成 · 3 条失败"
        );
    }

    #[test]
    fn latest_batch_is_none_when_nothing_published() {
        let records = [record(None, TaskStatus::Draft, 1)];
        assert!(latest_batch(&records).is_none());
    }

    #[test]
    fn rate_limit_alerts_once_per_hour_and_resets_on_done() {
        let mut tracker = RateLimitTracker::default();

        tracker.record_wait(3_599_999);
        assert!(!tracker.take_alert(10_000_000, 1), "差 1 ms 不算达标");

        tracker.record_wait(1);
        assert!(tracker.take_alert(10_000_000, 1), "达阈值应提醒");

        tracker.record_wait(900_000);
        assert!(
            !tracker.take_alert(10_500_000, 1),
            "距上次提醒不足 1 小时不重复"
        );
        assert!(
            tracker.take_alert(13_600_001, 1),
            "超过 1 小时且仍超阈值，再次提醒"
        );

        tracker.reset();
        assert_eq!(tracker.total_wait_ms(), 0);
        tracker.record_wait(900_000);
        assert!(!tracker.take_alert(20_000_000, 1), "Done 后累计清零");
    }

    #[test]
    fn record_batch_writes_last_notified_batch_once() {
        use crate::adapters::test_support::TempDir;

        let dir = TempDir::new("notify");
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        let config = ConfigStore::load(dir.path()).unwrap();

        record_batch(&config, "b1").unwrap();
        assert_eq!(config.get().last_notified_batch.as_deref(), Some("b1"));

        record_batch(&config, "b1").unwrap();
        assert_eq!(config.get().last_notified_batch.as_deref(), Some("b1"));
    }

    #[test]
    fn rate_limit_body_reports_whole_hours() {
        assert_eq!(
            rate_limit_body(6 * 3_600_000 + 59_000),
            "上游限流已累计等待约 6 小时，队列仍在继续"
        );
        assert!(rate_limit_body(1).contains("约 1 小时"));
    }
}
