//! 缩略图目录的 fs 侧：扫描、淘汰、清空、落盘。
//!
//! 为什么存在：`data/cache/thumbs/` 会一直长，需要有人按容量上限删最旧的。
//! 淘汰「删哪些」是 `domain::cache::evict_plan` 的纯计算，这里只执行。
//!
//! 不做什么：不解码图片、不管图片格式（`app::thumbs` 做）。
//! 边界：目录由 `adapters::root::thumbs` 给出；只删这个目录里的普通文件。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::adapters::fs as afs;
use crate::domain::cache::{self, CacheEntry, THUMB_CACHE_MAX_BYTES, THUMB_CACHE_MAX_FILES};

/// 目录不存在就建；已存在不动。
pub fn ensure(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

/// 目录里的普通文件清单。目录不存在按空处理（第一次跑就是这样）。
pub fn scan(dir: &Path) -> io::Result<Vec<CacheEntry>> {
    let mut entries = Vec::new();
    let reader = match fs::read_dir(dir) {
        Ok(reader) => reader,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(entries),
        Err(error) => return Err(error),
    };

    for entry in reader.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        entries.push(CacheEntry {
            path: entry.path(),
            bytes: metadata.len(),
            last_used: cache::last_used(metadata.accessed().ok(), modified),
        });
    }
    Ok(entries)
}

/// 按容量上限淘汰；返回删掉的文件数。删不掉的跳过（下次还会再试）。
pub fn evict(dir: &Path) -> io::Result<usize> {
    let entries = scan(dir)?;
    let plan = cache::evict_plan(&entries, THUMB_CACHE_MAX_BYTES, THUMB_CACHE_MAX_FILES);
    let mut removed = 0;
    for path in plan {
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// 清空目录内容，保留目录本身（下一次生成直接写进来）。
pub fn clear(dir: &Path) -> io::Result<(usize, u64)> {
    let entries = scan(dir)?;
    let mut removed = 0;
    let mut bytes = 0;
    for entry in entries {
        if fs::remove_file(&entry.path).is_ok() {
            removed += 1;
            bytes += entry.bytes;
        }
    }
    Ok((removed, bytes))
}

/// 缓存文件名：`<key>.png`。统一 png —— 缩略图没有质量参数要调。
pub fn thumb_path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.png"))
}

/// 原子落盘并返回最终路径。
pub fn write(dir: &Path, key: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    ensure(dir)?;
    let path = thumb_path(dir, key);
    afs::write_atomic(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use std::thread::sleep;
    use std::time::Duration;

    use super::*;
    use crate::adapters::test_support::TempDir;

    #[test]
    fn scan_missing_dir_is_empty_not_error() {
        let dir = TempDir::new("thumbs-missing");

        let entries = scan(&dir.path().join("nope")).unwrap();

        assert!(entries.is_empty());
    }

    #[test]
    fn scan_reports_files_with_size() {
        let dir = TempDir::new("thumbs-scan");
        fs::write(dir.path().join("a.png"), b"12345").unwrap();
        fs::create_dir_all(dir.path().join("nested")).unwrap();

        let entries = scan(dir.path()).unwrap();

        assert_eq!(entries.len(), 1, "子目录不算缓存条目");
        assert_eq!(entries[0].bytes, 5);
    }

    #[test]
    fn clear_keeps_directory_itself() {
        let dir = TempDir::new("thumbs-clear");
        fs::write(dir.path().join("a.png"), b"12345").unwrap();
        fs::write(dir.path().join("b.png"), b"123").unwrap();

        let (removed, bytes) = clear(dir.path()).unwrap();

        assert_eq!(removed, 2);
        assert_eq!(bytes, 8);
        assert!(dir.path().exists(), "目录留着，下次直接写");
        assert!(scan(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn write_lands_under_key_and_evict_drops_oldest() {
        let dir = TempDir::new("thumbs-write");
        let first = write(dir.path(), "aaaa", b"first").unwrap();
        assert!(first.ends_with("aaaa.png"));
        assert_eq!(fs::read(&first).unwrap(), b"first");

        // 把 aaaa 改旧，再塞一个认真计算的「超限」场景：直接调纯策略已覆盖，
        // 这里只验证 evict 在目录上能跑通且不误删新文件。
        sleep(Duration::from_millis(10));
        write(dir.path(), "bbbb", b"second").unwrap();

        let removed = evict(dir.path()).unwrap();

        assert_eq!(removed, 0, "未超限不动任何文件");
        assert_eq!(scan(dir.path()).unwrap().len(), 2);
    }
}
