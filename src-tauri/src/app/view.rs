//! 读投影唯一出口：`/state` 与 P4 共用同一份字段集。
//!
//! 派生字段只有 `statusLabel`（查表）、`modelName`（查目录）、`files[].present`（stat）。
//! `files[].name` 直接取记录里存好的显示名，不重算。

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::adapters::fs::long_path;
use crate::domain::catalog::{Catalog, ModelEntry};
use crate::domain::problem::Problem;
use crate::domain::record::TaskRecord;
use crate::domain::status::{TaskStatus, row};

pub const VIEW_VERSION: u32 = 1;

/// 单条记录 → `viewVersion: 1` 的投影。
pub fn view(record: &TaskRecord, catalog: &Catalog, output_dir: &Path) -> Result<Value, Problem> {
    let mut files = Vec::with_capacity(record.files.len());
    let mut any_missing = false;
    for file in &record.files {
        let present = present(output_dir, &file.path, record.updated_at)?;
        any_missing |= !present;
        files.push(json!({
            "path": file.path,
            "name": file.name,
            "bytes": file.bytes,
            "present": present,
        }));
    }

    let unit_cost = record
        .attempts
        .iter()
        .rev()
        .find_map(|attempt| attempt.points);
    let spent: u64 = record
        .attempts
        .iter()
        .filter_map(|attempt| attempt.points)
        .map(u64::from)
        .sum();

    Ok(json!({
        "viewVersion": VIEW_VERSION,
        "id": record.id,
        "batchId": record.batch_id,
        "status": record.status.wire(),
        "statusLabel": row(record.status).label,
        "prompt": record.prompt,
        "model": record.model,
        "modelName": model_name(catalog, &record.model),
        "resolution": record.resolution,
        "ratio": record.ratio,
        "duration": record.duration,
        "voice": record.voice,
        "images": serde_json::to_value(&record.images)
            .map_err(|error| Problem::internal_at(record.updated_at, format!("素材序列化失败: {error}")))?,
        "files": files,
        "filesMissing": any_missing,
        "lost": record.lost,
        "unitCost": unit_cost,
        "spent": spent,
        "error": serde_json::to_value(&record.error)
            .map_err(|error| Problem::internal_at(record.updated_at, format!("错误序列化失败: {error}")))?,
        "attemptCount": record.attempt_count,
        "downloadAttempts": record.download_attempts,
        "createdAt": record.created_at,
        // 「已经等了多久」的唯一起点：`stateSinceWall` 会随状态重置，不能拿来算耗时。
        "submittedAt": record.submitted_at,
        "stateSinceWall": record.state_since_wall,
    }))
}

/// `/state` 的 counts 与 tasks 来自同一份过滤后的快照，数量对得上。
pub fn state(
    records: &[Arc<TaskRecord>],
    catalog: &Catalog,
    output_dir: &Path,
    include_drafts: bool,
    ready: bool,
) -> Result<Value, Problem> {
    let visible = || {
        records
            .iter()
            .filter(move |record| include_drafts || record.status.wire() != "draft")
    };

    let mut tasks = Vec::new();
    for record in visible() {
        tasks.push(view(record, catalog, output_dir)?);
    }

    let all: Vec<&Arc<TaskRecord>> = visible().collect();
    let total = all.len();
    let running = all
        .iter()
        .filter(|record| row(record.status).holds_slot)
        .count();
    let queued = all
        .iter()
        .filter(|record| record.status.wire() == "pending")
        .count();
    // 「已结束」= 不在跑也不在排队：含失败、未解决、下载失败。
    // 默认（不含待发）下 total = running + queued + finished，顶栏四个数必然加得齐。
    let finished = all
        .iter()
        .filter(|record| {
            record.status != TaskStatus::Draft
                && record.status != TaskStatus::Pending
                && !row(record.status).holds_slot
        })
        .count();
    let spent_total: u64 = all
        .iter()
        .flat_map(|record| record.attempts.iter())
        .filter_map(|attempt| attempt.points)
        .map(u64::from)
        .sum();

    Ok(json!({
        "counts": {
            "total": total,
            "running": running,
            "queued": queued,
            "finished": finished,
            "spentTotal": spent_total,
            "ready": ready,
        },
        "tasks": tasks,
    }))
}

