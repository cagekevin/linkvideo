//! 花钱前的唯一闸门：价格算得出、素材过得了 `admit`。
//!
//! 素材不自己判：存在 / 格式 / 单张 / 合计全走 `admit::inspect`（plan 09 §0.1）。
//! 参数合法性在 `prepare` 已做过；磁盘余量 P2 不做（记债）。

use std::path::Path;

use crate::app::admit;
use crate::app::records::DraftInput;
use crate::domain::catalog::{Catalog, Model, ModelEntry};
use crate::domain::pricing::price;
use crate::domain::problem::{Problem, Subject};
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

        // 素材判据只有 `admit::inspect` 一处（单张 20 MB、扩展名 + 魔数、合计 150 MB）。
        // URL 素材它不探测，与入队时同口径。这里只把 subject 换回自己的套（请求级），
        // 不保留逐张下标 —— 与原行为一致，且一个 Subject 表达不了「第 2 条的第 1 张」。
        let paths: Vec<std::path::PathBuf> = input
            .images
            .iter()
            .filter_map(|spec| match &spec.source {
                Source::Local(path) => Some(path.clone()),
                Source::Url(_) => None,
            })
            .collect();
        if !paths.is_empty() {
            let (_specs, media_problems) = admit::inspect(&paths, now);
            for problem in media_problems {
                problems.push(with_subject(problem, subject.clone()));
            }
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

    /// 单张超 20 MB、合计远不到 150 MB：入队会拒，发布前也必须拒。
    /// 判据来自 PRD §1（单文件 20 MB），不是从实现反推。
    #[test]
    fn preflight_rejects_oversize_single_image() {
        let dir = TempDir::new("preflight-oversize");
        let path = dir.path().join("big.png");
        // 只占长度不写真数据：大小判断在魔数之前，21 MB 的“图”必须被拒。
        let file = fs::File::create(&path).unwrap();
        file.set_len(21 * 1024 * 1024).unwrap();

        let problems = preflight(
            &[input(Some(path))],
            &catalog(),
            dir.path(),
            Subject::RequestIndex(0),
            1,
        )
        .unwrap_err();

        assert!(
            problems
                .iter()
                .any(|problem| problem.kind == crate::domain::problem::ProblemKind::TooLarge),
            "单张 21 MB 应在发布前被拒，实际：{problems:?}"
        );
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

    /// 合计 150 MB 仍要能在发布前拦住：一张 19 MB 的图重复 9 次 = 171 MB。
    /// 用稀疏文件（先写 8 字节 PNG 头，再 `set_len` 撑到 19 MB），不真写 171 MB。
    #[test]
    fn over_150mb_is_reported() {
        let dir = TempDir::new("preflight-large");
        let path = dir.path().join("a.png");
        fs::write(&path, PNG).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(19 * 1024 * 1024).unwrap();
        drop(file);

        // 合计是**一条任务**的口径（PRD §1），所以 9 张要塞进同一个 input；
        // 9 条各 19 MB 是合法的，测不到这条规则。
        let mut big = input(None);
        big.images = (0..9)
            .map(|_| Spec {
                source: Source::Local(path.clone()),
                kind: MediaKind::Image,
                size_at_admit: None,
            })
            .collect();
        let problems = preflight(&[big], &catalog(), dir.path(), Subject::RequestIndex(0), 1)
            .unwrap_err();

        assert!(
            problems.iter().any(|problem| problem.message.contains("150 MB")),
            "171 MB 合计应在发布前被拒，实际：{problems:?}"
        );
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
