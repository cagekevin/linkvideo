//! Tauri 命令层：参数转换、错误映射、调 `Service`；不含业务规则。
//!
//! 前端只经 `src/api/` 调这里（plan §5.1）；每个命令的资格复核在 `Service` 内完成。

pub mod composer;
pub mod drafts;
pub mod library;
pub mod presets;
pub mod settings;
pub mod state;
pub mod tasks;
pub mod transfer;

use std::sync::Arc;

use serde::Serialize;

use crate::app::service::Service;
use crate::domain::problem::{Problem, Subject};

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

impl AppError {
    /// 整批失败的唯一展平点：`message` 给界面一句话，`details` 保留每条原文与序号。
    ///
    /// 业务层保留 `Vec<Problem>`（每条带自己的 `subject`），只有这里按契约压成单条错误。
    pub fn from_problems(problems: Vec<Problem>) -> Self {
        let message = if problems.is_empty() {
            "请求被拒绝".to_string()
        } else {
            problems
                .iter()
                .map(|problem| problem.message.as_str())
                .collect::<Vec<_>>()
                .join("；")
        };
        let details = problems
            .iter()
            .map(|problem| match &problem.subject {
                Some(Subject::DraftOrder(index)) => {
                    format!("第 {} 条：{}", index + 1, problem.message)
                }
                _ => problem.message.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            code: problems
                .first()
                .map(|problem| problem.kind.wire().to_string())
                .unwrap_or_else(|| "invalid".to_string()),
            message,
            details: if details.is_empty() { None } else { Some(details) },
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

    pub fn service_arc(&self) -> Arc<Service> {
        Arc::clone(&self.service)
    }
}

/// 碰磁盘 / 网络的命令体统一从这里进阻塞池：不占主线程，也不占 async 运行时 worker。
///
/// 与 `#[tauri::command(async)]` 的区别：那个只是把同步函数丢给运行时线程，阻塞调用照样
/// 霸占 worker；`spawn_blocking` 用的是专门的阻塞池。返回值与同步命令一致，契约不变。
pub(crate) async fn blocking<T, F>(handles: &AppHandles, work: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(Arc<Service>) -> Result<T, AppError> + Send + 'static,
{
    let service = handles.service_arc();
    tauri::async_runtime::spawn_blocking(move || work(service))
        .await
        .map_err(|error| AppError {
            code: "internal".to_string(),
            message: "命令线程没有返回结果".to_string(),
            details: Some(error.to_string()),
        })?
}
