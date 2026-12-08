//! 配置的唯一持有者。程序写走 save；手改文件只在下一次启动或 reload 生效。

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use crate::adapters::clock::{Clock, RealClock};
use crate::adapters::fs::{long_path, write_atomic_durable};
use crate::domain::config::Config;
use crate::domain::problem::Problem;

pub struct ConfigStore {
    path: PathBuf,
    inner: RwLock<Arc<Config>>,
}

impl ConfigStore {
    pub fn load(root: &Path) -> Result<Self, Problem> {
        let path = long_path(&config_path(root));
        let config = load_config_file(&path, RealClock.wall_ms())?;
        Ok(Self {
            path,
            inner: RwLock::new(Arc::new(config)),
        })
    }

    pub fn get(&self) -> Arc<Config> {
        let guard = self.inner.read().unwrap_or_else(|error| error.into_inner());
        Arc::clone(&guard)
    }

    pub fn save(&self, next: Config) -> Result<(), Problem> {
        let now = RealClock.wall_ms();
        next.validate(now)?;
        let bytes = serde_json::to_vec_pretty(&next)
            .map_err(|error| Problem::invalid_at(now, format!("配置序列化失败: {error}")))?;
        write_atomic_durable(&self.path, &bytes)
            .map_err(|error| Problem::storage_at(now, "写入配置失败", Some(error.to_string())))?;

        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        *guard = Arc::new(next);
        Ok(())
    }

    pub fn reload(&self) -> Result<Arc<Config>, Problem> {
        let config = load_config_file(&self.path, RealClock.wall_ms())?;
        let next = Arc::new(config);
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|error| error.into_inner());
        *guard = Arc::clone(&next);
        Ok(next)
    }
}

fn config_path(root: &Path) -> PathBuf {
    root.join("data").join("config.json")
}

