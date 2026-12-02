//! 事件形状与进程内 sink。P0 不接 Tauri，测试用 RecordingSink，生产用 NoopSink。

use std::sync::Arc;

use serde::Serialize;

use crate::domain::problem::Problem;
use crate::domain::record::TaskRecord;
use crate::domain::status::TaskStatus;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Changed {
        id: String,
        status: TaskStatus,
    },
    Deleted {
        id: String,
    },
    BulkChanged,
    PublishProgress {
        #[serde(rename = "batchId")]
        batch_id: String,
        done: u32,
        total: u32,
    },
    PublishDone {
        #[serde(rename = "batchId")]
        batch_id: String,
    },
    StorageFailed {
        problem: Problem,
    },
    Paused {
        reason: PauseReason,
    },
    Resumed,
    OnlineChanged {
        online: bool,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PauseReason {
    AuthFailed { problem: Problem },
    StorageFailure { problem: Problem },
    UserRequested,
}

pub trait EventSink: Send + Sync {
    fn send(&self, event: Event);
}

pub struct NoopSink;

impl EventSink for NoopSink {
    fn send(&self, _event: Event) {}
}

/// 可克隆的发射器：`startup` 要把同一份 sink 同时给 `AppState` 与 `OnlineListener`。
#[derive(Clone)]
pub struct Events {
    sink: Arc<dyn EventSink>,
}

impl Events {
    pub fn new(sink: Arc<dyn EventSink>) -> Self {
        Self { sink }
    }

    pub fn noop() -> Self {
        Self::new(Arc::new(NoopSink))
    }

    pub fn emit(&self, event: Event) {
        self.sink.send(event);
    }

    pub fn changed(&self, record: &TaskRecord) {
        self.emit(Event::Changed {
            id: record.id.clone(),
            status: record.status,
        });
    }

    pub fn deleted(&self, id: &str) {
        self.emit(Event::Deleted { id: id.to_string() });
    }

    pub fn bulk_changed(&self) {
        self.emit(Event::BulkChanged);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn event_payload_camel_case() {
        let value = serde_json::to_value(Event::PublishProgress {
            batch_id: "b7d21f04".into(),
            done: 1,
            total: 12,
        })
        .unwrap();

        assert_eq!(value["type"], "publish_progress");
        assert_eq!(value["batchId"], "b7d21f04");
        assert_eq!(value["done"], 1);
        assert_eq!(value["total"], 12);

        let value = serde_json::to_value(Event::PublishDone {
            batch_id: "b7d21f04".into(),
        })
        .unwrap();
        assert_eq!(value["type"], "publish_done");
        assert_eq!(value["batchId"], "b7d21f04");

        let value = serde_json::to_value(Event::OnlineChanged { online: true }).unwrap();
        assert_eq!(value["type"], "online_changed");
        assert_eq!(value["online"], true);

        let value: Value = serde_json::to_value(Event::Resumed).unwrap();
        assert_eq!(value["type"], "resumed");
    }
}
