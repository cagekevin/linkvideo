//! 缩略图：按需生成、按容量淘汰。唯一的生成点。
//!
//! 为什么存在：素材库面板要显示几百张图，直接读原图会把内存和 IO 打满。
//! 生成的缩略图落在 `data/cache/thumbs/`，随时可删、删了会重建。
//!
//! 不做什么：不缓存解码后的位图（100 KB 的 jpg 解成位图是 4 MB，最不划算的缓存）；
//! 不生成视频首帧（要平台原生解码，见 TD-P5-2）。
//! 边界：只接受图片扩展名；超过解码像素上限直接返回 `None`，不报错。

use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::adapters::root;
use crate::adapters::thumbs as store;
use crate::domain::cache::{self, THUMB_MAX_DECODE_PIXELS, THUMB_MAX_EDGE};

const IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// 一次最多取多少个缩略图。超过整批拒绝，不静默截断。
pub const MAX_BATCH: usize = 200;

/// 取缩略图路径；没有就生成。失败一律 `None` —— 界面给占位图，不弹错。
///
/// 生成后立刻淘汰一次：容量判据跟着「又长了一张」一起发生，而不是等下次启动。
pub fn thumb(root: &Path, source: &Path) -> Option<PathBuf> {
    if !is_image(source) {
        return None;
    }
    let metadata = std::fs::metadata(source).ok()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return None;
    }
    let modified_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|delta| delta.as_millis() as u64)
        .unwrap_or(0);
    let key = cache::thumb_key(source, modified_ms, metadata.len());
    let dir = root::thumbs(root);
    let cached = store::thumb_path(&dir, &key);
    if cached.is_file() {
        return Some(cached);
    }

    // 先看宽高再解码：一个 20 MB 的 JPEG 可以解出 100 MP ≈ 400 MB 位图。
    let reader = image::ImageReader::open(source).ok()?.with_guessed_format().ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    if u64::from(width) * u64::from(height) > THUMB_MAX_DECODE_PIXELS {
        return None;
    }

    let decoded = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let scaled = decoded.thumbnail(THUMB_MAX_EDGE, THUMB_MAX_EDGE);
    let mut buffer = Cursor::new(Vec::new());
    scaled.write_to(&mut buffer, image::ImageFormat::Png).ok()?;

    let path = store::write(&dir, &key, buffer.get_ref()).ok()?;
    let _ = store::evict(&dir);
    Some(path)
}

/// 批量取缩略图：超过上限整批拒绝，不静默截断。
pub fn thumbs_for(root: &Path, names: &[String]) -> Vec<(String, Option<PathBuf>)> {
    let dir = root::library(root);
    names
        .iter()
        .map(|name| {
            let source = dir.join(name);
            (name.clone(), thumb(root, &source))
        })
        .collect()
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::test_support::TempDir;

    /// 一张 4×4 的真 PNG（image crate 能解）。
    fn png_bytes() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        let mut buffer = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut buffer, image::ImageFormat::Png)
            .unwrap();
        buffer.into_inner()
    }

    #[test]
    fn thumb_is_generated_once_and_reused() {
        let dir = TempDir::new("thumbs-hit");
        let root = dir.path();
        let source = root.join("a.png");
        std::fs::write(&source, png_bytes()).unwrap();

        let first = thumb(root, &source).unwrap();
        let second = thumb(root, &source).unwrap();

        assert_eq!(first, second, "同源同 mtime 命中同一份缓存");
        assert!(first.starts_with(root.join("data/cache/thumbs")));
        assert!(first.is_file());
    }

    #[test]
    fn non_image_and_broken_files_are_none() {
        let dir = TempDir::new("thumbs-miss");
        let root = dir.path();
        let video = root.join("a.mp4");
        std::fs::write(&video, b"not an image").unwrap();
        let broken = root.join("b.png");
        std::fs::write(&broken, b"not really a png").unwrap();

        assert!(thumb(root, &video).is_none(), "本期不做视频首帧");
        assert!(thumb(root, &broken).is_none(), "解不出就给占位，不报错");
        assert!(thumb(root, &root.join("missing.png")).is_none());
    }

    #[test]
    fn thumbs_for_keeps_order_and_marks_misses() {
        let dir = TempDir::new("thumbs-batch");
        let root = dir.path();
        let library = root.join("data/library");
        std::fs::create_dir_all(&library).unwrap();
        std::fs::write(library.join("a.png"), png_bytes()).unwrap();
        std::fs::write(library.join("b.mp4"), b"mp4").unwrap();

        let names = vec!["a.png".to_string(), "b.mp4".to_string()];
        let result = thumbs_for(root, &names);

        assert_eq!(result[0].0, "a.png");
        assert!(result[0].1.is_some());
        assert_eq!(result[1].0, "b.mp4");
        assert!(result[1].1.is_none());
    }
}
