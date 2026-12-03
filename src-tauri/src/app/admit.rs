//! 素材准入：唯一读文件系统的校验入口。`domain` 不碰 fs。
//!
//! 一条任务的素材要么全过要么一条不写：数量、格式、单张大小、合计大小任一不过都进 `problems`。

use std::fs;
use std::io::Read;
use std::path::Path;

use crate::domain::catalog::Model;
use crate::domain::problem::{Problem, ProblemKind, Subject};
use crate::domain::spec::{MediaKind, Source, Spec};
use crate::domain::validate::image_kind;

pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 150 * 1024 * 1024;

/// 编辑区入口：只看素材本身（存在 / 格式 / 单张 / 合计），不看模型上限。
///
/// 张数上限属于 `admit`（要模型），这里不重复判；坏的条目跳过但仍返回已探到的 `Spec`，
/// 界面能按 `SpecIndex` 标红对应槽位。
pub fn inspect(paths: &[std::path::PathBuf], now: u64) -> (Vec<Spec>, Vec<Problem>) {
    let mut specs = Vec::with_capacity(paths.len());
    let mut problems = Vec::new();
    let mut total: u64 = 0;

    for (index, path) in paths.iter().enumerate() {
        match admit_local(path, index, now) {
            Ok(size) => {
                total += size;
                specs.push(Spec {
                    source: Source::Local(path.clone()),
                    kind: MediaKind::Image,
                    size_at_admit: Some(size),
                });
            }
            Err(problem) => problems.push(problem),
        }
    }

    if total > MAX_TOTAL_BYTES {
        problems.push(media_problem(
            now,
            None,
            ProblemKind::TooLarge,
            format!("素材合计 {} MB，超过 150 MB 上限", total / 1024 / 1024),
        ));
    }

    (specs, problems)
}

/// 校验一批素材；通过时返回带 `size_at_admit` 的副本。
pub fn admit(images: &[Spec], model: &Model, now: u64) -> Result<Vec<Spec>, Vec<Problem>> {
    if images.is_empty() {
        return Err(vec![media_problem(
            now,
            None,
            ProblemKind::Missing,
            "至少一张图",
        )]);
    }
    if model.max_images == 0 {
        return Err(vec![media_problem(
            now,
            None,
            ProblemKind::Invalid,
            "该模型不支持参考图",
        )]);
    }

    let mut problems = Vec::new();

    if images.len() as u64 > u64::from(model.max_images) {
        problems.push(media_problem(
            now,
            None,
            ProblemKind::Invalid,
            format!(
                "该模型最多 {} 张图，当前 {} 张",
                model.max_images,
                images.len()
            ),
        ));
    }

    let mut total: u64 = 0;
    let mut admitted = Vec::with_capacity(images.len());

    for (index, spec) in images.iter().enumerate() {
        if spec.kind != MediaKind::Image {
            problems.push(media_problem(
                now,
                Some(index),
                ProblemKind::Invalid,
                "只收图片",
            ));
            continue;
        }

        match &spec.source {
            Source::Url(_) => admitted.push(Spec {
                source: spec.source.clone(),
                kind: MediaKind::Image,
                size_at_admit: None,
            }),
            Source::Local(path) => match admit_local(path, index, now) {
                Ok(size) => {
                    total += size;
                    admitted.push(Spec {
                        source: spec.source.clone(),
                        kind: MediaKind::Image,
                        size_at_admit: Some(size),
                    });
                }
                Err(problem) => problems.push(problem),
            },
        }
    }

    if total > MAX_TOTAL_BYTES {
        problems.push(media_problem(
            now,
            None,
            ProblemKind::TooLarge,
            format!("素材合计 {} MB，超过 150 MB 上限", total / 1024 / 1024),
        ));
    }

    if problems.is_empty() {
        Ok(admitted)
    } else {
        Err(problems)
    }
}

