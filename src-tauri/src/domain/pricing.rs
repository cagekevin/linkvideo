//! 目录价格：三种上游形状收敛成一个枚举；查价只有一个入口。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::domain::catalog::{Catalog, ModelEntry};
use crate::domain::problem::Problem;
use crate::domain::validate::Plan;

pub const PRICE_FIELD: &str = "price";
pub const FIELD_RESOLUTION: &str = "resolution";
pub const FIELD_RATIO: &str = "ratio";
pub const FIELD_DURATION: &str = "duration";
pub const FIELD_PROMPT: &str = "prompt";
pub const FIELD_VOICE: &str = "voice";

/// 上游价格只有这三种形状；判别顺序固定 `ByVoice -> Flat -> ByDuration`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pricing {
    /// 分辨率 -> 点数
    Flat(BTreeMap<String, u32>),
    /// voice / noVoice -> 分辨率 -> 秒 -> 点数
    ByVoice {
        voice: BTreeMap<String, BTreeMap<u32, u32>>,
        no_voice: BTreeMap<String, BTreeMap<u32, u32>>,
    },
    /// 分辨率 -> 秒 -> 点数
    ByDuration(BTreeMap<String, BTreeMap<u32, u32>>),
}

impl Pricing {
    /// 把上游 `pricing` 收敛成三型之一；结构不认识返回 `None`（该模型 `Unavailable`）。
    pub fn from_json(value: &Value) -> Option<Self> {
        let table = value.as_object()?;
        if table.is_empty() {
            return None;
        }

        // ByVoice：顶层键恰好是 voice / noVoice，二者都必须存在。
        if table.keys().all(|key| key == "voice" || key == "noVoice") {
            let voice = parse_resolution_table(table.get("voice")?)?;
            let no_voice = parse_resolution_table(table.get("noVoice")?)?;
            return Some(Self::ByVoice { voice, no_voice });
        }

        let mut flat = BTreeMap::new();
        let mut by_duration = BTreeMap::new();
        let mut flat_only = true;
        let mut duration_only = true;

        for (resolution, entry) in table {
            match entry {
                Value::Number(number) => {
                    duration_only = false;
                    match number.as_u64() {
                        Some(points) if points <= u32::MAX as u64 => {
                            flat.insert(resolution.clone(), points as u32);
                        }
                        _ => flat_only = false,
                    }
                }
                Value::Object(seconds) => {
                    flat_only = false;
                    match parse_seconds_table(seconds) {
                        Some(points) => {
                            by_duration.insert(resolution.clone(), points);
                        }
                        None => duration_only = false,
                    }
                }
                _ => {
                    flat_only = false;
                    duration_only = false;
                }
            }
        }

        if flat_only && !flat.is_empty() {
            return Some(Self::Flat(flat));
        }
        if duration_only && !by_duration.is_empty() {
            return Some(Self::ByDuration(by_duration));
        }
        None
    }
}

/// 用当前目录里的模型价表算参考价。查不到就是查不到，不回退别的档位。
pub fn price(plan: &Plan, catalog: &Catalog, now: u64) -> Result<u32, Vec<Problem>> {
    let model = catalog.entries.iter().find_map(|entry| match entry {
        ModelEntry::Available(model) if model.code == plan.model.code => Some(model),
        _ => None,
    });
    let Some(model) = model else {
        return Err(vec![price_not_found(plan, "模型不在目录或不可用", now)]);
    };

    let points = match &model.pricing {
        Pricing::ByVoice { voice, no_voice } => {
            let table = if plan.voice { voice } else { no_voice };
            lookup(table, &plan.resolution, plan.duration)
        }
        Pricing::Flat(flat) => flat.get(&plan.resolution).copied(),
        Pricing::ByDuration(by_duration) => lookup(by_duration, &plan.resolution, plan.duration),
    };

    match points {
        Some(points) => Ok(points),
        None => Err(vec![price_not_found(plan, "查不到该组合的价格", now)]),
    }
}

fn lookup(
    table: &BTreeMap<String, BTreeMap<u32, u32>>,
    resolution: &str,
    duration: u32,
) -> Option<u32> {
    table
        .get(resolution)
        .and_then(|seconds| seconds.get(&duration))
        .copied()
}

fn price_not_found(plan: &Plan, why: &str, now: u64) -> Problem {
    let mut problem = Problem::not_found_at(
        now,
        format!(
            "查不到 {} {} {}s 的价格（{why}）",
            plan.model.name, plan.resolution, plan.duration
        ),
    );
    problem.field = Some(PRICE_FIELD.to_string());
    problem
}

fn parse_resolution_table(value: &Value) -> Option<BTreeMap<String, BTreeMap<u32, u32>>> {
    let table = value.as_object()?;
    if table.is_empty() {
        return None;
    }
    let mut out = BTreeMap::new();
    for (resolution, entry) in table {
        out.insert(resolution.clone(), parse_seconds_table(entry.as_object()?)?);
    }
    Some(out)
}

fn parse_seconds_table(seconds: &serde_json::Map<String, Value>) -> Option<BTreeMap<u32, u32>> {
    if seconds.is_empty() {
        return None;
    }
    let mut out = BTreeMap::new();
    for (second, points) in seconds {
        let second: u32 = second.parse().ok()?;
        let points = points.as_u64()?;
        if points > u32::MAX as u64 {
            return None;
        }
        out.insert(second, points as u32);
    }
    Some(out)
}
