//! 唯一对外业务入口：HTTP 与 P4 命令共用这套编排。
//!
//! 只做「解析 → prepare → preflight → 写 → 发布 / 读投影」；校验、算价、命名都复用已有模块。
//! `Service` 不改已有记录，状态迁移只由 Runner 与恢复流程做。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::adapters::http::NetStatus;
use crate::adapters::local_http::{Endpoint, Handler, LocalRequest, LocalResponse};
use crate::adapters::transfer::{ImportLimits, ReadError};
use crate::adapters::root::{resolve_output, thumbs as thumbs_dir};
use crate::app::catalog::CatalogStore;
use crate::app::enqueue::prepare;
use crate::app::library::{self, LibraryKind};
use crate::app::presets::{self, PresetDraft, PresetStore};
use crate::app::thumbs;
use crate::app::preflight::preflight;
use crate::app::records::{AppState, BulkWriteError, Clear, DraftInput, RecordPatch};
use crate::app::runner::Runner;
use crate::app::view;
use crate::domain::catalog::{Catalog, Model, ModelEntry};
use crate::domain::config::Defaults;
use crate::domain::problem::{Problem, ProblemKind, Subject};
use crate::domain::record::{TaskRecord, TaskSnapshot};
use crate::domain::spec::{MediaKind, Source, Spec};
use crate::domain::status::{TaskStatus, row};
use crate::domain::transfer::{Format, MAX_IMPORT_BYTES, MAX_IMPORT_LINES, Params};
use crate::domain::validate::{Plan, Ratio, Wish, canonical_ratio, collect};

/// 批量改参数的输入：`None` = 这一项不动（不写默认值）。
#[derive(Debug, Clone, Default)]
pub struct DraftParams {
    pub model: Option<String>,
    pub resolution: Option<String>,
    pub ratio: Option<String>,
    pub duration: Option<u32>,
    pub voice: Option<bool>,
}

