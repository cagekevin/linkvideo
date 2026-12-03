//! 花钱前的唯一闸门：价格算得出、素材存在、单条 ≤ 150 MB。
//!
//! 只看这三件事。参数合法性在 `prepare` 已做过；磁盘余量 P2 不做（记债）。

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::app::admit::MAX_TOTAL_BYTES;
use crate::app::records::DraftInput;
use crate::domain::catalog::{Catalog, Model, ModelEntry};
use crate::domain::pricing::price;
use crate::domain::problem::{Problem, ProblemKind, Subject};
use crate::domain::spec::Source;
use crate::domain::validate::{Plan, canonical_ratio};

/// `base` 只取变体：`RequestIndex(_)` / `DraftOrder(_)`，实际下标由输入位置重写。
///
/// `Ok(u32)` = 整批总点数（价格只在这里算一次）；调用方只需要闸门时丢弃它即可。
pub fn preflight(
    inputs: &[DraftInput],
    catalog: &Catalog,
    _output_dir: &Path,
    base: Subject,
    now: u64,
) -> Result<u32, Vec<Problem>> {
    let make_subject: fn(usize) -> Subject = match base {
        Subject::RequestIndex(_) => Subject::RequestIndex,
        Subject::DraftOrder(_) => Subject::DraftOrder,
        _ => {
            return Err(vec![Problem::internal_at(
                now,
                "preflight 的 base 只能是 RequestIndex 或 DraftOrder",
            )]);
        }
    };

    let mut problems = Vec::new();
    let mut total_points: u32 = 0;
    for (index, input) in inputs.iter().enumerate() {
        let subject = make_subject(index);

        let model = match find_model(catalog, &input.model, now) {
            Ok(model) => model,
            Err(problem) => {
                problems.push(with_subject(problem, subject));
                continue;
            }
        };

        let plan = Plan {
            model: model.clone(),
            resolution: input.resolution.clone(),
            ratio: canonical_ratio(model, input.ratio.as_deref()),
            duration: input.duration,
            prompt: input.prompt.clone(),
            voice: input.voice,
        };

        match price(&plan, catalog, now) {
            Ok(points) => total_points = total_points.saturating_add(points),
            Err(found) => {
                for problem in found {
                    problems.push(with_subject(problem, subject.clone()));
                }
            }
        }

        let mut total = 0u64;
        for spec in &input.images {
            let Source::Local(path) = &spec.source else {
                continue;
            };
            match fs::metadata(path) {
                Ok(metadata) if metadata.is_file() => total += metadata.len(),
                Ok(_) => problems.push(with_subject(
                    Problem::invalid_at(now, format!("{} 不是文件", path.display())),
                    subject.clone(),
                )),
                Err(error) if error.kind() == ErrorKind::NotFound => problems.push(with_subject(
                    Problem::storage_at(
                        now,
                        format!("找不到 {}", path.display()),
                        Some(error.to_string()),
                    ),
                    subject.clone(),
                )),
                Err(error) => problems.push(with_subject(
                    Problem::storage_at(
                        now,
                        format!("读取素材失败 {}", path.display()),
                        Some(error.to_string()),
                    ),
                    subject.clone(),
                )),
            }
        }

        if total > MAX_TOTAL_BYTES {
            problems.push(with_subject(
                Problem {
                    kind: ProblemKind::TooLarge,
                    message: format!("素材合计 {} MB，超过 150 MB 上限", total / 1024 / 1024),
                    detail: None,
                    retryable: false,
                    field: None,
                    allowed: Vec::new(),
                    alternatives: Vec::new(),
                    subject: None,
                    at: now,
                },
                subject,
            ));
        }
    }

    if problems.is_empty() {
        Ok(total_points)
    } else {
        Err(problems)
    }
}

fn find_model<'a>(catalog: &'a Catalog, code: &str, now: u64) -> Result<&'a Model, Problem> {
    match catalog.entries.iter().find(|entry| entry.code() == code) {
        Some(ModelEntry::Available(model)) => Ok(model),
        Some(ModelEntry::Unavailable { reason, .. }) => Err(Problem::invalid_at(
            now,
            format!("模型 {code} 不可用：{reason}"),
        )),
        None => Err(Problem::invalid_at(now, format!("模型 {code} 不在目录里"))),
    }
}

