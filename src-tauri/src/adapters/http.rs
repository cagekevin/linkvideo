//! 上游 HTTP 的唯一适配器：目录、上传、建单、查询、下载。
//!
//! 其他代码不许建 client、不许直接 `reqwest`。上游 JSON 字段名只出现在本文件，
//! 执行器只读 typed 结果；业务码与 HTTP 状态在这里收敛成 `Fault`。
//!
//! 上游契约里最容易踩的四条（来自接口实测，不在上游文档里）：
//!
//! - 成功只看业务码 `code == 200` —— 整数与字符串两种形态都出现过，HTTP 2xx 不代表成功。
//! - 目录 GET 不带鉴权，但请求头必须带 `Referer` 与浏览器 UA。
//! - 建单的 `videoType` 要用目录里的 `api_code`，不是展示用的 `code`。
//! - `imageUrl`（单张）与 `imageList`（多张）互斥，同一次只能出一个。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use reqwest::blocking::Client;
use serde_json::{Value, json};

use crate::adapters::fs::long_path;

const BASE_URL: &str = "https://ai-api.linkfox.com";
const CATALOG_URL: &str = "https://ai-api.linkfox.com/image/video/model/config/list?bizType=30";
const UPLOAD_PATH: &str = "/image/v2/uploadByBase64";
const CREATE_PATH: &str = "/image/v3/make/imageToVideo";
const QUERY_PATH: &str = "/image/v2/make/info";

const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HttpError {
    Timeout(String),
    Connect(String),
    Status(u16),
    Body(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(detail) => write!(formatter, "请求超时: {detail}"),
            Self::Connect(detail) => write!(formatter, "连接失败: {detail}"),
            Self::Status(code) => write!(formatter, "HTTP {code}"),
            Self::Body(detail) => write!(formatter, "读取响应失败: {detail}"),
        }
    }
}

/// 目录端口：只取原始响应体，不解析、不映射成 `Problem`。
pub(crate) trait CatalogTransport: Send + Sync {
    fn fetch_catalog(&self) -> Result<String, HttpError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    Timeout,
    Connect,
    /// HTTP 非 2xx；`UpstreamError.http_status` 带具体码。
    Status,
    /// 2xx 但业务码不是 200。
    Business,
    /// `data/.env` 没有 key。
    MissingKey,
    /// 2xx、业务码 200，但 JSON 或必需字段缺失。
    Protocol,
}

#[derive(Debug, Clone)]
pub(crate) struct UpstreamError {
    pub http_status: u16,
    /// 上游业务码，原样保留；P2 的失败分类只看 HTTP 与 `Fault`。
    #[allow(dead_code)]
    pub code: Option<i64>,
    pub message: String,
    pub raw: String,
    pub fault: Fault,
}

impl std::fmt::Display for UpstreamError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.message)
    }
}

/// 可达性端口：适配器只认「在线变了」，不认识 `Event`。
///
/// 实现与装配都在 `app`（plan §0.7）；`adapters` 不许 `use crate::app`。
pub(crate) trait OnlineListener: Send + Sync {
    fn online_changed(&self, online: bool);
}

/// 上游可达性：唯一写者是 `Http`，唯一读者是 `Service::ui_state`。
///
/// 会话态、不落盘；首个请求前为 `true`（PRD §离线：不主动探活）。
pub(crate) struct NetStatus {
    online: AtomicBool,
    listener: OnceLock<Arc<dyn OnlineListener>>,
}

impl NetStatus {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            online: AtomicBool::new(true),
            listener: OnceLock::new(),
        })
    }

    pub(crate) fn is_online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    /// 只许装一次；装配在 `startup::finish`。
    pub(crate) fn set_listener(&self, listener: Arc<dyn OnlineListener>) {
        let _ = self.listener.set(listener);
    }

    /// `None` = 这次没有形成观测（请求没发出去）；只有翻转才回调。
    fn observe(&self, reachable: Option<bool>) {
        let Some(value) = reachable else {
            return;
        };
        let previous = self.online.swap(value, Ordering::SeqCst);
        if previous == value {
            return;
        }
        if let Some(listener) = self.listener.get() {
            listener.online_changed(value);
        }
    }
}

