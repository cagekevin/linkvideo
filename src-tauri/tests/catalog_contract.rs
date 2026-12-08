//! 目录解析契约：能力来自本地清单，上游只供 apiCode / 价格 / 维护态。
//! 预期值来自真实上游响应与 `docs/PRD.md` §3。

use serde_json::{Value, json};

use link_video_lib::domain::catalog::{
    LocalModel, LocalModelList, ModelEntry, default_local_models, parse_catalog,
    validate_local_models,
};
use link_video_lib::domain::pricing::Pricing;
use link_video_lib::domain::problem::ProblemKind;

const LIVE: &str = include_str!("fixtures/catalog/live-2026-12-02.json");

fn body(data: Value) -> String {
    json!({ "code": 200, "msg": "ok", "data": data }).to_string()
}

fn row(code: &str, api_code: &str) -> Value {
    json!({
        "code": code,
        "apiCode": api_code,
        "name": "上游名字",
        "pricing": { "720P": { "5": 100 } }
    })
}

#[test]
fn live_parses_into_local_model_order() {
    let locals = default_local_models().models;
    let catalog = parse_catalog(LIVE, &locals, 1_000, 2_000).unwrap();

    assert_eq!(catalog.fetched_at, 1_000);
    assert_eq!(catalog.entries.len(), 5);
    let codes: Vec<&str> = catalog.entries.iter().map(ModelEntry::code).collect();
    assert_eq!(
        codes,
        vec![
            "GEMINI_OMNI_FLASH_1_1",
            "SEED_MINI",
            "SEED_V25",
            "SEED",
            "AIGC_MINIMAX_H3"
        ]
    );

    let h3 = catalog
        .entries
        .iter()
        .find(|entry| entry.code() == "AIGC_MINIMAX_H3")
        .unwrap();
    match h3 {
        ModelEntry::Available(model) => {
            assert_eq!(model.api_code, "minimax-h3-lite");
            assert_eq!(model.name, "MiniMax H3");
            assert_eq!(model.resolutions, vec!["720P", "768P", "1080P"]);
            assert_eq!(model.ratios, vec!["adaptive", "9:16", "16:9"]);
            assert_eq!(model.durations, vec![5, 10, 15]);
            assert_eq!(model.max_images, 9);
            assert!(!model.has_voice);
            assert!(matches!(model.pricing, Pricing::ByDuration(_)));
        }
        other => panic!("AIGC_MINIMAX_H3 应 Available: {other:?}"),
    }

    let mini = &catalog.entries[1];
    match mini {
        ModelEntry::Available(model) => {
            assert_eq!(model.ratios, vec!["9:16", "16:9"]);
            assert_eq!(model.max_images, 9);
        }
        other => panic!("SEED_MINI 应 Available: {other:?}"),
    }
}

#[test]
fn maintenance_is_unavailable_but_kept_in_order() {
    let mut bad = row("SEED_MINI", "api-mini");
    bad["isMaintenance"] = json!(true);
    let catalog = parse_catalog(&body(json!([bad])), &default_local_models().models, 0, 0).unwrap();

    assert_eq!(catalog.entries.len(), 5);
    match &catalog.entries[1] {
        ModelEntry::Unavailable { code, reason } => {
            assert_eq!(code, "SEED_MINI");
            assert_eq!(reason, "维护中");
        }
        other => panic!("应 Unavailable: {other:?}"),
    }
}

#[test]
fn missing_upstream_row_is_unavailable() {
    let catalog = parse_catalog(
        &body(json!([row("OTHER", "api-other")])),
        &default_local_models().models,
        0,
        0,
    )
    .unwrap();

    match &catalog.entries[0] {
        ModelEntry::Unavailable { code, reason } => {
            assert_eq!(code, "GEMINI_OMNI_FLASH_1_1");
            assert_eq!(reason, "上游未提供");
        }
        other => panic!("应 Unavailable: {other:?}"),
    }
}

#[test]
fn bad_pricing_is_unavailable_without_breaking_others() {
    let mut bad = row("SEED_MINI", "api-mini");
    bad["pricing"] = json!({ "720P": "not-a-price" });
    let payload = body(json!([bad, row("SEED", "api-seed")]));
    let catalog = parse_catalog(&payload, &default_local_models().models, 0, 0).unwrap();

    match &catalog.entries[1] {
        ModelEntry::Unavailable { reason, .. } => assert_eq!(reason, "价格结构无法识别"),
        other => panic!("坏价格应 Unavailable: {other:?}"),
    }
    assert!(matches!(catalog.entries[3], ModelEntry::Available(_)));
}

