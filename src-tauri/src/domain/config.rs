//! 配置形状。字段名走 camelCase；缺字段用默认值，未知键报错。

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::domain::problem::Problem;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Config {
    pub concurrency: usize,
    pub submit_interval_ms: u64,
    pub task_timeout_min: u32,
    pub max_timeouts: u32,
    pub poll_interval_sec: u32,
    pub max_attempts: u32,
    pub max_busy_retries: u32,
    pub download_retries: u32,
    pub rate_limit_alert_hours: u32,
    pub models: Vec<String>,
    pub defaults: Defaults,
    pub output_dir: String,
    pub previous_output_dir: Option<String>,
    pub date_subdir: bool,
    pub name_format: NameFormat,
    pub name_template: Option<String>,
    pub clear_editor_after_queue: bool,
    pub confirm_before_publish: bool,
    pub confirm_preset_overwrite: bool,
    pub confirm_delete_running: bool,
    pub notify_on_finish: bool,
    pub sound_on_finish: SoundOnFinish,
    pub last_notified_batch: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            concurrency: 10,
            submit_interval_ms: 0,
            task_timeout_min: 20,
            max_timeouts: 3,
            poll_interval_sec: 10,
            max_attempts: 3,
            max_busy_retries: 1000,
            download_retries: 3,
            rate_limit_alert_hours: 6,
            models: vec![
                "SEED_MINI".into(),
                "SEED_V25".into(),
                "SEED".into(),
                "GEMINI_OMNI_FLASH_1_1".into(),
            ],
            defaults: Defaults::default(),
            output_dir: "output".into(),
            previous_output_dir: None,
            date_subdir: true,
            name_format: NameFormat::SummaryId,
            name_template: None,
            clear_editor_after_queue: true,
            confirm_before_publish: true,
            confirm_preset_overwrite: true,
            confirm_delete_running: true,
            notify_on_finish: true,
            sound_on_finish: SoundOnFinish::Off,
            last_notified_batch: None,
        }
    }
}

