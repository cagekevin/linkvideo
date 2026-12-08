//! 读 jsonl：先看文件大小，再逐行读，超过条数上限立刻停。
//!
//! 为什么存在：本地导入没有 HTTP 的 8 MB 限制，用户可以拖一个几百 MB 的文件进来；
//! 一次性读进内存会直接吃满。上限由应用层从领域常量传入，这里只执行。
//!
//! 不做什么：不解析 JSON、不校验字段、不认识 `Problem`（`app::service` 做映射）。
//! 边界：`Service::import_drafts` 先调这里，再交给纯函数解析。

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;

pub struct ImportLimits {
    pub max_bytes: u64,
    pub max_lines: usize,
}

#[derive(Debug)]
pub enum ReadError {
    Storage { message: String, detail: String },
    TooLarge { message: String },
}

/// 读出所有非空行；大小或条数超限直接拒绝整份文件。
pub fn read_lines(path: &Path, limits: &ImportLimits) -> Result<Vec<String>, ReadError> {
    let metadata = fs::metadata(path).map_err(|error| ReadError::Storage {
        message: format!("读不到 {}", path.display()),
        detail: error.to_string(),
    })?;
    if metadata.len() > limits.max_bytes {
        return Err(ReadError::TooLarge {
            message: format!(
                "这个文件 {} MB，超过 {} MB 导入上限",
                metadata.len() / 1024 / 1024,
                limits.max_bytes / 1024 / 1024
            ),
        });
    }

    let file = File::open(path).map_err(|error| ReadError::Storage {
        message: format!("打不开 {}", path.display()),
        detail: error.to_string(),
    })?;
    let mut reader = BufReader::new(file);

    let mut lines = Vec::new();
    let mut raw = String::new();
    let mut lineno = 0usize;
    loop {
        raw.clear();
        let read = reader.read_line(&mut raw).map_err(|error| ReadError::Storage {
            message: format!("读 {} 失败", path.display()),
            detail: error.to_string(),
        })?;
        if read == 0 {
            break;
        }
        lineno += 1;

        let line = raw.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            continue;
        }
        if lines.len() == limits.max_lines {
            return Err(ReadError::TooLarge {
                message: format!(
                    "超过 {} 条导入上限（读到第 {lineno} 行）",
                    limits.max_lines
                ),
            });
        }
        lines.push(line.to_string());
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;

    fn limits() -> ImportLimits {
        ImportLimits {
            max_bytes: 16 * 1024 * 1024,
            max_lines: 5000,
        }
    }

    #[test]
    fn reads_non_empty_lines_and_skips_blanks() {
        let dir = TempDir::new("transfer-read");
        let path = dir.path().join("a.jsonl");
        fs::write(&path, "{\"a\":1}\r\n\n{\"b\":2}\n").unwrap();

        let lines = read_lines(&path, &limits()).unwrap();

        assert_eq!(lines, vec!["{\"a\":1}", "{\"b\":2}"]);
    }

    #[test]
    fn missing_file_is_storage_error() {
        let dir = TempDir::new("transfer-missing");

        let error = read_lines(&dir.path().join("nope.jsonl"), &limits()).unwrap_err();

        assert!(matches!(error, ReadError::Storage { .. }));
    }

    #[test]
    fn more_than_limit_is_too_large() {
        let dir = TempDir::new("transfer-lines");
        let path = dir.path().join("big.jsonl");
        let mut text = String::new();
        for index in 0..5001 {
            text.push_str(&format!("{{\"i\":{index}}}\n"));
        }
        fs::write(&path, text).unwrap();

        let error = read_lines(&path, &limits()).unwrap_err();

        match error {
            ReadError::TooLarge { message } => {
                assert!(message.contains("5000"), "{message}");
            }
            other => panic!("应 TooLarge: {other:?}"),
        }
    }

    #[test]
    fn over_byte_limit_is_too_large() {
        let dir = TempDir::new("transfer-bytes");
        let path = dir.path().join("big.jsonl");
        fs::write(&path, b"12345").unwrap();

        let error = read_lines(
            &path,
            &ImportLimits {
                max_bytes: 4,
                max_lines: 5000,
            },
        )
        .unwrap_err();

        assert!(matches!(error, ReadError::TooLarge { .. }));
    }
}
