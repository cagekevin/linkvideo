//! 凭据与目录命令：保存即验证，失败原样返回；队列继续只调 `Runner::resume`。

use serde_json::{Value, json};
use tauri::State;

use crate::app::service::SettingsPatch;
use crate::commands::{AppError, AppHandles, blocking};
use crate::domain::config::{Defaults, NameFormat};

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

/// 设置改动集：只含 PRD 暴露的字段；缺省 = 这一项不动。
///
/// `deny_unknown_fields` 是故意的：内部字段（`models` / `notifyOnFinish` / 超时等）
/// 误传就报错，不静默忽略 —— 否则前端以为改了，实际没改。
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatchDto {
    pub defaults: Option<Defaults>,
    pub output_dir: Option<String>,
    pub date_subdir: Option<bool>,
    pub name_format: Option<NameFormat>,
    pub name_template: Option<String>,
    pub concurrency: Option<usize>,
    pub max_attempts: Option<u32>,
    pub clear_editor_after_queue: Option<bool>,
    pub confirm_before_publish: Option<bool>,
    pub confirm_preset_overwrite: Option<bool>,
}

impl From<SettingsPatchDto> for SettingsPatch {
    fn from(dto: SettingsPatchDto) -> Self {
        Self {
            defaults: dto.defaults,
            output_dir: dto.output_dir,
            date_subdir: dto.date_subdir,
            name_format: dto.name_format,
            name_template: dto.name_template,
            concurrency: dto.concurrency,
            max_attempts: dto.max_attempts,
            clear_editor_after_queue: dto.clear_editor_after_queue,
            confirm_before_publish: dto.confirm_before_publish,
            confirm_preset_overwrite: dto.confirm_preset_overwrite,
        }
    }
}

/// 写配置：校验失败一字节不写；成功返回新配置快照（与 `get_state.config` 同形状）。
#[tauri::command]
pub async fn update_settings(
    handles: State<'_, AppHandles>,
    patch: SettingsPatchDto,
) -> Result<Value, AppError> {
    let patch = SettingsPatch::from(patch);
    blocking(&handles, move |service| {
        service.update_settings(patch).map_err(AppError::from)
    })
    .await
}
