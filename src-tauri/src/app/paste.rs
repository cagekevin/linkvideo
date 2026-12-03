//! 剪贴板图片落盘：Rust 侧读，写成 `data/paste/<随机>.png`，再走同一套 `inspect` / `admit`。
//!
//! 不经过 IPC 传图片字节；WebView 对剪贴板图片的暴露方式各平台不一，只有 Rust 侧稳定。

use std::fs;
use std::path::Path;

use crate::adapters::fs::long_path;
use crate::domain::problem::Problem;
use crate::domain::spec::{MediaKind, Source, Spec};

/// 读剪贴板图片并落盘；返回可直接放进编辑区的 `Spec`。
pub fn save_clipboard_png(root: &Path, now: u64) -> Result<Spec, Vec<Problem>> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| {
        vec![Problem::storage_at(
            now,
            "读不到剪贴板",
            Some(error.to_string()),
        )]
    })?;

    let image = clipboard.get_image().map_err(|_| {
        vec![Problem::missing_at(now, "images", "剪贴板里没有图片")]
    })?;

    let dir = root.join("data").join("paste");
    fs::create_dir_all(long_path(&dir)).map_err(|error| {
        vec![Problem::storage_at(
            now,
            "创建粘贴目录失败",
            Some(error.to_string()),
        )]
    })?;
    let path = dir.join(format!("{:032x}.png", rand::random::<u128>()));

    let width = u32::try_from(image.width)
        .map_err(|_| vec![Problem::invalid_at(now, "剪贴板图片宽度超范围")])?;
    let height = u32::try_from(image.height)
        .map_err(|_| vec![Problem::invalid_at(now, "剪贴板图片高度超范围")])?;
    write_png(&path, width, height, &image.bytes)
        .map_err(|error| vec![Problem::storage_at(now, "保存粘贴图片失败", Some(error))])?;

    let bytes = fs::metadata(long_path(&path))
        .map(|metadata| metadata.len())
        .map_err(|error| {
            vec![Problem::storage_at(
                now,
                "读取粘贴图片大小失败",
                Some(error.to_string()),
            )]
        })?;

    Ok(Spec {
        source: Source::Local(path),
        kind: MediaKind::Image,
        size_at_admit: Some(bytes),
    })
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let file = fs::File::create(long_path(path)).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(rgba)
        .map_err(|error| error.to_string())
}
