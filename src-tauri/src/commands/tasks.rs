//! 任务动作命令：重试、下载、打开文件夹、打开输出目录、打开日志目录、诊断信息、关于。
//!
//! 资格复核在 `Service`（读 `view::actions`）；这里只做参数转换、调服务与错误映射。
//! 三条打开命令的路径都由 `Service` 给，打开动作走 opener，失败映射同一套。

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

/// 帮助菜单第三项：日志目录同样由 `Service` 给，命令层不拼路径。
#[tauri::command]
pub async fn open_log_dir(
    app: tauri::AppHandle,
    handles: State<'_, AppHandles>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let dir = service.log_dir().to_string_lossy().to_string();
        app.opener()
            .open_path(dir, None::<&str>)
            .map_err(opener_error)?;
        Ok(json!({}))
    })
    .await
}

/// 诊断文本：服务端拼好的整段，前端只显示与复制（plan 12 §0.3）。
#[tauri::command]
pub fn diagnostics(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    Ok(json!({ "text": handles.service().diagnostics() }))
}

/// 版本与运行环境；标识符取自 `tauri.conf.json`，不在这里写第二份。
#[tauri::command]
pub fn about(app: tauri::AppHandle) -> Result<Value, AppError> {
    let info = app.package_info();
    Ok(json!({
        "version": info.version.to_string(),
        "identifier": app.config().identifier,
        "runtime": format!("Tauri {} · {}", tauri::VERSION, crate::adapters::host::os_summary()),
    }))
}