fn load_config_file(path: &Path, now: u64) -> Result<Config, Problem> {
    if !path.exists() {
        return Ok(Config::default());
    }

    let text = std::fs::read_to_string(path)
        .map_err(|error| Problem::storage_at(now, "读取配置失败", Some(error.to_string())))?;
    let config: Config = serde_json::from_str(&text)
        .map_err(|error| Problem::invalid_at(now, format!("配置 JSON 无效: {error}")))?;
    config.validate(now)?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use serde_json::Value;

    use super::*;
    use crate::adapters::fs::{FailMode, clear_fail_mode, set_fail_mode};
    use crate::adapters::test_support::TempDir;
    use crate::domain::config::{NameFormat, SoundOnFinish};

    fn store() -> (TempDir, ConfigStore) {
        let dir = TempDir::new("config");
        fs::create_dir_all(dir.path().join("data")).unwrap();
        let store = ConfigStore::load(dir.path()).unwrap();
        (dir, store)
    }

    fn write_config(dir: &TempDir, text: &str) {
        fs::write(dir.path().join("data/config.json"), text).unwrap();
    }

    #[test]
    fn config_defaults_match_prd() {
        let (dir, store) = store();
        let config = store.get();

        assert_eq!(config.concurrency, 10);
        assert_eq!(config.submit_interval_ms, 0);
        assert_eq!(config.task_timeout_min, 20);
        assert_eq!(config.max_timeouts, 3);
        assert_eq!(config.poll_interval_sec, 10);
        assert_eq!(config.max_attempts, 3);
        assert_eq!(config.download_retries, 3);
        assert_eq!(config.rate_limit_alert_hours, 6);
        assert_eq!(config.defaults.model, "GEMINI_OMNI_FLASH_1_1");
        assert_eq!(config.defaults.resolution, "720P");
        assert_eq!(config.defaults.ratio.as_deref(), Some("9:16"));
        assert_eq!(config.defaults.duration, 5);
        assert_eq!(config.output_dir, "output");
        assert!(config.date_subdir);
        assert_eq!(config.name_format, NameFormat::SummaryId);
        assert!(config.clear_editor_after_queue);
        assert!(config.confirm_before_publish);
        assert!(config.confirm_preset_overwrite);
        assert!(config.confirm_delete_running);
        assert!(config.notify_on_finish);
        assert_eq!(config.sound_on_finish, SoundOnFinish::Off);
        assert!(config.last_notified_batch.is_none());

        drop(dir);
    }

    #[test]
    fn config_partial_edit_uses_defaults() {
        let (dir, _) = store();
        write_config(&dir, r#"{"notifyOnFinish":false}"#);
        let config = ConfigStore::load(dir.path()).unwrap().get();

        assert!(!config.notify_on_finish);
        assert_eq!(config.concurrency, 10);
        assert_eq!(config.defaults.resolution, "720P");
        assert_eq!(config.sound_on_finish, SoundOnFinish::Off);
    }

    #[test]
    fn config_invalid_values_rejected() {
        let (dir, _) = store();
        write_config(&dir, r#"{"concurrency":0}"#);
        assert!(ConfigStore::load(dir.path()).is_err());

        write_config(&dir, r#"{"taskTimeoutMin":61}"#);
        assert!(ConfigStore::load(dir.path()).is_err());

        write_config(&dir, r#"{"pollIntervalSec":9}"#);
        assert!(ConfigStore::load(dir.path()).is_err());
    }

    #[test]
    fn config_bad_name_template_rejected() {
        let (dir, _) = store();
        write_config(&dir, r#"{"nameFormat":"custom","nameTemplate":"{nope}"}"#);
        let error = ConfigStore::load(dir.path()).err().unwrap();
        assert!(error.message.contains("占位符"), "{}", error.message);
    }

    #[test]
    fn config_unknown_key_rejected() {
        let (dir, _) = store();
        write_config(&dir, r#"{"concurreny":2}"#);
        let error = ConfigStore::load(dir.path()).err().unwrap();
        assert!(error.message.contains("unknown field") || error.message.contains("concurreny"));

        write_config(&dir, r#"{"models":["SEED_MINI"]}"#);
        let error = ConfigStore::load(dir.path()).err().unwrap();
        assert!(error.message.contains("models"), "{}", error.message);
    }

    #[test]
    fn config_bad_json_errors_without_reset() {
        let (dir, store) = store();
        let before = store.get();
        write_config(&dir, "{not json");

        assert!(store.reload().is_err());
        assert_eq!(store.get().concurrency, before.concurrency);
    }

    #[test]
    fn config_save_updates_memory_and_disk() {
        let (dir, store) = store();
        let mut next = (*store.get()).clone();
        next.concurrency = 5;
        store.save(next).unwrap();

        assert_eq!(store.get().concurrency, 5);
        let value: Value =
            serde_json::from_str(&fs::read_to_string(dir.path().join("data/config.json")).unwrap())
                .unwrap();
        assert_eq!(value["concurrency"], 5);
    }

    #[test]
    fn config_save_failure_keeps_old_file_and_memory() {
        let (dir, store) = store();

        let mut first = (*store.get()).clone();
        first.concurrency = 5;
        store.save(first).unwrap();
        let old_bytes = fs::read(dir.path().join("data/config.json")).unwrap();
        let old_concurrency = store.get().concurrency;

        let mut next = (*store.get()).clone();
        next.concurrency = 9;
        set_fail_mode(FailMode::BeforeRename);
        let result = store.save(next);
        clear_fail_mode();

        assert!(result.is_err());
        assert_eq!(
            fs::read(dir.path().join("data/config.json")).unwrap(),
            old_bytes
        );
        assert_eq!(store.get().concurrency, old_concurrency);
    }

    #[test]
    fn config_manual_edit_not_seen_until_reload() {
        let (dir, store) = store();
        write_config(&dir, r#"{"concurrency":7}"#);

        assert_eq!(store.get().concurrency, 10);
        let reloaded = store.reload().unwrap();
        assert_eq!(reloaded.concurrency, 7);
        assert_eq!(store.get().concurrency, 7);
    }

    #[test]
    fn config_reload_picks_manual_edit() {
        let (dir, store) = store();
        write_config(&dir, r#"{"concurrency":8}"#);

        store.reload().unwrap();
        assert_eq!(store.get().concurrency, 8);
    }

    #[test]
    fn config_lock_poison_recovers() {
        let (_dir, store) = store();
        let shared = Arc::new(store);

        let poison = Arc::clone(&shared);
        let _ = std::thread::spawn(move || {
            let _guard = poison.inner.write().unwrap();
            panic!("poison config lock");
        })
        .join();

        assert_eq!(shared.get().concurrency, 10);
        let mut next = (*shared.get()).clone();
        next.concurrency = 3;
        shared.save(next).unwrap();
        assert_eq!(shared.get().concurrency, 3);
    }
}