/// 业务请求的可达性判定（plan §0.7 的表）：
/// 有响应即为通（含 4xx）；无响应或 5xx 为不通；`MissingKey` 没有发出去，不构成观测。
pub(crate) fn reachability(error: &UpstreamError) -> Option<bool> {
    match error.fault {
        Fault::Timeout | Fault::Connect => Some(false),
        Fault::Status => Some(error.http_status < 500),
        Fault::Business | Fault::Protocol => Some(true),
        Fault::MissingKey => None,
    }
}

/// 目录请求同上；`Body` 是读到一半失败，按不通算。
fn catalog_reachability(error: &HttpError) -> Option<bool> {
    match error {
        HttpError::Timeout(_) | HttpError::Connect(_) | HttpError::Body(_) => Some(false),
        HttpError::Status(code) => Some(*code < 500),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CreateTaskRequest {
    pub api_code: String,
    pub prompt: String,
    pub resolution: String,
    pub ratio: String,
    pub duration: u32,
    pub voice: bool,
    pub image_urls: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct CreateTaskResult {
    pub task_id: String,
    /// 建单原始响应；诊断用，P2 的落盘只存 `task_id`。
    #[allow(dead_code)]
    pub raw: String,
}

#[derive(Debug, Clone)]
pub(crate) struct QueryTaskResult {
    pub status: i64,
    pub error_msg: Option<String>,
    pub results: Vec<QueryResult>,
    pub raw: String,
}

#[derive(Debug, Clone)]
pub(crate) struct QueryResult {
    pub status: i64,
    pub url: Option<String>,
}

pub(crate) trait LinkfoxTransport: Send + Sync {
    fn upload(&self, file_name: &str, bytes: &[u8]) -> Result<String, UpstreamError>;
    fn create_task(&self, request: &CreateTaskRequest) -> Result<CreateTaskResult, UpstreamError>;
    fn query_task(&self, id: &str) -> Result<QueryTaskResult, UpstreamError>;
    fn download(&self, url: &str, part: &Path) -> Result<u64, UpstreamError>;
}

/// 唯一持有 `reqwest::blocking::Client` 的适配器。
///
/// 建 client 失败不在启动时 panic：记成 `Connect` 错误，目录退回缓存 / 空目录。
pub(crate) struct Http {
    client: Result<Client, String>,
    /// key 的真源是 `data/.env`；这里只留根，每次请求现读（plan §0.3）。
    root: PathBuf,
    net: Arc<NetStatus>,
}

impl Http {
    pub(crate) fn new(root: &Path) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|error| error.to_string());
        Self {
            client,
            root: root.to_path_buf(),
            net: NetStatus::new(),
        }
    }

    /// `app` 侧拿读句柄装监听器；`new(root)` 签名不变，现有测试不受影响。
    pub(crate) fn net_status(&self) -> Arc<NetStatus> {
        Arc::clone(&self.net)
    }

    fn client(&self) -> Result<&Client, UpstreamError> {
        self.client.as_ref().map_err(|detail| UpstreamError {
            http_status: 0,
            code: None,
            message: format!("HTTP client 构建失败: {detail}"),
            raw: String::new(),
            fault: Fault::Connect,
        })
    }

    /// 每次请求现读文件：换 key 不需要重启，也不需要第二份内存真源。
    fn api_key(&self) -> Result<String, UpstreamError> {
        read_api_key(&self.root).ok_or_else(|| UpstreamError {
            http_status: 0,
            code: None,
            message: "data/.env 没有 LINKFOX_API_KEY".into(),
            raw: String::new(),
            fault: Fault::MissingKey,
        })
    }

    /// 上传 / 建单 / 查询的唯一收尾点：一次请求一次观测。
    fn post_json(&self, path: &str, body: &Value) -> Result<(Value, String), UpstreamError> {
        let result = self.post_json_inner(path, body);
        self.net.observe(match &result {
            Ok(_) => Some(true),
            Err(error) => reachability(error),
        });
        result
    }

    fn post_json_inner(&self, path: &str, body: &Value) -> Result<(Value, String), UpstreamError> {
        let client = self.client()?;
        let request = client
            .post(format!("{BASE_URL}{path}"))
            .timeout(Duration::from_secs(30))
            .bearer_auth(self.api_key()?)
            .json(body);
        let response = request.send().map_err(classify_send)?;
        let status = response.status().as_u16();
        let text = response.text().map_err(classify_read)?;

        if !(200..=299).contains(&status) {
            return Err(UpstreamError {
                http_status: status,
                code: parse_code(&text),
                message: format!("上游 HTTP {status}"),
                raw: text,
                fault: Fault::Status,
            });
        }

        let value: Value = serde_json::from_str(&text).map_err(|error| UpstreamError {
            http_status: status,
            code: None,
            message: format!("上游响应不是 JSON: {error}"),
            raw: text.clone(),
            fault: Fault::Protocol,
        })?;

        check_code(&value, &text, status)?;
        Ok((value, text))
    }
}

impl CatalogTransport for Http {
    fn fetch_catalog(&self) -> Result<String, HttpError> {
        let result = self.fetch_catalog_inner();
        self.net.observe(match &result {
            Ok(_) => Some(true),
            Err(error) => catalog_reachability(error),
        });
        result
    }
}

impl Http {
    fn fetch_catalog_inner(&self) -> Result<String, HttpError> {
        let client = self
            .client
            .as_ref()
            .map_err(|detail| HttpError::Connect(detail.clone()))?;
        let response = client
            .get(CATALOG_URL)
            .timeout(Duration::from_secs(30))
            .header("Referer", "https://wiki.linkfox.com/")
            .header("User-Agent", "Mozilla/5.0")
            .send()
            .map_err(classify_send_http)?;

        let status = response.status();
        if !status.is_success() {
            return Err(HttpError::Status(status.as_u16()));
        }

        response.text().map_err(classify_read_http)
    }
}

impl LinkfoxTransport for Http {
    fn upload(&self, file_name: &str, bytes: &[u8]) -> Result<String, UpstreamError> {
        let body = json!({
            "fileName": file_name,
            "base64": base64::engine::general_purpose::STANDARD.encode(bytes),
        });
        let (value, raw) = self.post_json(UPLOAD_PATH, &body)?;
        let url = value
            .pointer("/data/viewUrl")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .ok_or_else(|| protocol(&raw, "上传成功但响应里没有 viewUrl"))?;
        Ok(url.to_string())
    }

    fn create_task(&self, request: &CreateTaskRequest) -> Result<CreateTaskResult, UpstreamError> {
        let body = create_body(request);
        let (value, raw) = self.post_json(CREATE_PATH, &body)?;
        let task_id = value
            .pointer("/data/id")
            .and_then(value_as_string)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                protocol(
                    &raw,
                    "建单成功但响应无 task_id；结果未知，可能已扣点，未自动重试",
                )
            })?;
        Ok(CreateTaskResult { task_id, raw })
    }

    fn query_task(&self, id: &str) -> Result<QueryTaskResult, UpstreamError> {
        let (value, raw) = self.post_json(QUERY_PATH, &json!({ "id": id }))?;
        let data = value
            .get("data")
            .and_then(Value::as_object)
            .ok_or_else(|| protocol(&raw, "查询响应里没有 data"))?;

        let status = data
            .get("status")
            .and_then(value_as_i64)
            .ok_or_else(|| protocol(&raw, "查询响应里没有 data.status"))?;
        let error_msg = data
            .get("errorMsg")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string);

        let results = data
            .get("resultList")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(|row| QueryResult {
                        status: row.get("status").and_then(value_as_i64).unwrap_or(0),
                        url: row
                            .get("url")
                            .or_else(|| row.get("viewUrl"))
                            .and_then(Value::as_str)
                            .filter(|url| !url.is_empty())
                            .map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(QueryTaskResult {
            status,
            error_msg,
            results,
            raw,
        })
    }

    fn download(&self, url: &str, part: &Path) -> Result<u64, UpstreamError> {
        let result = self.download_inner(url, part);
        self.net.observe(match &result {
            Ok(_) => Some(true),
            Err(error) => reachability(error),
        });
        result
    }
}

