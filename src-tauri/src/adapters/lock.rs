//! 单实例锁。Windows 共享模式 0；Unix flock 非阻塞。

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

pub struct FileLock {
    _file: File,
    _path: PathBuf,
}

impl FileLock {
    pub fn acquire(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(path)?;

        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt;

            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .share_mode(0)
                .open(path)?
        };

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;

            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result == -1 {
                return Err(io::Error::last_os_error());
            }
        }

        Ok(Self {
            _file: file,
            _path: path.to_path_buf(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;

    #[test]
    fn two_file_locks_mutually_exclusive() {
        let dir = TempDir::new("lock");
        let path = dir.path().join("lock");

        let first = FileLock::acquire(&path).expect("第一把锁应成功");
        let second = FileLock::acquire(&path);
        assert!(second.is_err(), "第二把锁应被拒绝");

        drop(first);
        let third = FileLock::acquire(&path).expect("释放后应能重抢");
        drop(third);
    }
}
