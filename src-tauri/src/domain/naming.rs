//! 文件名：摘要五步、三种显示名格式、`_rN` 目标名。
//!
//! 这里只算名字，不碰文件系统；重名是否真的独占由 `adapters::fs::rename_noreplace` 裁决。
//! 显示名只在下载改名时算一次并写进记录，`view` 不再重算。

use crate::domain::config::{Config, NameFormat};
use crate::domain::problem::Problem;

pub const MAX_SLUG_CHARS: usize = 20;

const ILLEGAL: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

/// 提示词摘要：换行/制表 → 空格，删非法字符，连续空白 → 下划线，trim，全空用 `prompt`，
/// 最后按字符数截断。
pub fn slugify(text: &str, max_len: usize) -> String {
    let mut cleaned = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\n' | '\r' | '\t' => cleaned.push(' '),
            ch if ILLEGAL.contains(&ch) => {}
            _ => cleaned.push(ch),
        }
    }

    let mut result = String::new();
    let mut pending_space = false;
    for ch in cleaned.chars() {
        if ch.is_whitespace() {
            pending_space = !result.is_empty();
            continue;
        }
        if pending_space {
            result.push('_');
            pending_space = false;
        }
        result.push(ch);
    }

    if result.is_empty() {
        return "prompt".to_string();
    }
    result.chars().take(max_len).collect()
}

/// 下载落盘用的内部名；只有显示名是在它之后改出来的。
pub fn internal_name(id: &str) -> String {
    format!("{id}.mp4")
}

/// 把 `<stem>` 变成 `<stem>_r<N>.mp4`；`_rN` 永远在扩展名之前。
pub fn retry_name(desired: &str, n: u32) -> String {
    let stem = desired.strip_suffix(".mp4").unwrap_or(desired);
    format!("{stem}_r{n}.mp4")
}

/// 按 `nameFormat` 生成显示名（含 `.mp4`）。
///
/// 模板不合法时返回 `Problem`，不回落默认格式——坏配置不能靠静默换名藏起来。
pub fn display_name(
    prompt: &str,
    id: &str,
    config: &Config,
    date: &str,
    now: u64,
) -> Result<String, Problem> {
    let base = match config.name_format {
        NameFormat::SummaryId => format!("{}_{}", slugify(prompt, MAX_SLUG_CHARS), id),
        NameFormat::IdOnly => id.to_string(),
        NameFormat::Custom => expand_template(
            config.name_template.as_deref().unwrap_or_default(),
            date,
            prompt,
            id,
            now,
        )?,
    };
    let base = base.trim_end_matches(['.', ' ']);
    if base.is_empty() {
        return Err(invalid(now, "文件名模板展开后为空"));
    }
    Ok(format!("{base}.mp4"))
}

/// 展开自定义模板；只认 `{date}` / `{prompt}` / `{id}`，别的占位符是配置错误。
pub fn expand_template(
    template: &str,
    date: &str,
    prompt: &str,
    id: &str,
    now: u64,
) -> Result<String, Problem> {
    let mut out = String::new();
    let mut chars = template.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                let mut name = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == '}' {
                        closed = true;
                        break;
                    }
                    name.push(next);
                }
                if !closed {
                    return Err(invalid(now, "文件名模板括号不匹配"));
                }
                match name.as_str() {
                    "date" => out.push_str(date),
                    "prompt" => out.push_str(&slugify(prompt, MAX_SLUG_CHARS)),
                    "id" => out.push_str(id),
                    other => {
                        return Err(invalid(
                            now,
                            format!("文件名模板里有不认识的占位符 {{{other}}}"),
                        ));
                    }
                }
            }
            '}' => return Err(invalid(now, "文件名模板括号不匹配")),
            ch if ILLEGAL.contains(&ch) => {
                return Err(invalid(
                    now,
                    format!("文件名模板不能包含路径或非法字符: {ch}"),
                ));
            }
            _ => out.push(ch),
        }
    }

    let base = out.trim_end_matches(['.', ' ']);
    if base.is_empty() {
        return Err(invalid(now, "文件名模板展开后为空"));
    }
    if base.contains("..") {
        return Err(invalid(now, "文件名模板不能包含 .."));
    }
    Ok(base.to_string())
}

/// 配置校验入口：保存前与启动读取配置时共用同一套模板规则。
pub fn validate_template(template: &str, now: u64) -> Result<(), Problem> {
    expand_template(template, "1970-01-01", "prompt", "00000000", now).map(|_| ())
}

fn invalid(now: u64, message: impl Into<String>) -> Problem {
    Problem::invalid_at(now, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(format: NameFormat, template: Option<&str>) -> Config {
        Config {
            name_format: format,
            name_template: template.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn slugify_prd_examples() {
        assert_eq!(
            slugify("镜头缓慢推进，人物转头看镜头", 20),
            "镜头缓慢推进，人物转头看镜头"
        );
        assert_eq!(slugify("A cat / wearing a hat?", 20), "A_cat_wearing_a_hat");
        assert_eq!(slugify("第一行\n第二行", 20), "第一行_第二行");
    }

    #[test]
    fn slugify_truncates_by_chars_and_handles_empty() {
        let long = "一二三四五六七八九十一二三四五六七八九十多";
        assert_eq!(slugify(long, 20).chars().count(), 20);
        assert_eq!(slugify("///", 20), "prompt");
        assert_eq!(slugify("   ", 20), "prompt");
    }

    #[test]
    fn display_name_three_formats() {
        let summary = config(NameFormat::SummaryId, None);
        assert_eq!(
            display_name("镜头推进", "a3f9c1e2", &summary, "2026-12-02", 1).unwrap(),
            "镜头推进_a3f9c1e2.mp4"
        );

        let id_only = config(NameFormat::IdOnly, None);
        assert_eq!(
            display_name("镜头推进", "a3f9c1e2", &id_only, "2026-12-02", 1).unwrap(),
            "a3f9c1e2.mp4"
        );

        let custom = config(NameFormat::Custom, Some("{date}_{prompt}_{id}"));
        assert_eq!(
            display_name("镜头推进", "a3f9c1e2", &custom, "2026-12-02", 1).unwrap(),
            "2026-12-02_镜头推进_a3f9c1e2.mp4"
        );
    }

    #[test]
    fn template_rejects_unknown_placeholder_and_path() {
        assert!(expand_template("{nope}", "d", "p", "id", 1).is_err());
        assert!(expand_template("{date", "d", "p", "id", 1).is_err());
        assert!(expand_template("a/b", "d", "p", "id", 1).is_err());
        assert!(expand_template("..", "d", "p", "id", 1).is_err());
        assert!(validate_template("{date}_{id}", 1).is_ok());
    }

    #[test]
    fn retry_name_keeps_suffix_before_extension() {
        assert_eq!(retry_name("a_b.mp4", 1), "a_b_r1.mp4");
        assert_eq!(retry_name("a_b.mp4", 12), "a_b_r12.mp4");
    }

    #[test]
    fn internal_name_is_id_only() {
        assert_eq!(internal_name("a3f9c1e2"), "a3f9c1e2.mp4");
    }
}
