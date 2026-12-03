//! 读 jsonl：先看文件大小，再逐行读，超过条数上限立刻停。
//!
//! 为什么存在：本地导入没有 HTTP 的 8 MB 限制，用户可以拖一个几百 MB 的文件进来；
//! 一次性读进内存会直接吃满。16 MB / 5000 条是 PRD 的边界。
//!
//! 不做什么：不解析 JSON、不校验字段（`domain::transfer` 与 `admit` 做）。
//! 边界：`Service::import_drafts` 先调这里，再交给纯函数解析。

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;

use crate::domain::problem::{Problem, ProblemKind};
use crate::domain::transfer::{MAX_IMPORT_BYTES, MAX_IMPORT_LINES};

/// 读出所有非空行；大小或条数超限直接拒绝整份文件。
pub fn read_lines(path: &Path, now: u64) -> Result<Vec<String>, Problem> {
    let metadata = fs::metadata(path).map_err(|error| {
        Problem::storage_at(
            now,
            format!("读不到 {}", path.display()),
            Some(error.to_string()),
        )
    })?;
    if metadata.len() > MAX_IMPORT_BYTES {
        return Err(too_large(now, metadata.len()));
    }

    let file = File::open(path).map_err(|error| {
        Problem::storage_at(
            now,
            format!("打不开 {}", path.display()),
            Some(error.to_string()),
        )
    })?;
    let mut reader = BufReader::new(file);

    let mut lines = Vec::new();
    let mut raw = String::new();
    let mut lineno = 0usize;
    loop {
        raw.clear();
        let read = reader.read_line(&mut raw).map_err(|error| {
            Problem::storage_at(
                now,
                format!("读 {} 失败", path.display()),
                Some(error.to_string()),
            )
        })?;
        if read == 0 {
            break;
        }
        lineno += 1;

        let line = raw.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            continue;
        }
        if lines.len() == MAX_IMPORT_LINES {
            return Err(Problem {
                kind: ProblemKind::TooLarge,
                ..Problem::invalid_at(
                    now,
                    format!("超过 {MAX_IMPORT_LINES} 条导入上限（读到第 {lineno} 行）"),
                )
            });
        }
        lines.push(line.to_string());
    }
    Ok(lines)
}

fn too_large(now: u64, bytes: u64) -> Problem {
    Problem {
        kind: ProblemKind::TooLarge,
        ..Problem::invalid_at(
            now,
            format!(
                "这个文件 {} MB，超过 {} MB 导入上限",
                bytes / 1024 / 1024,
                MAX_IMPORT_BYTES / 1024 / 1024
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;

    #[test]
    fn reads_non_empty_lines_and_skips_blanks() {
        let dir = TempDir::new("transfer-read");
        let path = dir.path().join("a.jsonl");
        fs::write(&path, "{\"a\":1}\r\n\n{\"b\":2}\n").unwrap();

        let lines = read_lines(&path, 1).unwrap();

        assert_eq!(lines, vec!["{\"a\":1}", "{\"b\":2}"]);
    }

    #[test]
    fn missing_file_is_storage_problem() {
        let dir = TempDir::new("transfer-missing");

        let problem = read_lines(&dir.path().join("nope.jsonl"), 1).unwrap_err();

        assert_eq!(problem.kind, ProblemKind::Storage);
    }

    #[test]
    fn more_than_limit_is_too_large() {
        let dir = TempDir::new("transfer-lines");
        let path = dir.path().join("big.jsonl");
        let mut text = String::new();
        for index in 0..(MAX_IMPORT_LINES + 1) {
            text.push_str(&format!("{{\"i\":{index}}}\n"));
        }
        fs::write(&path, text).unwrap();

        let problem = read_lines(&path, 1).unwrap_err();

        assert_eq!(problem.kind, ProblemKind::TooLarge);
        assert!(problem.message.contains("5000"), "{}", problem.message);
    }
}
