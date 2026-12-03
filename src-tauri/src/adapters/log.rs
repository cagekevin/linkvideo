//! 结构化日志旁路：固定行格式、字段白名单、body 脱敏、串行写。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::adapters::fs::long_path;

const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;
const MAX_BODY_CHARS: usize = 200;

#[derive(Debug, Clone, Copy)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Clone)]
pub struct LogSink {
    inner: Arc<LogInner>,
}

struct LogInner {
    path: PathBuf,
    file: Mutex<Option<File>>,
    disabled: bool,
}

impl LogSink {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            inner: Arc::new(LogInner {
                path: long_path(&path.into()),
                file: Mutex::new(None),
                disabled: false,
            }),
        }
    }

    /// 日志文件打不开时的真正 no-op：不建文件、不重试、每行直接丢弃。
    pub fn disabled() -> Self {
        Self {
            inner: Arc::new(LogInner {
                path: PathBuf::new(),
                file: Mutex::new(None),
                disabled: true,
            }),
        }
    }

    pub fn line(&self, level: Level, code: &str, event: &str, fields: &[(&str, &str)]) {
        if self.inner.disabled {
            return;
        }

        let text = format_line(level, code, event, fields);

        let Ok(mut guard) = self.inner.file.lock() else {
            return;
        };
        if guard.is_none() {
            *guard = open_log(&self.inner.path).ok();
        }

        let needs_rotation = guard
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .map(|meta| meta.len() >= MAX_LOG_BYTES)
            .unwrap_or(false);
        if needs_rotation {
            *guard = None;
            let backup = rotated_path(&self.inner.path);
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(&self.inner.path, &backup);
            *guard = open_log(&self.inner.path).ok();
        }

        let Some(file) = guard.as_mut() else {
            return;
        };
        if file.write_all(text.as_bytes()).is_err() {
            *guard = None;
        }
    }
}

fn open_log(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn rotated_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".1");
    path.with_file_name(name)
}

fn format_line(level: Level, code: &str, event: &str, fields: &[(&str, &str)]) -> String {
    let code = if code.is_empty() { "--------" } else { code };
    let mut line = format!("{} {} {} {}", now_timestamp(), level.as_str(), code, event);

    let allowed = allowed_fields(event);
    for &(key, value) in fields {
        if !allowed.contains(&key) {
            continue;
        }
        let value = if key == "body" {
            truncate_chars(&redact_body(value), MAX_BODY_CHARS)
        } else {
            value.to_string()
        };
        line.push(' ');
        line.push_str(key);
        line.push('=');
        line.push_str(&format_value(key, &value));
    }

    line.push('\n');
    line
}

fn allowed_fields(event: &str) -> &'static [&'static str] {
    match event {
        "submit" => &["model", "res", "dur", "cost"],
        "got_task_id" => &["task_id"],
        "state" => &["state"],
        "upstream_error" => &["http", "body"],
        "retry" => &["attempt", "next"],
        "download" => &["bytes", "ms"],
        "upload" => &["kind", "bytes", "ms"],
        "panic" => &["worker", "msg"],
        "invariant" => &["msg"],
        "storage" => &["detail"],
        "read_failed" => &["detail"],
        "parse_failed" => &["detail"],
        "cleanup" => &["detail"],
        "cache" => &["detail"],
        // 启动阶段的失败（锁冲突、数据目录被占）必须带原因，否则日志等于没写。
        "startup" => &["detail"],
        _ => &[],
    }
}

fn redact_body(body: &str) -> String {
    const SECRET_KEYS: &[&str] = &[
        "Signature",
        "OSSAccessKeyId",
        "Expires",
        "X-Amz-Signature",
        "X-Amz-Credential",
        "X-Amz-Security-Token",
        "token",
        "access_token",
        "api_key",
        "apikey",
    ];

    let mut value = body.to_string();
    for key in SECRET_KEYS {
        value = redact_key(&value, key);
    }
    value
}

