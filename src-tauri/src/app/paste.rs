//! 剪贴板图片落盘：Rust 侧读，写成 `data/paste/<随机>.png`，再走同一套 `inspect` / `admit`。
//!
//! 不经过 IPC 传图片字节；WebView 对剪贴板图片的暴露方式各平台不一，只有 Rust 侧稳定。

use std::fs;
use std::path::Path;

use crate::adapters::fs::long_path;
use crate::domain::problem::Problem;
use crate::domain::spec::{MediaKind, Source, Spec};

/// 读剪贴板图片并落盘；返回可直接放进编辑区的 `Spec`。
pub fn save_clipboard_png(root: &Path, now: u64) -> Result<Spec, Vec<Problem>> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| {
        vec![Problem::storage_at(
            now,
            "读不到剪贴板",
            Some(error.to_string()),
        )]
    })?;

    let image = clipboard.get_image().map_err(|_| {
        vec![Problem::missing_at(now, "images", "剪贴板里没有图片")]
    })?;

    let dir = root.join("data").join("paste");
    fs::create_dir_all(long_path(&dir)).map_err(|error| {
        vec![Problem::storage_at(
            now,
            "创建粘贴目录失败",
            Some(error.to_string()),
        )]
    })?;
    let path = dir.join(format!("{:032x}.png", rand::random::<u128>()));

    let width = u32::try_from(image.width)
        .map_err(|_| vec![Problem::invalid_at(now, "剪贴板图片宽度超范围")])?;
    let height = u32::try_from(image.height)
        .map_err(|_| vec![Problem::invalid_at(now, "剪贴板图片高度超范围")])?;
    write_png(&path, width, height, &image.bytes)
        .map_err(|error| vec![Problem::storage_at(now, "保存粘贴图片失败", Some(error))])?;

    let bytes = fs::metadata(long_path(&path))
        .map(|metadata| metadata.len())
        .map_err(|error| {
            vec![Problem::storage_at(
                now,
                "读取粘贴图片大小失败",
                Some(error.to_string()),
            )]
        })?;

    Ok(Spec {
        source: Source::Local(path),
        kind: MediaKind::Image,
        size_at_admit: Some(bytes),
    })
}

/// 粘贴目录的清理：删「没被任何记录引用」且「超过 7 天」的图。
///
/// 引用集合从快照现算，不落盘（不需要索引，也不需要缓存）。
/// 只比文件名：粘贴图是 128 位随机名，不会和别的目录重名。
/// 删不掉只记日志，不阻断启动。
pub fn gc(root: &Path, referenced: &std::collections::HashSet<std::ffi::OsString>, now: u64) -> (usize, usize) {
    const TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;

    let dir = root.join("data").join("paste");
    let Ok(reader) = fs::read_dir(long_path(&dir)) else {
        return (0, 0);
    };

    let mut removed = 0;
    let mut kept = 0;
    for entry in reader.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() || referenced.contains(&entry.file_name()) {
            kept += 1;
            continue;
        }
        let modified_ms = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|delta| delta.as_millis() as u64)
            .unwrap_or(now);
        if now.saturating_sub(modified_ms) < TTL_MS {
            kept += 1;
            continue;
        }
        if fs::remove_file(long_path(&path)).is_ok() {
            removed += 1;
        } else {
            kept += 1;
        }
    }
    (removed, kept)
}

/// 快照里所有本地素材的文件名。粘贴图是 128 位随机名，按名字比对足够。
pub fn referenced_names(
    records: &[std::sync::Arc<crate::domain::record::TaskRecord>],
) -> std::collections::HashSet<std::ffi::OsString> {
    let mut names = std::collections::HashSet::new();
    for record in records {
        for spec in &record.images {
            if let Source::Local(path) = &spec.source {
                if let Some(name) = path.file_name() {
                    names.insert(name.to_os_string());
                }
            }
        }
    }
    names
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let file = fs::File::create(long_path(path)).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(rgba)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;
    use std::collections::HashSet;
    use std::ffi::OsString;
    use std::time::{Duration, SystemTime};

    fn paste_file(root: &Path, name: &str, age_days: u64) -> std::path::PathBuf {
        let dir = root.join("data/paste");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, b"png").unwrap();
        if age_days > 0 {
            let stamp = SystemTime::now() - Duration::from_secs(age_days * 24 * 60 * 60);
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(stamp).unwrap();
        }
        path
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    #[test]
    fn gc_keeps_referenced_files_even_if_old() {
        let dir = TempDir::new("paste-gc-ref");
        paste_file(dir.path(), "keep.png", 30);
        let referenced: HashSet<OsString> = ["keep.png".to_string().into()].into_iter().collect();

        let (removed, kept) = gc(dir.path(), &referenced, now_ms() + 1_000);

        assert_eq!((removed, kept), (0, 1));
        assert!(dir.path().join("data/paste/keep.png").exists());
    }

    #[test]
    fn gc_deletes_old_unreferenced_and_keeps_recent() {
        let dir = TempDir::new("paste-gc-age");
        paste_file(dir.path(), "old.png", 30);
        paste_file(dir.path(), "new.png", 0);
        let referenced = HashSet::new();

        let (removed, kept) = gc(dir.path(), &referenced, now_ms());

        assert_eq!((removed, kept), (1, 1));
        assert!(!dir.path().join("data/paste/old.png").exists());
        assert!(dir.path().join("data/paste/new.png").exists(), "未超期不删");
    }

    #[test]
    fn gc_on_missing_dir_is_noop() {
        let dir = TempDir::new("paste-gc-missing");

        assert_eq!(gc(dir.path(), &HashSet::new(), now_ms()), (0, 0));
    }
}
