//! 第 1 步：钉住上游目录的真实形状。
//!
//! `live-2026-12-02.json` 是一次真实 GET 的原样响应；常规测试只读它，不发网络。
//! 真 GET 走 `#[ignore]`，仅在设置 `LINKFOX_LIVE=1` 且联网时手动跑。

use serde_json::Value;

const LIVE: &str = include_str!("fixtures/catalog/live-2026-12-02.json");

#[test]
fn live_catalog_shape() {
    let payload: Value = serde_json::from_str(LIVE).expect("fixture 必须是合法 JSON");

    assert_eq!(payload["code"], 200, "顶层 code 必须是 200");

    let rows = payload["data"].as_array().expect("data 必须是数组");
    assert_eq!(rows.len(), 13, "上游返回 13 个模型");

    let codes: Vec<&str> = rows.iter().filter_map(|row| row["code"].as_str()).collect();
    for expected in [
        "SEED_MINI",
        "SEED_V25",
        "SEED",
        "GEMINI_OMNI_FLASH_1_1",
        "AIGC_MINIMAX_H3",
    ] {
        assert!(
            codes.contains(&expected),
            "白名单模型 {expected} 不在目录里: {codes:?}"
        );
    }
}

#[test]
fn live_catalog_white_model_pricing_is_by_duration() {
    let payload: Value = serde_json::from_str(LIVE).unwrap();
    let rows = payload["data"].as_array().unwrap();

    for code in [
        "SEED_MINI",
        "SEED_V25",
        "SEED",
        "GEMINI_OMNI_FLASH_1_1",
        "AIGC_MINIMAX_H3",
    ] {
        let row = rows
            .iter()
            .find(|row| row["code"] == code)
            .unwrap_or_else(|| panic!("缺 {code}"));
        let pricing = row["pricing"].as_object().expect("pricing 是对象");
        let (resolution, table) = pricing.iter().next().expect("pricing 非空");
        assert!(
            table.is_object(),
            "{code} 的 {resolution} 价格应是 秒->点数 的对象"
        );
    }
}

/// 真 GET 与已保存 fixture 的形状必须一致。`#[ignore]` 保证默认不跑，手动 `--ignored` 即真做。
#[test]
#[ignore = "真 GET 上游，需联网"]
fn live_get_matches_saved_shape() {
    let body = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("构造 client 失败")
        .get("https://ai-api.linkfox.com/image/video/model/config/list?bizType=30")
        .header("Referer", "https://wiki.linkfox.com/")
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .expect("GET 失败")
        .text()
        .expect("读取响应失败");

    let live: Value = serde_json::from_str(&body).expect("上游不是 JSON");
    let saved: Value = serde_json::from_str(LIVE).expect("fixture 不是 JSON");
    assert_eq!(
        without_trace(live.clone()),
        without_trace(saved),
        "上游结构变了：重抓 fixture；traceId 不参与比较"
    );
    assert_eq!(live["code"], 200);
    let rows = live["data"].as_array().expect("data 不是数组");
    assert_eq!(rows.len(), 13);
    let codes: Vec<&str> = rows.iter().filter_map(|row| row["code"].as_str()).collect();
    for expected in [
        "SEED_MINI",
        "SEED_V25",
        "SEED",
        "GEMINI_OMNI_FLASH_1_1",
        "AIGC_MINIMAX_H3",
    ] {
        assert!(codes.contains(&expected), "缺 {expected}");
    }
}

/// 上游每次都换 `traceId`，它不是目录内容；比较前删掉。
fn without_trace(mut payload: Value) -> Value {
    if let Some(object) = payload.as_object_mut() {
        object.remove("traceId");
    }
    payload
}
