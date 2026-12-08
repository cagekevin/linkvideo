//! 本地模型清单的唯一持有者：启动读 `data/models.json`，缺文件写内置 5 项后继续。
//!
//! 不做什么：不提供第二个写入口（`save`），不改清单内容，不把坏文件降级成默认值。
//! 边界：只有 `startup::finish` 调 `load`；读出的能力交给 `CatalogStore`，价格仍走上游。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::adapters::clock::{Clock, RealClock};
use crate::adapters::fs::{long_path, write_atomic};
use crate::domain::catalog::{
    default_local_models, validate_local_models, LocalModel, LocalModelList,
};
use crate::domain::problem::Problem;

pub struct ModelListStore {
    models: Arc<Vec<LocalModel>>,
}

impl ModelListStore {
    pub fn load(root: &Path) -> Result<Self, Problem> {
        let path = long_path(&model_list_path(root));
        let now = RealClock.wall_ms();
        let list = if path.exists() {
            let text = std::fs::read_to_string(&path)
                .map_err(|error| Problem::storage_at(now, "读取 data/models.json 失败", Some(error.to_string())))?;
            let list: LocalModelList = serde_json::from_str(&text).map_err(|error| {
                Problem::invalid_at(now, format!("data/models.json 不是合法 JSON: {error}"))
            })?;
            validate_local_models(&list, now).map_err(|problems| {
                let detail = problems
                    .iter()
                    .map(|problem| problem.message.as_str())
                    .collect::<Vec<_>>()
                    .join("；");
                Problem::invalid_at(now, format!("data/models.json 无效: {detail}"))
            })?;
            list
        } else {
            let list = default_local_models();
            let bytes = serde_json::to_vec_pretty(&list).map_err(|error| {
                Problem::invalid_at(now, format!("模型清单序列化失败: {error}"))
            })?;
            write_atomic(&path, &bytes)
                .map_err(|error| Problem::storage_at(now, "写入 data/models.json 失败", Some(error.to_string())))?;
            list
        };

        Ok(Self {
            models: Arc::new(list.models),
        })
    }

    pub fn models(&self) -> &[LocalModel] {
        &self.models
    }
}

fn model_list_path(root: &Path) -> PathBuf {
    root.join("data").join("models.json")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::adapters::test_support::TempDir;

    fn dir() -> TempDir {
        let dir = TempDir::new("model-list");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        dir
    }

    fn write(dir: &TempDir, body: &str) {
        fs::write(dir.path().join("data/models.json"), body).unwrap();
    }

    #[test]
    fn missing_file_writes_defaults_and_reload_reads_them() {
        let dir = dir();
        let store = ModelListStore::load(dir.path()).unwrap();

        assert_eq!(store.models().len(), 5);
        assert!(dir.path().join("data/models.json").exists());
        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.path().join("data/models.json")).unwrap())
                .unwrap();
        assert_eq!(raw["schemaVersion"], 1);
        assert_eq!(raw["models"][4]["code"], "AIGC_MINIMAX_H3");

        drop(store);
        let again = ModelListStore::load(dir.path()).unwrap();
        assert_eq!(again.models().len(), 5);
    }

    #[test]
    fn bad_schema_blocks_load() {
        let dir = dir();
        write(&dir, r#"{"schemaVersion":99,"models":[]}"#);

        let problem = ModelListStore::load(dir.path()).err().unwrap();
        assert!(problem.message.contains("schemaVersion"), "{}", problem.message);
    }

    #[test]
    fn empty_models_blocks_load() {
        let dir = dir();
        write(&dir, r#"{"schemaVersion":1,"models":[]}"#);

        let problem = ModelListStore::load(dir.path()).err().unwrap();
        assert!(problem.message.contains("models"), "{}", problem.message);
    }

    #[test]
    fn manual_edit_is_the_only_source_after_first_run() {
        let dir = dir();
        let mut list = default_local_models();
        list.models.truncate(1);
        write(&dir, &serde_json::to_string(&list).unwrap());

        let store = ModelListStore::load(dir.path()).unwrap();
        assert_eq!(store.models().len(), 1);
        assert_eq!(store.models()[0].code, "GEMINI_OMNI_FLASH_1_1");
    }
}