pub struct Service {
    state: Arc<AppState>,
    catalog: Arc<CatalogStore>,
    runner: Arc<Runner>,
    root: PathBuf,
    ready: Arc<AtomicBool>,
    net: Arc<NetStatus>,
    /// 上次异常退出的两个数；正常启动为 `None`。
    abnormal_exit: Option<crate::app::startup::AbnormalExit>,
    /// 本机脚本接口状态：`(running, 未运行的原因)`，会话态、不落盘。
    /// 启动时由 `startup::finish` 写一次；界面据此提示「脚本接口没起来」。
    local_http: Mutex<(bool, String)>,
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
        abnormal_exit: Option<crate::app::startup::AbnormalExit>,
    ) -> Arc<Self> {
        Arc::new(Self {
            state,
            catalog,
            runner,
            root,
            ready,
            net,
            abnormal_exit,
            local_http: Mutex::new((false, "未启动".to_string())),
        })
    }

    /// 保存 key：写 `data/.env` 后立刻刷目录；无效 key 把刷新失败原样返回（PRD §16 一）。
    pub fn set_api_key(&self, key: &str) -> Result<(), Vec<Problem>> {
        let now = self.now();
        let key = key.trim();
        if key.is_empty() {
            return Err(vec![Problem::missing_at(now, "apiKey", "API Key 不能为空")]);
        }
        if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(vec![Problem::invalid_field_at(
                now,
                "apiKey",
                "API Key 不能包含空白或控制字符",
                Vec::new(),
            )]);
        }
        crate::adapters::http::write_api_key(&self.root, key).map_err(|error| {
            vec![Problem::storage_at(
                now,
                "写入 data/.env 失败",
                Some(error.to_string()),
            )]
        })?;
        self.refresh_catalog()
    }

    /// 手动重拉目录：与启动同一条 `CatalogStore::refresh`，只是 force。
    pub fn refresh_catalog(&self) -> Result<(), Vec<Problem>> {
        self.catalog.refresh(true, &self.state.log)
    }

    /// 认证暂停后的「继续」；状态机与事件都在 `Runner`。
    pub fn resume_queue(&self) {
        self.runner.resume();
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
        match price_input(&input, &catalog, now) {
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

        let need_bytes: u64 = inputs
            .iter()
            .flat_map(|input| input.images.iter())
            .filter_map(|spec| spec.size_at_admit)
            .sum();
        match self.state.create_drafts(inputs) {
            Ok(records) => {
                let mut warnings = Vec::new();
                if let Some(free) = crate::adapters::fs::free_bytes(&self.output_dir()) {
                    if needs_disk_warning(free, need_bytes) {
                        warnings.push(Problem::storage_at(
                            now,
                            format!(
                                "输出盘只剩 {}，这一批可能存不下；已照常入队，下载失败时先看空间",
                                human_bytes(free)
                            ),
                            None,
                        ));
                    }
                }
                let ids = records.into_iter().map(|record| record.id).collect();
                (ids, warnings)
            }
            Err(error) => {
                let ids = error.written.into_iter().map(|record| record.id).collect();
                (ids, vec![error.problem])
            }
        }
    }

    /// GUI 全量投影：`get_state` 的唯一产出（plan §6.1）。
    ///
    /// `tasks` 按快照倒序给看板（新发布在前，含 draft 供外层过滤）；`drafts` 另按 `seq` 升序给发布顺序。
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
        for record in records.iter().rev() {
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
        let local_http = {
            let state = self
                .local_http
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let (running, reason) = (state.0, state.1.clone());
            json!({
                "running": running,
                "problem": if running { Value::Null } else { Value::from(reason) },
            })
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
            "config": config_view(&config),
            "hasApiKey": crate::adapters::http::has_api_key(&self.root),
            "paused": paused,
            "abnormalExit": match &self.abnormal_exit {
                Some(value) => serde_json::to_value(value).unwrap_or(Value::Null),
                None => Value::Null,
            },
            "localHttp": local_http,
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
    /// 删除资格只看状态：占并发位的 `submitting/running/timeout` 一律拒绝，一个字节都不写。
    ///
    /// 判定走 `view::actions`（plan §0.13），只读单字段，不在命令里组合条件。
    pub fn delete(&self, id: &str) -> Result<(), Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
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

    /// 批量删除：占槽条目进 `skipped`，不算失败；真存储错误整批返回 `Problem`（plan §5.1）。
    pub fn delete_tasks(&self, ids: &[String]) -> Result<(Vec<String>, Vec<String>), Problem> {
        let now = self.now();
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        let mut deleted = Vec::new();
        let mut skipped = Vec::new();

        for id in ids {
            let record = self.state.load_one(id)?;
            if !view::actions(&record, &output_dir, now)?.can_delete {
                skipped.push(id.clone());
                continue;
            }
            self.state.delete(id)?;
            deleted.push(id.clone());
        }

        Ok((deleted, skipped))
    }

    /// 修改一条待发：与入队共用 `prepare`，改在原位、不新增记录（PRD §7）。
    ///
    /// 入队时的 `TaskSnapshot` 不动（PRD §16 四：已在待发的按入队时的值跑）。
    /// `Ok((None, problems))` = 输入校验没过、一个字节没写；资格拒绝走 `Err`。
    pub fn update_draft(
        &self,
        id: &str,
        wish: Wish,
    ) -> Result<(Option<String>, Vec<Problem>), Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if !view::actions(&record, &output_dir, now)?.can_edit {
            return Err(draft_only(now, &record, "编辑"));
        }
        let catalog = self
            .catalog()
            .ok_or_else(|| catalog_problem(now, "目录不可用，不能修改待发"))?;
        let input = match prepare(&self.state, wish, &catalog) {
            Ok(input) => input,
            Err(problems) => return Ok((None, problems)),
        };
        let patch = RecordPatch {
            expected_status: Some(TaskStatus::Draft),
            prompt: Some(input.prompt),
            model: Some(input.model),
            resolution: Some(input.resolution),
            ratio: input.ratio,
            duration: Some(input.duration),
            voice: Some(input.voice),
            images: Some(input.images),
            ..Default::default()
        };
        match self.state.patch(id, patch) {
            Ok(Some(record)) => Ok((Some(record.id), Vec::new())),
            Ok(None) => Err(not_draft_anymore(now, id)),
            Err(problem) => Err(problem),
        }
    }

    /// 复制一条待发：资格只看 `actions`，位置与 seq 由 `AppState::copy_draft` 负责。
    pub fn copy_draft(&self, id: &str) -> Result<String, Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if !view::actions(&record, &output_dir, now)?.can_edit {
            return Err(draft_only(now, &record, "复制"));
        }
        Ok(self.state.copy_draft(id)?.id)
    }

    /// 重排待发：先按 `actions` 复核每条都能编辑，集合校验仍由 `AppState` 做。
    pub fn reorder_drafts(&self, ids: &[String]) -> Result<(), Problem> {
        let now = self.now();
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        let records = self.state.snapshot.load();
        let by_id: HashMap<&str, &Arc<crate::domain::record::TaskRecord>> = records
            .iter()
            .map(|record| (record.id.as_str(), record))
            .collect();
        for id in ids {
            let Some(record) = by_id.get(id.as_str()).copied() else {
                return Err(Problem::not_found_at(now, format!("任务 {id} 不存在")));
            };
            if !view::actions(record.as_ref(), &output_dir, now)?.can_edit {
                return Err(draft_only(now, record.as_ref(), "排序"));
            }
        }
        self.state.reorder_drafts(ids)
    }

    /// 批量改参数：逐条按 draft 校验并 patch；非 draft 或参数不合法进 `problems`，不自动改。
    pub fn apply_draft_params(
        &self,
        ids: &[String],
        params: &DraftParams,
    ) -> (Vec<String>, Vec<Problem>) {
        let now = self.now();
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        let Some(catalog) = self.catalog() else {
            return (Vec::new(), vec![catalog_problem(now, "目录不可用，不能改参数")]);
        };
        let mut updated = Vec::new();
        let mut problems = Vec::new();

        for id in ids {
            let record = match self.state.load_one(id) {
                Ok(record) => record,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            let actions = match view::actions(&record, &output_dir, now) {
                Ok(actions) => actions,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            if !actions.can_edit {
                problems.push(draft_only(now, &record, "改参数"));
                continue;
            }

            let model_code = params
                .model
                .clone()
                .unwrap_or_else(|| record.model.clone())
                .to_uppercase();
            let Some(model) = find_model(&catalog, &model_code) else {
                problems.push(with_task(
                    Problem::invalid_at(now, format!("模型 {model_code} 不在目录里")),
                    id,
                ));
                continue;
            };

            let resolution = params
                .resolution
                .clone()
                .unwrap_or_else(|| record.resolution.clone());
            let ratio = params.ratio.clone().or_else(|| record.ratio.clone());
            let duration = params.duration.unwrap_or(record.duration);
            let voice = params.voice.unwrap_or(record.voice);
            // 校验用领域同一套 `collect`：不在这里另写「哪些值合法」。
            let wish = Wish {
                images: record.images.clone(),
                model: Some(model_code.clone()),
                resolution: Some(resolution.clone()),
                ratio: ratio.clone().map(Ratio::Value).unwrap_or(Ratio::NotChosen),
                duration: Some(duration),
                prompt: Some(record.prompt.clone()),
                voice: Some(voice),
            };
            let mut found = collect(&model, &wish, now);
            if !found.is_empty() {
                for problem in &mut found {
                    problem.subject = Some(Subject::Task(id.clone()));
                }
                problems.append(&mut found);
                continue;
            }

            let patch = RecordPatch {
                expected_status: Some(TaskStatus::Draft),
                model: (model_code != record.model).then(|| model_code.clone()),
                resolution: (resolution != record.resolution).then(|| resolution.clone()),
                ratio: match (&ratio, record.ratio.as_ref()) {
                    (Some(next), Some(current)) if next != current => Some(next.clone()),
                    (Some(next), None) => Some(next.clone()),
                    _ => None,
                },
                duration: (duration != record.duration).then_some(duration),
                voice: (voice != record.voice).then_some(voice),
                ..Default::default()
            };
            if patch.model.is_none()
                && patch.resolution.is_none()
                && patch.ratio.is_none()
                && patch.duration.is_none()
                && patch.voice.is_none()
            {
                continue;
            }

            match self.state.patch(id, patch) {
                Ok(Some(_)) => updated.push(id.clone()),
                Ok(None) => problems.push(not_draft_anymore(now, id)),
                Err(problem) => problems.push(problem),
            }
        }

        (updated, problems)
    }

    /// 发布预估：与发布走同一个 `preflight`，算不出价 / 素材不在都整批拒。
    pub fn quote_publish(&self, ids: &[String]) -> Result<(Option<u32>, Vec<Problem>), Problem> {
        let now = self.now();
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        let catalog = self
            .catalog()
            .ok_or_else(|| catalog_problem(now, "目录不可用，算不出发布预估"))?;
        let records = self.draft_records(ids, &output_dir, now)?;
        if records.is_empty() {
            return Err(Problem::invalid_at(now, "发布列表为空"));
        }

        // 价与闸门都只在 `preflight` 里算一次：预估和发布不会给出两个数。
        let inputs = self.publish_inputs(&records, now);
        match preflight(
            &inputs,
            &catalog,
            &output_dir,
            Subject::DraftOrder(0),
            now,
        ) {
            Ok(total) => Ok((Some(total), Vec::new())),
            Err(problems) => Ok((None, problems)),
        }
    }

    /// 发布：资格与预估都由本层复核，迁移与进度由 `Runner::publish` 在后台做。
    ///
    /// 失败保留 `Vec<Problem>` 到命令边界：每条原因有自己的 `subject`，不在这里合成一条。
    pub fn publish_drafts(&self, ids: &[String]) -> Result<String, Vec<Problem>> {
        let now = self.now();
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        let Some(catalog) = self.catalog() else {
            return Err(vec![catalog_problem(now, "目录不可用，不能发布")]);
        };
        let records = self
            .draft_records(ids, &output_dir, now)
            .map_err(|problem| vec![problem])?;
        if records.is_empty() {
            return Err(vec![Problem::invalid_at(now, "发布列表为空")]);
        }

        let inputs = self.publish_inputs(&records, now);
        preflight(
            &inputs,
            &catalog,
            &output_dir,
            Subject::DraftOrder(0),
            now,
        )?;

        self.runner.publish(ids.to_vec())
    }

    /// 重试 = 同一条记录回 `pending`（plan §0.4）；`can_retry` 为假一律拒绝，不写一个字节。
    pub fn retry_task(&self, id: &str) -> Result<(), Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if !view::actions(&record, &output_dir, now)?.can_retry {
            return Err(not_allowed(now, &record, "重试"));
        }
        let patch = RecordPatch {
            status: Some(TaskStatus::Pending),
            expected_status: Some(record.status),
            clear: vec![Clear::TaskId, Clear::Seq, Clear::Error],
            attempt_count: Some(0),
            upload_attempts: Some(0),
            download_attempts: Some(0),
            timeout_count: Some(0),
            gone_count: Some(0),
            busy_retries: Some(0),
            ready_at: Some(now),
            ..Default::default()
        };
        match self.state.patch(id, patch) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(state_changed(now, id)),
            Err(problem) => Err(problem),
        }
    }

    /// 手动下载：资格复核在 `Service`，落盘与「成功才写」在 `Runner::download_now`。
    pub fn download_task(&self, id: &str) -> Result<(), Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if !view::actions(&record, &output_dir, now)?.can_download {
            return Err(not_allowed(now, &record, "下载"));
        }
        self.runner.download_now(id)
    }

    /// 「打开文件夹」要的绝对路径：第一条实际存在的产物。
    pub fn reveal_target(&self, id: &str) -> Result<PathBuf, Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        for file in &record.files {
            if let Some(path) = view::present_path(file, &output_dir, now)? {
                return Ok(path);
            }
        }
        Err(with_task(
            Problem::not_found_at(now, "这条没有可打开的产物"),
            id,
        ))
    }

    /// 「打开输出目录」要的绝对路径。
    pub fn output_dir(&self) -> PathBuf {
        resolve_output(&self.root, &self.state.config.get().output_dir)
    }

    /// 启动时写一次本机接口状态；运行中不再变化。
    pub fn set_local_http(&self, running: bool, reason: String) {
        let mut state = self
            .local_http
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *state = (running, reason);
    }

    /// 「打开日志目录」要的绝对路径；日志文件名固定 `run.log`，由 `startup::prepare` 打开。
    pub fn log_dir(&self) -> PathBuf {
        crate::adapters::root::logs(&self.root)
    }

    /// 诊断文本：贴进聊天就能开始排查（plan 12 §0.3）。
    ///
    /// - 派生文本，不落盘；每次现拼。
    /// - 单项读不到写 `未知`/`0`，整条不失败。
    /// - 完整 key、配置文件原文、日志内容一律不出现。
    pub fn diagnostics(&self) -> String {
        let now = self.now();
        let records = self.state.snapshot.load();
        let ready = self.ready.load(Ordering::SeqCst);
        let counts = view::counts(records.as_slice(), false, ready);

        let key = crate::adapters::http::masked_api_key(&self.root)
            .map(|masked| format!("{masked}（已配置）"))
            .unwrap_or_else(|| "未配置".to_string());

        let (models, cache) = match self.catalog.snapshot().catalog {
            Some(catalog) => {
                let available = catalog
                    .entries
                    .iter()
                    .filter(|entry| matches!(entry, ModelEntry::Available(_)))
                    .count();
                let minutes = now.saturating_sub(catalog.fetched_at) / 60_000;
                (available, format!("缓存 {minutes} 分钟前"))
            }
            None => (0, "无缓存".to_string()),
        };

        let log_path = self.log_dir().join("run.log");
        let size = std::fs::metadata(crate::adapters::fs::long_path(&log_path))
            .map(|meta| meta.len())
            .unwrap_or(0);

        format!(
            "link-video {version} · {os} · 运行 {uptime}\n\
             API Key: {key}\n\
             模型目录: {models} 个可用，{cache}\n\
             \n\
             队列: {total} 条 · {running} 在跑 · {queued} 排队 · {finished} 已结束\n\
             \n\
             最近 5 条错误:\n{errors}\n\
             \n\
             日志: {log}（{size}）",
            version = env!("CARGO_PKG_VERSION"),
            os = crate::adapters::host::os_summary(),
            uptime = uptime_text(),
            key = key,
            models = models,
            cache = cache,
            total = counts["total"].as_u64().unwrap_or(0),
            running = counts["running"].as_u64().unwrap_or(0),
            queued = counts["queued"].as_u64().unwrap_or(0),
            finished = counts["finished"].as_u64().unwrap_or(0),
            errors = recent_errors(records.as_slice()),
            log = log_path.display(),
            size = human_bytes(size),
        )
    }

    /// 发布的两条路径共用：每个 id 都必须是待发，否则整批拒绝。
    fn draft_records(
        &self,
        ids: &[String],
        output_dir: &Path,
        now: u64,
    ) -> Result<Vec<TaskRecord>, Problem> {
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            let record = self.state.load_one(id)?;
            if !view::actions(&record, output_dir, now)?.can_edit {
                return Err(draft_only(now, &record, "发布"));
            }
            records.push(record);
        }
        Ok(records)
    }

    /// 记录 → `preflight` 的输入；快照只是占位，`preflight` 不读它。
    fn publish_inputs(&self, records: &[TaskRecord], now: u64) -> Vec<DraftInput> {
        let config = self.state.config.get();
        records
            .iter()
            .map(|record| DraftInput {
                prompt: record.prompt.clone(),
                model: record.model.clone(),
                resolution: record.resolution.clone(),
                ratio: record.ratio.clone(),
                duration: record.duration,
                voice: record.voice,
                images: record.images.clone(),
                snapshot: record
                    .snapshot
                    .clone()
                    .unwrap_or_else(|| TaskSnapshot::from(&config, now)),
            })
            .collect()
    }
}

