// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    ensure_webview2();
    link_video_lib::run()
}

/// Windows：WebView2 缺失时 Tauri 初始化会静默失败，用户只看到黑屏（PRD §14）。
///
/// 查注册表走 `reg.exe`，不引新依赖、不写 unsafe 的注册表调用；
/// 弹窗用系统 `MessageBoxW`（`windows-sys` 的这些 feature 已在 `Cargo.toml` 里开）。
///
/// 本机是 macOS，这段没有在真机跑过 —— 记债 `TD-P6-2`。
#[cfg(windows)]
fn ensure_webview2() {
    if webview2_installed() {
        return;
    }
    show_fatal_dialog(
        "link-video 启动失败：\n\n\
WebView2 Runtime 未安装。\n\n\
这是 Windows 上运行本程序必需的系统组件（微软免费提供）。\n\
Win11 自带；Win10 1803 以上多数已随 Edge 更新安装。\n\n\
下载安装后重新打开本程序。",
        "link-video",
    );
    std::process::exit(1);
}

#[cfg(not(windows))]
fn ensure_webview2() {}

/// 注册表里 `pv` 有值且不是 `0.0.0.0` 就算装了；HKLM 与 HKCU 任一处命中即可。
#[cfg(windows)]
fn webview2_installed() -> bool {
    const CLIENT: &str = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let keys = [
        format!(r"HKLM\SOFTWARE\WOW6432Node\{CLIENT}"),
        format!(r"HKCU\SOFTWARE\{CLIENT}"),
    ];
    keys.iter().any(|key| {
        std::process::Command::new("reg")
            .args(["query", key.as_str(), "/v", "pv"])
            .output()
            .map(|output| {
                output.status.success()
                    && !String::from_utf8_lossy(&output.stdout).contains("0.0.0.0")
            })
            .unwrap_or(false)
    })
}

#[cfg(windows)]
fn show_fatal_dialog(message: &str, title: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MessageBoxW,
    };

    let text: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    let caption: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 两个指针都指向本函数内的 UTF-16 缓冲区，调用期间不释放。
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