fn admit_local(path: &Path, index: usize, now: u64) -> Result<u64, Problem> {
    let metadata = fs::metadata(path).map_err(|error| {
        media_problem(
            now,
            Some(index),
            ProblemKind::Storage,
            format!("找不到 {}: {error}", path.display()),
        )
    })?;
    if metadata.is_dir() {
        return Err(media_problem(
            now,
            Some(index),
            ProblemKind::Invalid,
            "是目录，不是图片",
        ));
    }
    if metadata.len() == 0 {
        return Err(media_problem(
            now,
            Some(index),
            ProblemKind::Invalid,
            "是空文件",
        ));
    }
    if metadata.len() > MAX_IMAGE_BYTES {
        return Err(media_problem(
            now,
            Some(index),
            ProblemKind::TooLarge,
            format!("{} MB，超过 20 MB 上限", metadata.len() / 1024 / 1024),
        ));
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let head = read_head(path, index, now)?;
    if image_kind(extension, &head).is_none() {
        return Err(media_problem(
            now,
            Some(index),
            ProblemKind::Invalid,
            "不是支持的图片格式",
        ));
    }
    Ok(metadata.len())
}

fn read_head(path: &Path, index: usize, now: u64) -> Result<Vec<u8>, Problem> {
    let mut file = fs::File::open(path).map_err(|error| {
        media_problem(
            now,
            Some(index),
            ProblemKind::Storage,
            format!("读取 {} 失败: {error}", path.display()),
        )
    })?;
    let mut buffer = vec![0u8; 16];
    let read = file.read(&mut buffer).map_err(|error| {
        media_problem(
            now,
            Some(index),
            ProblemKind::Storage,
            format!("读取 {} 失败: {error}", path.display()),
        )
    })?;
    buffer.truncate(read);
    Ok(buffer)
}

fn media_problem(
    now: u64,
    index: Option<usize>,
    kind: ProblemKind,
    message: impl Into<String>,
) -> Problem {
    Problem {
        kind,
        message: message.into(),
        detail: None,
        retryable: false,
        field: None,
        allowed: Vec::new(),
        alternatives: Vec::new(),
        subject: index.map(Subject::SpecIndex),
        at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;
    use crate::domain::pricing::Pricing;

    const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

    fn model() -> Model {
        Model {
            code: "SEED_MINI".into(),
            api_code: "api".into(),
            name: "Seedance 2.0 mini".into(),
            resolutions: vec!["720P".into()],
            ratios: vec!["9:16".into()],
            durations: vec![5],
            max_images: 9,
            has_voice: true,
            pricing: Pricing::from_json(&serde_json::json!({ "720P": { "5": 70 } })).unwrap(),
        }
    }

    fn local(path: std::path::PathBuf) -> Spec {
        Spec {
            source: Source::Local(path),
            kind: MediaKind::Image,
            size_at_admit: None,
        }
    }

    #[test]
    fn valid_png_is_admitted_with_size() {
        let dir = TempDir::new("admit-ok");
        let path = dir.path().join("a.png");
        fs::write(&path, PNG).unwrap();

        let admitted = admit(&[local(path)], &model(), 1).unwrap();

        assert_eq!(admitted.len(), 1);
        assert_eq!(admitted[0].size_at_admit, Some(PNG.len() as u64));
    }

    #[test]
    fn empty_images_is_missing() {
        let problems = admit(&[], &model(), 1).unwrap_err();

        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].kind, ProblemKind::Missing);
    }

    #[test]
    fn max_images_zero_rejects_any_image() {
        let mut model = model();
        model.max_images = 0;
        let dir = TempDir::new("admit-zero");
        let path = dir.path().join("a.png");
        fs::write(&path, PNG).unwrap();

        let problems = admit(&[local(path)], &model, 1).unwrap_err();

        assert_eq!(problems[0].kind, ProblemKind::Invalid);
    }

    #[test]
    fn too_many_images_is_rejected() {
        let mut model = model();
        model.max_images = 1;
        let dir = TempDir::new("admit-count");
        let a = dir.path().join("a.png");
        let b = dir.path().join("b.png");
        fs::write(&a, PNG).unwrap();
        fs::write(&b, PNG).unwrap();

        let problems = admit(&[local(a), local(b)], &model, 1).unwrap_err();

        assert!(
            problems
                .iter()
                .any(|problem| problem.message.contains("最多"))
        );
    }

    #[test]
    fn wrong_extension_is_rejected() {
        let dir = TempDir::new("admit-ext");
        let path = dir.path().join("a.txt");
        fs::write(&path, PNG).unwrap();

        let problems = admit(&[local(path)], &model(), 1).unwrap_err();

        assert_eq!(problems[0].kind, ProblemKind::Invalid);
        assert_eq!(problems[0].subject, Some(Subject::SpecIndex(0)));
    }

    #[test]
    fn extension_and_magic_must_agree() {
        let dir = TempDir::new("admit-mismatch");
        let png_as_jpg = dir.path().join("a.jpg");
        let jpeg_as_png = dir.path().join("b.png");
        fs::write(&png_as_jpg, PNG).unwrap();
        fs::write(&jpeg_as_png, [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();

        let problems = admit(&[local(png_as_jpg), local(jpeg_as_png)], &model(), 1).unwrap_err();

        assert_eq!(problems.len(), 2);
        assert!(
            problems
                .iter()
                .all(|problem| problem.kind == ProblemKind::Invalid)
        );
        assert_eq!(problems[0].subject, Some(Subject::SpecIndex(0)));
        assert_eq!(problems[1].subject, Some(Subject::SpecIndex(1)));
    }

    #[test]
    fn empty_file_is_rejected() {
        let dir = TempDir::new("admit-empty");
        let path = dir.path().join("a.png");
        fs::write(&path, b"").unwrap();

        let problems = admit(&[local(path)], &model(), 1).unwrap_err();

        assert!(
            problems
                .iter()
                .any(|problem| problem.message.contains("空文件"))
        );
    }

    #[test]
    fn url_is_not_probed() {
        let spec = Spec {
            source: Source::Url("https://example.com/a.png".into()),
            kind: MediaKind::Image,
            size_at_admit: None,
        };

        let admitted = admit(&[spec], &model(), 1).unwrap();

        assert_eq!(admitted[0].size_at_admit, None);
    }
}

#[cfg(test)]
mod inspect_tests {
    use std::fs;

    use super::*;
    use crate::adapters::test_support::TempDir;

    const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

    #[test]
    fn inspect_keeps_good_files_and_reports_bad_ones() {
        let dir = TempDir::new("admit-inspect");
        let good = dir.path().join("a.png");
        fs::write(&good, PNG).unwrap();
        let wrong_magic = dir.path().join("b.png");
        fs::write(&wrong_magic, b"not a png").unwrap();
        let missing = dir.path().join("missing.png");

        let (specs, problems) = inspect(&[good, wrong_magic, missing], 1);

        assert_eq!(specs.len(), 1, "好的那张仍要返回，界面能显示槽位");
        assert_eq!(specs[0].size_at_admit, Some(PNG.len() as u64));
        assert_eq!(problems.len(), 2);
        assert!(problems.iter().any(|p| p.kind == ProblemKind::Invalid));
        assert!(problems.iter().any(|p| p.kind == ProblemKind::Storage));
        assert!(
            problems
                .iter()
                .filter_map(|p| match &p.subject {
                    Some(Subject::SpecIndex(index)) => Some(*index),
                    _ => None,
                })
                .eq([1, 2]),
            "坏条目的下标要与传入顺序一致"
        );
    }

    #[test]
    fn inspect_does_not_enforce_model_image_limit() {
        let dir = TempDir::new("admit-inspect-count");
        let mut paths = Vec::new();
        for index in 0..3 {
            let path = dir.path().join(format!("{index}.png"));
            fs::write(&path, PNG).unwrap();
            paths.push(path);
        }

        // 模型只允许 1 张，但 inspect 不判上限（那是 admit 的事）。
        let (specs, problems) = inspect(&paths, 1);

        assert_eq!(specs.len(), 3);
        assert!(problems.is_empty());
    }
}