fn with_subject(mut problem: Problem, subject: Subject) -> Problem {
    problem.subject = Some(subject);
    problem
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::adapters::test_support::TempDir;
    use crate::domain::catalog::ModelEntry;
    use crate::domain::pricing::Pricing;
    use crate::domain::record::TaskSnapshot;
    use crate::domain::spec::{MediaKind, Spec};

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

    fn input(path: Option<PathBuf>) -> DraftInput {
        DraftInput {
            prompt: "测试".into(),
            model: "SEED_MINI".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: path
                .map(|path| {
                    vec![Spec {
                        source: Source::Local(path),
                        kind: MediaKind::Image,
                        size_at_admit: Some(PNG.len() as u64),
                    }]
                })
                .unwrap_or_default(),
            snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1),
        }
    }

    fn png(dir: &TempDir) -> PathBuf {
        let path = dir.path().join("a.png");
        fs::write(&path, PNG).unwrap();
        path
    }

    #[test]
    fn valid_input_passes_and_returns_total_points() {
        let dir = TempDir::new("preflight-ok");
        let total = preflight(
            &[input(Some(png(&dir)))],
            &catalog(),
            dir.path(),
            Subject::RequestIndex(0),
            1,
        )
        .unwrap();
        // 夹具里 720P / 5s = 70 点；预估与发布共用这一个数。
        assert_eq!(total, 70);
    }

    #[test]
    fn total_sums_every_input() {
        let dir = TempDir::new("preflight-total");
        let good = png(&dir);
        let total = preflight(
            &[input(Some(good.clone())), input(Some(good))],
            &catalog(),
            dir.path(),
            Subject::DraftOrder(0),
            1,
        )
        .unwrap();
        assert_eq!(total, 140);
    }

    #[test]
    fn ratio_none_uses_the_same_default_as_submit() {
        let dir = TempDir::new("preflight-ratio");
        let mut input = input(Some(png(&dir)));
        input.ratio = None;

        let result = preflight(
            &[input],
            &catalog(),
            dir.path(),
            Subject::RequestIndex(0),
            1,
        );

        assert!(result.is_ok(), "ratio=None 应按模型默认比例算价");
    }

    #[test]
    fn missing_file_is_reported_with_request_index() {
        let dir = TempDir::new("preflight-missing");
        let problems = preflight(
            &[input(Some(dir.path().join("nope.png")))],
            &catalog(),
            dir.path(),
            Subject::RequestIndex(0),
            1,
        )
        .unwrap_err();

        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].subject, Some(Subject::RequestIndex(0)));
        assert!(problems[0].message.contains("找不到"));
    }

    #[test]
    fn unknown_price_is_reported() {
        let dir = TempDir::new("preflight-price");
        let mut input = input(Some(png(&dir)));
        input.duration = 10;
        let problems =
            preflight(&[input], &catalog(), dir.path(), Subject::DraftOrder(0), 1).unwrap_err();

        assert_eq!(problems[0].subject, Some(Subject::DraftOrder(0)));
        assert_eq!(problems[0].field.as_deref(), Some("price"));
    }

    #[test]
    fn over_150mb_is_reported() {
        let dir = TempDir::new("preflight-large");
        let path = dir.path().join("a.png");
        // 稀疏文件：只验大小，不真写 151 MB。
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_TOTAL_BYTES + 1).unwrap();

        let problems = preflight(
            &[input(Some(path))],
            &catalog(),
            dir.path(),
            Subject::RequestIndex(0),
            1,
        )
        .unwrap_err();

        assert!(problems[0].message.contains("150 MB"));
    }

    #[test]
    fn second_input_gets_index_one() {
        let dir = TempDir::new("preflight-index");
        let good = input(Some(png(&dir)));
        let bad = input(Some(dir.path().join("nope.png")));
        let problems = preflight(
            &[good, bad],
            &catalog(),
            dir.path(),
            Subject::RequestIndex(0),
            1,
        )
        .unwrap_err();

        assert_eq!(problems[0].subject, Some(Subject::RequestIndex(1)));
    }

    #[test]
    fn invalid_base_is_a_caller_error() {
        let dir = TempDir::new("preflight-base");
        let result = preflight(
            &[input(Some(png(&dir)))],
            &catalog(),
            dir.path(),
            Subject::Task("a3f9c1e2".into()),
            1,
        );
        assert!(result.is_err());
    }
}
