//! 上游 HTTP 的唯一适配器：目录、上传、建单、查询、下载。
//!
//! 其他代码不许建 client、不许直接 `reqwest`。上游 JSON 字段名只出现在本文件，
//! 执行器只读 typed 结果；业务码与 HTTP 状态在这里收敛成 `Fault`。

use std::io::Read;
use std::path::Path;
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
    api_key: Option<String>,
}

impl Http {
    pub(crate) fn new(root: &Path) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|error| error.to_string());
        Self {
            client,
            api_key: read_api_key(root),
        }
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

    fn api_key(&self) -> Result<&str, UpstreamError> {
        self.api_key.as_deref().ok_or_else(|| UpstreamError {
            http_status: 0,
            code: None,
            message: "data/.env 没有 LINKFOX_API_KEY".into(),
            raw: String::new(),
            fault: Fault::MissingKey,
        })
    }

    fn post_json(&self, path: &str, body: &Value) -> Result<(Value, String), UpstreamError> {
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

    use super::*;
    use crate::adapters::test_support::TempDir;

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
        assert_eq!(http.api_key.as_deref(), Some("sk-test"));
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
}