/// 动作资格不足的单一形状：说清当前状态 + 哪个动作，带 task 主体。
fn not_allowed(now: u64, record: &TaskRecord, verb: &str) -> Problem {
    with_task(
        Problem::invalid_at(
            now,
            format!("当前是「{}」，不能{verb}", row(record.status).label),
        ),
        &record.id,
    )
}

/// `UiState.config` 的唯一形状：`get_state` 与 `update_settings` 共用一份。
fn config_view(config: &crate::domain::config::Config) -> Value {
    json!({
        "defaults": {
            "model": config.defaults.model,
            "resolution": config.defaults.resolution,
            "ratio": config.defaults.ratio,
            "duration": config.defaults.duration,
        },
        "outputDir": config.output_dir,
        "dateSubdir": config.date_subdir,
        "nameFormat": config.name_format,
        "nameTemplate": config.name_template,
        "concurrency": config.concurrency,
        "maxAttempts": config.max_attempts,
        "notifyOnFinish": config.notify_on_finish,
        "clearEditorAfterQueue": config.clear_editor_after_queue,
        "confirmBeforePublish": config.confirm_before_publish,
        "confirmPresetOverwrite": config.confirm_preset_overwrite,
    })
}

/// `update_settings` 的改动集：只有 PRD 暴露的字段，缺省 = 这一项不动。
#[derive(Debug, Clone, Default)]
pub struct SettingsPatch {
    pub defaults: Option<Defaults>,
    pub output_dir: Option<String>,
    pub date_subdir: Option<bool>,
    pub name_format: Option<crate::domain::config::NameFormat>,
    pub name_template: Option<String>,
    pub concurrency: Option<usize>,
    pub max_attempts: Option<u32>,
    pub clear_editor_after_queue: Option<bool>,
    pub confirm_before_publish: Option<bool>,
    pub confirm_preset_overwrite: Option<bool>,
}

/// 素材库、预设、导入导出、设置、请求体预览。全部薄编排：
/// 文件由 `app::library` / `app::presets` / `app::thumbs` 动，这里只做顺序与错误映射。
impl Service {
    // ---------- 素材库 ----------

    /// 库清单：目录里所有文件，`kind` / `usable` 由后端算。
    pub fn list_library(&self) -> Result<Vec<Value>, Problem> {
        let now = self.now();
        let dir = library::ensure_dir(&self.root);
        let entries = library::scan(&dir).map_err(|error| {
            Problem::storage_at(
                now,
                format!("素材库读不出来：{}", dir.display()),
                Some(error.to_string()),
            )
        })?;

        Ok(entries
            .into_iter()
            .map(|entry| {
                let kind = LibraryKind::of(&entry.name);
                json!({
                    "name": entry.name,
                    "absPath": dir.join(&entry.name).to_string_lossy(),
                    "bytes": entry.bytes,
                    "modifiedAt": entry.modified_at,
                    "kind": kind.wire(),
                    "usable": kind.usable(),
                })
            })
            .collect())
    }