impl Http {
    fn download_inner(&self, url: &str, part: &Path) -> Result<u64, UpstreamError> {
        let client = self.client()?;
        let mut response = client
            .get(url)
            .timeout(Duration::from_secs(300))
            .send()
            .map_err(classify_send)?;
        let status = response.status().as_u16();
        if !(200..=299).contains(&status) {
            return Err(UpstreamError {
                http_status: status,
                code: None,
                message: format!("下载 HTTP {status}"),
                raw: String::new(),
                fault: Fault::Status,
            });
        }

        if let Some(content_type) = response.headers().get("content-type") {
            let content_type = String::from_utf8_lossy(content_type.as_bytes()).to_lowercase();
            if content_type.contains("text/html")
                || content_type.contains("text/xml")
                || content_type.contains("application/xml")
            {
                return Err(protocol("", "上游返回了错误页，不是视频"));
            }
        }

        if let Some(length) = response.content_length() {
            if length > MAX_DOWNLOAD_BYTES {
                return Err(protocol(
                    "",
                    &format!("上游返回 {} MB，超过 512 MB 上限", length / 1024 / 1024),
                ));
            }
        }

        let path = long_path(part);
        let mut file = std::fs::File::create(&path).map_err(|error| UpstreamError {
            http_status: 0,
            code: None,
            message: format!("创建 .part 失败: {error}"),
            raw: String::new(),
            fault: Fault::Protocol,
        })?;

        let deadline = Instant::now() + Duration::from_secs(300);
        let mut head = Vec::with_capacity(8);
        let mut total = 0u64;
        let mut buffer = [0u8; 64 * 1024];

        loop {
            if Instant::now() > deadline {
                return Err(UpstreamError {
                    http_status: 0,
                    code: None,
                    message: "下载超时（5 分钟）".into(),
                    raw: String::new(),
                    fault: Fault::Timeout,
                });
            }
            let read = response.read(&mut buffer).map_err(classify_io)?;
            if read == 0 {
                break;
            }
            if head.len() < 8 {
                let take = (8 - head.len()).min(read);
                head.extend_from_slice(&buffer[..take]);
            }
            total += read as u64;
            if total > MAX_DOWNLOAD_BYTES {
                return Err(protocol("", "下载超过 512 MB，已中止"));
            }
            std::io::Write::write_all(&mut file, &buffer[..read]).map_err(|error| {
                UpstreamError {
                    http_status: 0,
                    code: None,
                    message: format!("写入 .part 失败: {error}"),
                    raw: String::new(),
                    fault: Fault::Protocol,
                }
            })?;
        }

        file.sync_all().map_err(|error| UpstreamError {
            http_status: 0,
            code: None,
            message: format!("同步 .part 失败: {error}"),
            raw: String::new(),
            fault: Fault::Protocol,
        })?;

        if total == 0 {
            return Err(protocol("", "下载响应为空"));
        }
        if head.len() < 8 || &head[4..8] != b"ftyp" {
            return Err(protocol("", "下载内容不是 mp4"));
        }
        Ok(total)
    }
}

