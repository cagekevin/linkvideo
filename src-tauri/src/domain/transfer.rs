//! jsonl 的两种格式：解析与序列化。纯函数，不碰文件系统。
//!
//! 为什么存在：导入导出是同一份形状的两端，读和写必须对得上；
//! 首行决定整份文件的格式（PRD「一个文件只能是一种格式」）。
//!
//! 不做什么：不 stat 素材（`admit` 做）、不判 `[img=n]` 越界（`collect` 做）、不读文件（`adapters::transfer` 做）。
//! 边界：`Service::import_drafts` 调 `parse_jsonl`，成功后交给 `create_drafts`。

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::domain::problem::{Problem, ProblemKind};
use crate::domain::record::TaskRecord;
use crate::domain::spec::{MediaKind, Source, Spec};
use crate::domain::validate::{Ratio, Wish};

/// 条数上限；与 PRD「导入的边界」一致。
pub const MAX_IMPORT_LINES: usize = 5000;
/// 整个文件上限。5000 条约 300 字节，16 MB 是余量。
pub const MAX_IMPORT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// 只含提示词，参数用编辑区当前值。
    Prompts,
    /// 完整任务，参数各条独立。
    Tasks,
}

impl Format {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Prompts => "prompts",
            Self::Tasks => "tasks",
        }
    }

    pub fn parse_wire(value: &str) -> Option<Self> {
        match value {
            "prompts" => Some(Self::Prompts),
            "tasks" => Some(Self::Tasks),
            _ => None,
        }
    }
}

/// 提示词清单用的参数：来自编辑区此刻的值，不是设置里的默认值（PRD 明文）。
#[derive(Debug, Clone)]
pub struct Params {
    pub model: String,
    pub resolution: String,
    pub ratio: Option<String>,
    pub duration: u32,
    pub voice: bool,
}

/// 解析整份 jsonl。任何一行有错都整份拒绝，错误一次列全。
pub fn parse_jsonl(
    lines: &[String],
    base: &Path,
    params: &Params,
    now: u64,
) -> Result<(Vec<Wish>, Format), Vec<Problem>> {
    if lines.is_empty() {
        return Err(vec![Problem::invalid_at(now, "这个文件里没有内容")]);
    }
    if lines.len() > MAX_IMPORT_LINES {
        return Err(vec![too_large(
            now,
            format!(
                "这个文件有 {} 条，超过 {MAX_IMPORT_LINES} 条导入上限",
                lines.len()
            ),
        )]);
    }

    let format = match detect(&lines[0], 1, now) {
        Ok(format) => format,
        Err(problem) => return Err(vec![problem]),
    };

    let mut problems = Vec::new();
    let mut wishes = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                problems.push(Problem::invalid_at(
                    now,
                    format!("第 {number} 行不是合法 JSON：{error}"),
                ));
                continue;
            }
        };

        match detect_value(&value) {
            Some(found) if found == format => {}
            Some(_) => {
                problems.push(Problem::invalid_at(now, mixed_message(number, format)));
                continue;
            }
            None => {
                problems.push(Problem::invalid_at(now, unknown_message(number, &value)));
                continue;
            }
        }

        match format {
            Format::Prompts => match wish_from_prompts(&value, base, params, number, now) {
                Ok(wish) => wishes.push(wish),
                Err(mut found) => problems.append(&mut found),
            },
            Format::Tasks => match wish_from_task(&value, base, number, now) {
                Ok(wish) => wishes.push(wish),
                Err(mut found) => problems.append(&mut found),
            },
        }
    }

    if problems.is_empty() {
        Ok((wishes, format))
    } else {
        Err(problems)
    }
}

/// 完整任务格式的行；导出用。
pub fn format_jsonl(records: &[TaskRecord], format: Format) -> String {
    let mut out = String::new();
    for record in records {
        let images: Vec<Value> = record
            .images
            .iter()
            .map(|spec| Value::String(source_text(&spec.source)))
            .collect();
        let value = match format {
            Format::Prompts => json!({ "prompt": record.prompt, "images": images }),
            Format::Tasks => {
                let mut object = json!({
                    "prompt": record.prompt,
                    "model": record.model,
                    "resolution": record.resolution,
                    "duration": record.duration,
                    "images": images,
                });
                if let Some(ratio) = &record.ratio {
                    object["ratio"] = Value::String(ratio.clone());
                }
                if record.voice {
                    object["voice"] = Value::Bool(true);
                }
                object
            }
        };
        out.push_str(&serde_json::to_string(&value).unwrap_or_default());
        out.push('\n');
    }
    out
}

