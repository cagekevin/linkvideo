//! 入队：模型解析 → 素材准入 → 参数校验 → 一次 `create_draft`。
//!
//! 本模块只组合已有能力，不自己写文件、不分配 id / seq、不算价。

use crate::app::admit::admit;
use crate::app::records::{AppState, DraftInput};
use crate::domain::catalog::{Catalog, ModelEntry};
use crate::domain::problem::Problem;
use crate::domain::record::{TaskRecord, TaskSnapshot};
use crate::domain::validate::{Plan, Wish, plan};

/// 入队的纯前半段：模型解析 → 素材准入 → 参数校验 → `DraftInput`，不写盘。
pub fn prepare(
    state: &AppState,
    wish: Wish,
    catalog: &Catalog,
) -> Result<DraftInput, Vec<Problem>> {
    let now = state.clock.wall_ms();
    let config = state.config.get();
    let code = wish
        .model
        .as_deref()
        .unwrap_or(&config.defaults.model)
        .to_uppercase();

    let model = match catalog.entries.iter().find(|entry| entry.code() == code) {
        Some(ModelEntry::Available(model)) => model,
        Some(ModelEntry::Unavailable { reason, .. }) => {
            return Err(vec![Problem::invalid_at(
                now,
                format!("模型 {code} 不可用：{reason}"),
            )]);
        }
        None => {
            return Err(vec![Problem::invalid_at(
                now,
                format!("模型 {code} 不在目录里"),
            )]);
        }
    };

    let mut problems = Vec::new();
    let admitted = match admit(&wish.images, model, now) {
        Ok(images) => Some(images),
        Err(mut found) => {
            problems.append(&mut found);
            None
        }
    };
    let planned = match plan(model, &wish, now) {
        Ok(planned) => Some(planned),
        Err(mut found) => {
            problems.append(&mut found);
            None
        }
    };
    if !problems.is_empty() {
        return Err(problems);
    }

    let planned = planned.expect("plan 成功时 planned 必定存在");
    let images = admitted.expect("admit 成功时 images 必定存在");
    let Plan {
        model,
        resolution,
        ratio,
        duration,
        prompt,
        voice,
        ..
    } = planned;

    Ok(DraftInput {
        prompt,
        model: model.code,
        resolution,
        ratio: Some(ratio),
        duration,
        voice,
        images,
        snapshot: TaskSnapshot::from(&config, now),
    })
}

/// 入队 = `prepare` + 唯一写入口 `create_draft`。
pub fn enqueue(
    state: &AppState,
    wish: Wish,
    catalog: &Catalog,
) -> Result<TaskRecord, Vec<Problem>> {
    let input = prepare(state, wish, catalog)?;
    state.create_draft(input).map_err(|problem| vec![problem])
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::adapters::fs::{FailMode, clear_fail_mode, set_fail_mode};
    use crate::adapters::test_support::TempDir;
    use crate::app::startup::boot_at;
    use crate::domain::catalog::Model;
    use crate::domain::pricing::Pricing;
    use crate::domain::spec::{MediaKind, Source, Spec};
    use crate::domain::status::TaskStatus;
    use crate::domain::validate::Ratio;

    const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

    fn model() -> Model {
        Model {
            code: "SEED_MINI".into(),
            api_code: "api".into(),
            name: "Seedance 2.0 mini".into(),
            resolutions: vec!["720P".into()],
            ratios: vec!["9:16".into()],
            durations: vec![5],
            max_images: 9,
            has_voice: true,
            pricing: Pricing::from_json(&serde_json::json!({ "720P": { "5": 70 } })).unwrap(),
        }
    }

    fn catalog() -> Catalog {
        Catalog {
            entries: vec![ModelEntry::Available(model())],
            fetched_at: 0,
        }
    }

    fn png(dir: &TempDir) -> PathBuf {
        let path = dir.path().join("a.png");
        fs::write(&path, PNG).unwrap();
        path
    }

    fn wish(image: PathBuf) -> Wish {
        Wish {
            images: vec![Spec {
                source: Source::Local(image),
                kind: MediaKind::Image,
                size_at_admit: None,
            }],
            model: Some("SEED_MINI".into()),
            resolution: Some("720P".into()),
            ratio: Ratio::Value("9:16".into()),
            duration: Some(5),
            prompt: Some("测试".into()),
            voice: None,
        }
    }

    fn record_count(root: &std::path::Path) -> usize {
        fs::read_dir(root.join("logs"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
            })
            .count()
    }

    #[test]
    fn valid_wish_writes_one_draft_with_snapshot_and_size() {
        let dir = TempDir::new("enqueue-ok");
        let boot = boot_at(dir.path()).unwrap();

        let record = enqueue(&boot.state, wish(png(&dir)), &catalog()).unwrap();

        assert_eq!(record.status, TaskStatus::Draft);
        assert_eq!(record.model, "SEED_MINI");
        assert!(record.snapshot.is_some());
        assert_eq!(record.images.len(), 1);
        assert_eq!(record.images[0].size_at_admit, Some(PNG.len() as u64));
        assert_eq!(record_count(dir.path()), 1);
    }

    #[test]
    fn validation_problems_are_collected_and_nothing_is_written() {
        let dir = TempDir::new("enqueue-bad");
        let boot = boot_at(dir.path()).unwrap();
        let mut wish = wish(png(&dir));
        wish.resolution = None;
        wish.duration = None;
        wish.prompt = Some("   ".into());

        let problems = enqueue(&boot.state, wish, &catalog()).unwrap_err();

        assert_eq!(problems.len(), 3);
        assert_eq!(record_count(dir.path()), 0);
    }

    #[test]
    fn missing_image_and_missing_field_are_reported_together() {
        let dir = TempDir::new("enqueue-bad-image");
        let boot = boot_at(dir.path()).unwrap();
        let mut wish = wish(png(&dir));
        wish.images.clear();
        wish.resolution = None;

        let problems = enqueue(&boot.state, wish, &catalog()).unwrap_err();

        assert_eq!(problems.len(), 2);
        assert_eq!(record_count(dir.path()), 0);
    }

    #[test]
    fn unknown_or_unavailable_model_is_rejected_before_writing() {
        let dir = TempDir::new("enqueue-model");
        let boot = boot_at(dir.path()).unwrap();
        let mut wish = wish(png(&dir));
        wish.model = Some("NOPE".into());

        let problems = enqueue(&boot.state, wish, &catalog()).unwrap_err();

        assert!(problems[0].message.contains("不在目录里"));
        assert_eq!(record_count(dir.path()), 0);
    }

    #[test]
    fn create_draft_failure_leaves_no_half_record() {
        let dir = TempDir::new("enqueue-write-fail");
        let boot = boot_at(dir.path()).unwrap();

        set_fail_mode(FailMode::BeforeRename);
        let result = enqueue(&boot.state, wish(png(&dir)), &catalog());
        clear_fail_mode();

        assert!(result.is_err());
        assert_eq!(record_count(dir.path()), 0);
    }
}
