//! Tauri 命令层：参数转换、错误映射、调 `Service`；不含业务规则。
//!
//! 前端只经 `src/api/` 调这里（plan §5.1）；每个命令的资格复核在 `Service` 内完成。

pub mod composer;
pub mod state;

use std::sync::Arc;

use serde::Serialize;

use crate::app::service::Service;
use crate::domain::problem::Problem;

/// 前端唯一错误形状；`code` 取 `ProblemKind` 的 wire，不另造字符串。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: String,
    pub message: String,
    pub details: Option<String>,
}

impl From<Problem> for AppError {
    fn from(problem: Problem) -> Self {
        Self {
            code: problem.kind.wire().to_string(),
            message: problem.message,
            details: problem.detail,
        }
    }
}

/// 命令共享状态：业务入口只有 `Service` 一个。
pub struct AppHandles {
    service: Arc<Service>,
}

impl AppHandles {
    pub fn new(service: Arc<Service>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &Service {
        &self.service
    }
}
