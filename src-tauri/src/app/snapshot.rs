//! 进程内只读全量视图。写只改索引（O(log n)），读只在脏时物化一次指针数组。
//!
//! 一次写之后第一次 `load()` 复制 n 个 `Arc<TaskRecord>` 指针并分配一个 Vec，
//! 之后到下次写之前都是 O(1) 的 `Arc` 克隆；记录内容从不复制。

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};

use crate::domain::record::TaskRecord;

/// 全序键：`(created_at, seq [None 在后], id)`。装载排序与 `order` 共用这一个定义。
type SortKey = (u64, u32, String);

/// 唯一排序规则：`(created_at, seq [None 在后], id)`。装载排序与 `order` 都从这里取。
pub(crate) fn sort_key(record: &TaskRecord) -> (u64, u32, &str) {
    (
        record.created_at,
        record.seq.unwrap_or(u32::MAX),
        record.id.as_str(),
    )
}

fn owned_key(record: &TaskRecord) -> SortKey {
    let (created_at, seq, id) = sort_key(record);
    (created_at, seq, id.to_string())
}

/// 装载路径（`records::scan_logs`）用同一条规则排序，不留第二份比较器。
pub(crate) fn sort_records(records: &mut [TaskRecord]) {
    records.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
}

#[derive(Default)]
struct Inner {
    by_id: HashMap<String, Arc<TaskRecord>>,
    order: BTreeMap<SortKey, String>,
    /// 脏时置空：任何写都让缓存失效，读时按 `order` 重新物化。
    view: Option<Arc<Vec<Arc<TaskRecord>>>>,
}

pub struct Snapshot {
    inner: RwLock<Inner>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            inner: RwLock::new(Inner::default()),
        }
    }
}

impl Snapshot {
    /// 顺序视图：只在脏时物化一次，之后返回同一个 `Arc<Vec<..>>`。
    pub fn load(&self) -> Arc<Vec<Arc<TaskRecord>>> {
        {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(view) = &guard.view {
                return Arc::clone(view);
            }
        }

        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(view) = &guard.view {
            return Arc::clone(view);
        }
        let view: Vec<Arc<TaskRecord>> = guard
            .order
            .values()
            .filter_map(|id| guard.by_id.get(id).cloned())
            .collect();
        let view = Arc::new(view);
        guard.view = Some(Arc::clone(&view));
        view
    }

    /// 单条读取：命中时返回同一条 `Arc`，不复制记录内容。
    pub fn get(&self, id: &str) -> Option<Arc<TaskRecord>> {
        self.inner
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .by_id
            .get(id)
            .cloned()
    }

    pub fn upsert(&self, record: TaskRecord) {
        self.write().upsert(record);
    }

    pub fn merge(&self, records: Vec<TaskRecord>) {
        let mut guard = self.write();
        for record in records {
            guard.upsert(record);
        }
    }

    pub fn remove(&self, id: &str) {
        let mut guard = self.write();
        if let Some(old) = guard.by_id.remove(id) {
            guard.order.remove(&owned_key(old.as_ref()));
        }
        guard.view = None;
    }

    pub fn replace_all(&self, records: Vec<TaskRecord>) {
        let mut guard = self.write();
        guard.by_id.clear();
        guard.order.clear();
        // 空列表时循环不执行，必须在这里显式失效，否则会返回替换前的旧视图。
        guard.view = None;
        for record in records {
            guard.upsert(record);
        }
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Inner> {
        self.inner
            .write()
            .unwrap_or_else(|error| error.into_inner())
    }
}

impl Inner {
    fn upsert(&mut self, record: TaskRecord) {
        // seq 被清空时旧键必须删掉，否则同一条记录会在 `order` 里出现两次。
        if let Some(old) = self.by_id.remove(&record.id) {
            self.order.remove(&owned_key(old.as_ref()));
        }
        let key = owned_key(&record);
        self.order.insert(key, record.id.clone());
        self.by_id.insert(record.id.clone(), Arc::new(record));
        self.view = None;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::*;
    use crate::domain::status::TaskStatus;

    fn draft(id: &str) -> TaskRecord {
        TaskRecord {
            schema_version: crate::domain::record::CURRENT_SCHEMA_VERSION,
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
    fn snapshot_get_returns_same_arc_after_unrelated_upsert() {
        let snapshot = Snapshot::default();
        snapshot.merge(vec![draft("a3f9c1e2"), draft("b7d21f04")]);
        let before = snapshot.get("b7d21f04").unwrap();

        let mut changed = draft("a3f9c1e2");
        changed.prompt = "新".into();
        snapshot.upsert(changed);

        let after = snapshot.get("b7d21f04").unwrap();
        assert!(Arc::ptr_eq(&before, &after), "无关记录的 Arc 不该被替换");
    }

    #[test]
    fn snapshot_load_after_upsert_reuses_unrelated_arcs() {
        let snapshot = Snapshot::default();
        snapshot.merge(vec![draft("a3f9c1e2"), draft("b7d21f04")]);
        let before = snapshot.get("b7d21f04").unwrap();

        let mut changed = draft("a3f9c1e2");
        changed.prompt = "新".into();
        snapshot.upsert(changed);

        let view = snapshot.load();
        let after = view
            .iter()
            .find(|record| record.id == "b7d21f04")
            .unwrap()
            .clone();
        assert!(
            Arc::ptr_eq(&before, &after),
            "物化视图应是指针级复制，不复制记录内容"
        );
        assert_eq!(view.len(), 2);
    }

    #[test]
    fn snapshot_replace_all_invalidates_view() {
        let snapshot = Snapshot::default();
        snapshot.upsert(draft("a3f9c1e2"));
        let before = snapshot.load();
        assert_eq!(before.len(), 1);

        snapshot.replace_all(Vec::new());
        let after = snapshot.load();

        assert!(after.is_empty(), "清空后不得返回旧视图");
        assert!(!Arc::ptr_eq(&before, &after), "整体替换必须让旧视图失效");
    }

    #[test]
    fn snapshot_load_caches_arc_until_mutation() {
        let snapshot = Snapshot::default();
        snapshot.upsert(draft("a3f9c1e2"));

        let first = snapshot.load();
        let second = snapshot.load();
        assert!(Arc::ptr_eq(&first, &second), "无写操作时应返回同一个视图");

        snapshot.upsert(draft("b7d21f04"));
        let third = snapshot.load();
        assert!(!Arc::ptr_eq(&first, &third), "写之后应重建视图");
        assert_eq!(third.len(), 2);
    }
}
