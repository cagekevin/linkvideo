//! 待发命令：改、复制、重排、批量改参数、批量删除、发布。
//!
//! 只做 DTO ↔ 领域类型转换与错误映射；资格复核、集合校验都在 `Service` / `AppState`。
//! 全部碰磁盘，命令体统一走阻塞池。

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::app::service::DraftParams;
use crate::commands::composer::WishDto;
use crate::commands::{AppError, AppHandles, blocking};
use crate::domain::validate::Wish;

/// 批量改参数的入参：缺省即「这一项不动」，不替用户补默认值。
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftParamsDto {
    pub model: Option<String>,
    pub resolution: Option<String>,
    pub ratio: Option<String>,
    pub duration: Option<u32>,
    pub voice: Option<bool>,
}

impl From<DraftParamsDto> for DraftParams {
    fn from(dto: DraftParamsDto) -> Self {
        Self {
            model: dto.model,
            resolution: dto.resolution,
            ratio: dto.ratio,
            duration: dto.duration,
            voice: dto.voice,
        }
    }
}

#[tauri::command]
pub async fn update_draft(
    handles: State<'_, AppHandles>,
    id: String,
    task: WishDto,
) -> Result<Value, AppError> {
    let wish = Wish::from(task);
    blocking(&handles, move |service| {
        let (saved, problems) = service
            .update_draft(&id, wish)
            .map_err(AppError::from)?;
        Ok(json!({ "id": saved, "problems": problems }))
    })
    .await
}

#[tauri::command]
pub async fn copy_draft(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let id = service.copy_draft(&id).map_err(AppError::from)?;
        Ok(json!({ "id": id }))
    })
    .await
}

#[tauri::command]
pub async fn reorder_drafts(
    handles: State<'_, AppHandles>,
    ids: Vec<String>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        service.reorder_drafts(&ids).map_err(AppError::from)?;
        Ok(json!({}))
    })
    .await
}

#[tauri::command]
pub async fn apply_draft_params(
    handles: State<'_, AppHandles>,
    ids: Vec<String>,
    params: DraftParamsDto,
) -> Result<Value, AppError> {
    let params = DraftParams::from(params);
    blocking(&handles, move |service| {
        let (updated, problems) = service.apply_draft_params(&ids, &params);
        Ok(json!({ "updated": updated, "problems": problems }))
    })
    .await
}

#[tauri::command]
pub async fn delete_tasks(
    handles: State<'_, AppHandles>,
    ids: Vec<String>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let (deleted, skipped) = service.delete_tasks(&ids).map_err(AppError::from)?;
        Ok(json!({ "deleted": deleted, "skipped": skipped }))
    })
    .await
}

#[tauri::command]
pub async fn quote_publish(
    handles: State<'_, AppHandles>,
    ids: Vec<String>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let (total, problems) = service
            .quote_publish(&ids)
            .map_err(AppError::from)?;
        Ok(json!({ "total": total, "problems": problems }))
    })
    .await
}

#[tauri::command]
pub async fn publish_drafts(
    handles: State<'_, AppHandles>,
    ids: Vec<String>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let batch_id = service
            .publish_drafts(&ids)
            .map_err(AppError::from_problems)?;
        Ok(json!({ "batchId": batch_id }))
    })
    .await
}
