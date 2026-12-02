//! 第 4 步：参数校验与素材魔数判定。纯逻辑，不碰文件系统。

use tauri_app_lib::domain::catalog::{Catalog, Model, ModelEntry};
use tauri_app_lib::domain::pricing::Pricing;
use tauri_app_lib::domain::problem::ProblemKind;
use tauri_app_lib::domain::spec::MediaKind;
use tauri_app_lib::domain::validate::{collect, image_kind, plan, Ratio, Wish};

fn model() -> Model {
    Model {
        code: "SEED_MINI".into(),
        api_code: "api".into(),
        name: "Seedance 2.0 mini".into(),
        resolutions: vec!["480P".into(), "720P".into()],
        ratios: vec!["9:16".into(), "16:9".into()],
        durations: vec![5, 10],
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

fn wish() -> Wish {
    Wish {
        images: vec![],
        model: Some("SEED_MINI".into()),
        resolution: None,
        ratio: Ratio::NotChosen,
        duration: None,
        prompt: Some("测试".into()),
        voice: None,
    }
}

#[test]
fn missing_resolution_and_duration_are_reported_together() {
    let problems = collect(&model(), &wish(), &catalog(), 1);

    assert_eq!(problems.len(), 2);
    assert!(problems
        .iter()
        .any(|problem| problem.field.as_deref() == Some("resolution")));
    assert!(problems
        .iter()
        .any(|problem| problem.field.as_deref() == Some("duration")));
    assert!(problems
        .iter()
        .all(|problem| problem.kind == ProblemKind::Missing));
}

#[test]
fn blank_prompt_is_missing() {
    let mut wish = wish();
    wish.prompt = Some("   ".into());
    wish.resolution = Some("720P".into());
    wish.duration = Some(5);

    let problems = collect(&model(), &wish, &catalog(), 1);

    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].kind, ProblemKind::Missing);
    assert_eq!(problems[0].field.as_deref(), Some("prompt"));
}

#[test]
fn unsupported_ratio_value_carries_allowed() {
    let mut wish = wish();
    wish.resolution = Some("720P".into());
    wish.duration = Some(5);
    wish.ratio = Ratio::Value("4:3".into());

    let problems = collect(&model(), &wish, &catalog(), 1);

    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].kind, ProblemKind::Invalid);
    assert_eq!(problems[0].field.as_deref(), Some("ratio"));
    assert_eq!(problems[0].allowed, vec!["9:16", "16:9"]);
}

#[test]
fn ratio_not_chosen_defaults_to_9_16() {
    let mut wish = wish();
    wish.resolution = Some("720P".into());
    wish.duration = Some(5);

    let plan = plan(&model(), &wish, &catalog(), 1).unwrap();

    assert_eq!(plan.ratio, "9:16");
    assert_eq!(plan.voice, false);
}

#[test]
fn voice_true_requires_support() {
    let mut model = model();
    model.has_voice = false;
    let mut wish = wish();
    wish.resolution = Some("720P".into());
    wish.duration = Some(5);
    wish.voice = Some(true);

    let problems = collect(&model, &wish, &catalog(), 1);

    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].field.as_deref(), Some("voice"));
}

#[test]
fn image_kind_checks_extension_and_magic() {
    assert_eq!(image_kind("jpg", &[0xFF, 0xD8, 0xFF]), Some(MediaKind::Image));
    assert_eq!(
        image_kind("png", &[0x89, 0x50, 0x4E, 0x47]),
        Some(MediaKind::Image)
    );
    assert_eq!(image_kind("webp", b"RIFF0000WEBP"), Some(MediaKind::Image));
    assert_eq!(image_kind("gif", &[0x89, 0x50, 0x4E, 0x47]), None);
    assert_eq!(image_kind("jpg", b"not-a-jpeg"), None);
}
