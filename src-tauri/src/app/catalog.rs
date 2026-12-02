//! 目录持有者：启动读缓存，刷新成功替换、失败保留旧目录。
//!
//! 读目录只有一个入口 `snapshot()`；`refresh()` 只负责更新，不返回第二份目录。
//! 缓存是外部副本，坏缓存只进 `problems`，不阻断启动、不删文件。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};

use crate::adapters::clock::Clock;
use crate::adapters::fs::{long_path, write_atomic};
use crate::adapters::http::{CatalogTransport, HttpError};
use crate::adapters::log::{Level, LogSink};
use crate::domain::catalog::{Catalog, parse_catalog};
use crate::domain::problem::{Problem, ProblemKind};

const TTL_MS: u64 = 10 * 60 * 1000;
const CACHE_SCHEMA_VERSION: u32 = 1;

/// 目录的唯一读形状。`catalog = Some` 时目录可用，`problems` 只描述最近一次失败。
///
/// P1 不判定「目录是否过旧」；消费者不要自己拿 `fetched_at` 算。
/// P4 需要提示时，在这里加一个显式字段，由 `snapshot()` 生产。
#[derive(Debug, Clone)]
pub struct CatalogSnapshot {
    pub catalog: Option<Arc<Catalog>>,
    pub problems: Vec<Problem>,
}

pub struct CatalogStore {
    cache_path: PathBuf,
    transport: Arc<dyn CatalogTransport>,
    clock: Arc<dyn Clock>,
    state: RwLock<CatalogSnapshot>,
    /// 刷新串行化：网络请求不能在状态锁里跑，也不能让两次刷新互相覆盖。
    refresh_lock: Mutex<()>,
}

impl CatalogStore {
    pub(crate) fn new(
        root: &Path,
        transport: Arc<dyn CatalogTransport>,
        clock: Arc<dyn Clock>,
        codes: &[String],
    ) -> Self {
        let cache_path = catalog_cache(root);
        let now = clock.wall_ms();
        let (catalog, problems) = load_cache(&cache_path, codes, now);
        Self {
            cache_path,
            transport,
            clock,
            state: RwLock::new(CatalogSnapshot { catalog, problems }),
            refresh_lock: Mutex::new(()),
        }
    }

    pub fn snapshot(&self) -> CatalogSnapshot {
        self.state
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// `force = false` 且缓存未过 TTL 时直接返回；拉取 / 解析失败保留旧目录并记 `problems`。
    pub fn refresh(
        &self,
        codes: &[String],
        force: bool,
        log: &LogSink,
    ) -> Result<(), Vec<Problem>> {
        let _refreshing = self
            .refresh_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = self.clock.wall_ms();

        if !force {
            let current = self.snapshot();
            if let Some(catalog) = &current.catalog {
                if now < catalog.fetched_at.saturating_add(TTL_MS) {
                    return Ok(());
                }
            }
        }

        let body = match self.transport.fetch_catalog() {
            Ok(body) => body,
            Err(error) => {
                let problems = vec![http_problem(now, error)];
                self.set_problems(problems.clone());
                return Err(problems);
            }
        };

        let catalog = match parse_catalog(&body, codes, now, now) {
            Ok(catalog) => catalog,
            Err(problems) => {
                self.set_problems(problems.clone());
                return Err(problems);
            }
        };

        let fetched_at = catalog.fetched_at;
        {
            let mut guard = self
                .state
                .write()
                .unwrap_or_else(|error| error.into_inner());
            guard.catalog = Some(Arc::new(catalog));
            guard.problems.clear();
        }

        write_cache(&self.cache_path, &body, fetched_at, log);
        Ok(())
    }

    fn set_problems(&self, problems: Vec<Problem>) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(|error| error.into_inner());
        guard.problems = problems;
    }
}

