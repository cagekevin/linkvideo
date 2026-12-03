//! 唯一对外业务入口：HTTP 与 P4 命令共用这套编排。
//!
//! 只做「解析 → prepare → preflight → 写 → 发布 / 读投影」；校验、算价、命名都复用已有模块。
//! `Service` 不改已有记录，状态迁移只由 Runner 与恢复流程做。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::adapters::http::NetStatus;
use crate::adapters::local_http::{Endpoint, Handler, LocalRequest, LocalResponse};
use crate::adapters::root::resolve_output;
use crate::app::catalog::CatalogStore;
use crate::app::enqueue::prepare;
use crate::app::preflight::preflight;
use crate::app::records::{AppState, BulkWriteError, DraftInput};
use crate::app::runner::Runner;
use crate::app::view;
use crate::domain::catalog::{Catalog, Model, ModelEntry};
use crate::domain::config::Defaults;
use crate::domain::problem::{Problem, ProblemKind, Subject};
use crate::domain::spec::{MediaKind, Source, Spec};
use crate::domain::status::{TaskStatus, row};
use crate::domain::validate::{Plan, Ratio, Wish, canonical_ratio};

pub struct Service {
    state: Arc<AppState>,
    catalog: Arc<CatalogStore>,
    runner: Arc<Runner>,
    root: PathBuf,
    ready: Arc<AtomicBool>,
    net: Arc<NetStatus>,
}

