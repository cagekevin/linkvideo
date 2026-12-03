//! 步骤 3：手写 fixture 钉住记录文件的外部形状；写入口的拒绝逻辑留到步骤 7。

use serde_json::Value;

use link_video_lib::domain::problem::Subject;
use link_video_lib::domain::record::TaskRecord;
use link_video_lib::domain::spec::Source;
use link_video_lib::domain::status::TaskStatus;

const RECORD: &str = include_str!("fixtures/record.json");
const MISSING_REQUIRED: &str = include_str!("fixtures/record_missing_required.json");
const UNKNOWN_STATUS: &str = include_str!("fixtures/record_unknown_status.json");
const TRANSIENT_SUBJECT: &str = include_str!("fixtures/record_transient_subject.json");

#[test]
fn record_fixture_parses_camel_case_status_wire_and_snapshot_null() {
    let record: TaskRecord = serde_json::from_str(RECORD).unwrap();

    assert_eq!(record.id, "a3f9c1e2");
    assert_eq!(record.status, TaskStatus::Draft);
    assert!(record.snapshot.is_none());
    assert_eq!(record.images.len(), 2);
    assert_eq!(record.images[0].source, Source::Local("/tmp/a.png".into()));
    assert_eq!(
        record.images[1].source,
        Source::Url("https://example.com/b.png".into())
    );

    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(value["batchId"], Value::Null);
    assert_eq!(value["taskId"], Value::Null);
    assert_eq!(value["status"], "draft");
    assert_eq!(value["stateSinceWall"], 1764547200000_u64);
    assert_eq!(value["filesMissing"], false);
    assert_eq!(value["snapshot"], Value::Null);
    assert!(value.get("stateSinceMono").is_none());
}

#[test]
fn record_fixture_missing_required_field_rejected() {
    let error = serde_json::from_str::<TaskRecord>(MISSING_REQUIRED)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("prompt"),
        "缺字段错误没有指向 prompt: {error}"
    );
}

#[test]
fn record_fixture_unknown_status_rejected() {
    let error = serde_json::from_str::<TaskRecord>(UNKNOWN_STATUS)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("未知状态码"),
        "未知状态错误没有固定文案: {error}"
    );
    assert!(
        error.contains("downloadFailed"),
        "未知状态错误没有带原值: {error}"
    );
}

#[test]
fn record_fixture_keeps_transient_problem_subject_wire() {
    let record: TaskRecord = serde_json::from_str(TRANSIENT_SUBJECT).unwrap();
    let problem = record.error.expect("fixture 带 error");

    assert_eq!(
        problem.kind,
        link_video_lib::domain::problem::ProblemKind::Invalid
    );
    assert_eq!(problem.subject, Some(Subject::DraftOrder(3)));
    // 真正拒绝 DraftOrder 落盘是步骤 7 的 write() 责任，这里只钉 serde 能表达的形状。
}

#[test]
fn problem_subject_wire_roundtrips() {
    let task = serde_json::to_value(Subject::Task("a3f9c1e2".into())).unwrap();
    assert_eq!(task["type"], "task");
    assert_eq!(task["id"], "a3f9c1e2");
    assert_eq!(
        serde_json::from_value::<Subject>(task).unwrap(),
        Subject::Task("a3f9c1e2".into())
    );

    let request = serde_json::to_value(Subject::RequestIndex(4)).unwrap();
    assert_eq!(request["type"], "request_index");
    assert_eq!(request["index"], 4);
    assert_eq!(
        serde_json::from_value::<Subject>(request).unwrap(),
        Subject::RequestIndex(4)
    );

    let draft = serde_json::to_value(Subject::DraftOrder(3)).unwrap();
    assert_eq!(draft["type"], "draft_order");
    assert_eq!(draft["index"], 3);
    assert_eq!(
        serde_json::from_value::<Subject>(draft).unwrap(),
        Subject::DraftOrder(3)
    );

    let spec = serde_json::to_value(Subject::SpecIndex(5)).unwrap();
    assert_eq!(spec["type"], "spec_index");
    assert_eq!(spec["index"], 5);
    assert_eq!(
        serde_json::from_value::<Subject>(spec).unwrap(),
        Subject::SpecIndex(5)
    );
}
