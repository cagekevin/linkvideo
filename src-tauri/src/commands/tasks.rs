//! 任务动作命令：重试、下载、标记丢失、打开文件夹、打开输出目录。
//!
//! 资格复核在 `Service`（读 `view::actions`）；这里只做参数转换、调服务与错误映射。
//! `reveal` / `open_output_dir` 的路径由 `Service` 给，打开动作走 opener。

use serde_json::{Value, json};
use tauri::State;
use tauri_plugin_opener::OpenerExt;

use crate::commands::{AppError, AppHandles, blocking};

fn opener_error(error: impl std::fmt::Display) -> AppError {
    AppError {
        code: "internal".to_string(),
        message: "打开失败".to_string(),
        details: Some(error.to_string()),
    }
}

#[tauri::command]
pub async fn retry_task(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        service.retry_task(&id).map_err(AppError::from)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
pub async fn download_task(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        service.download_task(&id).map_err(AppError::from)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
pub async fn mark_task_lost(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        service.mark_task_lost(&id).map_err(AppError::from)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
pub async fn reveal_task(
    app: tauri::AppHandle,
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let path = service.reveal_target(&id).map_err(AppError::from)?;
        app.opener()
            .reveal_item_in_dir(path)
            .map_err(opener_error)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
pub async fn open_output_dir(
    app: tauri::AppHandle,
    handles: State<'_, AppHandles>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let dir = service.output_dir().to_string_lossy().to_string();
        app.opener()
            .open_path(dir, None::<&str>)
            .map_err(opener_error)?;
        Ok(json!({}))
    })
    .await
}