/// 建单请求体：`videoType` 必须是 `api_code`；`imageUrl` / `imageList` 互斥。
pub(crate) fn create_body(request: &CreateTaskRequest) -> Value {
    let mut body = serde_json::Map::new();
    body.insert("videoType".into(), json!(request.api_code));
    body.insert("videoTime".into(), json!(request.duration));
    body.insert("prompt".into(), json!(request.prompt));
    body.insert("resolution".into(), json!(request.resolution));
    body.insert("aspectRatio".into(), json!(request.ratio));

    match request.image_urls.len() {
        1 => {
            body.insert("imageUrl".into(), json!(request.image_urls[0]));
        }
        n if n >= 2 => {
            body.insert("imageList".into(), json!(request.image_urls));
        }
        _ => {}
    }

    if request.voice {
        body.insert("voice".into(), json!(true));
    }

    Value::Object(body)
}

fn check_code(value: &Value, raw: &str, http_status: u16) -> Result<(), UpstreamError> {
    let code = value.get("code").and_then(value_as_i64);
    if code == Some(200) {
        return Ok(());
    }
    let message = value
        .get("msg")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or("上游业务错误");
    Err(UpstreamError {
        http_status,
        code,
        message: message.to_string(),
        raw: raw.to_string(),
        fault: Fault::Business,
    })
}

