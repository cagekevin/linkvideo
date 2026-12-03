//! fs 具体适配：原子写、长路径、故障注入。返回 io::Result，不返回领域 Problem。

#[cfg(test)]
use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailMode {
    None,
    BeforeRename,
    /// 只让 durable 写在 fsync 之前失败；用来验证"哪些写必须 fsync"。
    BeforeSync,
    FailAfterWrites(usize),
    DeleteFile,
}

#[cfg(test)]
thread_local! {
    static FAIL_MODE: Cell<FailMode> = const { Cell::new(FailMode::None) };
    static FAIL_WRITES: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub fn set_fail_mode(mode: FailMode) {
    FAIL_MODE.with(|m| m.set(mode));
    FAIL_WRITES.with(|count| count.set(0));
}

#[cfg(test)]
pub fn clear_fail_mode() {
    set_fail_mode(FailMode::None);
}

#[cfg(test)]
fn should_fail_before_rename() -> bool {
    FAIL_MODE.with(|m| m.get() == FailMode::BeforeRename)
}

#[cfg(test)]
fn should_fail_write() -> bool {
    FAIL_MODE.with(|m| match m.get() {
        FailMode::FailAfterWrites(after) => {
            let count = FAIL_WRITES.with(Cell::get);
            FAIL_WRITES.with(|counter| counter.set(count + 1));
            count >= after
        }
        _ => false,
    })
}

#[cfg(test)]
fn should_fail_before_sync() -> bool {
    FAIL_MODE.with(|m| m.get() == FailMode::BeforeSync)
}

#[cfg(test)]
fn should_fail_delete() -> bool {
    FAIL_MODE.with(|m| m.get() == FailMode::DeleteFile)
}

/// 原子写但不 fsync；draft 导入用。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_impl(path, bytes, false)
}

/// 先写同目录 tmp，fsync 文件，再 rename，最后 fsync 目录。
pub fn write_atomic_durable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_impl(path, bytes, true)
}

fn write_atomic_impl(path: &Path, bytes: &[u8], durable: bool) -> io::Result<()> {
    let path = long_path(path);
    let tmp = long_path(&sibling_tmp(&path));

    #[cfg(test)]
    if should_fail_write() {
        return Err(io::Error::other("injected write failure"));
    }

    {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        if durable {
            #[cfg(test)]
            if should_fail_before_sync() {
                // 与 BeforeRename 一致：注入失败不留 tmp，否则后续按目录内容计数的测试会莫名多一个文件。
                let _ = fs::remove_file(&tmp);
                return Err(io::Error::other("injected failure before sync"));
            }
            sync_file(&file)?;
        }
    }

    #[cfg(test)]
    if should_fail_before_rename() {
        let _ = fs::remove_file(&tmp);
        return Err(io::Error::other("injected failure before rename"));
    }

    replace_file(&tmp, &path)?;
    if durable {
        sync_dir(path.parent())?;
    }
    Ok(())
}

/// 删除文件并刷父目录；坏 JSON 也能删。
pub fn remove_file_durable(path: &Path) -> io::Result<()> {
    #[cfg(test)]
    if should_fail_delete() {
        return Err(io::Error::other("injected delete failure"));
    }

    let path = long_path(path);
    fs::remove_file(&path)?;
    sync_dir(path.parent())
}

/// 复制文件：先拷到目标目录的 tmp，再 rename。目标目录不存在就连它一起建。
/// 不返回 `Problem`；失败由调用方映射（素材库把坏条目收进 `problems`）。
pub fn copy_file(src: &Path, dst: &Path) -> io::Result<u64> {
    let src = long_path(src);
    let dst = long_path(dst);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = long_path(&sibling_tmp(&dst));
    let copied = fs::copy(&src, &tmp)?;
    replace_file(&tmp, &dst)?;
    Ok(copied)
}

/// 删除 `logs/` 与 `data/` 下的 `*.tmp`；锁已持有，无并发写者。
/// 返回删除失败的路径与错误，由调用方记日志后继续。
/// 盘上还剩多少字节可写；读不到返回 `None`（只用于提示，不影响流程）。
#[cfg(unix)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let target = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` 只写传出参数；缓冲区是本栈的零值结构。
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(target.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    Some(stat.f_bavail as u64 * stat.f_frsize as u64)
}

#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available: u64 = 0;
    // SAFETY: 只传本栈的宽字符串与可写输出指针。
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut())
    };
    if ok == 0 {
        None
    } else {
        Some(available)
    }
}

#[cfg(not(any(unix, windows)))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

pub fn cleanup_orphan_tmp(root: &Path) -> Vec<(PathBuf, io::Error)> {
    let mut failures = Vec::new();
    for name in ["logs", "data"] {
        let dir = long_path(&root.join(name));
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = long_path(&entry.path());
            if path.extension().and_then(|value| value.to_str()) != Some("tmp") {
                continue;
            }
            if let Err(error) = fs::remove_file(&path) {
                failures.push((path, error));
            }
        }
    }
    failures
}

/// 删除输出目录下残留的 `*.part`（当前目录 + 一层日期子目录）。
///
/// 启动时锁已持有、本进程还没开始下载，因此不按 mtime 留窗口（原方案的 1 小时
/// 前提是「可能有并发下载」，单实例锁下不成立）；崩溃后立刻重启也能清掉。
/// 只扫一层，避免用户把输出目录设到更大的树时递归删掉别人的 `.part`。
pub fn cleanup_part_files(dir: &Path) -> Vec<(PathBuf, io::Error)> {
    let mut failures = Vec::new();
    remove_parts_in(dir, &mut failures);

    let dir = long_path(dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return failures;
    };
    for entry in entries.flatten() {
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        if is_dir {
            remove_parts_in(&entry.path(), &mut failures);
        }
    }
    failures
}

