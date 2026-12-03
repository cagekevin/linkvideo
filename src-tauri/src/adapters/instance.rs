//! 进程级单实例：判「本 app 有没有实例」，与 exe 放哪无关。
//!
//! 为什么单独一层：`FileLock` 锁的是 `<exe 目录>/data/lock`，把 exe 拷到两个目录就能起两个实例。
//! 单实例的粒度必须是「一个 app 一个实例」，所以用系统级互斥（plan 10 §0.3 ①）。
//!
//! Windows 用 named mutex（`CreateMutexW` + `ERROR_ALREADY_EXISTS`），Unix 用临时文件 flock；
//! 语义相同：`acquire` 成功 = 本实例唯一，`Guard` 活到进程退出（进程崩了由 OS 释放）。
//!
//! 不做什么：不转发参数、不叫窗口（`adapters::window`）、不管 `data/` 目录（`adapters::lock`）。

/// 唯一性凭据。drop 或进程退出时释放。
pub struct Guard {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    _lock: crate::adapters::lock::FileLock,
}

/// 已有本 app 的实例在运行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlreadyRunning;

/// 抢「本 app 唯一实例」。`name` 只用 ASCII（mutex 名不分大小写）。
pub fn acquire(name: &str) -> Result<Guard, AlreadyRunning> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;

        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: 只传本进程构造的宽字符串；句柄由 `Guard` 关闭。
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        if handle.is_null() {
            // 创建失败按「已有实例」处理：宁可少开一个，也不冒两个实例写同一份数据的险。
            return Err(AlreadyRunning);
        }
        // `CreateMutexW` 在名字已存在时**返回有效句柄**，靠 `GetLastError` 区分。
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            unsafe { CloseHandle(handle) };
            return Err(AlreadyRunning);
        }
        Ok(Guard { handle })
    }

    #[cfg(not(windows))]
    {
        let path = std::env::temp_dir().join(format!("{name}.instance"));
        crate::adapters::lock::FileLock::acquire(&path)
            .map(|lock| Guard { _lock: lock })
            .map_err(|_| AlreadyRunning)
    }
}

#[cfg(windows)]
impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: `handle` 由本结构独占，只关一次。
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
    }
}

#[cfg(not(windows))]
impl Drop for Guard {
    fn drop(&mut self) {
        // `FileLock` 自己关文件。
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个用例一个独立名字：测试进程里多个用例共享 mutex 命名空间。
    fn name(tag: &str) -> String {
        format!("link-video-test-{tag}-{}", std::process::id())
    }

    #[test]
    fn second_acquire_is_rejected() {
        let guard = acquire(&name("second")).expect("第一次应成功");
        assert!(
            acquire(&name("second")).is_err(),
            "同名第二次必须被拒"
        );
        drop(guard);
    }

    #[test]
    fn reacquire_after_drop() {
        let guard = acquire(&name("reacquire")).expect("第一次应成功");
        drop(guard);
        assert!(
            acquire(&name("reacquire")).is_ok(),
            "释放后应能再抢"
        );
    }
}
