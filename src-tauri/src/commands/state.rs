//! 读投影：界面唯一的全量快照入口。

use serde_json::Value;
use tauri::State;

use crate::commands::{AppError, AppHandles};

#[tauri::command]
pub fn get_state(handles: State<'_, AppHandles>) -> Result<Value, AppError> {
    handles.service().ui_state().map_err(AppError::from)
}
