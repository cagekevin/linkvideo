//! 进程 RSS 端口。只读外部读数，不落盘、不依赖 `app` / `domain`。
//!
//! 平台读数不可靠是有意的假设：拿不到时返回 `None`，调用方**不许**因此暂停队列。

/// 当前进程常驻内存（字节）。`None` = 读不到，不是「内存为 0」。
pub trait MemoryProbe: Send + Sync {
    fn rss_bytes(&self) -> Option<u64>;
}

pub struct OsMemory;

impl MemoryProbe for OsMemory {
    fn rss_bytes(&self) -> Option<u64> {
        rss_bytes()
    }
}

#[cfg(target_os = "macos")]
fn rss_bytes() -> Option<u64> {
    use std::mem;

    let mut info: libc::proc_taskinfo = unsafe { mem::zeroed() };
    let size = mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    let written = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            &mut info as *mut libc::proc_taskinfo as *mut libc::c_void,
            size,
        )
    };
    if written == size {
        Some(info.pti_resident_size)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn rss_bytes() -> Option<u64> {
    // `/proc/self/statm` 第二列是常驻页数。
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages.saturating_mul(4096))
}

#[cfg(windows)]
fn rss_bytes() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok != 0 {
        Some(counters.WorkingSetSize as u64)
    } else {
        None
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn rss_bytes() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_memory_reports_a_positive_number() {
        let rss = OsMemory.rss_bytes();
        assert!(rss.is_some(), "本机应能读到 RSS");
        assert!(rss.unwrap() > 0, "RSS 必须为正");
    }
}