fn remove_parts_in(dir: &Path, failures: &mut Vec<(PathBuf, io::Error)>) {
    let dir = long_path(dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = long_path(&entry.path());
        if path.extension().and_then(|value| value.to_str()) != Some("part") {
            continue;
        }
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        if let Err(error) = fs::remove_file(&path) {
            failures.push((path, error));
        }
    }
}

fn sibling_tmp(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{:08x}.tmp",
        std::process::id(),
        rand::random::<u32>()
    ));
    path.with_file_name(name)
}

#[cfg(windows)]
pub fn long_path(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    if !path.is_absolute() {
        return path.to_path_buf();
    }

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let long_prefix = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if wide.len() <= 240 || wide.starts_with(&long_prefix) {
        return path.to_path_buf();
    }

    if wide.starts_with(&[b'\\' as u16, b'\\' as u16]) {
        let mut prefixed = OsString::from(r"\\?\UNC\");
        prefixed.push(OsString::from_wide(&wide[2..]));
        PathBuf::from(prefixed)
    } else {
        let mut prefixed = OsString::from(r"\\?\");
        prefixed.push(path.as_os_str());
        PathBuf::from(prefixed)
    }
}

#[cfg(not(windows))]
pub fn long_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(unix)]
fn sync_file(file: &File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::io::AsRawFd;

        let ret = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) };
        if ret == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        file.sync_all()
    }
}

#[cfg(not(unix))]
fn sync_file(file: &File) -> io::Result<()> {
    file.sync_all()
}

#[cfg(unix)]
fn sync_dir(dir: Option<&Path>) -> io::Result<()> {
    let Some(dir) = dir else { return Ok(()) };
    match File::open(dir).and_then(|d| d.sync_all()) {
        Ok(()) => Ok(()),
        #[cfg(target_os = "macos")]
        Err(error) if error.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: Option<&Path>) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// 目标已存在时失败，绝不覆盖。下载改显示名用；`.part → <id>.mp4` 用 `replace_file`。
#[cfg(unix)]
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let from = long_path(from);
    let to = long_path(to);
    // `link` 在目标存在时返回 EEXIST，天然是「检查 + 独占」的一步。
    std::fs::hard_link(&from, &to)?;
    std::fs::remove_file(&from)
}

#[cfg(windows)]
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let from: Vec<u16> = long_path(from)
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let to: Vec<u16> = long_path(to)
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // 不带 MOVEFILE_REPLACE_EXISTING：目标存在 ⇒ ERROR_ALREADY_EXISTS。
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x8) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::adapters::test_support::TempDir;

    #[test]
    fn atomic_write_failure_before_rename_keeps_old_target() {
        let dir = TempDir::new("atomic");
        let target = dir.path().join("record.json");
        fs::write(&target, b"old").unwrap();

        set_fail_mode(FailMode::BeforeRename);
        let result = write_atomic_durable(&target, b"new");
        clear_fail_mode();

        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        let has_tmp = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"));
        assert!(!has_tmp, "rename 前失败应删掉 tmp");
    }

    #[test]
    fn copy_file_creates_parent_and_leaves_no_tmp() {
        let dir = TempDir::new("copy-file");
        let source = dir.path().join("a.png");
        fs::write(&source, b"png-bytes").unwrap();
        let target = dir.path().join("library").join("a.png");

        let copied = copy_file(&source, &target).unwrap();

        assert_eq!(copied, 9);
        assert_eq!(fs::read(&target).unwrap(), b"png-bytes");
        assert!(source.exists(), "复制不搬走原文件");
        let leftovers: Vec<_> = fs::read_dir(dir.path().join("library"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "rename 成功后不留 tmp");
    }

    #[test]
    fn cleanup_part_files_removes_only_parts_one_level_deep() {
        let dir = TempDir::new("cleanup-part");
        fs::create_dir_all(dir.path().join("2026-12-02")).unwrap();
        fs::create_dir_all(dir.path().join("2026-12-02/nested")).unwrap();
        fs::write(dir.path().join("2026-12-02/a3f9c1e2.mp4.part"), b"x").unwrap();
        fs::write(dir.path().join("2026-12-02/a3f9c1e2.mp4"), b"x").unwrap();
        fs::write(dir.path().join("b7d21f04.mp4.part"), b"x").unwrap();
        // 第二层不动：输出目录只会有一层日期子目录。
        fs::write(dir.path().join("2026-12-02/nested/deep.mp4.part"), b"x").unwrap();

        let failures = cleanup_part_files(dir.path());

        assert!(failures.is_empty());
        assert!(!dir.path().join("2026-12-02/a3f9c1e2.mp4.part").exists());
        assert!(!dir.path().join("b7d21f04.mp4.part").exists());
        assert!(
            dir.path().join("2026-12-02/a3f9c1e2.mp4").exists(),
            "只删 .part，不碰正式产物"
        );
        assert!(
            dir.path().join("2026-12-02/nested/deep.mp4.part").exists(),
            "只扫一层日期子目录"
        );
    }

    #[test]
    fn cleanup_part_files_ignores_missing_dir() {
        let dir = TempDir::new("cleanup-part-missing");
        assert!(cleanup_part_files(&dir.path().join("nope")).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn long_path_handles_relative_and_unc() {
        use std::path::Path;

        assert_eq!(
            long_path(Path::new(r"relative\file.txt")),
            Path::new(r"relative\file.txt")
        );

        let long_unc = format!(r"\\server\share\{}", "x".repeat(260));
        let converted = long_path(Path::new(&long_unc));
        assert!(converted.to_string_lossy().starts_with(r"\\?\UNC\"));
    }
}
