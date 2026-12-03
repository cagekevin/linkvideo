//! 编辑区命令：素材探测、粘贴、报价、换模型收敛、加入待发。
//!
//! 只做 DTO ↔ 领域类型转换；校验、算价、准入都在 `Service` / `domain`。

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::commands::{AppError, AppHandles};
use crate::domain::config::Defaults;
use crate::domain::spec::Spec;
use crate::domain::validate::{Ratio, Wish};

/// 前端 `Wish`：`ratio` 是可选字符串，`images` 是 `inspect_assets` 产出的 `Spec[]`。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WishDto {
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub resolution: Option<String>,
    pub ratio: Option<String>,
    pub duration: Option<u32>,
    pub voice: Option<bool>,
    #[serde(default)]
    pub images: Vec<Spec>,
}

impl From<WishDto> for Wish {
    fn from(dto: WishDto) -> Self {
        Self {
            images: dto.images,
            model: dto.model,
            resolution: dto.resolution,
            ratio: dto.ratio.map(Ratio::Value).unwrap_or(Ratio::NotChosen),
            duration: dto.duration,
            prompt: dto.prompt,
            voice: dto.voice,
        }
    }
}

#[tauri::command]
pub fn inspect_assets(
    handles: State<'_, AppHandles>,
    paths: Vec<String>,
) -> Result<Value, AppError> {
    let (specs, problems) = handles.service().inspect_assets(paths);
    Ok(json!({ "specs": specs, "problems": problems }))
}

#[tauri::command]
pub fn paste_image(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    let (specs, problems) = handles.service().paste_image();
    Ok(json!({ "specs": specs, "problems": problems }))
}

#[tauri::command]
pub fn quote(handles: State<'_, AppHandles>, wish: WishDto) -> Result<Value, AppError> {
    let (points, problems) = handles.service().quote(wish.into());
    Ok(json!({ "points": points, "problems": problems }))
}

#[tauri::command]
pub fn converge_params(
    handles: State<'_, AppHandles>,
    model: String,
    defaults: Defaults,
) -> Result<Value, AppError> {
    let (defaults, hints) = handles
        .service()
        .converge_params(&model, &defaults)
        .map_err(AppError::from)?;
    Ok(json!({ "defaults": defaults, "hints": hints }))
}

#[tauri::command]
pub fn create_tasks(
    handles: State<'_, AppHandles>,
    tasks: Vec<WishDto>,
) -> Result<Value, AppError> {
    let (ids, problems) = handles
        .service()
        .create_tasks(tasks.into_iter().map(Wish::from).collect());
    Ok(json!({ "ids": ids, "problems": problems }))
}
