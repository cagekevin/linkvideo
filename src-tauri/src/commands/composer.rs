//! 编辑区命令：素材探测、粘贴、报价、换模型收敛、加入待发。
//!
//! 只做 DTO ↔ 领域类型转换；校验、算价、准入都在 `Service` / `domain`。
//! 碰磁盘的命令体走阻塞池；`converge_params` 只在内存里收敛，保持同步。

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::commands::{AppError, AppHandles, blocking};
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
pub async fn inspect_assets(
    handles: State<'_, AppHandles>,
    paths: Vec<String>,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let (specs, problems) = service.inspect_assets(paths);
        Ok(json!({ "specs": specs, "problems": problems }))
    })
    .await
}

#[tauri::command]
pub async fn paste_image(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    blocking(&handles, |service| {
        let (specs, problems) = service.paste_image();
        Ok(json!({ "specs": specs, "problems": problems }))
    })
    .await
}

#[tauri::command]
pub async fn quote(
    handles: State<'_, AppHandles>,
    wish: WishDto,
) -> Result<Value, AppError> {
    let wish = Wish::from(wish);
    blocking(&handles, move |service| {
        let (points, problems) = service.quote(wish);
        Ok(json!({ "points": points, "problems": problems }))
    })
    .await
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
pub async fn create_tasks(
    handles: State<'_, AppHandles>,
    tasks: Vec<WishDto>,
) -> Result<Value, AppError> {
    let tasks: Vec<Wish> = tasks.into_iter().map(Wish::from).collect();
    blocking(&handles, move |service| {
        let (ids, problems) = service.create_tasks(tasks);
        Ok(json!({ "ids": ids, "problems": problems }))
    })
    .await
}

/// 「查看将发出的请求体」：与提交共用 `create_body`，图片位置标未解析。
#[tauri::command]
pub async fn preview_request(
    handles: State<'_, AppHandles>,
    id: String,
) -> Result<Value, AppError> {
    blocking(&handles, move |service| {
        let (request, unresolved) = service.preview_request(&id).map_err(AppError::from)?;
        Ok(json!({ "request": request, "unresolved": unresolved }))
    })
    .await
}

/// 「先看示例」：复制示例图进库 + 建一条待发，一次做完。**不发布。**
#[tauri::command]
pub async fn load_example(
    app: tauri::AppHandle,
    handles: State<'_, AppHandles>,
) -> Result<Value, AppError> {
    use tauri::Manager;

    let source = app
        .path()
        .resolve(
            "resources/example.png",
            tauri::path::BaseDirectory::Resource,
        )
        .map_err(|error| AppError {
            code: "storage".to_string(),
            message: "示例图不在安装包里".to_string(),
            details: Some(error.to_string()),
        })?;

    blocking(&handles, move |service| {
        let (value, problems) = service.load_example(&source);
        if value.is_null() {
            return Err(AppError::from_problems(problems));
        }
        Ok(value)
    })
    .await
}
