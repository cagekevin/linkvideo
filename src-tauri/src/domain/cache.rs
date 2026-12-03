//! 缓存容量策略：只算「该删哪些」，一个文件都不删。
//!
//! 为什么存在：缩略图没有上限就会一直长。淘汰判据要能单测，
//! 所以排序与取舍留在这里，读目录 / 删文件在 `adapters::thumbs`。
//!
//! 不做什么：不读目录、不判断图片、不生成缩略图。
//! 边界：`app::thumbs` 生成后调 `evict_plan`，`adapters::thumbs` 执行删除。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// 两个上限同时管：字节数与文件数，任一超出就淘汰。
pub const THUMB_CACHE_MAX_BYTES: u64 = 500 * 1024 * 1024;
pub const THUMB_CACHE_MAX_FILES: usize = 5000;

/// 缩略图长边。网格卡片够用，再大只是白占磁盘。
pub const THUMB_MAX_EDGE: u32 = 256;

/// 解码前的像素上限。一个 20 MB 的 JPEG 可以解出 100 MP ≈ 400 MB 位图，
/// 超过这条线不生成缩略图（返回 `None`，界面给占位图），免得缩略图把内存打爆。
pub const THUMB_MAX_DECODE_PIXELS: u64 = 40_000_000;

#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub path: PathBuf,
    pub bytes: u64,
    pub last_used: SystemTime,
}

/// 「最久没被读过」的时钟：读文件更新 `atime`，而缩略图生成后不会被改（`mtime` 固定）。
/// Windows 上 `atime` 常被 `NtfsDisableLastAccessUpdate` 关掉，取不到或为 0 时退回 `mtime` ——
/// 退化成「按生成顺序删」，效果差一点，但不会因为 0 值把新文件全删了。
pub fn last_used(accessed: Option<SystemTime>, modified: SystemTime) -> SystemTime {
    match accessed {
        Some(at) if at > UNIX_EPOCH => at,
        _ => modified,
    }
}

/// 缩略图缓存 key：源路径 + 修改时间 + 字节数。
///
/// 用 `DefaultHasher` 而不是 `sha2`：这是缓存标识，不是安全用途；哈希算法变了只是重新生成一遍。
/// 源文件被替换（`mtime` 或大小变）⇒ key 变 ⇒ 旧缓存成孤儿，靠 LRU 自然淘汰。
pub fn thumb_key(path: &std::path::Path, modified_ms: u64, bytes: u64) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    path.to_string_lossy().hash(&mut hasher);
    modified_ms.hash(&mut hasher);
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// 超限时按最旧优先给出要删的路径；未超限返回空表。
pub fn evict_plan(entries: &[CacheEntry], max_bytes: u64, max_files: usize) -> Vec<PathBuf> {
    let total: u64 = entries.iter().map(|entry| entry.bytes).sum();
    if total <= max_bytes && entries.len() <= max_files {
        return Vec::new();
    }

    let mut sorted: Vec<&CacheEntry> = entries.iter().collect();
    // `last_used` 相同再按路径排：同一批文件每次算出的删除表一致，便于复现。
    sorted.sort_by(|left, right| {
        left.last_used
            .cmp(&right.last_used)
            .then_with(|| left.path.cmp(&right.path))
    });

    let mut current_bytes = total;
    let mut current_files = entries.len();
    let mut plan = Vec::new();
    for entry in sorted {
        if current_bytes <= max_bytes && current_files <= max_files {
            break;
        }
        plan.push(entry.path.clone());
        current_bytes = current_bytes.saturating_sub(entry.bytes);
        current_files -= 1;
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn entry(name: &str, bytes: u64, seconds: u64) -> CacheEntry {
        CacheEntry {
            path: PathBuf::from(name),
            bytes,
            last_used: UNIX_EPOCH + Duration::from_secs(seconds),
        }
    }

    #[test]
    fn under_both_caps_deletes_nothing() {
        let entries = vec![entry("a", 10, 1), entry("b", 10, 2)];

        assert!(evict_plan(&entries, 100, 10).is_empty());
    }

    #[test]
    fn exactly_at_both_caps_deletes_nothing() {
        let entries = vec![entry("a", 50, 1), entry("b", 50, 2)];

        assert!(evict_plan(&entries, 100, 2).is_empty());
    }

    #[test]
    fn over_byte_cap_deletes_oldest_first() {
        let entries = vec![entry("old", 80, 1), entry("new", 80, 2)];

        let plan = evict_plan(&entries, 100, 10);

        assert_eq!(plan, vec![PathBuf::from("old")]);
    }

    #[test]
    fn over_file_cap_deletes_oldest_first() {
        let entries = vec![entry("old", 1, 1), entry("mid", 1, 2), entry("new", 1, 3)];

        let plan = evict_plan(&entries, 1_000, 2);

        assert_eq!(plan, vec![PathBuf::from("old")]);
    }

    #[test]
    fn oldest_is_read_timestamp_not_creation_order() {
        // 生成顺序是 a→b，但 b 最近被读过：守 a 不守 b。
        let entries = vec![entry("b", 60, 9), entry("a", 60, 1)];

        let plan = evict_plan(&entries, 60, 10);

        assert_eq!(plan, vec![PathBuf::from("a")]);
    }

    #[test]
    fn thumb_key_is_stable_and_changes_with_source() {
        let path = std::path::Path::new("/library/a.jpg");

        let first = thumb_key(path, 1_000, 2_048);
        assert_eq!(first, thumb_key(path, 1_000, 2_048));
        assert_ne!(first, thumb_key(path, 1_001, 2_048));
        assert_ne!(first, thumb_key(path, 1_000, 2_049));
        assert_ne!(first, thumb_key(std::path::Path::new("/library/b.jpg"), 1_000, 2_048));
        assert_eq!(first.len(), 16);
    }

    #[test]
    fn last_used_falls_back_to_modified_when_access_missing() {
        let modified = UNIX_EPOCH + Duration::from_secs(42);

        assert_eq!(last_used(None, modified), modified);
        assert_eq!(last_used(Some(UNIX_EPOCH), modified), modified);
        assert_eq!(
            last_used(Some(UNIX_EPOCH + Duration::from_secs(7)), modified),
            UNIX_EPOCH + Duration::from_secs(7)
        );
    }
}