impl Service {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        state: Arc<AppState>,
        catalog: Arc<CatalogStore>,
        runner: Arc<Runner>,
        root: PathBuf,
        ready: Arc<AtomicBool>,
        net: Arc<NetStatus>,
    ) -> Arc<Self> {
        Arc::new(Self {
            state,
            catalog,
            runner,
            root,
            ready,
            net,
        })
    }

    fn now(&self) -> u64 {
        self.state.clock.wall_ms()
    }

    fn catalog(&self) -> Option<Arc<Catalog>> {
        self.catalog.snapshot().catalog
    }

    fn state_view(&self, include_drafts: bool) -> LocalResponse {
        let records = self.state.snapshot.load();
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        let catalog = self.catalog().unwrap_or_else(|| {
            Arc::new(Catalog {
                entries: Vec::new(),
                fetched_at: 0,
            })
        });
        let ready = self.ready.load(Ordering::SeqCst);
        match view::state(
            records.as_slice(),
            &catalog,
            &output_dir,
            include_drafts,
            ready,
        ) {
            Ok(value) => LocalResponse {
                status: 200,
                body: value.to_string(),
            },
            Err(problem) => self.server_error(problem),
        }
    }

    /// 编辑区素材入口：只探测，不写盘、不判模型张数上限（那是 `admit`）。
    pub fn inspect_assets(&self, paths: Vec<String>) -> (Vec<Spec>, Vec<Problem>) {
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        crate::app::admit::inspect(&paths, self.now())
    }

    /// 粘贴图片：Rust 读剪贴板、落成 PNG，再走同一个 `admit`。
    pub fn paste_image(&self) -> (Vec<Spec>, Vec<Problem>) {
        match crate::app::paste::save_clipboard_png(&self.root, self.now()) {
            Ok(spec) => (vec![spec], Vec::new()),
            Err(problems) => (Vec::new(), problems),
        }
    }

    /// 单条报价：与入队同一条链路（`prepare` + `price`），不写盘。
    pub fn quote(&self, wish: Wish) -> (Option<u32>, Vec<Problem>) {
        let now = self.now();
        let Some(catalog) = self.catalog() else {
            return (
                None,
                vec![catalog_problem(now, "目录不可用，算不出价格")],
            );
        };
        let input = match prepare(&self.state, wish, &catalog) {
            Ok(input) => input,
            Err(problems) => return (None, problems),
        };
        let Some(model) = find_model(&catalog, &input.model) else {
            return (
                None,
                vec![Problem::not_found_at(
                    now,
                    format!("模型 {} 不在目录里", input.model),
                )],
            );
        };
        let plan = Plan {
            ratio: canonical_ratio(&model, input.ratio.as_deref()),
            model,
            resolution: input.resolution,
            duration: input.duration,
            prompt: input.prompt,
            voice: input.voice,
        };
        match crate::domain::pricing::price(&plan, &catalog, now) {
            Ok(points) => (Some(points), Vec::new()),
            Err(problems) => (None, problems),
        }
    }

    /// 换模型时收敛参数；模型不可用原样报错，不悄悄换成别的模型。
    pub fn converge_params(
        &self,
        model: &str,
        defaults: &Defaults,
    ) -> Result<(Defaults, Vec<String>), Problem> {
        let now = self.now();
        let catalog = self
            .catalog()
            .ok_or_else(|| catalog_problem(now, "目录不可用，无法收敛参数"))?;
        let requested = model.to_uppercase();
        match catalog.entries.iter().find(|entry| entry.code() == requested) {
            Some(ModelEntry::Available(found)) => {
                Ok(crate::domain::config::converge_defaults(defaults, found))
            }
            Some(ModelEntry::Unavailable { reason, .. }) => Err(Problem::invalid_at(
                now,
                format!("模型 {requested} 不可用：{reason}"),
            )),
            None => Err(Problem::invalid_at(
                now,
                format!("模型 {requested} 不在目录里"),
            )),
        }
    }

    /// GUI 入队：与 HTTP `/tasks` 共用 `prepare` 与 `create_drafts`，不另写校验。
    pub fn create_tasks(&self, wishes: Vec<Wish>) -> (Vec<String>, Vec<Problem>) {
        let now = self.now();
        let Some(catalog) = self.catalog() else {
            return (
                Vec::new(),
                vec![catalog_problem(now, "目录不可用，不能入队")],
            );
        };
        let parsed: Vec<Parsed> = wishes
            .into_iter()
            .enumerate()
            .map(|(index, wish)| Parsed {
                index,
                wish,
                problems: Vec::new(),
            })
            .collect();
        let (inputs, problems) = prepare_all(&self.state, parsed, &catalog);
        if !problems.is_empty() {
            return (Vec::new(), problems);
        }

        match self.state.create_drafts(inputs) {
            Ok(records) => (records.into_iter().map(|record| record.id).collect(), Vec::new()),
            Err(error) => {
                let ids = error.written.into_iter().map(|record| record.id).collect();
                (ids, vec![error.problem])
            }
        }
    }

    /// GUI 全量投影：`get_state` 的唯一产出（plan §6.1）。
    ///
    /// 任务按快照顺序（含 draft）给看板；`drafts` 另按 `seq` 升序给发布顺序。
    pub fn ui_state(&self) -> Result<Value, Problem> {
        let records = self.state.snapshot.load();
        let config = self.state.config.get();
        let output_dir = resolve_output(&self.root, &config.output_dir);
        let snapshot = self.catalog.snapshot();
        let catalog = snapshot.catalog.clone().unwrap_or_else(|| {
            Arc::new(Catalog {
                entries: Vec::new(),
                fetched_at: 0,
            })
        });
        let ready = self.ready.load(Ordering::SeqCst);

        let mut tasks = Vec::with_capacity(records.len());
        for record in records.iter() {
            tasks.push(view::view(record, &catalog, &output_dir)?);
        }

        let mut draft_records: Vec<&Arc<crate::domain::record::TaskRecord>> = records
            .iter()
            .filter(|record| record.status == TaskStatus::Draft)
            .collect();
        draft_records.sort_by(|left, right| {
            (
                left.seq.unwrap_or(u32::MAX),
                left.created_at,
                left.id.as_str(),
            )
                .cmp(&(
                    right.seq.unwrap_or(u32::MAX),
                    right.created_at,
                    right.id.as_str(),
                ))
        });
        let mut drafts = Vec::with_capacity(draft_records.len());
        for record in draft_records {
            drafts.push(view::view(record, &catalog, &output_dir)?);
        }

        let models: Vec<Value> = catalog.entries.iter().map(model_view).collect();
        let problems = serde_json::to_value(&snapshot.problems).unwrap_or_else(|_| json!([]));
        let paused = match self.runner.pause_reason() {
            Some(reason) => serde_json::to_value(reason).unwrap_or(Value::Null),
            None => Value::Null,
        };
        let publish = match self.runner.publish_progress() {
            Some(state) => json!({
                "batchId": state.batch_id,
                "done": state.done,
                "total": state.total,
            }),
            None => Value::Null,
        };
        let has_catalog = snapshot.catalog.is_some();
        let fetched_at = if has_catalog {
            Value::from(catalog.fetched_at)
        } else {
            Value::Null
        };

        Ok(json!({
            "counts": view::counts(records.as_slice(), false, ready),
            "tasks": tasks,
            "drafts": drafts,
            "publish": publish,
            "online": self.net.is_online(),
            "catalog": {
                "hasCatalog": has_catalog,
                "fetchedAt": fetched_at,
                "models": models,
                "problems": problems,
            },
            "config": {
                "defaults": {
                    "model": config.defaults.model,
                    "resolution": config.defaults.resolution,
                    "ratio": config.defaults.ratio,
                    "duration": config.defaults.duration,
                },
                "outputDir": config.output_dir,
                "dateSubdir": config.date_subdir,
                "concurrency": config.concurrency,
                "maxAttempts": config.max_attempts,
                "notifyOnFinish": config.notify_on_finish,
                "clearEditorAfterQueue": config.clear_editor_after_queue,
                "confirmBeforePublish": config.confirm_before_publish,
                "confirmPresetOverwrite": config.confirm_preset_overwrite,
            },
            "hasApiKey": crate::adapters::http::has_api_key(&self.root),
            "paused": paused,
            "abnormalExit": Value::Null,
        }))
    }

    fn drafts(&self, body: &[u8]) -> LocalResponse {
        let now = self.now();
        let Some(catalog) = self.catalog() else {
            return self.catalog_missing("目录不可用，不能入队");
        };
        let parsed = match parse_tasks(body, now) {
            Ok(parsed) => parsed,
            Err(problem) => return self.bad_request(vec![problem]),
        };
        let (inputs, problems) = prepare_all(&self.state, parsed, &catalog);
        if !problems.is_empty() {
            return self.bad_request(problems);
        }

        match self.state.create_drafts(inputs) {
            Ok(records) => {
                let ids: Vec<String> = records.into_iter().map(|record| record.id).collect();
                LocalResponse {
                    status: 200,
                    body: json!({ "ids": ids }).to_string(),
                }
            }
            Err(error) => self.bulk_error(error),
        }
    }

    fn tasks(&self, body: &[u8]) -> LocalResponse {
        let now = self.now();
        let Some(catalog) = self.catalog() else {
            return self.catalog_missing("目录不可用，不能发布");
        };
        let parsed = match parse_tasks(body, now) {
            Ok(parsed) => parsed,
            Err(problem) => return self.bad_request(vec![problem]),
        };
        let (inputs, problems) = prepare_all(&self.state, parsed, &catalog);
        if !problems.is_empty() {
            return self.bad_request(problems);
        }

        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if let Err(problems) = preflight(
            &inputs,
            &catalog,
            &output_dir,
            Subject::RequestIndex(0),
            now,
        ) {
            return self.bad_request(problems);
        }

        let written = match self.state.create_drafts(inputs) {
            Ok(records) => records,
            Err(error) => return self.bulk_error(error),
        };
        let ids: Vec<String> = written.into_iter().map(|record| record.id).collect();
        let accepted = ids.len();

        match self.runner.publish(ids.clone()) {
            Ok(batch_id) => LocalResponse {
                status: 200,
                body: json!({
                    "batchId": batch_id,
                    "ids": ids,
                    "accepted": accepted,
                    "receivedAt": now,
                })
                .to_string(),
            },
            Err(problems) => {
                if problems
                    .iter()
                    .any(|problem| problem.kind == ProblemKind::Internal)
                {
                    let problem = problems
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| Problem::internal_at(now, "发布失败"));
                    self.server_error(problem)
                } else {
                    self.bad_request(problems)
                }
            }
        }
    }

    fn bad_request(&self, problems: Vec<Problem>) -> LocalResponse {
        let error = format_problems(&problems);
        LocalResponse {
            status: 400,
            body: json!({ "error": error, "problems": problems }).to_string(),
        }
    }

    /// 目录缓存还没就绪：不是请求的问题，脚本可以原样重试（`TD-03-11` 裁定）。
    fn catalog_missing(&self, message: &str) -> LocalResponse {
        let mut problem = Problem::internal_at(self.now(), message);
        problem.detail = Some("catalog_missing".into());
        problem.retryable = true;
        self.server_error(problem)
    }

    fn server_error(&self, mut problem: Problem) -> LocalResponse {
        if problem.detail.is_none() {
            problem.detail = Some(problem.message.clone());
        }
        let error = problem.message.clone();
        LocalResponse {
            status: 500,
            body: json!({ "error": error, "problems": [problem] }).to_string(),
        }
    }

    fn bulk_error(&self, error: BulkWriteError) -> LocalResponse {
        let mut problem = error.problem;
        let ids: Vec<String> = error.written.into_iter().map(|record| record.id).collect();
        let extra = format!("已写 id: {}", ids.join(", "));
        problem.detail = Some(match problem.detail {
            Some(detail) => format!("{detail}; {extra}"),
            None => extra,
        });
        self.server_error(problem)
    }

    /// 单删唯一入口（P4 命令用；P3 不开 HTTP 删除端点）。
    ///
    /// 删除资格只看状态：占并发位的 `submitting/running/timeout` 一律拒绝，
    /// 一个字节都不写。不 stat 产物文件 —— 文件在不在不影响能不能删。
    pub fn delete(&self, id: &str) -> Result<(), Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        // `can_delete` 只看状态；动作判定统一走 `view::actions`（plan §0.13），
        // 代价是单条任务多一次 stat，换来「只有一个计算点」。
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if !view::actions(&record, &output_dir, now)?.can_delete {
            let mut problem = Problem::invalid_at(
                now,
                format!("上游还在跑（{}），等它结束再删", row(record.status).label),
            );
            problem.subject = Some(Subject::Task(id.to_string()));
            return Err(problem);
        }
        self.state.delete(id)
    }
}

