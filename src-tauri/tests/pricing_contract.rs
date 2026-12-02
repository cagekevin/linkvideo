//! 第 3 步：定价契约。预期价来自手写 fixture 与 `pricing_expectations.json`。

use serde_json::json;

use tauri_app_lib::domain::catalog::{Catalog, Model, ModelEntry};
use tauri_app_lib::domain::pricing::{price, Pricing, PRICE_FIELD};
use tauri_app_lib::domain::problem::ProblemKind;
use tauri_app_lib::domain::validate::Plan;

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
        images: vec![],
        voice,
    }
}

fn pricing_from(text: &str) -> Pricing {
    Pricing::from_json(&serde_json::from_str(text).unwrap()).unwrap()
}

#[test]
fn flat_pricing_ignores_duration_and_voice() {
    let pricing = pricing_from(include_str!("fixtures/catalog/pricing_flat.json"));
    let model = model_with("FLAT", pricing);
    let catalog = catalog_with(model.clone());

    assert_eq!(price(&plan(&model, "720P", 5, false), &catalog, 0).unwrap(), 100);
    assert_eq!(price(&plan(&model, "720P", 10, true), &catalog, 0).unwrap(), 100);
    assert_eq!(price(&plan(&model, "1080P", 5, false), &catalog, 0).unwrap(), 200);
}

#[test]
fn by_voice_pricing_selects_table_by_voice() {
    let pricing = pricing_from(include_str!("fixtures/catalog/pricing_by_voice.json"));
    let model = model_with("VOICE", pricing);
    let catalog = catalog_with(model.clone());

    assert_eq!(price(&plan(&model, "720P", 5, false), &catalog, 0).unwrap(), 150);
    assert_eq!(price(&plan(&model, "720P", 5, true), &catalog, 0).unwrap(), 200);
    assert_eq!(price(&plan(&model, "720P", 10, false), &catalog, 0).unwrap(), 300);
}

#[test]
fn by_duration_pricing_matches_resolution_and_seconds() {
    let pricing = pricing_from(include_str!("fixtures/catalog/pricing_by_duration.json"));
    let model = model_with("DUR", pricing);
    let catalog = catalog_with(model.clone());

    assert_eq!(price(&plan(&model, "720P", 5, false), &catalog, 0).unwrap(), 70);
    assert_eq!(price(&plan(&model, "1080P", 10, true), &catalog, 0).unwrap(), 340);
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

    assert_eq!(price(&plan(&model, "720P", 5, false), &catalog, 0).unwrap(), 0);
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
