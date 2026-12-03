//! 工作区根探测。先真实建 data/ 再写 .writable-test，验完删除。

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

/// 候选按顺序探测；任何 probe 错误都试下一个，全部失败才返回错误。
pub fn choose_root(candidates: &[PathBuf]) -> io::Result<PathBuf> {
    let mut last_error = None;
    for candidate in candidates {
        match probe_writable(candidate) {
            Ok(true) => return Ok(candidate.clone()),
            Ok(false) => {}
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error
        .unwrap_or_else(|| io::Error::new(ErrorKind::PermissionDenied, "没有可写的数据目录")))
}

/// 纯选择逻辑；测试注入 probe，不碰真实目录。
pub fn choose_root_with<F>(candidates: &[PathBuf], mut probe: F) -> Option<PathBuf>
where
    F: FnMut(&Path) -> bool,
{
    candidates.iter().find(|c| probe(c)).cloned()
}

/// 输出目录的唯一解析口：默认 `"output"` 落在 `<root>/output`，相对路径拼 root，
/// 绝对路径原样使用。不会拼出 `output/output`。
pub fn resolve_output(root: &Path, configured: &str) -> PathBuf {
    let configured = configured.trim();
    if configured.is_empty() {
        return root.join("output");
    }
    let path = Path::new(configured);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

/// 素材库：库就是这个目录本身，不建索引。
pub fn library(root: &Path) -> PathBuf {
    root.join("data").join("library")
}

/// 日志目录：`run.log` 的父目录。诊断与「打开日志目录」都从这里拿，不各自拼。
pub fn logs(root: &Path) -> PathBuf {
    root.join("logs")
}

/// 预设：清单与素材副本都在这里，每个预设一个子目录。
pub fn presets(root: &Path) -> PathBuf {
    root.join("data").join("presets")
}

/// 缩略图缓存：可随时整目录清空，程序会重建。
pub fn thumbs(root: &Path) -> PathBuf {
    root.join("data").join("cache").join("thumbs")
}

/// 粘贴落盘：被记录引用的持久文件，只能由 `app::paste::gc` 删。
pub fn paste(root: &Path) -> PathBuf {
    root.join("data").join("paste")
}

/// 要给 `asset://` 授权的目录：界面能显示的本地文件都从这里出。
///
/// 只在这一处列目录清单 —— 以前是 `lib.rs` 里一个个 `push`，漏一个就是「面板整片破图」。
pub fn asset_roots(root: &Path, output_dir: &Path) -> Vec<PathBuf> {
    vec![
        output_dir.to_path_buf(),
        library(root),
        thumbs(root),
        paste(root),
        presets(root),
    ]
}

/// 按日期分目录；调用方只在 `config.date_subdir` 为真时用它。
pub fn date_subdir(output: &Path, date: &str) -> PathBuf {
    output.join(date)
}

/// 墙钟毫秒 → 本地日期 `YYYY-MM-DD`；只用于目录名和文件名模板。
pub fn date_label(wall_ms: u64) -> String {
    use chrono::{Local, TimeZone};

    Local
        .timestamp_millis_opt(wall_ms as i64)
        .single()
        .map(|time| time.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".to_string())
}

/// 真实写探测：先 mkdir data，再写 .writable-test，最后无论成败都删掉测试文件。
pub fn probe_writable(root: &Path) -> io::Result<bool> {
    let data = root.join("data");
    match fs::create_dir_all(&data) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::PermissionDenied => return Ok(false),
        Err(error) => return Err(error),
    }

    let test = data.join(".writable-test");
    let result = match File::create(&test) {
        Ok(mut file) => match file.write_all(b"ok") {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(false),
            Err(error) => Err(error),
        },
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(false),
        Err(error) => Err(error),
    };

    let _ = fs::remove_file(&test);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;

    #[test]
    fn root_probe_falls_back() {
        let first = TempDir::new("root-first");
        let second = TempDir::new("root-second");
        let candidates = vec![first.path().to_path_buf(), second.path().to_path_buf()];

        let chosen = choose_root_with(&candidates, |path| path == second.path());
        assert_eq!(chosen, Some(second.path().to_path_buf()));
    }

    #[test]
    fn root_probe_continues_after_probe_error() {
        let first = TempDir::new("root-error");
        let second = TempDir::new("root-ok");

        let blocked = first.path().join("blocked");
        fs::write(&blocked, b"not a directory").unwrap();

        let candidates = vec![blocked, second.path().to_path_buf()];
        let chosen = choose_root(&candidates).unwrap();

        assert_eq!(chosen, second.path().to_path_buf());
    }

    #[test]
    fn root_probe_cleans_test_file() {
        let dir = TempDir::new("root-probe");
        let chosen = choose_root(&[dir.path().to_path_buf()]).unwrap();

        assert_eq!(chosen, dir.path().to_path_buf());
        assert!(!dir.path().join("data/.writable-test").exists());
    }

    #[test]
    fn resolve_output_never_doubles_output() {
        let root = Path::new("/workspace");
        assert_eq!(resolve_output(root, ""), Path::new("/workspace/output"));
        assert_eq!(
            resolve_output(root, "output"),
            Path::new("/workspace/output")
        );
        assert_eq!(
            resolve_output(root, "videos"),
            Path::new("/workspace/videos")
        );
        assert_eq!(
            resolve_output(root, "/mnt/e/videos"),
            Path::new("/mnt/e/videos")
        );
    }

    #[test]
    fn data_dirs_live_under_root() {
        let root = Path::new("/workspace");

        assert_eq!(library(root), Path::new("/workspace/data/library"));
        assert_eq!(presets(root), Path::new("/workspace/data/presets"));
        assert_eq!(thumbs(root), Path::new("/workspace/data/cache/thumbs"));
        assert_eq!(paste(root), Path::new("/workspace/data/paste"));
    }

    #[test]
    fn asset_roots_covers_every_shown_dir() {
        let root = Path::new("/workspace");
        let output = Path::new("/workspace/output");

        let roots = asset_roots(root, output);

        assert!(roots.contains(&output.to_path_buf()), "产物目录");
        assert!(roots.contains(&library(root)), "素材库");
        assert!(roots.contains(&thumbs(root)), "缩略图缓存");
        assert!(roots.contains(&paste(root)), "粘贴落盘");
        assert!(roots.contains(&presets(root)), "预设卡片（漏了就是整片破图）");
    }

    #[test]
    fn date_subdir_joins_under_output() {
        assert_eq!(
            date_subdir(Path::new("/workspace/output"), "2026-12-02"),
            Path::new("/workspace/output/2026-12-02")
        );
    }

    #[test]
    fn date_label_is_yyyy_mm_dd() {
        let label = date_label(1_796_097_366_428);
        assert_eq!(label.len(), 10);
        assert!(label.chars().filter(|ch| *ch == '-').count() == 2);
        assert!(label.chars().all(|ch| ch.is_ascii_digit() || ch == '-'));
    }
}