fn model_name(catalog: &Catalog, code: &str) -> String {
    catalog
        .entries
        .iter()
        .find(|entry| entry.code() == code)
        .and_then(|entry| match entry {
            ModelEntry::Available(model) => Some(model.name.clone()),
            ModelEntry::Unavailable { .. } => None,
        })
        .unwrap_or_else(|| code.to_string())
}

fn present(output_dir: &Path, relative: &str, now: u64) -> Result<bool, Problem> {
    let path = long_path(&output_dir.join(relative));
    match fs::metadata(&path) {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Problem::storage_at(
            now,
            format!("检查产物失败 {}", path.display()),
            Some(error.to_string()),
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::adapters::test_support::TempDir;
    use crate::domain::catalog::Model;
    use crate::domain::pricing::Pricing;
    use crate::domain::record::{CURRENT_SCHEMA_VERSION, FileEntry, TaskSnapshot};
    use crate::domain::status::TaskStatus;

    fn catalog() -> Catalog {
        Catalog {
            entries: vec![ModelEntry::Available(Model {
                code: "SEED_MINI".into(),
                api_code: "api".into(),
                name: "Seedance 2.0 mini".into(),
                resolutions: vec!["720P".into()],
                ratios: vec!["9:16".into()],
                durations: vec![5],
                max_images: 9,
                has_voice: true,
                pricing: Pricing::from_json(&serde_json::json!({ "720P": { "5": 70 } })).unwrap(),
            })],
            fetched_at: 0,
        }
    }

    fn record(status: TaskStatus, files: Vec<FileEntry>) -> TaskRecord {
        TaskRecord {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: "a3f9c1e2".into(),
            batch_id: Some("b7d21f04".into()),
            task_id: Some("2127604932748652544".into()),
            status,
            seq: None,
            prompt: "镜头推进".into(),
            model: "SEED_MINI".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
            images: vec![],
            files,
            files_missing: false,
            relocated_from: None,
            lost: false,
            error: None,
            attempts: vec![
                crate::domain::record::Attempt {
                    at: 1,
                    task_id: None,
                    status: crate::domain::record::AttemptStatus::Failed,
                    error: None,
                    points: None,
                },
                crate::domain::record::Attempt {
                    at: 2,
                    task_id: Some("2127604932748652544".into()),
                    status: crate::domain::record::AttemptStatus::Accepted,
                    error: None,
                    points: Some(70),
                },
            ],
            attempt_count: 0,
            upload_attempts: 0,
            download_attempts: 0,
            timeout_count: 0,
            busy_retries: 0,
            gone_count: 0,
            ready_at: 0,
            snapshot: Some(TaskSnapshot {
                task_timeout_min: 20,
                max_timeouts: 3,
                poll_interval_sec: 10,
                max_attempts: 3,
                max_busy_retries: 1000,
                download_retries: 3,
                concurrency: 2,
                taken_at: 1,
            }),
            created_at: 10,
            submitted_at: Some(20),
            state_since_wall: 20,
            state_since_mono: None,
            updated_at: 30,
        }
    }

    #[test]
    fn view_field_set_and_derived_fields() {
        let dir = TempDir::new("view-fields");
        fs::create_dir_all(dir.path().join("2026-12-02")).unwrap();
        fs::write(dir.path().join("2026-12-02/a3f9c1e2.mp4"), b"mp4").unwrap();

        let value = view(
            &record(
                TaskStatus::Done,
                vec![FileEntry {
                    path: "2026-12-02/a3f9c1e2.mp4".into(),
                    name: "镜头推进_a3f9c1e2.mp4".into(),
                    bytes: 3,
                }],
            ),
            &catalog(),
            dir.path(),
        )
        .unwrap();

        assert_eq!(value["viewVersion"], 1);
        assert_eq!(value["submittedAt"], 20, "耗时起点只认 submittedAt");
        assert_eq!(value["status"], "done");
        assert_eq!(value["statusLabel"], "已完成");
        assert_eq!(value["modelName"], "Seedance 2.0 mini");
        assert_eq!(value["files"][0]["present"], true);
        assert_eq!(value["files"][0]["name"], "镜头推进_a3f9c1e2.mp4");
        assert_eq!(value["unitCost"], 70);
        assert_eq!(value["spent"], 70);
        assert_eq!(value["filesMissing"], false);
    }

    #[test]
    fn missing_file_is_present_false() {
        let dir = TempDir::new("view-missing");
        let value = view(
            &record(
                TaskStatus::Done,
                vec![FileEntry {
                    path: "2026-12-02/a3f9c1e2.mp4".into(),
                    name: "a3f9c1e2.mp4".into(),
                    bytes: 3,
                }],
            ),
            &catalog(),
            dir.path(),
        )
        .unwrap();

        assert_eq!(value["files"][0]["present"], false);
        assert_eq!(value["filesMissing"], true);
    }

    #[test]
    fn other_io_error_is_not_reported_as_missing() {
        let dir = TempDir::new("view-io-error");
        let blocker = dir.path().join("2026-12-02");
        fs::write(&blocker, b"not a dir").unwrap();

        let result = view(
            &record(
                TaskStatus::Done,
                vec![FileEntry {
                    path: "2026-12-02/a3f9c1e2.mp4".into(),
                    name: "a3f9c1e2.mp4".into(),
                    bytes: 3,
                }],
            ),
            &catalog(),
            dir.path(),
        );

        assert!(result.is_err());
    }

    #[test]
    fn unit_cost_keeps_last_some_points() {
        let dir = TempDir::new("view-unit-cost");
        let mut record = record(TaskStatus::Done, vec![]);
        record.lost = true;
        record.attempts.push(crate::domain::record::Attempt {
            at: 3,
            task_id: Some("2127604932748652544".into()),
            status: crate::domain::record::AttemptStatus::Failed,
            error: None,
            points: None,
        });

        let value = view(&record, &catalog(), dir.path()).unwrap();
        assert_eq!(value["unitCost"], 70);
        assert_eq!(value["spent"], 70);
    }

    #[test]
    fn counts_add_up_with_unresolved_and_download_failed() {
        let dir = TempDir::new("view-counts-sum");
        let pending = {
            let mut record = record(TaskStatus::Pending, vec![]);
            record.task_id = None;
            record
        };
        let records = vec![
            Arc::new(record(TaskStatus::Running, vec![])),
            Arc::new(pending),
            Arc::new(record(TaskStatus::Done, vec![])),
            Arc::new(record(TaskStatus::Unresolved, vec![])),
            Arc::new(record(TaskStatus::DownloadFailed, vec![])),
            Arc::new(record(TaskStatus::Failed, vec![])),
        ];

        let value = state(&records, &catalog(), dir.path(), false, true).unwrap();
        let count = |key: &str| value["counts"][key].as_u64().unwrap();

        assert_eq!(count("total"), 6);
        assert_eq!(count("running"), 1);
        assert_eq!(count("queued"), 1);
        assert_eq!(
            count("finished"),
            4,
            "done / unresolved / download_failed / failed 都算已结束"
        );
        assert_eq!(
            count("total"),
            count("running") + count("queued") + count("finished"),
            "顶栏四个数必须加得齐"
        );
    }

    #[test]
    fn state_counts_and_tasks_share_filtered_snapshot() {
        let dir = TempDir::new("view-state");
        let done = Arc::new(record(TaskStatus::Done, vec![]));
        let draft = Arc::new({
            let mut record = record(TaskStatus::Draft, vec![]);
            record.task_id = None;
            record.batch_id = None;
            record.seq = Some(0);
            record
        });

        let without = state(
            &[done.clone(), draft.clone()],
            &catalog(),
            dir.path(),
            false,
            true,
        )
        .unwrap();
        assert_eq!(without["counts"]["total"], 1);
        assert_eq!(without["counts"]["finished"], 1);
        assert_eq!(without["tasks"].as_array().unwrap().len(), 1);

        let with = state(&[done, draft], &catalog(), dir.path(), true, true).unwrap();
        assert_eq!(with["counts"]["total"], 2);
        assert_eq!(with["counts"]["finished"], 1, "draft 不算已结束");
        assert_eq!(with["tasks"].as_array().unwrap().len(), 2);
        assert_eq!(with["counts"]["ready"], true);
    }
}