impl Handler for Service {
    fn handle(&self, request: LocalRequest) -> LocalResponse {
        match request.endpoint {
            Endpoint::State { include_drafts } => self.state_view(include_drafts),
            Endpoint::Drafts => self.drafts(&request.body),
            Endpoint::Tasks => self.tasks(&request.body),
        }
    }
}

/// 「目录没准备好」：可重试，`detail` 与 HTTP 的 `catalog_missing` 对齐。
fn catalog_problem(now: u64, message: &str) -> Problem {
    let mut problem = Problem::invalid_at(now, message);
    problem.detail = Some("catalog_missing".into());
    problem.retryable = true;
    problem
}

fn find_model(catalog: &Catalog, code: &str) -> Option<Model> {
    catalog.entries.iter().find_map(|entry| match entry {
        ModelEntry::Available(model) if model.code == code => Some(model.clone()),
        _ => None,
    })
}

/// 目录里的一项 → GUI 模型卡；不可用也列出，带原因（plan §6.3）。
fn model_view(entry: &ModelEntry) -> Value {
    match entry {
        ModelEntry::Available(model) => json!({
            "code": model.code,
            "name": model.name,
            "available": true,
            "reason": Value::Null,
            "resolutions": model.resolutions,
            "ratios": model.ratios,
            "durations": model.durations,
            "maxImages": model.max_images,
            "hasVoice": model.has_voice,
        }),
        ModelEntry::Unavailable { code, reason } => json!({
            "code": code,
            "name": code,
            "available": false,
            "reason": reason,
            "resolutions": Vec::<String>::new(),
            "ratios": Vec::<String>::new(),
            "durations": Vec::<u32>::new(),
            "maxImages": 0,
            "hasVoice": false,
        }),
    }
}

