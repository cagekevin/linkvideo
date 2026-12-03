//! 第 2 步：目录解析契约。预期值来自真实上游响应与 plan §9.2 的行为表。

use serde_json::json;

use link_video_lib::domain::catalog::{ModelEntry, effective_models, parse_catalog};
use link_video_lib::domain::pricing::Pricing;
use link_video_lib::domain::problem::ProblemKind;

const LIVE: &str = include_str!("fixtures/catalog/live-2026-12-02.json");

fn white() -> Vec<String> {
    ["SEED_MINI", "SEED_V25", "SEED", "GEMINI_OMNI_FLASH_1_1"]
        .iter()
        .map(|value| value.to_string())
        .collect()
}

fn body(data: serde_json::Value) -> String {
    json!({ "code": 200, "msg": "ok", "data": data }).to_string()
}

fn full_row(code: &str) -> serde_json::Value {
    json!({
        "code": code,
        "apiCode": format!("api-{code}"),
        "name": code,
        "supportedResolutions": ["720P"],
        "supportedRatios": ["9:16"],
        "supportedDurations": [5],
        "refImageCount": 2,
        "supportVoice": false,
        "isMaintenance": false,
        "pricing": { "720P": { "5": 100 } }
    })
}

#[test]
fn live_parses_into_four_entries_in_whitelist_order() {
    let codes = white();
    let catalog = parse_catalog(LIVE, &codes, 1_000, 2_000).unwrap();

    assert_eq!(catalog.entries.len(), 4);
    assert_eq!(catalog.fetched_at, 1_000);
    let entry_codes: Vec<&str> = catalog.entries.iter().map(ModelEntry::code).collect();
    assert_eq!(entry_codes, codes);

    let seed_mini = catalog
        .entries
        .iter()
        .find(|entry| entry.code() == "SEED_MINI")
        .unwrap();
    match seed_mini {
        ModelEntry::Available(model) => {
            assert_eq!(model.api_code, "doubao-seedance-2-0-mini");
            assert_eq!(model.resolutions, vec!["480P", "720P", "1080P"]);
            assert!(model.durations.contains(&5));
            assert_eq!(model.max_images, 9);
            assert!(model.has_voice);
            assert!(matches!(model.pricing, Pricing::ByDuration(_)));
        }
        other => panic!("SEED_MINI 应 Available: {other:?}"),
    }
}

#[test]
fn maintenance_is_unavailable_but_kept_in_order() {
    let mut row = full_row("SEED_MINI");
    row["isMaintenance"] = json!(true);
    let payload = body(json!([row]));

    let catalog = parse_catalog(&payload, &["SEED_MINI".to_string()], 0, 0).unwrap();
    assert_eq!(catalog.entries.len(), 1);
    match &catalog.entries[0] {
        ModelEntry::Unavailable { code, reason } => {
            assert_eq!(code, "SEED_MINI");
            assert_eq!(reason, "维护中");
        }
        other => panic!("应 Unavailable: {other:?}"),
    }
}

#[test]
fn missing_whitelist_code_is_unavailable() {
    let payload = body(json!([full_row("SEED")]));
    let catalog = parse_catalog(&payload, &["SEED_MINI".to_string()], 0, 0).unwrap();
    match &catalog.entries[0] {
        ModelEntry::Unavailable { code, reason } => {
            assert_eq!(code, "SEED_MINI");
            assert_eq!(reason, "上游未提供");
        }
        other => panic!("应 Unavailable: {other:?}"),
    }
}

#[test]
fn bad_pricing_is_unavailable_without_breaking_others() {
    let mut bad = full_row("SEED_MINI");
    bad["pricing"] = json!({ "720P": "not-a-price" });
    let payload = body(json!([bad, full_row("SEED")]));

    let catalog = parse_catalog(
        &payload,
        &["SEED_MINI".to_string(), "SEED".to_string()],
        0,
        0,
    )
    .unwrap();
    match &catalog.entries[0] {
        ModelEntry::Unavailable { reason, .. } => assert_eq!(reason, "价格结构无法识别"),
        other => panic!("坏价格应 Unavailable: {other:?}"),
    }
    assert!(matches!(catalog.entries[1], ModelEntry::Available(_)));
}

#[test]
fn duplicate_upstream_code_uses_first_row() {
    let mut first = full_row("SEED_MINI");
    first["name"] = json!("first");
    let mut second = full_row("SEED_MINI");
    second["name"] = json!("second");
    let payload = body(json!([first, second]));

    let catalog = parse_catalog(&payload, &["SEED_MINI".to_string()], 0, 0).unwrap();
    match &catalog.entries[0] {
        ModelEntry::Available(model) => assert_eq!(model.name, "first"),
        other => panic!("应取第一条: {other:?}"),
    }
}

