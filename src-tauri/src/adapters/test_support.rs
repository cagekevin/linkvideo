//! 单元测试用的临时目录；只在 cfg(test) 下存在。
//!
//! 目录固定在仓库内的 `src-tauri/target/test-tmp`，不走系统 `%TEMP%` / `$TMPDIR`：
//! Windows 上从低完整性目录启动的测试进程写不了中完整性的系统临时目录，
//! 而 `target/` 已被 git 忽略，放在这里不需要任何机器级 ACL / 完整性设置。

use std::fs;
use std::path::{Path, PathBuf};

pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "link-video-{name}-{}-{:08x}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
