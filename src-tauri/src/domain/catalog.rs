//! 模型目录：白名单、上游解析、两态模型。目录的唯一读入口在 `app::catalog`。
//!
//! 本模块只做纯逻辑，不碰 fs / env / HTTP / Tauri：`parse_catalog` 从已拿到的响应体解析，
//! `effective_models` 从已读到的配置与 env 字符串生成白名单。

use std::collections::HashSet;

use serde_json::Value;

use crate::domain::pricing::Pricing;
use crate::domain::problem::{Problem, ProblemKind};

/// 有效模型标识；`codes` 已去空、转大写、去重，`problems` 只装被丢弃的无效项。
#[derive(Debug, Clone)]
pub struct Whitelist {
    pub codes: Vec<String>,
    pub problems: Vec<Problem>,
}

/// 一个可选择模型的全部能力。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub code: String,
    pub api_code: String,
    pub name: String,
    pub resolutions: Vec<String>,
    pub ratios: Vec<String>,
    pub durations: Vec<u32>,
    pub max_images: u32,
    pub has_voice: bool,
    pub pricing: Pricing,
}

impl Model {
    /// 时长是连续区间，不是枚举：上游价格表按秒逐档覆盖，`durations` 只是推荐档位，
    /// 取首尾做边界。空列表按 0..=0 处理（目录解析已挡掉空时长，这里只兜底）。
    pub fn duration_range(&self) -> (u32, u32) {
        match (self.durations.iter().min(), self.durations.iter().max()) {
            (Some(min), Some(max)) => (*min, *max),
            _ => (0, 0),
        }
    }
}

/// 白名单里一个模型的两态；不可用原因是可直接显示的文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelEntry {
    Available(Model),
    Unavailable { code: String, reason: String },
}

impl ModelEntry {
    pub fn code(&self) -> &str {
        match self {
            Self::Available(model) => &model.code,
            Self::Unavailable { code, .. } => code,
        }
    }
}

/// 一次解析出的目录；`entries` 与白名单一一对应、同序。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub entries: Vec<ModelEntry>,
    pub fetched_at: u64,
}

/// 白名单：env 优先于 config，只在入口读一次。
pub fn effective_models(
    config_models: &[String],
    env_override: Option<&str>,
    now: u64,
) -> Result<Whitelist, Vec<Problem>> {
    let raw: Vec<&str> = match env_override {
        Some(value) => value.split(',').collect(),
        None => config_models.iter().map(String::as_str).collect(),
    };

    let mut codes = Vec::new();
    let mut problems = Vec::new();
    let mut seen = HashSet::new();

    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            problems.push(Problem::invalid_at(now, "模型标识不能为空"));
            continue;
        }
        let upper = trimmed.to_uppercase();
        if !seen.insert(upper.clone()) {
            problems.push(Problem::invalid_at(
                now,
                format!("模型标识重复，已忽略: {upper}"),
            ));
            continue;
        }
        codes.push(upper);
    }

    if codes.is_empty() {
        if problems.is_empty() {
            problems.push(Problem::invalid_at(now, "没有任何有效模型"));
        }
        return Err(problems);
    }

    Ok(Whitelist { codes, problems })
}

/// 把上游原始响应解析成目录。顶层结构坏 ⇒ `Err`；单条坏只让那条 `Unavailable`。
pub fn parse_catalog(
    body: &str,
    codes: &[String],
    fetched_at: u64,
    now: u64,
) -> Result<Catalog, Vec<Problem>> {
    let payload: Value = serde_json::from_str(body)
        .map_err(|error| vec![upstream_problem(now, format!("目录响应不是 JSON: {error}"))])?;

    let object = payload
        .as_object()
        .ok_or_else(|| vec![upstream_problem(now, "目录响应不是对象".into())])?;

    let top_code = object.get("code").and_then(|value| {
        value
            .as_i64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
    });
    if top_code != Some(200) {
        let message = object
            .get("msg")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        return Err(vec![upstream_problem(
            now,
            format!("目录返回异常: code={top_code:?} msg={message}"),
        )]);
    }

    let rows = object
        .get("data")
        .and_then(|value| value.as_array())
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| vec![upstream_problem(now, "目录 data 不是非空数组".into())])?;

    let mut entries = Vec::with_capacity(codes.len());
    for code in codes {
        let row = rows.iter().find(|row| {
            row.get("code")
                .and_then(|value| value.as_str())
                .map(|text| text.eq_ignore_ascii_case(code))
                .unwrap_or(false)
        });
        entries.push(match row {
            Some(row) => parse_entry(row, code),
            None => ModelEntry::Unavailable {
                code: code.clone(),
                reason: "上游未提供".into(),
            },
        });
    }

    Ok(Catalog {
        entries,
        fetched_at,
    })
}

