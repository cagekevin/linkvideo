//! 素材库：`data/library/` 这个目录本身，没有索引。
//!
//! 为什么存在：同一批图要出好几轮视频，得有个能反复取的池子。
//! 「目录即真相」是 PRD §2 的承诺：用户在文件管理器里增删，下次打开就对。
//!
//! 不做什么：不建索引 / 清单 / 引用计数；删除不检查有没有被引用（PRD 明文）；
//! 不解析提示词、不判模型张数上限（那是 `admit` 的事）。
//! 边界：这里是唯一的枚举点、唯一的复制点、唯一的删除点；
//! 文件校验只走 `admit::inspect`，不写第二套。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::adapters::fs as afs;
use crate::adapters::root;
use crate::app::admit;
use crate::domain::ids;
use crate::domain::problem::Problem;
use crate::domain::spec::{MediaKind, Source, Spec};

/// 库条目的类型。按扩展名派生，不落盘。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryKind {
    Image,
    Video,
    Audio,
    Other,
}

impl LibraryKind {
    pub fn of(name: &str) -> Self {
        match extension_of(name).as_str() {
            "jpg" | "jpeg" | "png" | "webp" => Self::Image,
            "mp4" | "mov" | "m4v" => Self::Video,
            "mp3" | "wav" | "m4a" => Self::Audio,
            _ => Self::Other,
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Other => "other",
        }
    }

    /// 本期素材槽只收图片（PRD §1）：「能不能用」由后端算，前端只读这个值。
    pub fn usable(self) -> bool {
        matches!(self, Self::Image)
    }
}

/// 一条库条目：只有元数据，没有缩略图（缩略图按需生成）。
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub bytes: u64,
    pub modified_at: u64,
}

/// 扫描库目录。目录不存在按空处理；读不动原样返回 `io::Error`（面板给「读不出来」）。
pub fn scan(dir: &Path) -> io::Result<Vec<Entry>> {
    let reader = match fs::read_dir(dir) {
        Ok(reader) => reader,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };

    let mut entries = Vec::new();
    for entry in reader.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        // 库是文件池：子目录不列（用户丢进来的文件夹不是素材）。
        if !metadata.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let modified_at = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|delta| delta.as_millis() as u64)
            .unwrap_or(0);
        entries.push(Entry {
            name,
            bytes: metadata.len(),
            modified_at,
        });
    }

    // 新的在前；同一时间按名字升序，保证每次打开顺序一致。
    entries.sort_by(|left, right| {
        right
            .modified_at
            .cmp(&left.modified_at)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(entries)
}

/// 把一条外部文件复制进库，返回它现在在库里的文件名。
///
/// 重名不覆盖：加 `-<短码>` 后缀。两个复制入口（手动加库、从任务卡归档）共用这一处规则。
pub fn copy_into(root_dir: &Path, source: &Path, now: u64) -> Result<String, Problem> {
    let original = source
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| {
            Problem::invalid_at(now, format!("{} 不是文件", source.display()))
        })?;
    let target_name = unique_name(root_dir, &original);
    afs::copy_file(source, &root_dir.join(&target_name)).map_err(|error| {
        Problem::storage_at(
            now,
            format!("复制 {original} 进素材库失败"),
            Some(error.to_string()),
        )
    })?;
    Ok(target_name)
}

/// 删除库里的一个文件。只接受文件名 —— 带分隔符的输入一律拒绝，别让删除跑出库目录。
pub fn remove(dir: &Path, name: &str, now: u64) -> Result<(), Problem> {
    let path = item_path(dir, name, now)?;
    let metadata = fs::metadata(&path).map_err(|_| {
        Problem::not_found_at(now, format!("库里没有 {name}"))
    })?;
    if !metadata.is_file() {
        return Err(Problem::invalid_at(now, format!("{name} 不是文件")));
    }
    fs::remove_file(&path)
        .map_err(|error| Problem::storage_at(now, format!("删除 {name} 失败"), Some(error.to_string())))
}