struct Parsed {
    index: usize,
    wish: Wish,
    problems: Vec<Problem>,
}

fn parse_tasks(body: &[u8], now: u64) -> Result<Vec<Parsed>, Problem> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|error| Problem::invalid_at(now, format!("请求体不是合法 JSON: {error}")))?;
    let tasks = value
        .get("tasks")
        .and_then(Value::as_array)
        .filter(|tasks| !tasks.is_empty())
        .ok_or_else(|| Problem::invalid_at(now, "tasks 必须是非空数组"))?;

    let mut parsed = Vec::with_capacity(tasks.len());
    for (index, item) in tasks.iter().enumerate() {
        let mut problems = Vec::new();
        let Some(object) = item.as_object() else {
            problems.push(index_problem(now, index, "任务必须是对象"));
            parsed.push(Parsed {
                index,
                wish: empty_wish(),
                problems,
            });
            continue;
        };

        let prompt = text_field(object, "prompt", now, index, &mut problems);
        let model = text_field(object, "model", now, index, &mut problems);
        if model
            .as_deref()
            .map_or(true, |value| value.trim().is_empty())
        {
            let mut problem = Problem::missing_at(now, "model", "模型必填");
            problem.subject = Some(Subject::RequestIndex(index));
            problems.push(problem);
        }
        let resolution = text_field(object, "resolution", now, index, &mut problems);
        let ratio = ratio_field(object, now, index, &mut problems);
        let duration = duration_field(object, now, index, &mut problems);
        let voice = voice_field(object, now, index, &mut problems);
        let images = images_field(object, now, index, &mut problems);

        parsed.push(Parsed {
            index,
            wish: Wish {
                images,
                model,
                resolution,
                ratio,
                duration,
                prompt,
                voice,
            },
            problems,
        });
    }
    Ok(parsed)
}

fn prepare_all(
    state: &AppState,
    parsed: Vec<Parsed>,
    catalog: &Catalog,
) -> (Vec<DraftInput>, Vec<Problem>) {
    let mut inputs = Vec::with_capacity(parsed.len());
    let mut problems = Vec::new();

    for Parsed {
        index,
        wish,
        problems: mut found,
    } in parsed
    {
        problems.append(&mut found);
        match prepare(state, wish, catalog) {
            Ok(input) => inputs.push(input),
            Err(mut found) => {
                for problem in &mut found {
                    problem.subject = Some(Subject::RequestIndex(index));
                }
                problems.append(&mut found);
            }
        }
    }

    (inputs, problems)
}

fn empty_wish() -> Wish {
    Wish {
        images: Vec::new(),
        model: None,
        resolution: None,
        ratio: Ratio::NotChosen,
        duration: None,
        prompt: None,
        voice: None,
    }
}

fn text_field(
    object: &serde_json::Map<String, Value>,
    key: &str,
    now: u64,
    index: usize,
    problems: &mut Vec<Problem>,
) -> Option<String> {
    match object.get(key) {
        None => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(_) => {
            problems.push(index_problem(now, index, format!("{key} 必须是字符串")));
            None
        }
    }
}

fn ratio_field(
    object: &serde_json::Map<String, Value>,
    now: u64,
    index: usize,
    problems: &mut Vec<Problem>,
) -> Ratio {
    match object.get("ratio") {
        None => Ratio::NotChosen,
        Some(Value::String(value)) => Ratio::Value(value.clone()),
        Some(_) => {
            problems.push(index_problem(now, index, "ratio 必须是字符串"));
            Ratio::NotChosen
        }
    }
}

fn duration_field(
    object: &serde_json::Map<String, Value>,
    now: u64,
    index: usize,
    problems: &mut Vec<Problem>,
) -> Option<u32> {
    match object.get("duration") {
        None => None,
        Some(value) => match value.as_u64() {
            Some(number) if number <= u64::from(u32::MAX) => Some(number as u32),
            _ => {
                problems.push(index_problem(now, index, "duration 必须是非负整数"));
                None
            }
        },
    }
}