#[test]
fn live_ref_image_count_and_support_voice_have_stable_json_types() {
    let payload: serde_json::Value = serde_json::from_str(LIVE).unwrap();
    let rows = payload["data"].as_array().unwrap();

    for row in rows {
        let code = row["code"].as_str().unwrap();
        assert!(
            row["refImageCount"].is_u64(),
            "{code} 的 refImageCount 不是 JSON number"
        );
        assert!(
            row["supportVoice"].is_boolean(),
            "{code} 的 supportVoice 不是 JSON boolean"
        );
    }
}

#[test]
fn non_native_ref_image_count_and_voice_types_are_unavailable() {
    let mut string_count = full_row("SEED_MINI");
    string_count["refImageCount"] = json!("9");
    let mut numeric_voice = full_row("SEED_V25");
    numeric_voice["supportVoice"] = json!(1);
    let payload = body(json!([string_count, numeric_voice]));

    let catalog = parse_catalog(
        &payload,
        &["SEED_MINI".to_string(), "SEED_V25".to_string()],
        0,
        0,
    )
    .unwrap();

    let reasons: Vec<&str> = catalog
        .entries
        .iter()
        .map(|entry| match entry {
            ModelEntry::Unavailable { reason, .. } => reason.as_str(),
            other => panic!("应 Unavailable: {other:?}"),
        })
        .collect();
    assert_eq!(
        reasons,
        vec!["字段不完整：参考图数量无法识别", "voice 支持类型无法识别"]
    );
}

#[test]
fn first_bad_duplicate_row_is_not_overwritten_by_later_good_row() {
    let mut bad = full_row("SEED_MINI");
    bad.as_object_mut().unwrap().remove("supportedResolutions");
    let payload = body(json!([bad, full_row("SEED_MINI")]));

    let catalog = parse_catalog(&payload, &["SEED_MINI".to_string()], 0, 0).unwrap();

    match &catalog.entries[0] {
        ModelEntry::Unavailable { reason, .. } => {
            assert_eq!(reason, "字段不完整：缺少分辨率");
        }
        other => panic!("第一条坏不能被第二条好覆盖: {other:?}"),
    }
}

#[test]
fn all_unavailable_is_still_ok() {
    let payload = body(json!([full_row("SEED")]));
    let codes = vec!["SEED_MINI".to_string(), "SEED_V25".to_string()];
    let catalog = parse_catalog(&payload, &codes, 0, 0).unwrap();

    assert_eq!(catalog.entries.len(), 2);
    assert!(
        catalog
            .entries
            .iter()
            .all(|entry| matches!(entry, ModelEntry::Unavailable { .. }))
    );
}

#[test]
fn missing_required_fields_are_unavailable() {
    let mut no_resolution = full_row("SEED_MINI");
    no_resolution
        .as_object_mut()
        .unwrap()
        .remove("supportedResolutions");
    let mut no_duration = full_row("SEED_V25");
    no_duration
        .as_object_mut()
        .unwrap()
        .remove("supportedDurations");
    let payload = body(json!([no_resolution, no_duration]));

    let catalog = parse_catalog(
        &payload,
        &["SEED_MINI".to_string(), "SEED_V25".to_string()],
        0,
        0,
    )
    .unwrap();

    let reasons: Vec<&str> = catalog
        .entries
        .iter()
        .map(|entry| match entry {
            ModelEntry::Unavailable { reason, .. } => reason.as_str(),
            other => panic!("应 Unavailable: {other:?}"),
        })
        .collect();
    assert_eq!(
        reasons,
        vec!["字段不完整：缺少分辨率", "字段不完整：缺少时长"]
    );
}

#[test]
fn top_level_failures_are_err() {
    for raw in [
        "not json",
        r#"{"code":500,"data":[]}"#,
        r#"{"code":200,"data":[]}"#,
    ] {
        let problems = parse_catalog(raw, &["SEED".to_string()], 0, 0).unwrap_err();
        assert_eq!(problems.len(), 1, "raw={raw}");
        assert_eq!(problems[0].kind, ProblemKind::Upstream4xx, "raw={raw}");
    }
}

#[test]
fn effective_models_env_overrides_config() {
    let whitelist =
        effective_models(&["SEED_MINI".to_string()], Some("seed_v25, SEED"), 42).unwrap();

    assert_eq!(whitelist.codes, vec!["SEED_V25", "SEED"]);
    assert!(whitelist.problems.is_empty());
}

#[test]
fn effective_models_reports_invalid_and_duplicate() {
    let whitelist = effective_models(&[], Some("SEED,,seed"), 42).unwrap();

    assert_eq!(whitelist.codes, vec!["SEED"]);
    assert_eq!(whitelist.problems.len(), 2);
    assert!(
        whitelist
            .problems
            .iter()
            .all(|problem| problem.kind == ProblemKind::Invalid)
    );
}

#[test]
fn effective_models_empty_is_err() {
    let problems = effective_models(&[], Some(" , "), 42).unwrap_err();
    assert!(!problems.is_empty());
    assert!(
        problems
            .iter()
            .all(|problem| problem.kind == ProblemKind::Invalid)
    );
}
