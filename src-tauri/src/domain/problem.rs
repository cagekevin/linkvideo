//! 全程序唯一的错误形状。生产者一次说清 kind/message/detail，消费者只转发。

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Problem {
    pub kind: ProblemKind,
    pub message: String,
    pub detail: Option<String>,
    pub retryable: bool,
    pub field: Option<String>,
    pub allowed: Vec<String>,
    pub alternatives: Vec<String>,
    pub subject: Option<Subject>,
    pub at: u64,
}

impl Problem {
    /// 领域内部错误；`at` 由调用方的 Clock 传入，不读全局钟。
    pub fn internal_at(now: u64, message: impl Into<String>) -> Self {
        Self::new_at(ProblemKind::Internal, now, message)
    }

    /// 输入/配置校验错误；`at` 由调用方传入。
    pub fn invalid_at(now: u64, message: impl Into<String>) -> Self {
        Self::new_at(ProblemKind::Invalid, now, message)
    }

    /// 本地存储/读取错误；`detail` 放 errno 或原始错误。
    pub fn storage_at(now: u64, message: impl Into<String>, detail: Option<String>) -> Self {
        let mut problem = Self::new_at(ProblemKind::Storage, now, message);
        problem.detail = detail;
        problem
    }

    pub fn not_found_at(now: u64, message: impl Into<String>) -> Self {
        Self::new_at(ProblemKind::NotFound, now, message)
    }

    /// 缺字段；`field` 只负责高亮。
    pub fn missing_at(now: u64, field: &str, message: impl Into<String>) -> Self {
        let mut problem = Self::new_at(ProblemKind::Missing, now, message);
        problem.field = Some(field.to_string());
        problem
    }

    /// 字段值不合法；`allowed` 是该字段的可选值。
    pub fn invalid_field_at(
        now: u64,
        field: &str,
        message: impl Into<String>,
        allowed: Vec<String>,
    ) -> Self {
        let mut problem = Self::new_at(ProblemKind::Invalid, now, message);
        problem.field = Some(field.to_string());
        problem.allowed = allowed;
        problem
    }

    fn new_at(kind: ProblemKind, now: u64, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            detail: None,
            retryable: false,
            field: None,
            allowed: Vec::new(),
            alternatives: Vec::new(),
            subject: None,
            at: now,
        }
    }
}

impl ProblemKind {
    /// wire 名：错误码只在这一处定义，`AppError.code` 与 JSON 序列化同源。
    pub fn wire(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Missing => "missing",
            Self::NotFound => "not_found",
            Self::TooLarge => "too_large",
            Self::Network => "network",
            Self::Upstream5xx => "upstream5xx",
            Self::Upstream4xx => "upstream4xx",
            Self::Auth => "auth",
            Self::ContentReview => "content_review",
            Self::NoArtifact => "no_artifact",
            Self::Expired => "expired",
            Self::Upload => "upload",
            Self::Download => "download",
            Self::Verify => "verify",
            Self::Storage => "storage",
            Self::Internal => "internal",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    Invalid,
    Missing,
    NotFound,
    TooLarge,
    Network,
    Upstream5xx,
    Upstream4xx,
    Auth,
    ContentReview,
    NoArtifact,
    Expired,
    Upload,
    Download,
    Verify,
    Storage,
    Internal,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Task(String),
    RequestIndex(usize),
    DraftOrder(usize),
    SpecIndex(usize),
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SubjectRef<'a> {
    Task { id: &'a str },
    RequestIndex { index: usize },
    DraftOrder { index: usize },
    SpecIndex { index: usize },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum SubjectOwned {
    Task { id: String },
    RequestIndex { index: usize },
    DraftOrder { index: usize },
    SpecIndex { index: usize },
}

impl Serialize for Subject {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Task(id) => SubjectRef::Task { id }.serialize(serializer),
            Self::RequestIndex(index) => {
                SubjectRef::RequestIndex { index: *index }.serialize(serializer)
            }
            Self::DraftOrder(index) => {
                SubjectRef::DraftOrder { index: *index }.serialize(serializer)
            }
            Self::SpecIndex(index) => SubjectRef::SpecIndex { index: *index }.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Subject {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match SubjectOwned::deserialize(deserializer)? {
            SubjectOwned::Task { id } => Self::Task(id),
            SubjectOwned::RequestIndex { index } => Self::RequestIndex(index),
            SubjectOwned::DraftOrder { index } => Self::DraftOrder(index),
            SubjectOwned::SpecIndex { index } => Self::SpecIndex(index),
        })
    }
}
