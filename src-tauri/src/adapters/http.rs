//! 目录上游的唯一 HTTP 适配器。其他代码不许建 client、不许直接 `reqwest`。
//!
//! 上游是免费 GET，不带 Authorization；Referer / UA 是对方文档要求的浏览器形状。

use std::time::Duration;

use reqwest::blocking::Client;

const CATALOG_URL: &str =
    "https://ai-api.linkfox.com/image/video/model/config/list?bizType=30";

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

/// 唯一持有 `reqwest::blocking::Client` 的适配器。
///
/// client 构建失败不在启动时 panic：记成一次 `Connect` 错误，目录退回缓存 / 空目录。
pub(crate) struct Http {
    client: Result<Client, String>,
}

impl Http {
    pub(crate) fn new() -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| error.to_string());
        Self { client }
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
            .header("Referer", "https://wiki.linkfox.com/")
            .header("User-Agent", "Mozilla/5.0")
            .send()
            .map_err(classify_send)?;

        let status = response.status();
        if !status.is_success() {
            return Err(HttpError::Status(status.as_u16()));
        }

        response.text().map_err(classify_body)
    }
}

fn classify_send(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        HttpError::Timeout(error.to_string())
    } else {
        HttpError::Connect(error.to_string())
    }
}

fn classify_body(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        HttpError::Timeout(error.to_string())
    } else {
        HttpError::Body(error.to_string())
    }
}
