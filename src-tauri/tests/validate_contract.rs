//! 第 4 步：参数校验与素材魔数判定。纯逻辑，不碰文件系统。

use tauri_app_lib::domain::catalog::Model;
use tauri_app_lib::domain::pricing::Pricing;
use tauri_app_lib::domain::problem::ProblemKind;
use tauri_app_lib::domain::spec::MediaKind;
use tauri_app_lib::domain::validate::{Ratio, Wish, collect, image_kind, plan};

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
    let problems = collect(&model(), &wish(), 1);

    assert_eq!(problems.len(), 2);
    assert!(
        problems
            .iter()
            .any(|problem| problem.field.as_deref() == Some("resolution"))
    );
    assert!(
        problems
            .iter()
            .any(|problem| problem.field.as_deref() == Some("duration"))
    );
    assert!(
        problems
            .iter()
            .all(|problem| problem.kind == ProblemKind::Missing)
    );
}

#[test]
fn blank_prompt_is_missing() {
    let mut wish = wish();
    wish.prompt = Some("   ".into());
    wish.resolution = Some("720P".into());
    wish.duration = Some(5);

    let problems = collect(&model(), &wish, 1);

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

    let problems = collect(&model(), &wish, 1);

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

    let plan = plan(&model(), &wish, 1).unwrap();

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

    let problems = collect(&model, &wish, 1);

    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].field.as_deref(), Some("voice"));
}

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
const JPEG_HEAD: [u8; 4] = [0xFF, 0xD8, 0xFF, 0xE0];

#[test]
fn image_kind_requires_extension_and_magic_to_agree() {
    assert_eq!(image_kind("jpg", &JPEG_HEAD), Some(MediaKind::Image));
    assert_eq!(image_kind("jpeg", &JPEG_HEAD), Some(MediaKind::Image));
    assert_eq!(image_kind("JPG", &JPEG_HEAD), Some(MediaKind::Image));
    assert_eq!(image_kind("png", &PNG_SIGNATURE), Some(MediaKind::Image));
    assert_eq!(image_kind("webp", b"RIFF0000WEBP"), Some(MediaKind::Image));

    assert_eq!(image_kind("gif", &PNG_SIGNATURE), None);
    assert_eq!(image_kind("jpg", b"not-a-jpeg"), None);
    assert_eq!(image_kind("webp", b"RIFFWEBP"), None, "WebP 头不足 12 字节");

    // 扩展名和魔数指向不同格式：两边都像图片也不能过。
    assert_eq!(image_kind("jpg", &PNG_SIGNATURE), None, ".jpg 里装 PNG");
    assert_eq!(image_kind("png", &JPEG_HEAD), None, ".png 里装 JPEG");
    assert_eq!(image_kind("webp", &JPEG_HEAD), None, ".webp 里装 JPEG");

    // PNG 必须匹配完整 8 字节签名，只匹配前 4 字节不够。
    assert_eq!(
        image_kind("png", &PNG_SIGNATURE[..4]),
        None,
        "PNG 只给前 4 字节"
    );
    assert_eq!(
        image_kind("png", &[0x89, 0x50, 0x4E, 0x48, 0x0D, 0x0A, 0x1A, 0x0A]),
        None,
        "PNG 第 4 字节不对"
    );
}