fn protocol(raw: &str, message: &str) -> UpstreamError {
    UpstreamError {
        http_status: 0,
        code: None,
        message: message.to_string(),
        raw: raw.to_string(),
        fault: Fault::Protocol,
    }
}

fn parse_code(raw: &str) -> Option<i64> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| value.get("code").and_then(value_as_i64))
}

fn value_as_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

fn value_as_string(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_string)
        .or_else(|| value.as_i64().map(|number| number.to_string()))
}

fn classify_send(error: reqwest::Error) -> UpstreamError {
    let (fault, message) = if error.is_timeout() {
        (Fault::Timeout, "请求超时")
    } else {
        (Fault::Connect, "连接失败")
    };
    UpstreamError {
        http_status: 0,
        code: None,
        message: format!("{message}: {error}"),
        raw: String::new(),
        fault,
    }
}

fn classify_io(error: std::io::Error) -> UpstreamError {
    UpstreamError {
        http_status: 0,
        code: None,
        message: format!("读取下载响应失败: {error}"),
        raw: String::new(),
        fault: Fault::Connect,
    }
}

fn classify_read(error: reqwest::Error) -> UpstreamError {
    let (fault, message) = if error.is_timeout() {
        (Fault::Timeout, "读取响应超时")
    } else {
        (Fault::Connect, "读取响应失败")
    };
    UpstreamError {
        http_status: 0,
        code: None,
        message: format!("{message}: {error}"),
        raw: String::new(),
        fault,
    }
}

fn classify_send_http(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        HttpError::Timeout(error.to_string())
    } else {
        HttpError::Connect(error.to_string())
    }
}

fn classify_read_http(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        HttpError::Timeout(error.to_string())
    } else {
        HttpError::Body(error.to_string())
    }
}

/// 界面只问「有没有 key」；不回显、不缓存，读法仍只有 `read_api_key` 一处。
pub(crate) fn has_api_key(root: &Path) -> bool {
    read_api_key(root).is_some()
}

/// 诊断用的掩码：前 4 后 4，中间固定 `****`；短 key 只留前 2 后 2。
///
/// 只给诊断文本用，任何命令、日志、事件都不许回显完整 key（plan 07 §0.3）。
pub(crate) fn masked_api_key(root: &Path) -> Option<String> {
    read_api_key(root).map(|key| mask_key(&key))
}

fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let (head, tail) = if chars.len() <= 8 { (2, 2) } else { (4, 4) };
    if chars.len() <= head + tail {
        return "****".to_string();
    }
    let head: String = chars[..head].iter().collect();
    let tail: String = chars[chars.len() - tail..].iter().collect();
    format!("{head}****{tail}")
}

/// 写 key 的唯一入口：原子写 `data/.env`，保留其它行；Unix 上收成 0600。
pub(crate) fn write_api_key(root: &Path, key: &str) -> std::io::Result<()> {
    let dir = root.join("data");
    std::fs::create_dir_all(long_path(&dir))?;
    let path = dir.join(".env");

    let mut lines: Vec<String> = std::fs::read_to_string(long_path(&path))
        .unwrap_or_default()
        .lines()
        .filter(|line| {
            line.split_once('=')
                .map(|(name, _)| name.trim() != "LINKFOX_API_KEY")
                .unwrap_or(true)
        })
        .map(str::to_string)
        .collect();
    lines.push(format!("LINKFOX_API_KEY={key}"));
    let mut text = lines.join("\n");
    text.push('\n');

    crate::adapters::fs::write_atomic(&path, text.as_bytes())?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = long_path(&path);
        let mut permissions = std::fs::metadata(&path)?.permissions();
        permissions.set_mode(0o600);
        std::fs::set_permissions(&path, permissions)?;
    }

    Ok(())
}