fn detect(line: &str, number: usize, now: u64) -> Result<Format, Problem> {
    let value: Value = serde_json::from_str(line).map_err(|error| {
        Problem::invalid_at(now, format!("第 {number} 行不是合法 JSON：{error}"))
    })?;
    detect_value(&value).ok_or_else(|| Problem::invalid_at(now, unknown_message(number, &value)))
}

/// 白名单键：多一个键就不算可识别的行（PRD 的报错要能列出多余字段）。
const PROMPT_KEYS: [&str; 2] = ["prompt", "images"];
const TASK_KEYS: [&str; 7] = [
    "prompt",
    "model",
    "resolution",
    "ratio",
    "duration",
    "images",
    "voice",
];

fn detect_value(value: &Value) -> Option<Format> {
    let object = value.as_object()?;
    let only = |keys: &[&str]| object.keys().all(|key| keys.contains(&key.as_str()));
    let has_all = |keys: &[&str]| keys.iter().all(|key| object.contains_key(*key));

    if only(&TASK_KEYS) && has_all(&["prompt", "model", "resolution", "duration", "images"]) {
        return Some(Format::Tasks);
    }
    if only(&PROMPT_KEYS) && has_all(&PROMPT_KEYS) {
        return Some(Format::Prompts);
    }
    None
}

fn mixed_message(number: usize, format: Format) -> String {
    match format {
        Format::Prompts => format!("第 {number} 行：首行是提示词清单，这一行却是完整任务"),
        Format::Tasks => format!("第 {number} 行：首行是完整任务，这一行却是提示词清单"),
    }
}

fn unknown_message(number: usize, value: &Value) -> String {
    let fields = value
        .as_object()
        .map(|object| object.keys().cloned().collect::<Vec<_>>().join(", "))
        .unwrap_or_else(|| "（不是 JSON 对象）".to_string());
    format!(
        "第 {number} 行：既不像提示词清单（要有 prompt + images）\
         也不像完整任务（要有 prompt + model + resolution + duration）\
         这一行的字段是：{fields}"
    )
}

fn wish_from_prompts(
    value: &Value,
    base: &Path,
    params: &Params,
    number: usize,
    now: u64,
) -> Result<Wish, Vec<Problem>> {
    let mut problems = Vec::new();
    let prompt = required_text(value, "prompt", number, now, &mut problems);
    let images = required_images(value, base, number, now, &mut problems);
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(Wish {
        prompt: Some(prompt.expect("无问题时 prompt 必定存在")),
        model: Some(params.model.clone()),
        resolution: Some(params.resolution.clone()),
        ratio: params
            .ratio
            .clone()
            .map(Ratio::Value)
            .unwrap_or(Ratio::NotChosen),
        duration: Some(params.duration),
        voice: Some(params.voice),
        images: images.expect("无问题时 images 必定存在"),
    })
}