fn voice_field(
    object: &serde_json::Map<String, Value>,
    now: u64,
    index: usize,
    problems: &mut Vec<Problem>,
) -> Option<bool> {
    match object.get("voice") {
        None => None,
        Some(Value::Bool(value)) => Some(*value),
        Some(_) => {
            problems.push(index_problem(now, index, "voice 必须是布尔值"));
            None
        }
    }
}

fn images_field(
    object: &serde_json::Map<String, Value>,
    now: u64,
    index: usize,
    problems: &mut Vec<Problem>,
) -> Vec<Spec> {
    let Some(value) = object.get("images") else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        problems.push(index_problem(now, index, "images 必须是字符串数组"));
        return Vec::new();
    };

    let mut images = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            problems.push(index_problem(now, index, "images 里每一项都必须是字符串"));
            continue;
        };
        let source = if text.starts_with("http://") || text.starts_with("https://") {
            Source::Url(text.to_string())
        } else {
            Source::Local(PathBuf::from(text))
        };
        images.push(Spec {
            source,
            kind: MediaKind::Image,
            size_at_admit: None,
        });
    }
    images
}

fn index_problem(now: u64, index: usize, message: impl Into<String>) -> Problem {
    let mut problem = Problem::invalid_at(now, message);
    problem.subject = Some(Subject::RequestIndex(index));
    problem
}

