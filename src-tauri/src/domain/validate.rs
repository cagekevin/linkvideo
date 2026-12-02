//! 入队参数：`Wish` 是原始输入，`Plan` 是校验后的确定值；两者都不带价格。
//! 本模块是纯逻辑，不碰 fs / env / HTTP / Tauri。

use crate::domain::catalog::Model;
use crate::domain::pricing::{
    FIELD_DURATION, FIELD_PROMPT, FIELD_RATIO, FIELD_RESOLUTION, FIELD_VOICE,
};
use crate::domain::problem::Problem;
use crate::domain::spec::{MediaKind, Spec};

/// 比例：未选 vs 明确值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ratio {
    NotChosen,
    Value(String),
}

/// 用户填进编辑区的原始输入；任何字段都可能缺。
#[derive(Debug, Clone)]
pub struct Wish {
    pub images: Vec<Spec>,
    pub model: Option<String>,
    pub resolution: Option<String>,
    pub ratio: Ratio,
    pub duration: Option<u32>,
    pub prompt: Option<String>,
    pub voice: Option<bool>,
}

/// 校验通过后的确定参数；价格与素材不在其中。
///
/// 素材由 `app::admit` 产出（带 `size_at_admit`），入队直接写 `DraftInput.images`；
/// `Plan` 再带一份 `wish.images` 会形成第二种形状，P2 拿到没有大小的副本。
#[derive(Debug, Clone)]
pub struct Plan {
    pub model: Model,
    pub resolution: String,
    pub ratio: String,
    pub duration: u32,
    pub prompt: String,
    pub voice: bool,
}

/// 顺序固定：prompt -> resolution -> ratio -> duration -> voice；全部收集完再返回。
pub fn collect(model: &Model, wish: &Wish, now: u64) -> Vec<Problem> {
    let mut problems = Vec::new();
    filter_prompt(wish, now, &mut problems);
    filter_resolution(model, wish, now, &mut problems);
    filter_ratio(model, wish, now, &mut problems);
    filter_duration(model, wish, now, &mut problems);
    filter_voice(model, wish, now, &mut problems);
    problems
}

fn filter_prompt(wish: &Wish, now: u64, problems: &mut Vec<Problem>) {
    let ok = wish
        .prompt
        .as_deref()
        .map(|text| !text.trim().is_empty())
        .unwrap_or(false);
    if !ok {
        problems.push(Problem::missing_at(now, FIELD_PROMPT, "提示词必填"));
    }
}

fn filter_resolution(model: &Model, wish: &Wish, now: u64, problems: &mut Vec<Problem>) {
    match &wish.resolution {
        None => problems.push(Problem::missing_at(now, FIELD_RESOLUTION, "没选分辨率")),
        Some(value) => {
            if !model.resolutions.iter().any(|item| item == value) {
                problems.push(Problem::invalid_field_at(
                    now,
                    FIELD_RESOLUTION,
                    format!("{} 不支持分辨率 {value}", model.name),
                    model.resolutions.clone(),
                ));
            }
        }
    }
}

fn filter_ratio(model: &Model, wish: &Wish, now: u64, problems: &mut Vec<Problem>) {
    if let Ratio::Value(value) = &wish.ratio {
        if !model.ratios.iter().any(|item| item == value) {
            problems.push(Problem::invalid_field_at(
                now,
                FIELD_RATIO,
                format!("{} 不支持比例 {value}", model.name),
                model.ratios.clone(),
            ));
        }
    }
}

fn filter_duration(model: &Model, wish: &Wish, now: u64, problems: &mut Vec<Problem>) {
    match wish.duration {
        None => problems.push(Problem::missing_at(now, FIELD_DURATION, "没选时长")),
        Some(value) => {
            if !model.durations.contains(&value) {
                let allowed = model
                    .durations
                    .iter()
                    .map(|seconds| format!("{seconds}s"))
                    .collect();
                problems.push(Problem::invalid_field_at(
                    now,
                    FIELD_DURATION,
                    format!("{} 不支持时长 {value}s", model.name),
                    allowed,
                ));
            }
        }
    }
}

fn filter_voice(model: &Model, wish: &Wish, now: u64, problems: &mut Vec<Problem>) {
    if wish.voice == Some(true) && !model.has_voice {
        problems.push(Problem::invalid_field_at(
            now,
            FIELD_VOICE,
            format!("{} 不支持语音", model.name),
            Vec::new(),
        ));
    }
}

/// 比例的唯一兜底：显式值优先；缺失或空串按「9:16 优先，否则模型首项」。
///
/// `preflight` 与执行器提交必须共用这一份，否则 `ratio=None` 会在预检按 9:16 过、
/// 提交时按空串算价失败。
pub fn canonical_ratio(model: &Model, ratio: Option<&str>) -> String {
    match ratio {
        Some(value) if !value.trim().is_empty() => value.to_string(),
        _ => {
            if model.ratios.iter().any(|item| item == "9:16") {
                "9:16".to_string()
            } else {
                model.ratios.first().cloned().unwrap_or_default()
            }
        }
    }
}

/// 校验并组装确定参数；素材准入由调用方先跑 `admit`，这里只管业务字段。
pub fn plan(model: &Model, wish: &Wish, now: u64) -> Result<Plan, Vec<Problem>> {
    let problems = collect(model, wish, now);
    if !problems.is_empty() {
        return Err(problems);
    }

    let resolution = wish.resolution.clone().expect("collect 已保证分辨率非空");
    let ratio = match &wish.ratio {
        Ratio::NotChosen => canonical_ratio(model, None),
        Ratio::Value(value) => canonical_ratio(model, Some(value)),
    };
    let duration = wish.duration.expect("collect 已保证时长非空");
    let prompt = wish.prompt.clone().unwrap_or_default();
    let voice = wish.voice == Some(true) && model.has_voice;

    Ok(Plan {
        model: model.clone(),
        resolution,
        ratio,
        duration,
        prompt,
        voice,
    })
}

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

/// 扩展名和魔数必须指向同一种格式；只有一边对（`.jpg` 装 PNG、`.png` 装 JPEG）不算图片。
pub fn image_kind(extension: &str, head: &[u8]) -> Option<MediaKind> {
    let extension = extension.to_ascii_lowercase();
    let matches_extension = match extension.as_str() {
        "jpg" | "jpeg" => head.starts_with(&[0xFF, 0xD8, 0xFF]),
        "png" => head.starts_with(&PNG_SIGNATURE),
        "webp" => head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP",
        _ => false,
    };
    matches_extension.then_some(MediaKind::Image)
}
