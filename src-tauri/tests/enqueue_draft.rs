//! 第 8 步：入队一条 draft 的跨模块契约。
//!
//! 单元测试已经覆盖组合细节；这里只从库的公开入口走一遍，证明调用方拿到的是一条
//! 已落盘的 `Draft`，失败时 `logs/` 不新增记录。

use std::fs;
use std::path::{Path, PathBuf};

use link_video_lib::app::enqueue::enqueue;
use link_video_lib::app::startup::boot_at;
use link_video_lib::domain::catalog::{Catalog, Model, ModelEntry};
use link_video_lib::domain::pricing::Pricing;
use link_video_lib::domain::spec::{MediaKind, Source, Spec};
use link_video_lib::domain::status::TaskStatus;
use link_video_lib::domain::validate::{Ratio, Wish};

const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

fn root(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("test-tmp")
        .join(format!("enqueue-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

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

fn catalog() -> Catalog {
    Catalog {
        entries: vec![ModelEntry::Available(model())],
        fetched_at: 0,
    }
}

fn wish(image: PathBuf) -> Wish {
    Wish {
        images: vec![Spec {
            source: Source::Local(image),
            kind: MediaKind::Image,
            size_at_admit: None,
        }],
        model: Some("SEED_MINI".into()),
        resolution: Some("720P".into()),
        ratio: Ratio::Value("9:16".into()),
        duration: Some(5),
        prompt: Some("测试".into()),
        voice: None,
    }
}

fn record_count(root: &Path) -> usize {
    fs::read_dir(root.join("logs"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .count()
}

#[test]
fn enqueue_writes_one_draft_through_public_entry() {
    let root = root("ok");
    let image = root.join("a.png");
    fs::write(&image, PNG).unwrap();
    let boot = boot_at(&root).unwrap();

    let record = enqueue(&boot.state, wish(image), &catalog()).unwrap();

    assert_eq!(record.status, TaskStatus::Draft);
    assert!(record.snapshot.is_some());
    assert_eq!(record.images[0].size_at_admit, Some(PNG.len() as u64));
    assert_eq!(record_count(&root), 1);

    drop(boot);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn enqueue_failure_leaves_logs_unchanged() {
    let root = root("fail");
    let image = root.join("a.png");
    fs::write(&image, PNG).unwrap();
    let boot = boot_at(&root).unwrap();
    let mut wish = wish(image);
    wish.resolution = None;

    let problems = enqueue(&boot.state, wish, &catalog()).unwrap_err();

    assert!(
        problems
            .iter()
            .any(|problem| problem.field.as_deref() == Some("resolution"))
    );
    assert_eq!(record_count(&root), 0);

    drop(boot);
    let _ = fs::remove_dir_all(root);
}