    /// 批量缩略图：超过 200 整批拒绝（不静默截断）。
    pub fn library_thumbs(&self, names: &[String]) -> Result<Vec<(String, Option<PathBuf>)>, Problem> {
        if names.len() > crate::app::thumbs::MAX_BATCH {
            return Err(Problem::invalid_at(
                self.now(),
                format!("一次最多取 {} 个缩略图", crate::app::thumbs::MAX_BATCH),
            ));
        }
        Ok(thumbs::thumbs_for(&self.root, names, self.now()))
    }

    /// 手动加库：先 `admit::inspect` 再复制，只收图片。
    pub fn add_to_library(&self, paths: Vec<String>) -> (Vec<Spec>, Vec<Problem>) {
        let now = self.now();
        let dir = library::ensure_dir(&self.root);
        library::add(&dir, &paths, now)
    }

    pub fn delete_library_item(&self, name: &str) -> Result<(), Problem> {
        let now = self.now();
        library::remove(&library::ensure_dir(&self.root), name, now)
    }

    /// 从任务卡存进素材库：归档产物（`Done` 时是 mp4），不是引用。
    pub fn save_task_to_library(&self, id: &str) -> Result<(String, LibraryKind), Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if !view::actions(&record, &output_dir, now)?.can_save_to_library {
            return Err(not_allowed(now, &record, "存进素材库"));
        }
        let mut source = None;
        for file in &record.files {
            if let Some(path) = view::present_path(file, &output_dir, now)? {
                source = Some(path);
                break;
            }
        }
        let source = source
            .ok_or_else(|| with_task(Problem::not_found_at(now, "产物文件不在了"), id))?;

        let dir = library::ensure_dir(&self.root);
        let name = library::copy_into(&dir, &source, now).map_err(|problem| with_task(problem, id))?;
        let kind = LibraryKind::of(&name);
        Ok((name, kind))
    }

    pub fn clear_thumb_cache(&self) -> Result<(usize, u64), Problem> {
        let now = self.now();
        let dir = thumbs_dir(&self.root);
        crate::adapters::thumbs::clear(&dir).map_err(|error| {
            Problem::storage_at(now, "清空缩略图缓存失败", Some(error.to_string()))
        })
    }

    // ---------- 预设 ----------

    pub fn list_presets(&self) -> Value {
        let now = self.now();
        let store = PresetStore::new(&self.root);
        let loaded = store.load(now);

        let presets: Vec<Value> = loaded
            .presets
            .iter()
            .map(|preset| {
                let images: Vec<Value> = preset
                    .assets
                    .iter()
                    .map(|asset| {
                        let path = store.asset_path(asset);
                        json!({
                            "file": asset.file,
                            "present": path.is_file(),
                            // 卡片缩略图直接用它：不再另生成一份缩略图来「猜」是哪张。
                            "absPath": path.to_string_lossy(),
                        })
                    })
                    .collect();
                let missing = preset
                    .assets
                    .iter()
                    .filter(|asset| !store.asset_path(asset).is_file())
                    .count();
                json!({
                    "id": preset.id,
                    "name": preset.name,
                    "displayName": presets::display_name(preset.name.as_deref(), &preset.text),
                    "text": preset.text,
                    "images": images,
                    "missing": missing,
                })
            })
            .collect();

        let bad: Vec<Value> = loaded
            .bad
            .iter()
            .map(|entry| json!({ "index": entry.index, "reason": entry.reason }))
            .collect();

        json!({
            "presets": presets,
            "bad": bad,
            "brokenBackup": loaded.broken_backup,
            "notice": presets::bad_notice(&loaded.bad),
        })
    }

    pub fn save_preset(
        &self,
        draft: PresetDraft,
    ) -> Result<presets::Preset, Vec<Problem>> {
        let now = self.now();
        PresetStore::new(&self.root).save(draft, now)
    }

    pub fn delete_preset(&self, id: &str) -> Result<(), Problem> {
        let now = self.now();
        PresetStore::new(&self.root).delete(id, now)
    }

    /// 套用预设：正文照给，缺素材跳过并报（不整条拒绝）。
    pub fn apply_preset(&self, id: &str) -> Result<(String, Vec<Spec>, Vec<String>, String), Problem> {
        let now = self.now();
        let store = PresetStore::new(&self.root);
        let preset = store
            .load(now)
            .presets
            .into_iter()
            .find(|preset| preset.id == id)
            .ok_or_else(|| Problem::not_found_at(now, format!("没有预设 {id}")))?;
        let (specs, missing) = store.apply(&preset, now);
        let message = presets::missing_message(&missing);
        Ok((preset.text, specs, missing, message))
    }

    // ---------- 导入导出 ----------

    /// 导入：读文件 → 解析 → 走 `create_tasks`（= `prepare` + `create_drafts`）。
    ///
    /// 任何一道闸不过就一条都不写；`ids` 为空表示整份被拒。
    pub fn import_drafts(
        &self,
        path: &str,
        params: Params,
    ) -> Result<(Vec<String>, Format, Vec<Problem>), Problem> {
        let now = self.now();
        let path = PathBuf::from(path);
        let limits = ImportLimits {
            max_bytes: MAX_IMPORT_BYTES,
            max_lines: MAX_IMPORT_LINES,
        };
        let lines = crate::adapters::transfer::read_lines(&path, &limits).map_err(|error| {
            match error {
                ReadError::Storage { message, detail } => {
                    Problem::storage_at(now, message, Some(detail))
                }
                ReadError::TooLarge { message } => Problem {
                    kind: ProblemKind::TooLarge,
                    ..Problem::invalid_at(now, message)
                },
            }
        })?;
        let base = path
            .parent()
            .map(|parent| parent.to_path_buf())
            .unwrap_or_else(|| self.root.clone());

        let (wishes, format) = match crate::domain::transfer::parse_jsonl(&lines, &base, &params, now) {
            Ok(parsed) => parsed,
            Err(problems) => return Ok((Vec::new(), Format::Tasks, problems)),
        };
        let (ids, problems) = self.create_tasks(wishes);
        Ok((ids, format, problems))
    }

    /// 导出：完整任务或提示词清单，写到用户选的路径。
    pub fn export_drafts(
        &self,
        ids: &[String],
        path: &str,
        format: Format,
    ) -> Result<usize, Problem> {
        let now = self.now();
        if ids.is_empty() {
            return Err(Problem::invalid_at(now, "没有可导出的条目"));
        }
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            records.push(self.state.load_one(id)?);
        }
        let text = crate::domain::transfer::format_jsonl(&records, format);
        crate::adapters::fs::write_atomic(Path::new(path), text.as_bytes()).map_err(|error| {
            Problem::storage_at(
                now,
                format!("写 {path} 失败"),
                Some(error.to_string()),
            )
        })?;
        Ok(records.len())
    }

    // ---------- 设置 ----------

    /// 配置写入：唯一写者仍是 `ConfigStore::save`；校验失败一字节不写。
    pub fn update_settings(&self, patch: SettingsPatch) -> Result<Value, Problem> {
        let now = self.now();
        let current = self.state.config.get();
        let mut next = (*current).clone();

        if let Some(defaults) = patch.defaults {
            next.defaults = defaults;
        }
        if let Some(output_dir) = patch.output_dir {
            let trimmed = output_dir.trim().to_string();
            if trimmed.is_empty() {
                return Err(Problem::invalid_at(now, "outputDir: 不能为空"));
            }
            if trimmed != next.output_dir {
                next.previous_output_dir = Some(next.output_dir.clone());
                next.output_dir = trimmed;
            }
        }
        if let Some(date_subdir) = patch.date_subdir {
            next.date_subdir = date_subdir;
        }
        if let Some(name_format) = patch.name_format {
            next.name_format = name_format;
        }
        if let Some(template) = patch.name_template {
            let trimmed = template.trim().to_string();
            next.name_template = if trimmed.is_empty() { None } else { Some(trimmed) };
        }
        if let Some(concurrency) = patch.concurrency {
            next.concurrency = concurrency;
        }
        if let Some(max_attempts) = patch.max_attempts {
            next.max_attempts = max_attempts;
        }
        if let Some(clear) = patch.clear_editor_after_queue {
            next.clear_editor_after_queue = clear;
        }
        if let Some(confirm) = patch.confirm_before_publish {
            next.confirm_before_publish = confirm;
        }
        if let Some(confirm) = patch.confirm_preset_overwrite {
            next.confirm_preset_overwrite = confirm;
        }

        self.state.config.save(next.clone())?;
        Ok(config_view(&next))
    }

    // ---------- 请求体预览 ----------

    /// 「查看将发出的请求体」：与提交共用 `create_body`；图片位置标未解析。
    pub fn preview_request(&self, id: &str) -> Result<(Value, Vec<String>), Problem> {
        let now = self.now();
        let record = self.state.load_one(id)?;
        let output_dir = resolve_output(&self.root, &self.state.config.get().output_dir);
        if !view::actions(&record, &output_dir, now)?.can_edit {
            return Err(not_allowed(now, &record, "查看将发出的请求体"));
        }

        let catalog = self
            .catalog()
            .ok_or_else(|| catalog_problem(now, "目录不可用，拼不出请求体"))?;
        let model = match catalog
            .entries
            .iter()
            .find(|entry| entry.code() == record.model.to_uppercase())
        {
            Some(ModelEntry::Available(model)) => model,
            _ => {
                return Err(with_task(
                    Problem::invalid_at(now, format!("模型 {} 不在目录里", record.model)),
                    id,
                ));
            }
        };

        let unresolved: Vec<String> = (0..record.images.len())
            .map(|index| format!("imageList, #{}", index + 1))
            .collect();
        let request = crate::adapters::http::CreateTaskRequest {
            api_code: model.api_code.clone(),
            prompt: record.prompt.clone(),
            resolution: record.resolution.clone(),
            ratio: canonical_ratio(model, record.ratio.as_deref()),
            duration: record.duration,
            voice: record.voice,
            image_urls: vec!["<提交时上传，替换为公网地址>".to_string(); record.images.len()],
        };
        Ok((crate::adapters::http::create_body(&request), unresolved))
    }

    // ---------- 先看示例 ----------

    /// 点一下做三件事：示例图进库、编辑区有内容、待发多一条。**不发布。**
    ///
    /// 复制幂等（同名已存在就复用），失败不回滚 —— 示例图留在库里没有坏处。
    pub fn load_example(&self, source: &Path) -> (Value, Vec<Problem>) {
        let now = self.now();
        let dir = library::ensure_dir(&self.root);
        let target = dir.join("example.png");
        if !target.is_file() {
            if let Err(error) = crate::adapters::fs::copy_file(source, &target) {
                return (
                    Value::Null,
                    vec![Problem::storage_at(
                        now,
                        "示例图复制失败",
                        Some(error.to_string()),
                    )],
                );
            }
        }

        let (spec, mut problems) = library::spec_for(&dir, "example.png", now);
        let Some(spec) = spec else {
            if problems.is_empty() {
                problems.push(Problem::invalid_at(now, "示例图读不出来"));
            }
            return (Value::Null, problems);
        };

        let config = self.state.config.get();
        let Some(catalog) = self.catalog() else {
            return (
                Value::Null,
                vec![catalog_problem(now, "目录不可用，不能加示例")],
            );
        };
        let wish = Wish {
            prompt: Some("镜头缓慢推进，人物转头看镜头，自然光".to_string()),
            model: Some(config.defaults.model.clone()),
            resolution: Some(config.defaults.resolution.clone()),
            ratio: config
                .defaults
                .ratio
                .clone()
                .map(Ratio::Value)
                .unwrap_or(Ratio::NotChosen),
            duration: Some(config.defaults.duration),
            voice: Some(false),
            images: vec![spec.clone()],
        };
        let input = match prepare(&self.state, wish, &catalog) {
            Ok(input) => input,
            Err(problems) => return (Value::Null, problems),
        };
        if let Err(problem) = self.state.create_draft(input) {
            return (Value::Null, vec![problem]);
        }

        (
            json!({
                "specs": vec![spec],
                "prompt": "镜头缓慢推进，人物转头看镜头，自然光",
                "defaults": {
                    "model": config.defaults.model,
                    "resolution": config.defaults.resolution,
                    "ratio": config.defaults.ratio,
                    "duration": config.defaults.duration,
                },
            }),
            Vec::new(),
        )
    }
}

