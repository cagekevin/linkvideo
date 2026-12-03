//! 素材库命令：清单、缩略图、加库、删库、从任务归档、清空缩略图缓存。
//!
//! 只做参数转换与错误映射；扫描、复制、删除、容量判据都在 `app::library` / `app::thumbs`。
//! 全部碰磁盘，命令体统一走阻塞池。

use serde_json::{Value, json};
use tauri::State;

use crate::commands::{AppError, AppHandles, blocking};

#[tauri::command]
pub async fn list_library(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    blocking(&handles, |service| {
        let items = service.list_library().map_err(AppError::from)?;
        // 不带 `problems`：扫描库没有「部分失败」这回事，有问题就是命令级错误。
        Ok(json!({ "items": items }))
    })
    .await
}

/// 批量取缩略图；`names` 超过 200 个整批拒绝（契约层常量见 `src/api/commands.ts`）。
#[tauri::command]
pub async fn library_thumbs(
    handles: State<'_, AppHandles>,
    names: Vec<String>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let thumbs = service
            .library_thumbs(&names)
            .map_err(AppError::from)?;
        let thumbs: Vec<Value> = thumbs
            .into_iter()
            .map(|(name, path)| {
                json!({
                    "name": name,
                    "absPath": path.map(|path| path.to_string_lossy().to_string()),
                })
            })
            .collect();
        Ok(json!({ "thumbs": thumbs }))
    })
    .await
}

/// 手动加库：只收图片，先校验再复制。返回库里的新文件名。
#[tauri::command]
pub async fn add_to_library(
    handles: State<'_, AppHandles>,
    paths: Vec<String>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let (specs, problems) = service.add_to_library(paths);
        let added: Vec<String> = specs
            .into_iter()
            .filter_map(|spec| match &spec.source {
                crate::domain::spec::Source::Local(path) => path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string()),
                crate::domain::spec::Source::Url(_) => None,
            })
            .collect();
        Ok(json!({ "added": added, "problems": problems }))
    })
    .await
}

#[tauri::command]
pub async fn delete_library_item(
    handles: State<'_, AppHandles>,
    name: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        service
            .delete_library_item(&name)
            .map_err(AppError::from)?;
        Ok(json!({}))
    })
    .await
}

/// 从任务卡存进素材库：归档产物（`Done` 时是 mp4），复核 `can_save_to_library`。
#[tauri::command]
pub async fn save_task_to_library(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let (name, kind) = service
            .save_task_to_library(&id)
            .map_err(AppError::from)?;
        Ok(json!({ "name": name, "kind": kind.wire() }))
    })
    .await
}

#[tauri::command]
pub async fn clear_thumb_cache(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    blocking(&handles, |service| {
        let (removed, bytes) = service.clear_thumb_cache().map_err(AppError::from)?;
        Ok(json!({ "removed": removed, "bytes": bytes }))
    })
    .await
}