fn catalog_cache(root: &Path) -> PathBuf {
    root.join("data").join("cache").join("catalog.json")
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogCache {
    schema_version: u32,
    fetched_at: u64,
    /// 上游原始响应体；缓存载入时重新解析，不保存 `Catalog`。
    body: String,
}

fn load_cache(
    path: &Path,
    codes: &[String],
    now: u64,
) -> (Option<Arc<Catalog>>, Vec<Problem>) {
    let text = match std::fs::read_to_string(long_path(path)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (None, Vec::new()),
        Err(error) => {
            return (
                None,
                vec![Problem::storage_at(
                    now,
                    "读取目录缓存失败",
                    Some(error.to_string()),
                )],
            );
        }
    };

    let cache: CatalogCache = match serde_json::from_str(&text) {
        Ok(cache) => cache,
        Err(error) => {
            return (
                None,
                vec![Problem::storage_at(
                    now,
                    "目录缓存 JSON 无效",
                    Some(error.to_string()),
                )],
            );
        }
    };

    if cache.schema_version != CACHE_SCHEMA_VERSION {
        return (
            None,
            vec![Problem::storage_at(
                now,
                "目录缓存版本无法识别",
                Some(format!("schemaVersion={}", cache.schema_version)),
            )],
        );
    }

    match parse_catalog(&cache.body, codes, cache.fetched_at, now) {
        Ok(catalog) => (Some(Arc::new(catalog)), Vec::new()),
        Err(problems) => {
            let detail = problems
                .iter()
                .map(|problem| problem.message.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            (
                None,
                vec![Problem::storage_at(
                    now,
                    "目录缓存无法解析",
                    Some(detail),
                )],
            )
        }
    }
}

fn write_cache(path: &Path, body: &str, fetched_at: u64, log: &LogSink) {
    let cache = CatalogCache {
        schema_version: CACHE_SCHEMA_VERSION,
        fetched_at,
        body: body.to_string(),
    };
    let bytes = match serde_json::to_vec(&cache) {
        Ok(bytes) => bytes,
        Err(error) => {
            log.line(
                Level::Warn,
                "",
                "cache",
                &[("detail", &format!("序列化目录缓存失败: {error}"))],
            );
            return;
        }
    };

    if let Some(parent) = path.parent() {
        if let Err(error) = std::fs::create_dir_all(long_path(parent)) {
            log.line(
                Level::Warn,
                "",
                "cache",
                &[(
                    "detail",
                    &format!("创建目录缓存目录失败 {}: {error}", parent.display()),
                )],
            );
            return;
        }
    }

    if let Err(error) = write_atomic(path, &bytes) {
        log.line(
            Level::Warn,
            "",
            "cache",
            &[("detail", &format!("写目录缓存失败 {}: {error}", path.display()))],
        );
    }
}

fn http_problem(now: u64, error: HttpError) -> Problem {
    let (kind, retryable, message) = match &error {
        HttpError::Timeout(_) => (ProblemKind::Network, true, "目录请求超时"),
        HttpError::Connect(_) => (ProblemKind::Network, true, "目录连接失败"),
        HttpError::Status(code) if *code == 401 || *code == 403 => {
            (ProblemKind::Auth, false, "目录请求未授权")
        }
        HttpError::Status(code) if (500..=599).contains(code) => {
            (ProblemKind::Upstream5xx, true, "目录服务暂时不可用")
        }
        HttpError::Status(_) => (ProblemKind::Upstream4xx, false, "目录请求失败"),
        HttpError::Body(_) => (ProblemKind::Network, true, "目录响应读取失败"),
    };

    Problem {
        kind,
        message: format!("{message}: {error}"),
        detail: Some(error.to_string()),
        retryable,
        field: None,
        allowed: Vec::new(),
        alternatives: Vec::new(),
        subject: None,
        at: now,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::adapters::clock::FakeClock;
    use crate::adapters::test_support::TempDir;
    use crate::domain::catalog::ModelEntry;

    const LIVE: &str = include_str!("../../tests/fixtures/catalog/live-2026-12-02.json");

    fn codes() -> Vec<String> {
        ["SEED_MINI", "SEED_V25", "SEED", "GEMINI_OMNI_FLASH_1_1"]
            .iter()
            .map(|value| value.to_string())
            .collect()
    }

    struct FakeTransport {
        calls: AtomicUsize,
        results: Mutex<VecDeque<Result<String, HttpError>>>,
    }

    impl FakeTransport {
        fn new(results: Vec<Result<String, HttpError>>) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                results: Mutex::new(results.into()),
            })
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl CatalogTransport for FakeTransport {
        fn fetch_catalog(&self) -> Result<String, HttpError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.results
                .lock()
                .unwrap()
                .pop_front()
                .expect("FakeTransport 没有预设结果")
        }
    }

    fn write_cache_file(root: &Path, body: &str, fetched_at: u64) {
        let path = catalog_cache(root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let cache = serde_json::json!({
            "schemaVersion": CACHE_SCHEMA_VERSION,
            "fetchedAt": fetched_at,
            "body": body,
        });
        std::fs::write(path, serde_json::to_vec(&cache).unwrap()).unwrap();
    }

    fn store_with(
        root: &Path,
        transport: Arc<FakeTransport>,
        clock: Arc<FakeClock>,
    ) -> CatalogStore {
        CatalogStore::new(
            root,
            transport as Arc<dyn CatalogTransport>,
            clock as Arc<dyn Clock>,
            &codes(),
        )
    }

    #[test]
    fn new_reads_cache_without_network() {
        let dir = TempDir::new("catalog-cache");
        write_cache_file(dir.path(), LIVE, 1_000);
        let transport = FakeTransport::new(Vec::new());
        let clock = Arc::new(FakeClock::new(2_000, 0));

        let store = store_with(dir.path(), Arc::clone(&transport), clock);
        let snapshot = store.snapshot();

        assert!(snapshot.problems.is_empty());
        let catalog = snapshot.catalog.expect("缓存应能载入");
        assert_eq!(catalog.fetched_at, 1_000);
        assert_eq!(catalog.entries.len(), 4);
        assert_eq!(transport.calls(), 0);
    }

    #[test]
    fn bad_cache_is_none_with_storage_problem() {
        let dir = TempDir::new("catalog-bad-cache");
        let path = catalog_cache(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"{not json").unwrap();
        let transport = FakeTransport::new(Vec::new());
        let clock = Arc::new(FakeClock::new(2_000, 0));

        let store = store_with(dir.path(), transport, clock);
        let snapshot = store.snapshot();

        assert!(snapshot.catalog.is_none());
        assert_eq!(snapshot.problems.len(), 1);
        assert_eq!(snapshot.problems[0].kind, ProblemKind::Storage);
    }

    #[test]
    fn unknown_cache_version_is_none_with_storage_problem() {
        let dir = TempDir::new("catalog-cache-version");
        let path = catalog_cache(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            br#"{"schemaVersion":99,"fetchedAt":1,"body":"{}"}"#,
        )
        .unwrap();
        let transport = FakeTransport::new(Vec::new());
        let clock = Arc::new(FakeClock::new(2_000, 0));

        let store = store_with(dir.path(), transport, clock);
        let snapshot = store.snapshot();

        assert!(snapshot.catalog.is_none());
        assert_eq!(snapshot.problems.len(), 1);
        assert_eq!(snapshot.problems[0].kind, ProblemKind::Storage);
    }

    #[test]
    fn refresh_success_replaces_and_writes_cache() {
        let dir = TempDir::new("catalog-refresh-ok");
        let transport = FakeTransport::new(vec![Ok(LIVE.to_string())]);
        let clock = Arc::new(FakeClock::new(2_000, 0));
        let store = store_with(dir.path(), Arc::clone(&transport), clock);
        assert!(store.snapshot().catalog.is_none());

        store
            .refresh(&codes(), true, &LogSink::disabled())
            .unwrap();

        let snapshot = store.snapshot();
        assert!(snapshot.problems.is_empty());
        assert_eq!(snapshot.catalog.unwrap().entries.len(), 4);
        assert_eq!(transport.calls(), 1);

        let cached: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(catalog_cache(dir.path())).unwrap())
                .unwrap();
        assert_eq!(cached["schemaVersion"], CACHE_SCHEMA_VERSION);
        assert_eq!(cached["fetchedAt"], 2_000);
        assert_eq!(cached["body"], LIVE);
    }

    #[test]
    fn refresh_failure_keeps_old_catalog_and_sets_problems() {
        let dir = TempDir::new("catalog-refresh-fail");
        write_cache_file(dir.path(), LIVE, 1_000);
        let transport = FakeTransport::new(vec![Err(HttpError::Status(500))]);
        let clock = Arc::new(FakeClock::new(2_000, 0));
        let store = store_with(dir.path(), Arc::clone(&transport), clock);

        let problems = store
            .refresh(&codes(), true, &LogSink::disabled())
            .unwrap_err();

        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].kind, ProblemKind::Upstream5xx);
        assert!(problems[0].retryable);
        let snapshot = store.snapshot();
        let catalog = snapshot.catalog.expect("失败应保留旧目录");
        assert_eq!(catalog.fetched_at, 1_000);
        assert_eq!(snapshot.problems.len(), 1);
        assert_eq!(transport.calls(), 1);
    }

    #[test]
    fn refresh_parse_failure_keeps_old_catalog() {
        let dir = TempDir::new("catalog-refresh-parse");
        write_cache_file(dir.path(), LIVE, 1_000);
        let transport = FakeTransport::new(vec![Ok(r#"{"code":500,"data":[]}"#.to_string())]);
        let clock = Arc::new(FakeClock::new(2_000, 0));
        let store = store_with(dir.path(), transport, clock);

        let problems = store
            .refresh(&codes(), true, &LogSink::disabled())
            .unwrap_err();

        assert_eq!(problems[0].kind, ProblemKind::Upstream4xx);
        assert_eq!(store.snapshot().catalog.unwrap().fetched_at, 1_000);
    }

    #[test]
    fn ttl_skips_network_and_force_bypasses() {
        let dir = TempDir::new("catalog-ttl");
        write_cache_file(dir.path(), LIVE, 1_000);
        let transport = FakeTransport::new(vec![Ok(LIVE.to_string())]);
        let clock = Arc::new(FakeClock::new(2_000, 0));
        let store = store_with(dir.path(), Arc::clone(&transport), clock);
        let log = LogSink::disabled();

        store.refresh(&codes(), false, &log).unwrap();
        assert_eq!(transport.calls(), 0);

        store.refresh(&codes(), true, &log).unwrap();
        assert_eq!(transport.calls(), 1);
    }

    #[test]
    fn zero_available_is_a_valid_catalog() {
        let dir = TempDir::new("catalog-zero");
        let body = serde_json::json!({
            "code": 200,
            "data": [{
                "code": "OTHER",
                "apiCode": "other",
                "supportedResolutions": ["720P"],
                "supportedRatios": ["9:16"],
                "supportedDurations": ["5"],
                "pricing": { "720P": { "5": 1 } }
            }]
        })
        .to_string();
        let transport = FakeTransport::new(vec![Ok(body)]);
        let clock = Arc::new(FakeClock::new(2_000, 0));
        let store = store_with(dir.path(), transport, clock);

        store
            .refresh(&codes(), true, &LogSink::disabled())
            .unwrap();

        let snapshot = store.snapshot();
        let catalog = snapshot.catalog.expect("零可用也应替换成有效目录");
        assert_eq!(catalog.entries.len(), 4);
        assert!(catalog
            .entries
            .iter()
            .all(|entry| matches!(entry, ModelEntry::Unavailable { .. })));
        assert!(snapshot.problems.is_empty());
    }

    #[test]
    fn http_errors_map_to_problem_kinds() {
        let cases = [
            (HttpError::Timeout("t".into()), ProblemKind::Network, true),
            (HttpError::Connect("c".into()), ProblemKind::Network, true),
            (HttpError::Status(500), ProblemKind::Upstream5xx, true),
            (HttpError::Status(403), ProblemKind::Auth, false),
            (HttpError::Status(404), ProblemKind::Upstream4xx, false),
            (HttpError::Body("b".into()), ProblemKind::Network, true),
        ];

        for (error, kind, retryable) in cases {
            let problem = http_problem(7, error);
            assert_eq!(problem.kind, kind);
            assert_eq!(problem.retryable, retryable);
            assert_eq!(problem.at, 7);
        }
    }
}