fn wish_from_task(
    value: &Value,
    base: &Path,
    number: usize,
    now: u64,
) -> Result<Wish, Vec<Problem>> {
    let mut problems = Vec::new();
    let prompt = required_text(value, "prompt", number, now, &mut problems);
    let model = required_text(value, "model", number, now, &mut problems);
    let resolution = required_text(value, "resolution", number, now, &mut problems);
    let images = required_images(value, base, number, now, &mut problems);

    let duration = match value.get("duration") {
        Some(Value::Number(number_value)) => number_value
            .as_u64()
            .filter(|seconds| *seconds > 0 && *seconds <= u64::from(u32::MAX))
            .map(|seconds| seconds as u32),
        Some(other) => {
            problems.push(Problem::invalid_at(
                now,
                format!("第 {number} 行：duration 必须是数字，当前是 {other}"),
            ));
            None
        }
        None => {
            problems.push(Problem::missing_at(
                now,
                "duration",
                format!("第 {number} 行：缺 duration"),
            ));
            None
        }
    };
    if duration.is_none() && value.get("duration").is_some() {
        problems.push(Problem::invalid_at(
            now,
            format!("第 {number} 行：duration 必须是大于 0 的秒数"),
        ));
    }

    let ratio = match value.get("ratio") {
        None | Some(Value::Null) => Ratio::NotChosen,
        Some(Value::String(text)) => Ratio::Value(text.clone()),
        Some(other) => {
            problems.push(Problem::invalid_at(
                now,
                format!("第 {number} 行：ratio 必须是字符串，当前是 {other}"),
            ));
            Ratio::NotChosen
        }
    };

    let voice = match value.get("voice") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(other) => {
            problems.push(Problem::invalid_at(
                now,
                format!("第 {number} 行：voice 必须是布尔值，当前是 {other}"),
            ));
            None
        }
    };

    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(Wish {
        prompt: Some(prompt.expect("无问题时 prompt 必定存在")),
        model: Some(model.expect("无问题时 model 必定存在")),
        resolution: Some(resolution.expect("无问题时 resolution 必定存在")),
        ratio,
        duration,
        voice,
        images: images.expect("无问题时 images 必定存在"),
    })
}

fn required_text(
    value: &Value,
    field: &str,
    number: usize,
    now: u64,
    problems: &mut Vec<Problem>,
) -> Option<String> {
    match value.get(field) {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        Some(Value::String(_)) => {
            problems.push(Problem::invalid_at(
                now,
                format!("第 {number} 行：{field} 不能为空"),
            ));
            None
        }
        Some(other) => {
            problems.push(Problem::invalid_at(
                now,
                format!("第 {number} 行：{field} 必须是字符串，当前是 {other}"),
            ));
            None
        }
        None => {
            problems.push(Problem::missing_at(
                now,
                field,
                format!("第 {number} 行：缺 {field}"),
            ));
            None
        }
    }
}

fn required_images(
    value: &Value,
    base: &Path,
    number: usize,
    now: u64,
    problems: &mut Vec<Problem>,
) -> Option<Vec<Spec>> {
    let Some(entries) = value.get("images") else {
        problems.push(Problem::missing_at(
            now,
            "images",
            format!("第 {number} 行：缺 images"),
        ));
        return None;
    };
    let Some(array) = entries.as_array() else {
        problems.push(Problem::invalid_at(
            now,
            format!("第 {number} 行：images 必须是字符串数组"),
        ));
        return None;
    };
    if array.is_empty() {
        problems.push(Problem::invalid_at(
            now,
            format!("第 {number} 行：images 至少要一张"),
        ));
        return None;
    }

    let mut specs = Vec::with_capacity(array.len());
    for entry in array {
        let Some(raw) = entry.as_str() else {
            problems.push(Problem::invalid_at(
                now,
                format!("第 {number} 行：images 里有一项不是字符串"),
            ));
            return None;
        };
        specs.push(spec_from_text(raw, base));
    }
    Some(specs)
}

/// `https://…` 透传；绝对路径原样；相对路径相对 **jsonl 所在目录**（PRD 明文）。
fn spec_from_text(raw: &str, base: &Path) -> Spec {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return Spec {
            source: Source::Url(raw.to_string()),
            kind: kind_from_ext(raw),
            size_at_admit: None,
        };
    }
    let path = Path::new(raw);
    let absolute: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    };
    Spec {
        source: Source::Local(absolute),
        kind: kind_from_ext(raw),
        size_at_admit: None,
    }
}

fn kind_from_ext(raw: &str) -> MediaKind {
    match raw
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
        .as_str()
    {
        "mp4" | "mov" | "m4v" | "webm" => MediaKind::Video,
        "mp3" | "wav" | "m4a" => MediaKind::Audio,
        _ => MediaKind::Image,
    }
}

fn source_text(source: &Source) -> String {
    match source {
        Source::Local(path) => path.to_string_lossy().to_string(),
        Source::Url(url) => url.clone(),
    }
}