/// CAS 落空（加载后状态刚变过）：提示刷新，不假装动作成功。
fn state_changed(now: u64, id: &str) -> Problem {
    with_task(
        Problem::invalid_at(now, "这条状态刚变过，刷新后再试"),
        id,
    )
}

/// 资格拒绝的单一形状：带 task 主体，命令层映射成 `AppError`。
fn draft_only(now: u64, record: &crate::domain::record::TaskRecord, verb: &str) -> Problem {
    let mut problem = Problem::invalid_at(
        now,
        format!("只有待发能{verb}，当前是「{}」", row(record.status).label),
    );
    problem.subject = Some(Subject::Task(record.id.clone()));
    problem
}

/// 给批量结果里的问题标上主体，界面才能定位到具体条目。
fn with_task(mut problem: Problem, id: &str) -> Problem {
    problem.subject = Some(Subject::Task(id.to_string()));
    problem
}

fn not_draft_anymore(now: u64, id: &str) -> Problem {
    with_task(
        Problem::invalid_at(now, "这条已经不是待发了（可能已被发布或删除）"),
        id,
    )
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
            Ok(input) => match price_input(&input, catalog, state.clock.wall_ms()) {
                Ok(_) => inputs.push(input),
                Err(mut found) => {
                    for problem in &mut found {
                        problem.subject = Some(Subject::RequestIndex(index));
                    }
                    problems.append(&mut found);
                }
            },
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

/// 单条入队输入的报价：模型解析 → `Plan` → `price()`。
/// 报价与入队共用这一条判据，算不出价在写盘前停住。
fn price_input(input: &DraftInput, catalog: &Catalog, now: u64) -> Result<u32, Vec<Problem>> {
    let Some(model) = find_model(catalog, &input.model) else {
        return Err(vec![Problem::not_found_at(
            now,
            format!("模型 {} 不在目录里", input.model),
        )]);
    };
    let plan = Plan {
        ratio: canonical_ratio(&model, input.ratio.as_deref()),
        model,
        resolution: input.resolution.clone(),
        duration: input.duration,
        prompt: input.prompt.clone(),
        voice: input.voice,
    };
    crate::domain::pricing::price(&plan, catalog, now)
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

/// 输出盘余量的提示线：输入总量 + 500 MB。只是提示，不拦入队（PRD §内存和缓存）。
const DISK_HEADROOM_BYTES: u64 = 500 * 1024 * 1024;

fn needs_disk_warning(free: u64, need: u64) -> bool {
    free < need.saturating_add(DISK_HEADROOM_BYTES)
}

/// 最近 5 条错误：按 `Problem.at` 倒序；一条都没有写 `无`。
fn recent_errors(records: &[Arc<TaskRecord>]) -> String {
    let mut errors: Vec<(&TaskRecord, &Problem)> = records
        .iter()
        .filter_map(|record| {
            record
                .error
                .as_ref()
                .map(|error| (record.as_ref(), error))
        })
        .collect();
    if errors.is_empty() {
        return "  无".to_string();
    }
    errors.sort_by_key(|(_, error)| std::cmp::Reverse(error.at));
    errors
        .iter()
        .take(5)
        .map(|(record, error)| {
            format!(
                "  {}  {}  {}（{}）",
                clock_text(error.at),
                short_code(&record.id),
                error.message,
                error.kind.wire()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 日志里的 8 位短码，与 `LogSink` 用的是同一段 id 前缀。
fn short_code(id: &str) -> String {
    id.chars().take(8).collect()
}

fn clock_text(at: u64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(at as i64)
        .single()
        .map(|time| time.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".to_string())
}

fn uptime_text() -> String {
    match crate::app::startup::uptime() {
        Some(elapsed) => {
            let total = elapsed.as_secs();
            format!("{} 小时 {} 分", total / 3600, (total % 3600) / 60)
        }
        None => "未知".to_string(),
    }
}

fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if size < KB * KB {
        format!("{:.1} KB", size / KB)
    } else {
        format!("{:.1} MB", size / (KB * KB))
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
    use crate::domain::record::{FileEntry, TaskSnapshot};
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

    fn locals() -> Vec<crate::domain::catalog::LocalModel> {
        use crate::domain::catalog::default_local_models;
        let mut models: Vec<crate::domain::catalog::LocalModel> = default_local_models()
            .models
            .into_iter()
            .filter(|model| model.code == "SEED_MINI")
            .collect();
        models.push(crate::domain::catalog::LocalModel {
            code: "NO_PRICE".into(),
            name: "No Price".into(),
            resolutions: vec!["720P".into(), "1080P".into()],
            ratios: vec!["9:16".into()],
            durations: vec![5],
            max_images: 9,
            has_voice: true,
        });
        models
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
        let local_models = locals();
        let catalog = Arc::new(CatalogStore::new(
            dir.path(),
            Arc::new(CatalogFetch(catalog_body())),
            clock.clone(),
            &local_models,
        ));
        catalog.refresh(true, &log).unwrap();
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
            None,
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
        let draft_ids: Vec<&str> = drafts.iter().map(|d| d["id"].as_str().unwrap()).collect();
        let task_ids: Vec<&str> = tasks.iter().map(|t| t["id"].as_str().unwrap()).collect();
        assert_eq!(task_ids, draft_ids.iter().rev().copied().collect::<Vec<_>>(), "任务新在前、待发仍按 seq");

        assert_eq!(state["counts"]["total"], 0, "counts 不含待发");
        assert_eq!(state["counts"]["finished"], 0);
        assert_eq!(state["counts"]["ready"], true);
        assert_eq!(state["publish"], Value::Null);
        assert_eq!(state["online"], true, "首个请求前按在线");
        assert_eq!(state["hasApiKey"], false);
        assert_eq!(state["abnormalExit"], Value::Null);
        assert_eq!(state["catalog"]["hasCatalog"], true);
        // 测试入口不启动本机 HTTP：界面要能说清「脚本接口没起来」。
        assert_eq!(state["localHttp"]["running"], false);
        assert!(
            state["localHttp"]["problem"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "未运行必须带原因：{}",
            state["localHttp"]
        );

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
    fn set_api_key_writes_and_flips_has_api_key() {
        let harness = harness();
        assert_eq!(harness.service.ui_state().unwrap()["hasApiKey"], false);

        harness.service.set_api_key("  sk-test  ").unwrap();

        assert_eq!(harness.service.ui_state().unwrap()["hasApiKey"], true);
        let text = fs::read_to_string(harness._dir.path().join("data/.env")).unwrap();
        assert!(
            text.contains("LINKFOX_API_KEY=sk-test"),
            "写前 trim: {text}"
        );
    }

    #[test]
    fn set_api_key_rejects_blank_without_writing() {
        let harness = harness();

        let problems = harness.service.set_api_key("   ").unwrap_err();

        assert!(
            problems
                .iter()
                .any(|problem| problem.field.as_deref() == Some("apiKey")),
            "{problems:?}"
        );
        assert!(!harness._dir.path().join("data/.env").exists());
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
        let local_models = locals();
        // 不 refresh：目录缓存为 None，等同于「ready=true 但目录还没刷新好」。
        let catalog = Arc::new(CatalogStore::new(
            dir.path(),
            Arc::new(CatalogFetch(catalog_body())),
            clock,
            &local_models,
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
            None,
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
    fn update_draft_rewrites_in_place() {
        let harness = harness();
        let id = draft_without_images(&harness);
        let mut wish = wish_from(&valid_body(&harness, 1));
        wish.prompt = Some("改过的提示词".into());

        let (saved, problems) = harness.service.update_draft(&id, wish).unwrap();

        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(saved.as_deref(), Some(id.as_str()));
        let record = harness.state.load_one(&id).unwrap();
        assert_eq!(record.prompt, "改过的提示词");
        assert_eq!(record.status, TaskStatus::Draft);
        assert_eq!(record.seq, Some(0), "修改不改顺序");
        assert_eq!(harness.state.snapshot.load().len(), 1, "修改不新增记录");
    }

    #[test]
    fn update_draft_keeps_enqueue_snapshot() {
        let harness = harness();
        let mut enqueued = TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000);
        enqueued.max_attempts = 7;
        let id = harness
            .state
            .create_draft(DraftInput {
                prompt: "镜头推进".into(),
                model: "SEED_MINI".into(),
                resolution: "720P".into(),
                ratio: Some("9:16".into()),
                duration: 5,
                voice: false,
                images: Vec::new(),
                snapshot: enqueued,
            })
            .unwrap()
            .id;

        let (_, problems) = harness
            .service
            .update_draft(&id, wish_from(&valid_body(&harness, 1)))
            .unwrap();

        assert!(problems.is_empty(), "{problems:?}");
        let record = harness.state.load_one(&id).unwrap();
        assert_eq!(
            record.snapshot.unwrap().max_attempts,
            7,
            "已在待发的按入队时的值跑（PRD §16 四）"
        );
    }

    #[test]
    fn update_draft_refuses_non_draft_without_writing() {
        let harness = harness();
        let id = draft_without_images(&harness);
        advance(&harness, &id, TaskStatus::Pending);
        let before = fs::read(record_file(&harness, &id)).unwrap();

        let problem = harness
            .service
            .update_draft(&id, wish_from(&valid_body(&harness, 1)))
            .unwrap_err();

        assert!(
            problem.message.contains("只有待发能编辑"),
            "实际: {}",
            problem.message
        );
        assert_eq!(problem.subject, Some(Subject::Task(id.clone())));
        assert_eq!(fs::read(record_file(&harness, &id)).unwrap(), before);
    }

    #[test]
    fn copy_draft_lands_next_to_source_and_refuses_non_draft() {
        let harness = harness();
        let id = draft_without_images(&harness);

        let copy_id = harness.service.copy_draft(&id).unwrap();

        assert_ne!(copy_id, id);
        let drafts = harness.service.ui_state().unwrap()["drafts"].clone();
        let ids: Vec<&str> = drafts
            .as_array()
            .unwrap()
            .iter()
            .map(|draft| draft["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![id.as_str(), copy_id.as_str()]);

        advance(&harness, &id, TaskStatus::Submitting);
        let problem = harness.service.copy_draft(&id).unwrap_err();
        assert!(
            problem.message.contains("只有待发能复制"),
            "实际: {}",
            problem.message
        );
    }

    #[test]
    fn reorder_drafts_moves_to_top_without_adding() {
        let harness = harness();
        let first = draft_without_images(&harness);
        let second = draft_without_images(&harness);
        let third = draft_without_images(&harness);

        harness
            .service
            .reorder_drafts(&[third.clone(), first.clone(), second.clone()])
            .unwrap();

        let drafts = harness.service.ui_state().unwrap()["drafts"].clone();
        let ids: Vec<&str> = drafts
            .as_array()
            .unwrap()
            .iter()
            .map(|draft| draft["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![third.as_str(), first.as_str(), second.as_str()]);
        assert_eq!(harness.state.snapshot.load().len(), 3, "排序不产生新记录");
    }

    #[test]
    fn reorder_drafts_rejects_incomplete_list_without_writing() {
        let harness = harness();
        let first = draft_without_images(&harness);
        let _second = draft_without_images(&harness);
        let before = fs::read(record_file(&harness, &first)).unwrap();

        let problem = harness
            .service
            .reorder_drafts(&[first.clone()])
            .unwrap_err();

        assert!(problem.message.contains("待发共 2 条"), "实际: {}", problem.message);
        assert_eq!(fs::read(record_file(&harness, &first)).unwrap(), before);
    }

    #[test]
    fn apply_draft_params_patches_drafts_and_reports_non_drafts() {
        let harness = harness();
        let draft = draft_without_images(&harness);
        let running = draft_without_images(&harness);
        advance(&harness, &running, TaskStatus::Submitting);

        let (updated, problems) = harness.service.apply_draft_params(
            &[draft.clone(), running.clone()],
            &DraftParams {
                resolution: Some("1080P".into()),
                duration: Some(10),
                voice: Some(true),
                ..Default::default()
            },
        );

        assert_eq!(updated, vec![draft.clone()]);
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].message.contains("只有待发能改参数"),
            "实际: {}",
            problems[0].message
        );
        assert_eq!(problems[0].subject, Some(Subject::Task(running)));

        let record = harness.state.load_one(&draft).unwrap();
        assert_eq!(record.resolution, "1080P");
        assert_eq!(record.duration, 10);
        assert!(record.voice);
        assert_eq!(record.seq, Some(0), "改参数不改顺序");
    }

    #[test]
    fn apply_draft_params_rejects_unsupported_value() {
        let harness = harness();
        let id = draft_without_images(&harness);
        let before = fs::read(record_file(&harness, &id)).unwrap();

        let (updated, problems) = harness.service.apply_draft_params(
            &[id.clone()],
            &DraftParams {
                resolution: Some("4K".into()),
                ..Default::default()
            },
        );

        assert!(updated.is_empty());
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].message.contains("不支持分辨率 4K"),
            "实际: {}",
            problems[0].message
        );
        assert_eq!(problems[0].subject, Some(Subject::Task(id.clone())));
        assert_eq!(fs::read(record_file(&harness, &id)).unwrap(), before);
    }

    #[test]
    fn delete_tasks_skips_holds_slot_and_deletes_the_rest() {
        let harness = harness();
        let draft = draft_without_images(&harness);
        let running = draft_without_images(&harness);
        advance(&harness, &running, TaskStatus::Submitting);

        let (deleted, skipped) = harness
            .service
            .delete_tasks(&[draft.clone(), running.clone()])
            .unwrap();

        assert_eq!(deleted, vec![draft.clone()]);
        assert_eq!(skipped, vec![running.clone()]);
        assert!(!record_file(&harness, &draft).exists());
        assert!(record_file(&harness, &running).exists(), "占槽的条目不能被删");
    }

    #[test]
    fn quote_publish_sums_the_same_price_as_quote() {
        let harness = harness();
        let (ids, problems) = harness.service.create_tasks(vec![
            wish_from(&valid_body(&harness, 1)),
            wish_from(&valid_body(&harness, 1)),
        ]);
        assert!(problems.is_empty(), "{problems:?}");

        let (total, problems) = harness.service.quote_publish(&ids).unwrap();

        assert!(problems.is_empty(), "{problems:?}");
        let (unit, problems) = harness.service.quote(wish_from(&valid_body(&harness, 1)));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(total, Some(unit.unwrap() * 2), "发布预估 = 单条价 × 条数");
    }

    #[test]
    fn quote_publish_rejects_missing_material() {
        let harness = harness();
        let wish = wish_from(&valid_body(&harness, 1));
        let path = match &wish.images[0].source {
            Source::Local(path) => path.clone(),
            _ => panic!("测试素材必须是本地文件"),
        };
        let (ids, problems) = harness.service.create_tasks(vec![wish]);
        assert!(problems.is_empty(), "{problems:?}");
        fs::remove_file(path).unwrap();

        let (total, problems) = harness.service.quote_publish(&ids).unwrap();

        assert!(total.is_none());
        assert!(
            problems.iter().any(|problem| problem.message.contains("找不到")),
            "{problems:?}"
        );
    }

    #[test]
    fn publish_moves_drafts_to_pending_and_clears_progress() {
        let harness = harness();
        let (ids, problems) = harness.service.create_tasks(vec![
            wish_from(&valid_body(&harness, 1)),
            wish_from(&valid_body(&harness, 1)),
        ]);
        assert!(problems.is_empty(), "{problems:?}");

        let batch_id = harness.service.publish_drafts(&ids).unwrap();

        assert_eq!(batch_id.len(), 8);
        let records = harness.state.snapshot.load();
        assert!(
            records
                .iter()
                .all(|record| record.status == TaskStatus::Pending)
        );
        assert!(
            records
                .iter()
                .all(|record| record.batch_id.as_deref() == Some(batch_id.as_str()))
        );
        assert!(
            harness.service.runner.publish_progress().is_none(),
            "批次结束必须清空进度"
        );
        assert!(
            harness.service.ui_state().unwrap()["drafts"]
                .as_array()
                .unwrap()
                .is_empty(),
            "发布后待发清空"
        );
    }

    #[test]
    fn create_tasks_rejects_unpriced_wish_without_writing() {
        let harness = harness();
        let mut wish = wish_from(&valid_body(&harness, 1));
        wish.model = Some("NO_PRICE".into());

        let (ids, problems) = harness.service.create_tasks(vec![wish]);

        assert!(ids.is_empty(), "算不出价不能产生待发条目");
        assert!(
            problems.iter().any(|problem| problem.field.as_deref() == Some("price")),
            "拒绝理由要带 price 字段，界面据此提示：{problems:?}"
        );
        assert!(
            harness.service.ui_state().unwrap()["drafts"]
                .as_array()
                .unwrap()
                .is_empty(),
            "写盘前就停住"
        );
    }

    #[test]
    fn publish_rejects_unpriced_batch_without_writing() {
        let harness = harness();
        let id = harness
            .state
            .create_draft(DraftInput {
                prompt: "缺价".into(),
                model: "NO_PRICE".into(),
                resolution: "720P".into(),
                ratio: Some("9:16".into()),
                duration: 5,
                voice: false,
                images: Vec::new(),
                snapshot: TaskSnapshot::from(&crate::domain::config::Config::default(), 1_000),
            })
            .unwrap()
            .id;
        let before = fs::read(record_file(&harness, &id)).unwrap();

        let problems = harness.service.publish_drafts(&[id.clone()]).unwrap_err();

        assert!(
            problems.iter().any(|problem| problem.message.contains("价格")),
            "实际: {problems:?}"
        );
        assert_eq!(fs::read(record_file(&harness, &id)).unwrap(), before);
        assert_eq!(
            harness.state.load_one(&id).unwrap().status,
            TaskStatus::Draft,
            "整批拒绝时一个字节都不写"
        );
    }

    #[test]
    fn publish_rejects_non_draft_and_empty_list() {
        let harness = harness();
        let id = draft_without_images(&harness);
        advance(&harness, &id, TaskStatus::Pending);

        let problems = harness.service.publish_drafts(&[id]).unwrap_err();
        assert!(
            problems
                .iter()
                .any(|problem| problem.message.contains("只有待发能发布")),
            "实际: {problems:?}"
        );

        let problems = harness.service.publish_drafts(&[]).unwrap_err();
        assert!(
            problems
                .iter()
                .any(|problem| problem.message.contains("发布列表为空")),
            "实际: {problems:?}"
        );
    }

    fn output_path(harness: &Harness, relative: &str) -> std::path::PathBuf {
        crate::adapters::root::resolve_output(
            harness._dir.path(),
            &harness.state.config.get().output_dir,
        )
        .join(relative)
    }

    /// 把一条待发推到 Done；`relative` 是记录里的产物路径，文件本身由调用方决定造不造。
    fn mark_done(harness: &Harness, id: &str, relative: &str) {
        advance(harness, id, TaskStatus::Submitting);
        harness
            .state
            .patch(
                id,
                RecordPatch {
                    status: Some(TaskStatus::Running),
                    expected_status: Some(TaskStatus::Submitting),
                    task_id: Some("2127604932748652544".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Submitting → Running");
        harness
            .state
            .patch(
                id,
                RecordPatch {
                    status: Some(TaskStatus::Done),
                    expected_status: Some(TaskStatus::Running),
                    files: Some(vec![FileEntry {
                        path: relative.into(),
                        name: "x.mp4".into(),
                        bytes: 3,
                    }]),
                    ..Default::default()
                },
            )
            .unwrap()
            .expect("Running → Done");
    }

    #[test]
    fn retry_refuses_done_while_file_is_present() {
        let harness = harness();
        let id = draft_without_images(&harness);
        mark_done(&harness, &id, "2026-12-02/x.mp4");
        let path = output_path(&harness, "2026-12-02/x.mp4");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"mp4").unwrap();
        let before = fs::read(record_file(&harness, &id)).unwrap();

        let problem = harness.service.retry_task(&id).unwrap_err();

        assert!(
            problem.message.contains("不能重试"),
            "实际: {}",
            problem.message
        );
        assert_eq!(fs::read(record_file(&harness, &id)).unwrap(), before);
    }

    #[test]
    fn retry_pulls_done_without_file_back_to_pending() {
        let harness = harness();
        let id = draft_without_images(&harness);
        mark_done(&harness, &id, "2026-12-02/x.mp4");
        let before = harness.state.clock.wall_ms();

        harness.service.retry_task(&id).unwrap();

        let record = harness.state.load_one(&id).unwrap();
        assert_eq!(record.status, TaskStatus::Pending);
        assert!(record.task_id.is_none());
        assert!(record.seq.is_none());
        assert!(record.ready_at >= before, "立刻可提交");
        assert_eq!(record.attempt_count, 0);
        assert_eq!(record.download_attempts, 0);
    }

    #[test]
    fn download_refuses_record_without_missing_video() {
        let harness = harness();
        let id = draft_without_images(&harness);
        advance(&harness, &id, TaskStatus::Pending);

        let problem = harness.service.download_task(&id).unwrap_err();

        assert!(problem.message.contains("不能下载"), "实际: {}", problem.message);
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

    /// 导入整份拒绝时一条都不许写（`TD-03-19`：此前只有解析层用例，没验写盘）。
    #[test]
    fn import_rejects_whole_file_and_writes_nothing() {
        let harness = harness();
        let params = Params {
            model: "SEED_MINI".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
        };

        // jsonl 与图片同目录：相对路径按 jsonl 所在目录解析。
        image(&harness, "a.png");

        // 第一行 prompts 格式、第二行 tasks 格式：首行定格式后混用，整份拒绝。
        let bad = harness._dir.path().join("mixed.jsonl");
        fs::write(
            &bad,
            concat!(
                r#"{"prompt":"p1","images":["a.png"]}"#,
                "\n",
                r#"{"prompt":"p2","model":"SEED_MINI","resolution":"720P","duration":5,"images":["a.png"]}"#,
                "\n"
            ),
        )
        .unwrap();
        let before = harness.state.snapshot.load().len();

        let (ids, _, problems) = harness
            .service
            .import_drafts(bad.to_str().unwrap(), params)
            .unwrap();

        assert!(ids.is_empty(), "整份拒绝不许返回 id");
        assert!(!problems.is_empty(), "必须报出第 2 行的问题");
        assert_eq!(
            harness.state.snapshot.load().len(),
            before,
            "拒绝时一条记录都不许写"
        );

        // 同一条路径换成合法文件必须真的写进去，否则上面那条断言可能是「永远不写」。
        let good = harness._dir.path().join("good.jsonl");
        fs::write(
            &good,
            concat!(
                r#"{"prompt":"p1","images":["a.png"]}"#,
                "\n",
                r#"{"prompt":"p2","images":["a.png"]}"#,
                "\n"
            ),
        )
        .unwrap();
        let params = Params {
            model: "SEED_MINI".into(),
            resolution: "720P".into(),
            ratio: Some("9:16".into()),
            duration: 5,
            voice: false,
        };
        let (ids, _, problems) = harness
            .service
            .import_drafts(good.to_str().unwrap(), params)
            .unwrap();

        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(ids.len(), 2);
        assert_eq!(
            harness.state.snapshot.load().len(),
            before + 2,
            "合法文件要写 2 条"
        );
    }

    #[test]
    fn disk_warning_only_when_below_input_plus_headroom() {
        let headroom = 500 * 1024 * 1024;
        assert!(needs_disk_warning(headroom - 1, 0), "低于余量要提示");
        assert!(!needs_disk_warning(headroom, 0), "刚好够不提示");
        assert!(
            needs_disk_warning(headroom + 10, 100),
            "输入再大一点就不够了"
        );
        assert!(!needs_disk_warning(u64::MAX, u64::MAX / 2), "饱和加法不许溢出");
    }

    #[test]
    fn free_bytes_reads_the_output_volume() {
        let dir = TempDir::new("service-free-bytes");
        let free = crate::adapters::fs::free_bytes(dir.path()).expect("临时目录能读剩余空间");
        assert!(free > 0, "剩余空间必须大于 0");
    }

    #[test]
    fn diagnostics_without_key_says_not_configured() {
        let harness = harness();

        let text = harness.service.diagnostics();

        assert!(text.contains("未配置"), "{text}");
        assert!(text.contains("模型目录: "), "{text}");
        assert!(text.contains("队列: "), "{text}");
        assert!(text.contains("日志: "), "{text}");
        assert!(text.contains("link-video "), "{text}");
    }

    #[test]
    fn diagnostics_masks_key() {
        let harness = harness();
        let key = "sk-abcdefghijkl";
        crate::adapters::http::write_api_key(harness._dir.path(), key).unwrap();

        let text = harness.service.diagnostics();

        assert!(text.contains("已配置"), "{text}");
        assert!(text.contains("sk-a****ijkl"), "前 4 后 4：{text}");
        assert!(!text.contains(key), "完整 key 不许出现");
    }

    #[test]
    fn diagnostics_recent_errors_capped_and_sorted() {
        let harness = harness();
        let response = post(&harness.service, Endpoint::Drafts, &valid_body(&harness, 6));
        assert_eq!(response.status, 200);
        let ids: Vec<String> = harness
            .state
            .snapshot
            .load()
            .iter()
            .map(|record| record.id.clone())
            .collect();
        assert_eq!(ids.len(), 6);

        for (index, id) in ids.iter().enumerate() {
            harness
                .state
                .patch(
                    id,
                    RecordPatch {
                        error: Some(Problem::invalid_at(
                            1_000 + index as u64 * 1_000,
                            format!("错误 {index}"),
                        )),
                        ..Default::default()
                    },
                )
                .unwrap();
        }

        let text = harness.service.diagnostics();

        assert!(!text.contains("错误 0"), "最旧那条要被挤掉：{text}");
        for index in 1..=5 {
            assert!(text.contains(&format!("错误 {index}")), "{text}");
        }
        let newest = text.find("错误 5").unwrap();
        let oldest = text.find("错误 1").unwrap();
        assert!(newest < oldest, "按时间倒序：{text}");
    }
}
