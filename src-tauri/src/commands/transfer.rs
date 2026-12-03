//! 导入导出命令：`.jsonl` 进待发、待发存成 `.jsonl`。
//!
//! 只做 DTO 转换与错误映射；读文件、解析、序列化、落盘都在 `Service` 与 `domain::transfer`。
//! 两条命令都碰磁盘，统一走阻塞池。

use serde_json::{Value, json};
use tauri::State;

use crate::commands::drafts::DraftParamsDto;
use crate::commands::{AppError, AppHandles, blocking};
use crate::domain::transfer::{Format, Params};

#[tauri::command]
pub async fn import_drafts(
    handles: State<'_, AppHandles>,
    path: String,
    params: DraftParamsDto,
) -> Result<Value, AppError> {
    // 提示词清单用编辑区此刻的参数；缺任何一项整份拒绝（PRD：不自动补默认值）。
    let model = params.model.ok_or_else(|| missing("导入前先在编辑区选好模型"))?;
    let resolution = params
        .resolution
        .ok_or_else(|| missing("导入前先在编辑区选好分辨率"))?;
    let duration = params
        .duration
        .ok_or_else(|| missing("导入前先在编辑区选好时长"))?;
    let params = Params {
        model,
        resolution,
        ratio: params.ratio,
        duration,
        voice: params.voice.unwrap_or(false),
    };

    blocking(&handles, move |service| {
        let (ids, format, problems) = service.import_drafts(&path, params).map_err(AppError::from)?;
        Ok(json!({
            "ids": ids,
            "format": format.wire(),
            "problems": problems,
        }))
    })
    .await
}

#[tauri::command]
pub async fn export_drafts(
    handles: State<'_, AppHandles>,
    ids: Vec<String>,
    path: String,
    format: String,
) -> Result<Value, AppError> {
    let format = Format::parse_wire(&format)
        .ok_or_else(|| AppError {
            code: "invalid".to_string(),
            message: format!("不认识的导出格式：{format}"),
            details: Some("只支持 tasks / prompts".to_string()),
        })?;

    blocking(&handles, move |service| {
        let count = service
            .export_drafts(&ids, &path, format)
            .map_err(AppError::from)?;
        Ok(json!({ "count": count }))
    })
    .await
}

fn missing(message: &str) -> AppError {
    AppError {
        code: "missing".to_string(),
        message: message.to_string(),
        details: None,
    }
}