fn too_large(now: u64, message: String) -> Problem {
    Problem {
        kind: ProblemKind::TooLarge,
        ..Problem::invalid_at(now, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Params {
        Params {
            model: "SEED_MINI".into(),
            resolution: "480P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
        }
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.to_string())
            .collect()
    }

    #[test]
    fn prompts_format_takes_params_from_editor() {
        let text = r#"{"prompt":"商品展示","images":["a.jpg"]}"#;

        let (wishes, format) =
            parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap();

        assert_eq!(format, Format::Prompts);
        assert_eq!(wishes.len(), 1);
        assert_eq!(wishes[0].model.as_deref(), Some("SEED_MINI"));
        assert_eq!(wishes[0].duration, Some(5));
    }

    #[test]
    fn relative_image_is_resolved_against_jsonl_dir() {
        let text = r#"{"prompt":"商品展示","images":["a.jpg","../shared/b.png"]}"#;

        let (wishes, _) =
            parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap();

        let Source::Local(first) = &wishes[0].images[0].source else {
            panic!("必须是本地路径");
        };
        assert_eq!(first, Path::new("/batch/a.jpg"));
    }

    #[test]
    fn url_image_is_passed_through() {
        let text = r#"{"prompt":"p","images":["https://example.com/a.png"]}"#;

        let (wishes, _) = parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap();

        assert!(matches!(wishes[0].images[0].source, Source::Url(_)));
    }

    #[test]
    fn tasks_format_uses_per_line_params() {
        let text = r#"{"prompt":"p","model":"SEED","resolution":"1080P","duration":10,"images":["a.jpg"],"voice":true}"#;

        let (wishes, format) =
            parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap();

        assert!(matches!(format, Format::Tasks));
        assert_eq!(wishes[0].model.as_deref(), Some("SEED"));
        assert_eq!(wishes[0].duration, Some(10));
        assert_eq!(wishes[0].voice, Some(true));
    }

    #[test]
    fn mixed_formats_rejected_with_line_number() {
        let text = concat!(
            r#"{"prompt":"p1","images":["a.jpg"]}"#,
            "\n",
            r#"{"prompt":"p2","model":"SEED","resolution":"1080P","duration":5,"images":["b.jpg"]}"#
        );

        let problems = parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap_err();

        assert!(
            problems[0].message.contains("第 2 行"),
            "{}",
            problems[0].message
        );
        assert!(problems[0].message.contains("完整任务"));
    }

    #[test]
    fn unknown_shape_lists_actual_fields() {
        // 多一个 foo 就不算可识别的行：PRD 要求把实际字段列出来。
        let text = r#"{"prompt":"p","images":["a.jpg"],"foo":1}"#;

        let problems = parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap_err();

        assert!(problems[0].message.contains("foo"), "{}", problems[0].message);
        assert!(problems[0].message.contains("既不像"));
    }

    #[test]
    fn one_bad_line_rejects_whole_file() {
        let text = concat!(
            r#"{"prompt":"p1","images":["a.jpg"]}"#,
            "\n",
            r#"{"prompt":"p2"}"#
        );

        let problems = parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap_err();

        assert!(problems[0].message.contains("第 2 行"));
        assert!(problems[0].message.contains("images"));
    }

    #[test]
    fn duration_must_be_number() {
        let text = r#"{"prompt":"p","model":"SEED","resolution":"1080P","duration":"五秒","images":["a.jpg"]}"#;

        let problems = parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap_err();

        assert!(problems[0].message.contains("duration 必须是数字"));
    }

    #[test]
    fn exported_tasks_line_parses_back_to_the_same_fields() {
        let text = r#"{"prompt":"p","model":"SEED","resolution":"1080P","duration":10,"images":["a.jpg"],"voice":true}"#;

        let (wishes, _) = parse_jsonl(&lines(text), Path::new("/batch"), &params(), 1).unwrap();

        assert_eq!(wishes[0].images.len(), 1);
        let exported = source_text(&wishes[0].images[0].source);
        assert!(
            exported.ends_with("a.jpg"),
            "导出写回解析后的绝对路径：{exported}"
        );
    }
}