fn parse_entry(row: &Value, code: &str) -> ModelEntry {
    let unavailable = |reason: &str| ModelEntry::Unavailable {
        code: code.to_string(),
        reason: reason.to_string(),
    };

    if row
        .get("isMaintenance")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        return unavailable("维护中");
    }

    let api_code = match row
        .get("apiCode")
        .and_then(|value| value.as_str())
        .filter(|text| !text.is_empty())
    {
        Some(value) => value.to_string(),
        None => return unavailable("字段不完整：缺少 apiCode"),
    };

    let name = row
        .get("name")
        .and_then(|value| value.as_str())
        .filter(|text| !text.is_empty())
        .unwrap_or(code)
        .to_string();

    let resolutions = match string_list(row.get("supportedResolutions")) {
        Some(values) if !values.is_empty() => values,
        _ => return unavailable("字段不完整：缺少分辨率"),
    };

    let ratios = match string_list(row.get("supportedRatios")) {
        Some(values) if !values.is_empty() => values,
        _ => return unavailable("字段不完整：缺少比例"),
    };

    let durations = match duration_list(row.get("supportedDurations")) {
        Some(values) if !values.is_empty() => values,
        _ => return unavailable("字段不完整：缺少时长"),
    };

    // 2026-12-02 的真实响应里 `refImageCount` 是 JSON number、`supportVoice` 是 JSON boolean；
    // 这里只接受这两种类型，数字字符串 / 0/1 不宽松转换，由测试钉住。
    let max_images = match row.get("refImageCount") {
        None => 0,
        Some(value) => match value.as_u64() {
            Some(number) if number <= u32::MAX as u64 => number as u32,
            _ => return unavailable("字段不完整：参考图数量无法识别"),
        },
    };

    let has_voice = match row.get("supportVoice") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return unavailable("voice 支持类型无法识别"),
    };

    let pricing = match row.get("pricing") {
        Some(value) => match Pricing::from_json(value) {
            Some(pricing) => pricing,
            None => return unavailable("价格结构无法识别"),
        },
        None => return unavailable("价格结构无法识别"),
    };

    ModelEntry::Available(Model {
        code: code.to_string(),
        api_code,
        name,
        resolutions,
        ratios,
        durations,
        max_images,
        has_voice,
        pricing,
    })
}

fn string_list(value: Option<&Value>) -> Option<Vec<String>> {
    let array = value?.as_array()?;
    let mut out = Vec::with_capacity(array.len());
    for item in array {
        let text = item.as_str()?;
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    Some(out)
}

fn duration_list(value: Option<&Value>) -> Option<Vec<u32>> {
    let array = value?.as_array()?;
    let mut out = Vec::with_capacity(array.len());
    for item in array {
        let number = item
            .as_u64()
            .or_else(|| item.as_str().and_then(|text| text.parse::<u64>().ok()))?;
        if number > u32::MAX as u64 {
            return None;
        }
        out.push(number as u32);
    }
    Some(out)
}

fn upstream_problem(now: u64, message: String) -> Problem {
    Problem {
        kind: ProblemKind::Upstream4xx,
        message,
        detail: None,
        retryable: false,
        field: None,
        allowed: Vec::new(),
        alternatives: Vec::new(),
        subject: None,
        at: now,
    }
}
