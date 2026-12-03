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

/// 顺序固定：prompt -> 图片引用 -> resolution -> ratio -> duration -> voice；全部收集完再返回。
pub fn collect(model: &Model, wish: &Wish, now: u64) -> Vec<Problem> {
    let mut problems = Vec::new();
    filter_prompt(wish, now, &mut problems);
    filter_image_refs(wish, now, &mut problems);
    filter_resolution(model, wish, now, &mut problems);
    filter_ratio(model, wish, now, &mut problems);
    filter_duration(model, wish, now, &mut problems);
    filter_voice(model, wish, now, &mut problems);
    problems
}

/// 提示词里 `[img=N]` 的越界编号（出现顺序、去重）。
///
/// 只认 `[img=N]`：N 为十进制、无空格、无符号，大小写不敏感；`N == 0` 也算越界。
/// 张数是**实际图片数**，不是模型上限 —— 上限由 `admit` 判，两处不重叠（plan §0.15）。
pub fn image_refs(prompt: &str, image_count: usize) -> Vec<u32> {
    let lower = prompt.to_ascii_lowercase();
    let bytes = prompt.as_bytes();
    let limit = u64::try_from(image_count).unwrap_or(u64::MAX);
    let mut out: Vec<u32> = Vec::new();
    let mut from = 0;

    while let Some(offset) = lower[from..].find("[img=") {
        let digits_start = from + offset + "[img=".len();
        let mut digits_end = digits_start;
        while digits_end < bytes.len() && bytes[digits_end].is_ascii_digit() {
            digits_end += 1;
        }
        let digits = &prompt[digits_start..digits_end];
        let closed = bytes.get(digits_end) == Some(&b']');
        if !digits.is_empty() && closed {
            let value: u64 = digits.parse().unwrap_or(u64::MAX);
            if value == 0 || value > limit {
                let index = u32::try_from(value).unwrap_or(u32::MAX);
                if !out.contains(&index) {
                    out.push(index);
                }
            }
        }
        from = digits_start;
    }
    out
}

fn filter_image_refs(wish: &Wish, now: u64, problems: &mut Vec<Problem>) {
    let Some(prompt) = wish.prompt.as_deref() else {
        return;
    };
    if prompt.trim().is_empty() {
        return;
    }
    let count = wish.images.len();
    for index in image_refs(prompt, count) {
        let mut problem = Problem::invalid_field_at(
            now,
            FIELD_PROMPT,
            format!("提示词引用了 [img={index}]，但只有 {count} 张图"),
            Vec::new(),
        );
        // 与界面高亮对齐：`[img=1]` 指第 0 张。
        problem.subject = Some(crate::domain::problem::Subject::SpecIndex(
            usize::try_from(index.saturating_sub(1)).unwrap_or(usize::MAX),
        ));
        problems.push(problem);
    }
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
            let (min, max) = model.duration_range();
            if value < min || value > max {
                let allowed = model
                    .durations
                    .iter()
                    .map(|seconds| format!("{seconds}s"))
                    .collect();
                problems.push(Problem::invalid_field_at(
                    now,
                    FIELD_DURATION,
                    format!("{} 的时长范围是 {min}–{max}s，你给了 {value}s", model.name),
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
