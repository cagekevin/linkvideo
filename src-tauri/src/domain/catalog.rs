//! 模型能力的唯一真源是本机清单；目录只把上游的 `apiCode` / 价格 / 维护态接到能力上。
//!
//! 本模块只做纯逻辑，不碰 fs / env / HTTP / Tauri：`parse_catalog` 从已拿到的响应体与
//! 本地清单组装目录；`validate_local_models` 是清单的唯一点校验。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::pricing::Pricing;
use crate::domain::problem::{Problem, ProblemKind};

pub const LOCAL_LIST_VERSION: u32 = 1;

/// 本地清单里的一项：一个下拉项的全部能力，价格不在这里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalModel {
    pub code: String,
    pub name: String,
    pub resolutions: Vec<String>,
    pub ratios: Vec<String>,
    pub durations: Vec<u32>,
    pub max_images: u32,
    pub has_voice: bool,
}

/// `data/models.json` 的形状；缺文件时由 `app::model_list` 写入 `default_local_models()`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalModelList {
    pub schema_version: u32,
    pub models: Vec<LocalModel>,
}

/// 内置 5 个模型：比例只保留 9:16 / 16:9，H3 另加 adaptive。
pub fn default_local_models() -> LocalModelList {
    let model = |code: &str, name: &str, resolutions: &[&str], ratios: &[&str], durations: &[u32], max_images: u32, has_voice: bool| LocalModel {
        code: code.into(),
        name: name.into(),
        resolutions: resolutions.iter().map(|item| (*item).into()).collect(),
        ratios: ratios.iter().map(|item| (*item).into()).collect(),
        durations: durations.to_vec(),
        max_images,
        has_voice,
    };

    LocalModelList {
        schema_version: LOCAL_LIST_VERSION,
        models: vec![
            model(
                "GEMINI_OMNI_FLASH_1_1",
                "Omni Flash 1.2",
                &["720P", "1080P", "4K"],
                &["16:9", "9:16"],
                &[5, 10, 15],
                10,
                false,
            ),
            model(
                "SEED_MINI",
                "Seedance 2.0 mini",
                &["480P", "720P", "1080P"],
                &["9:16", "16:9"],
                &[5, 10, 15],
                9,
                true,
            ),
            model(
                "SEED_V25",
                "Seedance 2.5",
                &["480P", "720P", "1080P"],
                &["9:16", "16:9"],
                &[5, 10, 15, 20, 25, 30],
                30,
                true,
            ),
            model(
                "SEED",
                "Seedance 2.0",
                &["480P", "720P", "1080P"],
                &["9:16", "16:9"],
                &[5, 10, 15],
                9,
                true,
            ),
            model(
                "AIGC_MINIMAX_H3",
                "MiniMax H3",
                &["720P", "768P", "1080P"],
                &["adaptive", "9:16", "16:9"],
                &[5, 10, 15],
                9,
                false,
            ),
        ],
    }
}

/// 清单是启动输入：任一项坏就停启动，不静默丢项、不用默认值补。
pub fn validate_local_models(list: &LocalModelList, now: u64) -> Result<(), Vec<Problem>> {
    let mut problems = Vec::new();
    if list.schema_version != LOCAL_LIST_VERSION {
        problems.push(Problem::invalid_at(
            now,
            format!(
                "schemaVersion 无法识别: {}，应为 {LOCAL_LIST_VERSION}",
                list.schema_version
            ),
        ));
    }
    if list.models.is_empty() {
        problems.push(Problem::invalid_at(now, "models 不能为空"));
    }

    let mut seen = HashSet::new();
    for item in &list.models {
        let label = if item.code.is_empty() {
            "<空标识>"
        } else {
            item.code.as_str()
        };
        if item.code.is_empty() {
            problems.push(Problem::invalid_at(now, "模型标识不能为空"));
        } else if !seen.insert(item.code.to_uppercase()) {
            problems.push(Problem::invalid_at(
                now,
                format!("模型标识重复: {}", item.code),
            ));
        }
        if item.name.is_empty() {
            problems.push(Problem::invalid_at(now, format!("{label}: name 不能为空")));
        }
        if item.resolutions.is_empty() {
            problems.push(Problem::invalid_at(
                now,
                format!("{label}: resolutions 不能为空"),
            ));
        }
        if item.ratios.is_empty() {
            problems.push(Problem::invalid_at(now, format!("{label}: ratios 不能为空")));
        }
        if item.durations.is_empty() {
            problems.push(Problem::invalid_at(
                now,
                format!("{label}: durations 不能为空"),
            ));
        }
        if item.max_images == 0 {
            problems.push(Problem::invalid_at(
                now,
                format!("{label}: maxImages 必须大于 0"),
            ));
        }
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// 一个可选择模型的全部能力；`api_code` / `pricing` 来自上游，其余来自本地清单。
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
    /// 取首尾做边界。空列表按 0..=0 处理（清单校验已挡掉空时长，这里只兜底）。
    pub fn duration_range(&self) -> (u32, u32) {
        match (self.durations.iter().min(), self.durations.iter().max()) {
            (Some(min), Some(max)) => (*min, *max),
            _ => (0, 0),
        }
    }
}

/// 清单里一个模型的两态；不可用原因是可直接显示的文案。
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

/// 一次解析出的目录；`entries` 与本地清单一一对应、同序。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub entries: Vec<ModelEntry>,
    pub fetched_at: u64,
}

/// 把上游原始响应接到本地清单上。顶层结构坏 ⇒ `Err`；单模型坏只让那条 `Unavailable`。
pub fn parse_catalog(
    body: &str,
    locals: &[LocalModel],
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

    let mut entries = Vec::with_capacity(locals.len());
    for local in locals {
        let row = rows.iter().find(|row| {
            row.get("code")
                .and_then(|value| value.as_str())
                .map(|text| text.eq_ignore_ascii_case(&local.code))
                .unwrap_or(false)
        });
        entries.push(match row {
            Some(row) => parse_entry(row, local),
            None => ModelEntry::Unavailable {
                code: local.code.clone(),
                reason: "上游未提供".into(),
            },
        });
    }

    Ok(Catalog {
        entries,
        fetched_at,
    })
}

fn parse_entry(row: &Value, local: &LocalModel) -> ModelEntry {
    let unavailable = |reason: &str| ModelEntry::Unavailable {
        code: local.code.clone(),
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

    let pricing = match row.get("pricing") {
        Some(value) => match Pricing::from_json(value) {
            Some(pricing) => pricing,
            None => return unavailable("价格结构无法识别"),
        },
        None => return unavailable("价格结构无法识别"),
    };

    ModelEntry::Available(Model {
        code: local.code.clone(),
        api_code,
        name: local.name.clone(),
        resolutions: local.resolutions.clone(),
        ratios: local.ratios.clone(),
        durations: local.durations.clone(),
        max_images: local.max_images,
        has_voice: local.has_voice,
        pricing,
    })
}

fn upstream_problem(now: u64, message: String) -> Problem {
    Problem {
        kind: ProblemKind::Upstream4xx,
        message,
        detail: None,
        retryable: false,
        field: None,
        allowed: Vec::new(),
        subject: None,
        at: now,
    }
}
