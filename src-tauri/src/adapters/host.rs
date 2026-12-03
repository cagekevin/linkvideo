//! 宿主环境摘要：诊断里「运行在什么系统上」的唯一出处。
//!
//! 只做展示，不参与任何判定；拿不到版本就退回 `std::env::consts::OS`，绝不 panic。
//!
//! Windows 目前只报 `windows`，不带内部版本号：真机没验过，不写看不见的代码
//! （要补走 `RtlGetVersion`，记债 `TD-P6-3`）。

/// 形态固定 `"{os} {version} · {arch}"`，例如 `macOS 14.2 · aarch64`。
pub fn os_summary() -> String {
    format!("{} · {}", os_name(), std::env::consts::ARCH)
}

#[cfg(target_os = "macos")]
fn os_name() -> String {
    let output = std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if version.is_empty() {
                "macOS".to_string()
            } else {
                format!("macOS {version}")
            }
        }
        // `sw_vers` 不在 PATH 或返回非零：照旧报个名字，不让诊断失败。
        _ => "macOS".to_string(),
    }
}

#[cfg(not(target_os = "macos"))]
fn os_name() -> String {
    std::env::consts::OS.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_is_never_empty_and_has_arch() {
        let text = os_summary();
        assert!(!text.trim().is_empty());
        assert!(
            text.ends_with(std::env::consts::ARCH),
            "summary 必须以架构结尾：{text}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_keeps_the_name_even_without_sw_vers() {
        // 不 mock `sw_vers`：只验「有输出且以 macOS 开头」，
        // 版本号来自真实系统，换机器也不会让这条用例红。
        let name = os_name();
        assert!(name.starts_with("macOS"), "{name}");
    }
}
