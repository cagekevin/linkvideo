//! 预设命令：清单、保存、删除、套用。
//!
//! 只做 DTO 转换与错误映射；清单读写、素材副本、显示名都在 `app::presets`。
//! 全部碰磁盘，命令体统一走阻塞池。

use serde_json::{Value, json};
use tauri::State;

use crate::app::presets::{PresetDraft, display_name};
use crate::commands::{AppError, AppHandles, blocking};
use crate::domain::spec::Spec;

#[tauri::command]
pub async fn list_presets(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    blocking(&handles, |service| Ok(service.list_presets())).await
}

/// 保存（新建或改）。校验失败返回 `{ id: null, problems }`，不是命令级错误。
#[tauri::command]
pub async fn save_preset(
    handles: State<'_, AppHandles>,
    id: Option<String>,
    name: Option<String>,
    text: String,
    images: Vec<Spec>,
) -> Result<Value, AppError> {
    let draft = PresetDraft {
        id,
        name,
        text,
        images,
    };
    blocking(&handles, move |service| match service.save_preset(draft) {
        Ok(preset) => Ok(json!({
            "id": preset.id,
            "displayName": display_name(preset.name.as_deref(), &preset.text),
            "problems": [],
        })),
        Err(problems) => Ok(json!({ "id": null, "problems": problems })),
    })
    .await
}

#[tauri::command]
pub async fn delete_preset(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        service.delete_preset(&id).map_err(AppError::from)?;
        Ok(json!({}))
    })
    .await
}

/// 套用：正文 + 素材一次给全；缺的素材跳过并带一句提示。
#[tauri::command]
pub async fn apply_preset(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let (text, specs, missing, message) = service.apply_preset(&id).map_err(AppError::from)?;
        Ok(json!({
            "text": text,
            "specs": specs,
            "missing": missing,
            "message": message,
        }))
    })
    .await
}