fn format_problems(problems: &[Problem]) -> String {
    let mut indexed: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut plain = Vec::new();
    for problem in problems {
        match &problem.subject {
            Some(Subject::RequestIndex(index)) => {
                indexed
                    .entry(*index)
                    .or_default()
                    .push(problem.message.clone());
            }
            _ => plain.push(problem.message.clone()),
        }
    }

    let mut lines = Vec::new();
    for (index, messages) in indexed {
        lines.push(format!("第 {} 条：{}", index + 1, messages.join("；")));
    }
    for message in plain {
        lines.push(format!("请求：{message}"));
    }
    if lines.is_empty() {
        "请求无效".to_string()
    } else {
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::adapters::clock::FakeClock;
    use crate::adapters::fs::{FailMode, clear_fail_mode, set_fail_mode};
    use crate::adapters::http::{CatalogTransport, HttpError, LinkfoxTransport};
    use crate::adapters::local_http::{Handler, LocalRequest};
    use crate::adapters::log::LogSink;
    use crate::adapters::test_support::TempDir;
    use crate::app::catalog::CatalogStore;
    use crate::app::records::{Clear, DraftInput, RecordPatch};
    use crate::app::runner::Runner;
    use crate::domain::record::TaskSnapshot;
    use crate::domain::status::TaskStatus;

    const LIVE: &str = include_str!("../../tests/fixtures/catalog/live-2026-12-02.json");

    struct CatalogFetch(String);

    impl CatalogTransport for CatalogFetch {
        fn fetch_catalog(&self) -> Result<String, HttpError> {
            Ok(self.0.clone())
        }
    }

    struct NoMemory;

    impl crate::adapters::memory::MemoryProbe for NoMemory {
        fn rss_bytes(&self) -> Option<u64> {
            None
        }
    }

    struct NoTransport;

    impl LinkfoxTransport for NoTransport {
        fn upload(
            &self,
            _file_name: &str,
            _bytes: &[u8],
        ) -> Result<String, crate::adapters::http::UpstreamError> {
            unreachable!()
        }

        fn create_task(
            &self,
            _request: &crate::adapters::http::CreateTaskRequest,
        ) -> Result<crate::adapters::http::CreateTaskResult, crate::adapters::http::UpstreamError>
        {
            unreachable!()
        }

        fn query_task(
            &self,
            _id: &str,
        ) -> Result<crate::adapters::http::QueryTaskResult, crate::adapters::http::UpstreamError>
        {
            unreachable!()
        }

        fn download(
            &self,
            _url: &str,
            _part: &Path,
        ) -> Result<u64, crate::adapters::http::UpstreamError> {
            unreachable!()
        }
    }

    struct Harness {
        _dir: TempDir,
        service: Arc<Service>,
        state: Arc<AppState>,
    }

    fn codes() -> Vec<String> {
        vec!["SEED_MINI".into(), "NO_PRICE".into()]
    }

    fn catalog_body() -> String {
        let mut value: Value = serde_json::from_str(LIVE).unwrap();
        value["data"].as_array_mut().unwrap().push(json!({
            "code": "NO_PRICE",
            "apiCode": "no-price",
            "name": "No Price",
            "supportedResolutions": ["720P", "1080P"],
            "supportedRatios": ["9:16"],
            "supportedDurations": ["5"],
            "refImageCount": 9,
            "supportVoice": true,
            // 故意缺 720P：prepare 能过，preflight 的 price 过不了。
            "pricing": { "1080P": { "5": 70 } }
        }));
        value.to_string()
    }

    fn harness() -> Harness {
        let dir = TempDir::new("service");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let log = LogSink::disabled();
        let clock = Arc::new(FakeClock::new(1_000, 0));
        let codes = codes();
        let catalog = Arc::new(CatalogStore::new(
            dir.path(),
            Arc::new(CatalogFetch(catalog_body())),
            clock.clone(),
            &codes,
        ));
        catalog.refresh(&codes, true, &log).unwrap();
        let boot = crate::app::startup::boot_at(dir.path()).unwrap();
        let state = Arc::clone(&boot.state);
        let runner = Runner::new(
            Arc::clone(&state),
            Arc::clone(&catalog),
            Arc::new(NoTransport),
            Arc::new(NoMemory),
            dir.path().to_path_buf(),
        );
        let ready = Arc::new(AtomicBool::new(true));
        let service = Service::new(
            Arc::clone(&state),
            catalog,
            runner,
            dir.path().to_path_buf(),
            ready,
            NetStatus::new(),
        );
        Harness {
            _dir: dir,
            service,
            state,
        }
    }

    #[test]
    fn ui_state_projects_drafts_counts_and_session_fields() {
        let harness = harness();
        let response = post(&harness.service, Endpoint::Drafts, &valid_body(&harness, 2));
        assert_eq!(response.status, 200);

        let state = harness.service.ui_state().unwrap();
        let drafts = state["drafts"].as_array().unwrap();
        let tasks = state["tasks"].as_array().unwrap();
        assert_eq!(drafts.len(), 2);
        assert_eq!(tasks.len(), 2, "看板含待发");
        assert_eq!(drafts[0]["id"], tasks[0]["id"], "同一条快照、同一顺序");

        assert_eq!(state["counts"]["total"], 0, "counts 不含待发");
        assert_eq!(state["counts"]["finished"], 0);
        assert_eq!(state["counts"]["ready"], true);
        assert_eq!(state["publish"], Value::Null);
        assert_eq!(state["online"], true, "首个请求前按在线");
        assert_eq!(state["hasApiKey"], false);
        assert_eq!(state["abnormalExit"], Value::Null);
        assert_eq!(state["catalog"]["hasCatalog"], true);

        let text = state.to_string();
        assert!(!text.contains("LINKFOX_API_KEY"), "任何投影都不回显 key");
        assert!(!text.contains("schemaVersion"), "不暴露持久形状");
    }

    fn wish_from(body: &str) -> Wish {
        parse_tasks(body.as_bytes(), 1_000)
            .unwrap()
            .remove(0)
            .wish
    }

    #[test]
    fn quote_returns_points_and_shares_the_image_ref_rule() {
        let harness = harness();
        let wish = wish_from(&valid_body(&harness, 1));

        let (points, problems) = harness.service.quote(wish);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(points.is_some(), "能算价就要给出点数");

        let mut out_of_range = wish_from(&valid_body(&harness, 1));
        out_of_range.prompt = Some("主体 [img=2]".into());
        let (points, problems) = harness.service.quote(out_of_range);
        assert!(points.is_none(), "越界的提示词不给价");
        assert!(
            problems
                .iter()
                .any(|problem| problem.message.contains("[img=2]")),
            "与 collect 同一条规则"
        );
    }

    #[test]
    fn create_tasks_writes_drafts_through_the_same_prepare() {
        let harness = harness();
        let wish = wish_from(&valid_body(&harness, 1));

        let (ids, problems) = harness.service.create_tasks(vec![wish]);

        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(ids.len(), 1);
        let records = harness.state.snapshot.load();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id, ids[0]);
        assert_eq!(records[0].status, TaskStatus::Draft);
    }

    #[test]
    fn converge_params_falls_back_and_reports_hints() {
        let harness = harness();
        let defaults = Defaults {
            model: "OLD".into(),
            resolution: "4K".into(),
            ratio: Some("4:3".into()),
            duration: 30,
        };

        let (next, hints) = harness.service.converge_params("SEED_MINI", &defaults).unwrap();

        assert_eq!(next.model, "SEED_MINI");
        assert!(!hints.is_empty(), "换掉的每一项都要有提示");
        assert!(next.resolution != "4K");
    }

    #[test]
    fn converge_params_rejects_unknown_model() {
        let harness = harness();
        let defaults = Defaults {
            model: "OLD".into(),
            resolution: "4K".into(),
            ratio: None,
            duration: 30,
        };

        let error = harness
            .service
            .converge_params("NOT_A_MODEL", &defaults)
            .unwrap_err();

        assert_eq!(error.kind, ProblemKind::Invalid);
    }

    #[test]
    fn inspect_assets_reports_missing_file() {
        let harness = harness();
        let (specs, problems) = harness
            .service
            .inspect_assets(vec!["/definitely/not/here.png".into()]);

        assert!(specs.is_empty());
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].kind, ProblemKind::Storage);
    }

    fn post(service: &Service, endpoint: Endpoint, body: &str) -> LocalResponse {
        service.handle(LocalRequest {
            endpoint,
            body: body.as_bytes().to_vec(),
        })
    }

    const PNG: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

    fn image(harness: &Harness, name: &str) -> std::path::PathBuf {
        let path = harness._dir.path().join(name);
        fs::write(&path, PNG).unwrap();
        path
    }

    fn valid_body(harness: &Harness, count: usize) -> String {
        let tasks: Vec<Value> = (0..count)
            .map(|index| {
                let path = image(harness, &format!("a{index}.png"));
                json!({
                    "prompt": format!("第 {index} 条"),
                    "model": "SEED_MINI",
                    "resolution": "720P",
                    "duration": 5,
                    "images": [path.to_string_lossy()],
                })
            })
            .collect();
        json!({ "tasks": tasks }).to_string()
    }

    #[test]
    fn drafts_writes_in_order_and_returns_ids() {
        let harness = harness();
        let response = post(&harness.service, Endpoint::Drafts, &valid_body(&harness, 2));

        assert_eq!(response.status, 200);
        let value: Value = serde_json::from_str(&response.body).unwrap();
        let ids = value["ids"].as_array().unwrap();
        assert_eq!(ids.len(), 2);
        let records = harness.state.snapshot.load();
        assert_eq!(records.len(), 2);
        assert_eq!(ids[0], records[0].id);
        assert_eq!(ids[1], records[1].id);
    }

    #[test]
    fn catalog_missing_is_retryable_500() {
        let dir = TempDir::new("service-catalog-missing");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        let clock = Arc::new(FakeClock::new(1_000, 0));
        let codes = codes();
        // 不 refresh：目录缓存为 None，等同于「ready=true 但目录还没刷新好」。
        let catalog = Arc::new(CatalogStore::new(
            dir.path(),
            Arc::new(CatalogFetch(catalog_body())),
            clock,
            &codes,
        ));
        let boot = crate::app::startup::boot_at(dir.path()).unwrap();
        let state = Arc::clone(&boot.state);
        let runner = Runner::new(
            Arc::clone(&state),
            Arc::clone(&catalog),
            Arc::new(NoTransport),
            Arc::new(NoMemory),
            dir.path().to_path_buf(),
        );
        let service = Service::new(
            Arc::clone(&state),
            catalog,
            runner,
            dir.path().to_path_buf(),
            Arc::new(AtomicBool::new(true)),
            NetStatus::new(),
        );

        for endpoint in [Endpoint::Drafts, Endpoint::Tasks] {
            let response = post(&service, endpoint, "{}");
            assert_eq!(response.status, 500);
            let value: Value = serde_json::from_str(&response.body).unwrap();
            assert_eq!(value["problems"][0]["detail"], "catalog_missing");
            assert_eq!(value["problems"][0]["retryable"], true);
        }
    }

    #[test]
    fn one_bad_task_rejects_whole_batch() {
        let harness = harness();
        let good = valid_body(&harness, 1);
        let mut value: Value = serde_json::from_str(&good).unwrap();
        value["tasks"].as_array_mut().unwrap().push(json!({
            "prompt": "坏的那条",
            "model": "SEED_MINI",
            "resolution": "720P",
            "duration": 5,
            "images": [harness._dir.path().join("missing.png").to_string_lossy()],
        }));

        let response = post(&harness.service, Endpoint::Drafts, &value.to_string());

        assert_eq!(response.status, 400);
        assert!(response.body.contains("第 2 条"));
        assert_eq!(harness.state.snapshot.load().len(), 0);
    }

    #[test]
    fn tasks_preflight_failure_writes_nothing() {
        let harness = harness();
        let mut value: Value = serde_json::from_str(&valid_body(&harness, 1)).unwrap();
        value["tasks"][0]["images"] =
            json!([harness._dir.path().join("missing.png").to_string_lossy()]);

        let response = post(&harness.service, Endpoint::Tasks, &value.to_string());

        assert_eq!(response.status, 400);
        assert_eq!(harness.state.snapshot.load().len(), 0);
    }

    #[test]
    fn tasks_price_missing_after_prepare_writes_nothing() {
        let harness = harness();
        let path = image(&harness, "price.png");
        let body = json!({
            "tasks": [{
                "prompt": "缺价",
                "model": "NO_PRICE",
                "resolution": "720P",
                "duration": 5,
                "images": [path.to_string_lossy()],
            }]
        })
        .to_string();

        let response = post(&harness.service, Endpoint::Tasks, &body);

        assert_eq!(response.status, 400);
        assert!(response.body.contains("价格"), "实际: {}", response.body);
        assert_eq!(harness.state.snapshot.load().len(), 0);
    }

    #[test]
    fn tasks_returns_batch_and_moves_drafts_to_pending() {
        let harness = harness();
        let response = post(&harness.service, Endpoint::Tasks, &valid_body(&harness, 2));

        assert_eq!(response.status, 200);
        let value: Value = serde_json::from_str(&response.body).unwrap();
        assert!(value["batchId"].as_str().unwrap().len() == 8);
        assert_eq!(value["accepted"], 2);
        assert_eq!(value["ids"].as_array().unwrap().len(), 2);
        assert!(value["receivedAt"].is_number());

        let records = harness.state.snapshot.load();
        assert!(
            records
                .iter()
                .all(|record| record.status == crate::domain::status::TaskStatus::Pending)
        );
        assert!(
            records
                .iter()
                .all(|record| record.batch_id.as_deref() == value["batchId"].as_str())
        );
    }

    #[test]
    fn missing_model_is_400_without_write() {
        let harness = harness();
        let path = image(&harness, "a.png");
        let body = json!({
            "tasks": [{
                "prompt": "一",
                "resolution": "720P",
                "duration": 5,
                "images": [path.to_string_lossy()],
            }]
        })
        .to_string();

        let response = post(&harness.service, Endpoint::Drafts, &body);

        assert_eq!(response.status, 400);
        assert!(response.body.contains("model"));
        assert_eq!(harness.state.snapshot.load().len(), 0);
    }

    #[test]
    fn partial_write_is_500_with_written_ids() {
        let harness = harness();
        let body = valid_body(&harness, 2);

        set_fail_mode(FailMode::FailAfterWrites(1));
        let response = post(&harness.service, Endpoint::Drafts, &body);
        clear_fail_mode();

        assert_eq!(response.status, 500);
        assert!(response.body.contains("已写 id"), "实际: {}", response.body);
        assert_eq!(harness.state.snapshot.load().len(), 1);
    }

    fn draft_without_images(harness: &Harness) -> String {
        harness
            .state
            .create_draft(DraftInput {
                prompt: "镜头推进".into(),
                model: "SEED_MINI".into(),
                resolution: "720P".into(),
                ratio: Some("9:16".into()),
                duration: 5,
                voice: false,
                images: Vec::new(),
                snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
            })
            .unwrap()
            .id
    }

    fn advance(harness: &Harness, id: &str, to: TaskStatus) {
        let steps: &[TaskStatus] = match to {
            TaskStatus::Pending => &[TaskStatus::Pending],
            TaskStatus::Submitting => &[TaskStatus::Pending, TaskStatus::Submitting],
            other => panic!("测试只推进到 Pending / Submitting，接到 {other:?}"),
        };
        let mut from = TaskStatus::Draft;
        for next in steps {
            harness
                .state
                .patch(
                    id,
                    RecordPatch {
                        status: Some(*next),
                        expected_status: Some(from),
                        // 测试 helper 造干净基线时顺手清 seq；生产路径由认领负责清（plan §0.5.1）。
                        clear: if *next == TaskStatus::Pending {
                            vec![Clear::Seq]
                        } else {
                            Vec::new()
                        },
                        ..Default::default()
                    },
                )
                .unwrap()
                .expect("CAS 应命中");
            from = *next;
        }
    }

    fn record_file(harness: &Harness, id: &str) -> std::path::PathBuf {
        harness._dir.path().join("logs").join(format!("{id}.json"))
    }

    #[test]
    fn delete_draft_removes_record() {
        let harness = harness();
        let id = draft_without_images(&harness);

        assert!(harness.service.delete(&id).is_ok());

        assert_eq!(harness.state.snapshot.load().len(), 0);
        assert!(!record_file(&harness, &id).exists());
    }

    #[test]
    fn delete_refuses_holds_slot_record() {
        let harness = harness();
        let id = draft_without_images(&harness);
        advance(&harness, &id, TaskStatus::Submitting);
        let before = fs::read(record_file(&harness, &id)).unwrap();

        let problem = harness.service.delete(&id).unwrap_err();

        assert!(
            problem.message.contains("上游还在跑"),
            "实际: {}",
            problem.message
        );
        assert_eq!(problem.subject, Some(Subject::Task(id.clone())));
        assert_eq!(fs::read(record_file(&harness, &id)).unwrap(), before);
        assert_eq!(harness.state.snapshot.load().len(), 1);
    }

    #[test]
    fn invalid_json_is_400() {
        let harness = harness();
        let response = post(&harness.service, Endpoint::Drafts, "{not json");
        assert_eq!(response.status, 400);
        assert!(response.body.contains("problems"));
    }

    #[test]
    fn state_reads_same_snapshot_and_include_drafts() {
        let harness = harness();
        let state = post(
            &harness.service,
            Endpoint::State {
                include_drafts: false,
            },
            "",
        );
        assert_eq!(state.status, 200);
        let value: Value = serde_json::from_str(&state.body).unwrap();
        assert_eq!(value["counts"]["total"], 0);
        assert_eq!(value["counts"]["ready"], true);
    }

    #[test]
    fn tasks_without_catalog_price_is_rejected_before_write() {
        let harness = harness();
        // 目录里没有 1080P：预检失败，一条记录都不写。
        let body = r#"{"tasks":[{"prompt":"一","model":"SEED_MINI","resolution":"1080P","duration":5,"images":["D:/a.png"]}]}"#;
        let response = post(&harness.service, Endpoint::Tasks, body);
        assert_eq!(response.status, 400);
        assert_eq!(harness.state.snapshot.load().len(), 0);
    }
}