#[test]
fn local_name_wins_over_upstream_name() {
    let catalog = parse_catalog(
        &body(json!([row("SEED_MINI", "api-mini")])),
        &default_local_models().models,
        0,
        0,
    )
    .unwrap();

    match &catalog.entries[1] {
        ModelEntry::Available(model) => assert_eq!(model.name, "Seedance 2.0 mini"),
        other => panic!("应 Available: {other:?}"),
    }
}

#[test]
fn upstream_capability_fields_do_not_override_local_list() {
    let mut upstream = row("SEED_MINI", "api-mini");
    upstream["supportedRatios"] = json!(["1:1", "4:3", "3:4", "21:9"]);
    upstream["supportedResolutions"] = json!(["480P"]);
    upstream["refImageCount"] = json!(1);
    upstream["supportVoice"] = json!(false);
    let catalog = parse_catalog(
        &body(json!([upstream])),
        &default_local_models().models,
        0,
        0,
    )
    .unwrap();

    match &catalog.entries[1] {
        ModelEntry::Available(model) => {
            assert_eq!(model.ratios, vec!["9:16", "16:9"]);
            assert_eq!(model.resolutions, vec!["480P", "720P", "1080P"]);
            assert_eq!(model.max_images, 9);
            assert!(model.has_voice);
        }
        other => panic!("应 Available: {other:?}"),
    }
}

#[test]
fn missing_or_empty_api_code_is_unavailable() {
    let mut empty = row("SEED_MINI", "api-mini");
    empty["apiCode"] = json!("");
    let mut absent = row("SEED", "api-seed");
    absent.as_object_mut().unwrap().remove("apiCode");
    let catalog = parse_catalog(
        &body(json!([empty, absent])),
        &default_local_models().models,
        0,
        0,
    )
    .unwrap();

    for index in [1, 3] {
        match &catalog.entries[index] {
            ModelEntry::Unavailable { reason, .. } => {
                assert_eq!(reason, "字段不完整：缺少 apiCode")
            }
            other => panic!("第 {index} 项应 Unavailable: {other:?}"),
        }
    }
}

#[test]
fn first_bad_duplicate_row_is_not_overwritten_by_later_good_row() {
    let mut bad = row("SEED_MINI", "api-mini");
    bad["pricing"] = json!({});
    let payload = body(json!([bad, row("SEED_MINI", "api-mini")]));
    let catalog = parse_catalog(&payload, &default_local_models().models, 0, 0).unwrap();

    match &catalog.entries[1] {
        ModelEntry::Unavailable { reason, .. } => assert_eq!(reason, "价格结构无法识别"),
        other => panic!("第一条坏不能被第二条好覆盖: {other:?}"),
    }
}

#[test]
fn all_unavailable_is_still_ok() {
    let catalog = parse_catalog(
        &body(json!([row("OTHER", "api-other")])),
        &default_local_models().models,
        0,
        0,
    )
    .unwrap();

    assert_eq!(catalog.entries.len(), 5);
    assert!(
        catalog
            .entries
            .iter()
            .all(|entry| matches!(entry, ModelEntry::Unavailable { .. }))
    );
}

#[test]
fn top_level_failures_are_err() {
    let locals = default_local_models().models;
    for raw in [
        "not json",
        r#"{"code":500,"data":[]}"#,
        r#"{"code":200,"data":[]}"#,
    ] {
        let problems = parse_catalog(raw, &locals, 0, 0).unwrap_err();
        assert_eq!(problems.len(), 1, "raw={raw}");
        assert_eq!(problems[0].kind, ProblemKind::Upstream4xx, "raw={raw}");
    }
}

#[test]
fn default_local_model_list_is_valid() {
    assert!(validate_local_models(&default_local_models(), 0).is_ok());
}

#[test]
fn bad_local_model_list_reports_each_problem() {
    let mut model: LocalModel = default_local_models().models.remove(0);
    model.code.clear();
    model.ratios.clear();
    model.max_images = 0;
    let mut duplicate = model.clone();
    duplicate.code = "SEED_MINI".into();
    let list = LocalModelList {
        schema_version: 9,
        models: vec![model, duplicate],
    };

    let problems = validate_local_models(&list, 0).unwrap_err();
    let messages: Vec<&str> = problems.iter().map(|problem| problem.message.as_str()).collect();
    assert!(messages.iter().any(|message| message.contains("schemaVersion")));
    assert!(messages.iter().any(|message| message.contains("模型标识不能为空")));
    assert!(messages.iter().any(|message| message.contains("ratios")));
    assert!(messages.iter().any(|message| message.contains("maxImages")));
}
