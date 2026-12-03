//! 凭据与目录命令：保存即验证，失败原样返回；队列继续只调 `Runner::resume`。

use serde_json::{Value, json};
use tauri::State;

use crate::commands::{AppError, AppHandles, blocking};

#[tauri::command]
pub async fn set_api_key(
    handles: State<'_, AppHandles>,
    key: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        service.set_api_key(&key).map_err(AppError::from_problems)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
pub async fn refresh_catalog(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    blocking(&handles, |service| {
        service.refresh_catalog().map_err(AppError::from_problems)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
pub fn resume_queue(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    handles.service().resume_queue();
    Ok(json!({}))
}