fn truncate_chars(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

fn format_value(key: &str, value: &str) -> String {
    let needs_quotes = key == "body"
        || key == "msg"
        || value.chars().any(|c| c.is_whitespace())
        || value.contains('"')
        || value.contains('\\');

    if !needs_quotes {
        return value.to_string();
    }

    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

fn redact_key(input: &str, key: &str) -> String {
    let needle = format!("{key}=");
    let mut result = String::new();
    let mut rest = input;

    while let Some(position) = rest.find(&needle) {
        result.push_str(&rest[..position + needle.len()]);
        let after = &rest[position + needle.len()..];
        let end = after
            .find(|c: char| c == '&' || c == ' ' || c == '"' || c == '\n')
            .unwrap_or(after.len());
        result.push_str("***");
        rest = &after[end..];
    }
    result.push_str(rest);
    result
}

fn now_timestamp() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    format_timestamp(millis)
}

fn format_timestamp(millis: u64) -> String {
    let seconds = millis / 1_000;
    let millis = millis % 1_000;
    let days = seconds / 86_400;
    let remainder = seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    let hour = remainder / 3_600;
    let minute = (remainder % 3_600) / 60;
    let second = remainder % 60;

    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{millis:03}")
}

/// Howard Hinnant 的 civil_from_days；只用于日志展示。
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };

    (year as i32, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::adapters::test_support::TempDir;

    #[test]
    fn log_rotates_at_8mb() {
        let dir = TempDir::new("log-rotate");
        let path = dir.path().join("run.log");
        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize]).unwrap();

        let sink = LogSink::new(path.clone());
        sink.line(Level::Info, "a3f9c1e2", "state", &[("state", "running")]);

        assert!(rotated_path(&path).exists());
        assert!(fs::metadata(&path).unwrap().len() < MAX_LOG_BYTES);
    }

    #[test]
    fn log_truncates_body_to_200_chars() {
        let dir = TempDir::new("log-truncate");
        let path = dir.path().join("run.log");
        let body = "x".repeat(250);
        let sink = LogSink::new(path.clone());

        sink.line(
            Level::Warn,
            "a3f9c1e2",
            "upstream_error",
            &[("body", &body)],
        );

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("body=\"{}\"", "x".repeat(MAX_BODY_CHARS))));
        assert!(!text.contains(&"x".repeat(MAX_BODY_CHARS + 1)));
    }

    #[test]
    fn log_quotes_msg_and_spaced_values() {
        let dir = TempDir::new("log-quote");
        let path = dir.path().join("run.log");
        let sink = LogSink::new(path.clone());

        sink.line(
            Level::Error,
            "",
            "panic",
            &[("worker", "worker 1"), ("msg", "a \"quoted\" \\ message")],
        );

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("--------"));
        assert!(text.contains("worker=\"worker 1\""));
        assert!(text.contains(r#"msg="a \"quoted\" \\ message""#));
    }

    #[test]
    fn log_line_format_and_redaction() {
        let dir = TempDir::new("log");
        let path = dir.path().join("run.log");
        let sink = LogSink::new(path.clone());

        sink.line(
            Level::Warn,
            "a3f9c1e2",
            "upstream_error",
            &[
                ("http", "500"),
                ("body", "Internal Signature=abc&Expires=1"),
                ("prompt", "SECRET"),
            ],
        );

        let text = fs::read_to_string(&path).unwrap();
        let first = text.lines().next().unwrap();
        assert_eq!(&first[4..5], "-");
        assert!(text.contains(" WARN "));
        assert!(text.contains("a3f9c1e2"));
        assert!(text.contains("upstream_error"));
        assert!(text.contains("http=500"));
        assert!(text.contains("body=\"Internal Signature=***&Expires=***\""));
        assert!(text.contains("Signature=***"));
        assert!(!text.contains("SECRET"));
        assert!(!text.contains("abc"));
        assert!(text.ends_with('\n'));
    }
}
