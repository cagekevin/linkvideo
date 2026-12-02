//! 8 位短码。格式校验在这里；唯一性由调用方传入已占用的集合。

use std::collections::HashSet;

/// `^[0-9a-f]{8}$`，不拼路径前先过这里。
pub fn is_valid_id(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 只负责格式，不保证唯一。
pub fn random_hex8(value: u32) -> String {
    format!("{value:08x}")
}

/// 从候选值里挑第一个未占用的 id；生成源由调用方给，测试可完全确定。
pub fn pick_unique<I>(candidates: I, taken: &HashSet<String>) -> Option<String>
where
    I: IntoIterator<Item = u32>,
{
    candidates
        .into_iter()
        .map(random_hex8)
        .find(|id| !taken.contains(id))
}

/// 生产入口：随机取，撞了重试。
pub fn new_id(taken: &HashSet<String>) -> String {
    loop {
        let id = random_hex8(rand::random::<u32>());
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// 批次号只由发布线程生成；8 位十六进制与任务短码同形，但两者不共用命名空间。
pub fn new_batch_id() -> String {
    random_hex8(rand::random::<u32>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_hex8_and_id_unique() {
        assert_eq!(random_hex8(0x1a), "0000001a");
        assert!(is_valid_id("a3f9c1e2"));

        let taken: HashSet<String> = ["00000001".to_string()].into_iter().collect();
        assert_eq!(pick_unique([1, 2], &taken), Some("00000002".to_string()));
        assert_eq!(pick_unique([1], &taken), None);

        let generated = new_id(&taken);
        assert!(is_valid_id(&generated));
        assert!(!taken.contains(&generated));
    }

    #[test]
    fn id_path_traversal_rejected() {
        assert!(!is_valid_id("../x"));
        assert!(!is_valid_id("a3f9c1e2x"));
        assert!(!is_valid_id("a3f9c1e"));
        assert!(!is_valid_id("A3F9C1E2"));
        assert!(is_valid_id("a3f9c1e2"));
    }
}