impl Config {
    pub fn validate(&self, now: u64) -> Result<(), Problem> {
        let invalid = |field: &str, message: &str| {
            Err(Problem::invalid_at(now, format!("{field}: {message}")))
        };

        if !(1..=10).contains(&self.concurrency) {
            return invalid("concurrency", "必须在 1–10");
        }
        if self.submit_interval_ms > 600_000 {
            return invalid("submitIntervalMs", "必须在 0–600000");
        }
        if !(1..=60).contains(&self.task_timeout_min) {
            return invalid("taskTimeoutMin", "必须在 1–60");
        }
        if !(1..=10).contains(&self.max_timeouts) {
            return invalid("maxTimeouts", "必须在 1–10");
        }
        if !(10..=120).contains(&self.poll_interval_sec) {
            return invalid("pollIntervalSec", "必须在 10–120");
        }
        if self.max_attempts > 10 {
            return invalid("maxAttempts", "必须在 0–10");
        }
        if self.models.is_empty() {
            return invalid("models", "至少一个模型");
        }
        let mut seen = HashSet::new();
        for model in &self.models {
            if model.is_empty() {
                return invalid("models", "模型标识不能为空");
            }
            if !seen.insert(model) {
                return invalid("models", "模型标识不能重复");
            }
        }
        if self.defaults.model.is_empty() {
            return invalid("defaults.model", "不能为空");
        }
        if self.defaults.resolution.is_empty() {
            return invalid("defaults.resolution", "不能为空");
        }
        if self.defaults.duration == 0 {
            return invalid("defaults.duration", "必须大于 0");
        }
        if self.output_dir.is_empty() {
            return invalid("outputDir", "不能为空");
        }
        if self.name_format == NameFormat::Custom {
            let template = self.name_template.as_deref().unwrap_or_default();
            if template.is_empty() {
                return invalid("nameTemplate", "自定义格式时必须非空");
            }
            crate::domain::naming::validate_template(template, now)?;
        }
        if let SoundOnFinish::Custom { path } = &self.sound_on_finish {
            if path.is_empty() {
                return invalid("soundOnFinish", "自定义提示音路径不能为空");
            }
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Defaults {
    pub model: String,
    pub resolution: String,
    pub ratio: Option<String>,
    pub duration: u32,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            model: "GEMINI_OMNI_FLASH_1_1".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameFormat {
    #[default]
    SummaryId,
    IdOnly,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SoundOnFinish {
    #[default]
    Off,
    SystemDefault,
    Custom {
        path: String,
    },
}

#[derive(Serialize)]
#[serde(untagged)]
enum SoundOnFinishRef<'a> {
    Simple(&'a str),
    Custom {
        #[serde(rename = "type")]
        kind: &'a str,
        path: &'a str,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SoundOnFinishOwned {
    Simple(String),
    Custom {
        #[serde(rename = "type")]
        kind: String,
        path: String,
    },
}

impl Serialize for SoundOnFinish {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Off => SoundOnFinishRef::Simple("off").serialize(serializer),
            Self::SystemDefault => SoundOnFinishRef::Simple("system_default").serialize(serializer),
            Self::Custom { path } => SoundOnFinishRef::Custom {
                kind: "custom",
                path,
            }
            .serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for SoundOnFinish {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        use serde::de::Error as _;

        match SoundOnFinishOwned::deserialize(deserializer)? {
            SoundOnFinishOwned::Simple(value) if value == "off" => Ok(Self::Off),
            SoundOnFinishOwned::Simple(value) if value == "system_default" => {
                Ok(Self::SystemDefault)
            }
            SoundOnFinishOwned::Simple(other) => {
                Err(D::Error::custom(format!("未知提示音值: {other}")))
            }
            SoundOnFinishOwned::Custom { kind, path } if kind == "custom" => {
                if path.is_empty() {
                    return Err(D::Error::custom("自定义提示音路径不能为空"));
                }
                Ok(Self::Custom { path })
            }
            SoundOnFinishOwned::Custom { kind, .. } => {
                Err(D::Error::custom(format!("未知提示音类型: {kind}")))
            }
        }
    }
}

/// 换模型时收敛默认参数；比例优先 9:16、分辨率优先 720P、时长优先 5，不支持时取第一个（时长取最短）。
/// 每次替换生成一条提示；纯函数，不写 `config.json`。
pub fn converge_defaults(
    current: &Defaults,
    model: &crate::domain::catalog::Model,
) -> (Defaults, Vec<String>) {
    let mut next = current.clone();
    let mut hints = Vec::new();

    next.model = model.code.clone();

    if !model
        .resolutions
        .iter()
        .any(|item| item == &next.resolution)
    {
        let fallback = if model.resolutions.iter().any(|item| item == "720P") {
            "720P"
        } else {
            model
                .resolutions
                .first()
                .map(String::as_str)
                .unwrap_or_default()
        };
        hints.push(format!(
            "你选的模型不支持 {}，已换成 {fallback}",
            next.resolution
        ));
        next.resolution = fallback.to_string();
    }

    if let Some(ratio) = next.ratio.clone() {
        if !model.ratios.iter().any(|item| item == &ratio) {
            let fallback = if model.ratios.iter().any(|item| item == "9:16") {
                "9:16"
            } else {
                model.ratios.first().map(String::as_str).unwrap_or_default()
            };
            hints.push(format!("你选的模型不支持 {ratio}，已换成 {fallback}"));
            next.ratio = Some(fallback.to_string());
        }
    }

    let (min_duration, max_duration) = model.duration_range();
    if next.duration < min_duration || next.duration > max_duration {
        // 越界时回到最短档（PRD §默认参数），不是贴到边界。
        let fallback = if model.durations.contains(&5) {
            5
        } else {
            min_duration
        };
        hints.push(format!(
            "你选的模型不支持 {}s，已换成 {fallback}s",
            next.duration
        ));
        next.duration = fallback;
    }

    (next, hints)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converge_defaults_reports_each_replacement() {
        use crate::domain::catalog::Model;
        use crate::domain::pricing::Pricing;

        let model = Model {
            code: "SEED_V25".into(),
            api_code: "api".into(),
            name: "Seedance 2.5".into(),
            resolutions: vec!["480P".into(), "720P".into(), "1080P".into()],
            ratios: vec!["9:16".into(), "16:9".into()],
            durations: vec![5, 10, 15],
            max_images: 30,
            has_voice: true,
            pricing: Pricing::from_json(&serde_json::json!({ "720P": { "5": 595 } })).unwrap(),
        };

        let current = Defaults {
            model: "OLD".into(),
            resolution: "4K".into(),
            ratio: Some("4:3".into()),
            duration: 30,
        };

        let (next, hints) = converge_defaults(&current, &model);

        assert_eq!(next.model, "SEED_V25");
        assert_eq!(next.resolution, "720P");
        assert_eq!(next.ratio.as_deref(), Some("9:16"));
        assert_eq!(next.duration, 5);
        assert_eq!(hints.len(), 3);
        assert!(hints.iter().any(|hint| hint.contains("4K")));
        assert!(hints.iter().any(|hint| hint.contains("4:3")));
        assert!(hints.iter().any(|hint| hint.contains("30s")));
    }

    #[test]
    fn config_sound_three_state() {
        assert_eq!(
            serde_json::to_string(&SoundOnFinish::Off).unwrap(),
            "\"off\""
        );
        assert_eq!(
            serde_json::to_string(&SoundOnFinish::SystemDefault).unwrap(),
            "\"system_default\""
        );
        assert_eq!(
            serde_json::to_string(&SoundOnFinish::Custom {
                path: "done.wav".into()
            })
            .unwrap(),
            r#"{"type":"custom","path":"done.wav"}"#
        );

        assert_eq!(
            serde_json::from_str::<SoundOnFinish>("\"off\"").unwrap(),
            SoundOnFinish::Off
        );
        assert_eq!(
            serde_json::from_str::<SoundOnFinish>(r#"{"type":"custom","path":"a.wav"}"#).unwrap(),
            SoundOnFinish::Custom {
                path: "a.wav".into()
            }
        );
        assert!(serde_json::from_str::<SoundOnFinish>(r#"{"type":"custom","path":""}"#).is_err());
    }
}