/// 库里某个条目的绝对路径；名字非法就报错（不拼 `../`）。
pub fn item_path(dir: &Path, name: &str, now: u64) -> Result<PathBuf, Problem> {
    if !is_plain_name(name) {
        return Err(Problem::invalid_at(now, format!("{name} 不是库里的文件名")));
    }
    Ok(dir.join(name))
}

/// 一条库文件变成编辑区可用的 `Spec`：先过 `admit::inspect`，拿到真实大小。
///
/// 只用 `kind == image`（调用方已按 `usable` 过滤）；坏文件返回 `None`，界面给占位。
pub fn spec_for(dir: &Path, name: &str, now: u64) -> (Option<Spec>, Vec<Problem>) {
    let Ok(path) = item_path(dir, name, now) else {
        return (None, Vec::new());
    };
    if LibraryKind::of(name) != LibraryKind::Image {
        return (None, Vec::new());
    }
    let (mut specs, problems) = admit::inspect(std::slice::from_ref(&path), now);
    (specs.pop(), problems)
}

/// 手动加库：先校验（存在 / 魔数 / 20 MB），再复制。
///
/// 只收图片：`admit::inspect` 只认图片扩展名，视频想进库只有一个入口 ——
/// 任务卡的「存进素材库」（归档产物）。
pub fn add(dir: &Path, paths: &[String], now: u64) -> (Vec<Spec>, Vec<Problem>) {
    let candidates: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let (specs, mut problems) = admit::inspect(&candidates, now);

    let mut added = Vec::with_capacity(specs.len());
    for spec in specs {
        let Source::Local(source) = &spec.source else {
            // 手动加库只接本地文件：对话框给不出 URL，这里也不该出现。
            problems.push(Problem::invalid_at(now, "只能加本地图片"));
            continue;
        };
        match copy_into(dir, source, now) {
            Ok(name) => added.push(Spec {
                source: Source::Local(dir.join(&name)),
                kind: MediaKind::Image,
                size_at_admit: spec.size_at_admit,
            }),
            Err(problem) => problems.push(problem),
        }
    }
    (added, problems)
}

/// 库里的文件名是否合法：非空、无路径分隔符、不是 `.` / `..`、不是绝对路径。
pub fn is_plain_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    !name.contains(['/', '\\', ':', '\0'])
}

fn unique_name(dir: &Path, original: &str) -> String {
    if !dir.join(original).exists() {
        return original.to_string();
    }
    let (stem, extension) = split_name(original);
    for _ in 0..8 {
        let candidate = format!(
            "{stem}-{}.{extension}",
            ids::random_hex8(rand::random::<u32>())
        );
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    // 八次都撞上等于撞了八次同一个 8 位短码，不再循环：直接用时间戳兜底。
    format!(
        "{stem}-{}.{extension}",
        std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|delta| delta.as_millis())
            .unwrap_or(0)
    )
}

fn split_name(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_string(), extension.to_string()),
        _ => (name.to_string(), "bin".to_string()),
    }
}

