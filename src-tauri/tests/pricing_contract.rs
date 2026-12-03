//! 第 3 步：定价契约。预期价来自手写 fixture 与 `pricing_expectations.json`。

use serde_json::json;

use link_video_lib::domain::catalog::{Catalog, Model, ModelEntry};
use link_video_lib::domain::pricing::{PRICE_FIELD, Pricing, price};
use link_video_lib::domain::problem::ProblemKind;
use link_video_lib::domain::validate::Plan;

fn model_with(code: &str, pricing: Pricing) -> Model {
    Model {
        code: code.to_string(),
        api_code: format!("api-{code}"),
        name: code.to_string(),
        resolutions: vec!["720P".to_string(), "1080P".to_string()],
        ratios: vec!["9:16".to_string()],
        durations: vec![5, 10],
        max_images: 9,
        has_voice: true,
        pricing,
    }
}

fn catalog_with(model: Model) -> Catalog {
    Catalog {
        entries: vec![ModelEntry::Available(model)],
        fetched_at: 0,
    }
}

fn plan(model: &Model, resolution: &str, duration: u32, voice: bool) -> Plan {
    Plan {
        model: model.clone(),
        resolution: resolution.to_string(),
        ratio: "9:16".to_string(),
        duration,
        prompt: "测试".to_string(),
        voice,
    }
}

fn pricing_from(text: &str) -> Pricing {
    Pricing::from_json(&serde_json::from_str(text).unwrap()).unwrap()
}

const EXPECTATIONS: &str = include_str!("fixtures/catalog/pricing_expectations.json");

fn assert_expectations(group: &str, fixture: &str) {
    let model = model_with(group, pricing_from(fixture));
    let catalog = catalog_with(model.clone());
    let table: serde_json::Value = serde_json::from_str(EXPECTATIONS).unwrap();
    let cases = table[group]
        .as_array()
        .unwrap_or_else(|| panic!("pricing_expectations.json 缺 {group}"));
    assert!(!cases.is_empty(), "{group} 没有期望价");

    for case in cases {
        let resolution = case["resolution"].as_str().unwrap();
        let duration = case["duration"].as_u64().unwrap() as u32;
        let voice = case["voice"].as_bool().unwrap();
        let expected = case["price"].as_u64().unwrap() as u32;
        assert_eq!(
            price(&plan(&model, resolution, duration, voice), &catalog, 0).unwrap(),
            expected,
            "{group}: {resolution} {duration}s voice={voice}"
        );
    }
}

#[test]
fn flat_pricing_ignores_duration_and_voice() {
    assert_expectations("flat", include_str!("fixtures/catalog/pricing_flat.json"));
}

#[test]
fn by_voice_pricing_selects_table_by_voice() {
    assert_expectations(
        "byVoice",
        include_str!("fixtures/catalog/pricing_by_voice.json"),
    );
}

#[test]
fn by_duration_pricing_matches_resolution_and_seconds() {
    assert_expectations(
        "byDuration",
        include_str!("fixtures/catalog/pricing_by_duration.json"),
    );
}

#[test]
fn missing_combination_is_not_found() {
    let pricing = pricing_from(include_str!("fixtures/catalog/pricing_by_duration.json"));
    let model = model_with("DUR", pricing);
    let catalog = catalog_with(model.clone());

    let problems = price(&plan(&model, "720P", 7, false), &catalog, 0).unwrap_err();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].kind, ProblemKind::NotFound);
    assert_eq!(problems[0].field.as_deref(), Some(PRICE_FIELD));
}

#[test]
fn keys_match_exactly_without_case_folding() {
    let pricing = pricing_from(include_str!("fixtures/catalog/pricing_by_duration.json"));
    let model = model_with("DUR", pricing);
    let catalog = catalog_with(model.clone());

    let problems = price(&plan(&model, "720p", 5, false), &catalog, 0).unwrap_err();
    assert_eq!(problems[0].kind, ProblemKind::NotFound);
}

#[test]
fn zero_is_a_valid_price() {
    let pricing = Pricing::from_json(&json!({ "720P": { "5": 0 } })).unwrap();
    let model = model_with("FREE", pricing);
    let catalog = catalog_with(model.clone());

    assert_eq!(
        price(&plan(&model, "720P", 5, false), &catalog, 0).unwrap(),
        0
    );
}

#[test]
fn model_absent_is_not_found() {
    let pricing = pricing_from(include_str!("fixtures/catalog/pricing_by_duration.json"));
    let model = model_with("DUR", pricing);
    let mut other = model.clone();
    other.code = "OTHER".to_string();
    let catalog = catalog_with(other);

    let problems = price(&plan(&model, "720P", 5, false), &catalog, 0).unwrap_err();
    assert_eq!(problems[0].kind, ProblemKind::NotFound);
}
