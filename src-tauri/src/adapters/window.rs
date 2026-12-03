//! 已有窗口的探测与处置：叫到前面、问一句、必要时结束。
//!
//! 为什么单独一层：`lib.rs` 只做编排，Win32 调用只在这里（plan 10 §7 ②）。
//! 判据：`SendMessageTimeoutW` 1 秒不回 `WM_NULL` 才算卡死；探测出错按「有响应」处理，绝不误杀。
//!
//! 不做什么：不建窗口、不读业务状态。非 Windows 全部退化为 `Missing` / `Unavailable`（`TD-03-20`）。

/// 已有窗口的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    /// 有窗口且 1 秒内回了消息。
    Responsive,
    /// 有窗口但没回消息（卡死）。
    Hung { pid: u32 },
    /// 找不到窗口：可能在退出、也可能是别的程序占着。
    Missing,
}

/// 用户/系统对冲突的处置结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// 已把窗口叫到前面，或用户选择不结束。
    Dismissed,
    /// 已结束无响应的实例，调用方可以重试。
    Killed,
    /// 平台不支持或 API 失败。
    Unavailable,
}

/// 纯判定：`responded` 来自 `SendMessageTimeout`（非 0 = 有响应）。
pub fn decide(responded: bool, pid: u32) -> WindowState {
    if responded {
        WindowState::Responsive
    } else {
        WindowState::Hung { pid }
    }
}

#[cfg(windows)]
pub fn probe(title: &str) -> WindowState {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW,
        WM_NULL,
    };

    let name = wide(title);
    // SAFETY: 只传本进程构造的宽字符串；句柄不持有。
    let hwnd = unsafe { FindWindowW(std::ptr::null(), name.as_ptr()) };
    if hwnd.is_null() {
        return WindowState::Missing;
    }
    let mut pid = 0u32;
    let mut result = 0usize;
    // SAFETY: 同上；`hwnd` 来自 FindWindowW，`pid`/`result` 是本栈变量。
    let answered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            1000,
            &mut result,
        )
    };
    let _ = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    decide(answered != 0, pid)
}

#[cfg(windows)]
pub fn resolve_conflict(title: &str) -> Conflict {
    match probe(title) {
        WindowState::Responsive => {
            focus(title);
            Conflict::Dismissed
        }
        WindowState::Missing => {
            warn_missing();
            Conflict::Dismissed
        }
        WindowState::Hung { pid } => {
            if ask_kill(pid) && kill(pid) {
                Conflict::Killed
            } else {
                Conflict::Dismissed
            }
        }
    }
}

#[cfg(not(windows))]
pub fn probe(_title: &str) -> WindowState {
    WindowState::Missing
}

#[cfg(not(windows))]
pub fn resolve_conflict(_title: &str) -> Conflict {
    // 没有等价且可靠的做法（TD-06-1）：只留日志，不弹框。
    Conflict::Unavailable
}

#[cfg(windows)]
fn focus(title: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FLASHW_ALL, FLASHW_TRAY, FLASHWINFO, FindWindowW, FlashWindowEx, IsIconic, SW_RESTORE,
        SW_SHOW, SetForegroundWindow, ShowWindow,
    };

    let name = wide(title);
    // SAFETY: 只传本进程构造的宽字符串。
    let hwnd = unsafe { FindWindowW(std::ptr::null(), name.as_ptr()) };
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: `hwnd` 来自 FindWindowW；`FLASHWINFO` 是本栈结构，调用期间有效。
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        SetForegroundWindow(hwnd);
        // 前台激活可能被系统拒绝（本进程不在前台），闪任务栏兜底。
        let flash = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_ALL | FLASHW_TRAY,
            uCount: 3,
            dwTimeout: 0,
        };
        FlashWindowEx(&flash);
    }
    true
}

#[cfg(windows)]
fn warn_missing() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONINFORMATION, MB_OK, MB_TOPMOST, MessageBoxW,
    };

    let text = wide(
        "另一个 link-video 还在运行（或正在退出），但找不到它的窗口。\n\n\
         如果界面没出现，请在任务管理器结束 link-video 后重试。",
    );
    let caption = wide("link-video");
    // SAFETY: 两个字符串都是本栈的宽字符串，调用期间有效。
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST,
        );
    }
}

#[cfg(windows)]
fn ask_kill(pid: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONWARNING, MB_TOPMOST, MB_YESNO, MessageBoxW,
    };

    let text = wide(&format!(
        "已有一个 link-video 在运行，但它的窗口没有响应（PID {pid}）。\n\n结束它并继续启动吗？"
    ));
    let caption = wide("link-video");
    // SAFETY: 两个字符串都是本栈的宽字符串，调用期间有效。
    let answer = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_TOPMOST,
        )
    };
    answer == IDYES
}

#[cfg(windows)]
fn kill(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};

    // SAFETY: 句柄由本函数关闭，不跨调用传递。
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let ok = unsafe { TerminateProcess(handle, 1) } != 0;
    let _ = unsafe { CloseHandle(handle) };
    ok
}

/// 致命错误对话框：只在 Windows 有实现（GUI 子系统没有控制台）。
///
/// 调用方负责先写日志、后退出；这里只管把话说到用户脸上。
#[cfg(windows)]
pub(crate) fn show_fatal(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_TOPMOST, MessageBoxW,
    };

    let text = wide(message);
    let caption = wide("link-video");
    // SAFETY: 两个字符串都是本栈的宽字符串，调用期间有效。
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR | MB_TOPMOST,
        );
    }
}

#[cfg(not(windows))]
pub(crate) fn show_fatal(_message: &str) {}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_maps_response_to_state() {
        assert_eq!(decide(true, 42), WindowState::Responsive);
        assert_eq!(decide(false, 42), WindowState::Hung { pid: 42 });
    }
}