fn extension_of(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

/// 库根目录（`data/library/`），不存在就建 —— 用户第一次打开面板时目录可能还没有。
pub fn ensure_dir(root_path: &Path) -> PathBuf {
    let dir = root::library(root_path);
    let _ = fs::create_dir_all(&dir);
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;
    use crate::domain::problem::{ProblemKind, Subject};

    const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

    #[test]
    fn kind_comes_from_extension_and_only_images_are_usable() {
        assert_eq!(LibraryKind::of("a.PNG"), LibraryKind::Image);
        assert_eq!(LibraryKind::of("a.mp4"), LibraryKind::Video);
        assert_eq!(LibraryKind::of("a.wav"), LibraryKind::Audio);
        assert_eq!(LibraryKind::of("a.pdf"), LibraryKind::Other);
        assert_eq!(LibraryKind::of("noext"), LibraryKind::Other);

        assert!(LibraryKind::Image.usable());
        assert!(!LibraryKind::Video.usable());
        assert_eq!(LibraryKind::Video.wire(), "video");
    }

    #[test]
    fn scan_lists_every_file_newest_first() {
        let dir = TempDir::new("library-scan");
        fs::write(dir.path().join("a.png"), PNG).unwrap();
        fs::write(dir.path().join("b.mp4"), b"mp4").unwrap();
        fs::create_dir_all(dir.path().join("nested")).unwrap();

        let entries = scan(dir.path()).unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();

        assert_eq!(names.len(), 2, "子目录不列");
        assert!(names.contains(&"a.png") && names.contains(&"b.mp4"));
    }

    #[test]
    fn scan_missing_dir_is_empty() {
        let dir = TempDir::new("library-missing");

        assert!(scan(&dir.path().join("nope")).unwrap().is_empty());
    }

    #[test]
    fn add_copies_and_points_at_the_library_copy() {
        let dir = TempDir::new("library-add");
        let library = dir.path().join("data/library");
        let source = dir.path().join("a.png");
        fs::write(&source, PNG).unwrap();

        let (added, problems) = add(&library, &[source.to_string_lossy().to_string()], 1);

        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(added.len(), 1);
        let Source::Local(path) = &added[0].source else {
            panic!("必须是本地路径");
        };
        assert!(path.starts_with(&library), "存的是库里的副本");
        assert!(path.exists());
        assert!(source.exists(), "原文件不动");
    }

    #[test]
    fn add_reports_bad_format_without_copying() {
        let dir = TempDir::new("library-add-bad");
        let library = dir.path().join("data/library");
        let source = dir.path().join("a.txt");
        fs::write(&source, PNG).unwrap();

        let (added, problems) = add(&library, &[source.to_string_lossy().to_string()], 1);

        assert!(added.is_empty());
        assert_eq!(problems[0].kind, ProblemKind::Invalid);
        assert_eq!(problems[0].subject, Some(Subject::SpecIndex(0)));
        assert!(!library.exists() || scan(&library).unwrap().is_empty());
    }

    #[test]
    fn copy_into_never_overwrites() {
        let dir = TempDir::new("library-dup");
        let library = dir.path().join("library");
        let source = dir.path().join("a.png");
        fs::write(&source, PNG).unwrap();

        let first = copy_into(&library, &source, 1).unwrap();
        let second = copy_into(&library, &source, 1).unwrap();

        assert_eq!(first, "a.png");
        assert_ne!(second, first);
        assert!(second.starts_with("a-"));
        assert!(second.ends_with(".png"));
        assert_eq!(scan(&library).unwrap().len(), 2);
    }

    #[test]
    fn remove_rejects_path_escape() {
        let dir = TempDir::new("library-escape");
        fs::create_dir_all(dir.path()).unwrap();

        for name in ["../x.png", "..\\x.png", "C:x.png", "", ".", ".."] {
            let problem = remove(dir.path(), name, 1).unwrap_err();
            assert_eq!(problem.kind, ProblemKind::Invalid, "{name}");
        }
    }

    #[test]
    fn remove_deletes_only_inside_library() {
        let dir = TempDir::new("library-remove");
        fs::write(dir.path().join("a.png"), PNG).unwrap();

        remove(dir.path(), "a.png", 1).unwrap();

        assert!(!dir.path().join("a.png").exists());
        assert!(remove(dir.path(), "a.png", 1).is_err(), "再删一次报找不到");
    }

    #[test]
    fn video_entry_is_not_turned_into_a_spec() {
        let dir = TempDir::new("library-video-spec");
        fs::write(dir.path().join("a.mp4"), b"mp4").unwrap();

        let (spec, problems) = spec_for(dir.path(), "a.mp4", 1);

        assert!(spec.is_none(), "本期素材槽只收图片");
        assert!(problems.is_empty(), "不是错误，只是不可用");
    }
}