/// 只认 `data/.env` 的 `LINKFOX_API_KEY`；缺失或不可读都按 MissingKey 处理。
fn read_api_key(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(long_path(&root.join("data").join(".env"))).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "LINKFOX_API_KEY" {
            continue;
        }
        let value = value.trim().trim_matches(['"', '\'']);
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Mutex;

    use super::*;
    use crate::adapters::test_support::TempDir;

    fn upstream(fault: Fault, http_status: u16) -> UpstreamError {
        UpstreamError {
            http_status,
            code: None,
            message: "测试".into(),
            raw: String::new(),
            fault,
        }
    }

    struct RecordingOnline(Arc<Mutex<Vec<bool>>>);

    impl OnlineListener for RecordingOnline {
        fn online_changed(&self, online: bool) {
            self.0.lock().unwrap().push(online);
        }
    }

    fn request(images: Vec<&str>) -> CreateTaskRequest {
        CreateTaskRequest {
            api_code: "doubao-seedance-2-0-mini".into(),
            prompt: "商品展示".into(),
            resolution: "480P".into(),
            ratio: "9:16".into(),
            duration: 5,
            voice: false,
            image_urls: images.into_iter().map(str::to_string).collect(),
        }
    }

    #[test]
    fn create_body_uses_api_code_and_exclusive_image_fields() {
        let one = create_body(&request(vec!["https://a"]));
        assert_eq!(one["videoType"], "doubao-seedance-2-0-mini");
        assert_eq!(one["videoTime"], 5);
        assert_eq!(one["aspectRatio"], "9:16");
        assert_eq!(one["imageUrl"], "https://a");
        assert!(one.get("imageList").is_none());
        assert!(one.get("voice").is_none());

        let two = create_body(&request(vec!["https://a", "https://b"]));
        assert!(two.get("imageUrl").is_none());
        assert_eq!(two["imageList"].as_array().unwrap().len(), 2);
        assert_eq!(two["imageList"][0], "https://a");
        assert_eq!(two["imageList"][1], "https://b");
    }

    #[test]
    fn create_body_only_sends_voice_when_true() {
        let mut request = request(vec!["https://a"]);
        request.voice = true;
        assert_eq!(create_body(&request)["voice"], true);
    }

    #[test]
    fn api_key_is_read_from_data_env() {
        let dir = TempDir::new("http-env");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(
            dir.path().join("data/.env"),
            "# comment\nLINKFOX_API_KEY=\"sk-test\"\nOTHER=x\n",
        )
        .unwrap();

        let http = Http::new(dir.path());
        assert_eq!(http.api_key().ok().as_deref(), Some("sk-test"));
    }

    #[test]
    fn key_change_is_visible_without_rebuilding() {
        let dir = TempDir::new("http-env-reload");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(dir.path().join("data/.env"), "LINKFOX_API_KEY=old\n").unwrap();
        let http = Http::new(dir.path());

        write_api_key(dir.path(), "new").unwrap();

        assert_eq!(
            http.api_key().ok().as_deref(),
            Some("new"),
            "每次请求现读，不缓存"
        );
    }

    #[test]
    fn mask_key_keeps_only_the_edges() {
        assert_eq!(mask_key("sk-1234567890ab"), "sk-1****90ab", "长 key 留前 4 后 4");
        assert_eq!(mask_key("12345678"), "12****78", "8 位留前 2 后 2");
        assert_eq!(mask_key("abc"), "****", "太短就全遮");
        assert!(!mask_key("sk-1234567890ab").contains("23456789"));
    }

    #[test]
    fn write_api_key_keeps_other_lines() {
        let dir = TempDir::new("http-env-write");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(
            dir.path().join("data/.env"),
            "OTHER=x\nLINKFOX_API_KEY=old\n",
        )
        .unwrap();

        write_api_key(dir.path(), "sk-new").unwrap();

        let text = fs::read_to_string(dir.path().join("data/.env")).unwrap();
        assert!(text.contains("OTHER=x"), "不吞掉别的配置: {text}");
        assert!(text.contains("LINKFOX_API_KEY=sk-new"));
        assert_eq!(text.matches("LINKFOX_API_KEY=").count(), 1, "不重复写");
    }

    #[cfg(unix)]
    #[test]
    fn write_api_key_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new("http-env-mode");
        write_api_key(dir.path(), "sk").unwrap();

        let mode = fs::metadata(dir.path().join("data/.env"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn missing_key_is_missing_key_fault() {
        let dir = TempDir::new("http-no-key");
        let http = Http::new(dir.path());
        let error = http.upload("a.png", b"x").unwrap_err();
        assert_eq!(error.fault, Fault::MissingKey);
    }

    #[test]
    fn download_rejects_non_mp4_body() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            if let Ok(request) = server.recv() {
                let header = tiny_http::Header::from_bytes("Content-Type", "video/mp4").unwrap();
                let response =
                    tiny_http::Response::from_data(b"not mp4".to_vec()).with_header(header);
                let _ = request.respond(response);
            }
        });

        let dir = TempDir::new("http-bad-mp4");
        let http = Http::new(dir.path());
        let part = dir.path().join("x.mp4.part");
        let error = http
            .download(&format!("http://127.0.0.1:{port}/x.mp4"), &part)
            .unwrap_err();

        assert_eq!(error.fault, Fault::Protocol);
        assert!(error.message.contains("mp4"), "{}", error.message);
    }

    #[test]
    fn reachability_table() {
        assert_eq!(reachability(&upstream(Fault::Timeout, 0)), Some(false));
        assert_eq!(reachability(&upstream(Fault::Connect, 0)), Some(false));
        assert_eq!(reachability(&upstream(Fault::Status, 500)), Some(false));
        assert_eq!(reachability(&upstream(Fault::Status, 503)), Some(false));
        assert_eq!(reachability(&upstream(Fault::Status, 401)), Some(true));
        assert_eq!(reachability(&upstream(Fault::Status, 404)), Some(true));
        assert_eq!(reachability(&upstream(Fault::Business, 200)), Some(true));
        assert_eq!(reachability(&upstream(Fault::Protocol, 200)), Some(true));
        assert_eq!(
            reachability(&upstream(Fault::MissingKey, 0)),
            None,
            "没发出去的请求不构成观测"
        );
    }

    #[test]
    fn catalog_reachability_table() {
        assert_eq!(catalog_reachability(&HttpError::Timeout("t".into())), Some(false));
        assert_eq!(catalog_reachability(&HttpError::Connect("c".into())), Some(false));
        assert_eq!(catalog_reachability(&HttpError::Body("b".into())), Some(false));
        assert_eq!(catalog_reachability(&HttpError::Status(500)), Some(false));
        assert_eq!(catalog_reachability(&HttpError::Status(403)), Some(true));
    }

    #[test]
    fn net_status_only_reports_flips() {
        let net = NetStatus::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        net.set_listener(Arc::new(RecordingOnline(Arc::clone(&seen))));

        assert!(net.is_online(), "首个请求前为在线");
        net.observe(Some(false));
        net.observe(Some(false));
        assert!(!net.is_online());
        net.observe(None);
        assert!(!net.is_online(), "无观测不改状态");
        net.observe(Some(true));
        net.observe(Some(true));

        assert_eq!(*seen.lock().unwrap(), vec![false, true], "只有翻转才回调");
    }

    #[test]
    fn download_5xx_marks_offline() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            if let Ok(request) = server.recv() {
                let _ = request.respond(tiny_http::Response::empty(500));
            }
        });

        let dir = TempDir::new("http-net-500");
        let http = Http::new(dir.path());
        let seen = Arc::new(Mutex::new(Vec::new()));
        http.net_status()
            .set_listener(Arc::new(RecordingOnline(Arc::clone(&seen))));

        let error = http
            .download(
                &format!("http://127.0.0.1:{port}/x.mp4"),
                &dir.path().join("x.mp4.part"),
            )
            .unwrap_err();

        assert_eq!(error.fault, Fault::Status);
        assert!(!http.net_status().is_online());
        assert_eq!(*seen.lock().unwrap(), vec![false]);
    }

    #[test]
    fn download_404_keeps_online() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            if let Ok(request) = server.recv() {
                let _ = request.respond(tiny_http::Response::empty(404));
            }
        });

        let dir = TempDir::new("http-net-404");
        let http = Http::new(dir.path());
        let seen = Arc::new(Mutex::new(Vec::new()));
        http.net_status()
            .set_listener(Arc::new(RecordingOnline(Arc::clone(&seen))));

        http.download(
            &format!("http://127.0.0.1:{port}/x.mp4"),
            &dir.path().join("x.mp4.part"),
        )
        .unwrap_err();

        assert!(http.net_status().is_online(), "4xx 说明网络通");
        assert!(seen.lock().unwrap().is_empty(), "不翻转就不发事件");
    }
}
