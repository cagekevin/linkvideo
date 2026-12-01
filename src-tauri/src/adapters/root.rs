//! 工作区根探测。先真实建 data/ 再写 .writable-test，验完删除。

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

/// 候选按顺序探测；任何 probe 错误都试下一个，全部失败才返回错误。
pub fn choose_root(candidates: &[PathBuf]) -> io::Result<PathBuf> {
    let mut last_error = None;
    for candidate in candidates {
        match probe_writable(candidate) {
            Ok(true) => return Ok(candidate.clone()),
            Ok(false) => {}
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error
        .unwrap_or_else(|| io::Error::new(ErrorKind::PermissionDenied, "没有可写的数据目录")))
}

/// 纯选择逻辑；测试注入 probe，不碰真实目录。
pub fn choose_root_with<F>(candidates: &[PathBuf], mut probe: F) -> Option<PathBuf>
where
    F: FnMut(&Path) -> bool,
{
    candidates.iter().find(|c| probe(c)).cloned()
}

/// 真实写探测：先 mkdir data，再写 .writable-test，最后无论成败都删掉测试文件。
pub fn probe_writable(root: &Path) -> io::Result<bool> {
    let data = root.join("data");
    match fs::create_dir_all(&data) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::PermissionDenied => return Ok(false),
        Err(error) => return Err(error),
    }

    let test = data.join(".writable-test");
    let result = match File::create(&test) {
        Ok(mut file) => match file.write_all(b"ok") {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(false),
            Err(error) => Err(error),
        },
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(false),
        Err(error) => Err(error),
    };

    let _ = fs::remove_file(&test);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;

    #[test]
    fn root_probe_falls_back() {
        let first = TempDir::new("root-first");
        let second = TempDir::new("root-second");
        let candidates = vec![first.path().to_path_buf(), second.path().to_path_buf()];

        let chosen = choose_root_with(&candidates, |path| path == second.path());
        assert_eq!(chosen, Some(second.path().to_path_buf()));
    }

    #[test]
    fn root_probe_continues_after_probe_error() {
        let first = TempDir::new("root-error");
        let second = TempDir::new("root-ok");

        let blocked = first.path().join("blocked");
        fs::write(&blocked, b"not a directory").unwrap();

        let candidates = vec![blocked, second.path().to_path_buf()];
        let chosen = choose_root(&candidates).unwrap();

        assert_eq!(chosen, second.path().to_path_buf());
    }

    #[test]
    fn root_probe_cleans_test_file() {
        let dir = TempDir::new("root-probe");
        let chosen = choose_root(&[dir.path().to_path_buf()]).unwrap();

        assert_eq!(chosen, dir.path().to_path_buf());
        assert!(!dir.path().join("data/.writable-test").exists());
    }
}
