"""素材层：把本地文件或 URL 变成接口能用的公网地址。

母体 A：文件路径、后缀、大小都可能是意外的，先校验再用。
不缓存。上传地址 8 小时后过期，缓存必然拿到死链。
"""

import base64
from pathlib import Path

from . import transport

UPLOAD_PATH = "/image/v2/uploadByBase64"

LIMITS = {"image": 20 * 1024 * 1024,
          "video": 100 * 1024 * 1024,
          "audio": 30 * 1024 * 1024}

EXTS = {"image": ("jpg", "jpeg", "png", "webp"),
        "video": ("mp4", "mov"),
        "audio": ("mp3", "wav")}


class MediaError(Exception):
    """素材有问题。"""


def is_url(spec):
    return isinstance(spec, str) and spec.lower().startswith(("http://", "https://"))


def _kind(ext):
    for kind, exts in EXTS.items():
        if ext in exts:
            return kind
    return None


def _upload(spec):
    file = Path(spec)
    if not file.is_file():
        raise MediaError(f"文件不存在: {spec}")

    ext = file.suffix.lstrip(".").lower()
    kind = _kind(ext)
    if kind is None:
        allowed = "；".join(f"{k} {', '.join(v)}" for k, v in EXTS.items())
        raise MediaError(f"不支持 .{ext}。允许: {allowed}")

    size = file.stat().st_size
    if size > LIMITS[kind]:
        raise MediaError(
            f"{file.name} 是 {size:,} 字节，超过 {kind} 上限 {LIMITS[kind]:,} 字节")
    if size == 0:
        raise MediaError(f"{file.name} 是空文件")

    response, _ = transport.post(
        UPLOAD_PATH,
        {"fileName": file.name,
         "base64": base64.b64encode(file.read_bytes()).decode("ascii")},
        timeout=180)

    if not transport.ok(response):
        raise MediaError(f"上传 {file.name} 失败: {transport.error_text(response)}")

    data = response.get("data")
    url = data.get("viewUrl") if isinstance(data, dict) else None
    if not isinstance(url, str) or not url:
        raise MediaError(f"上传 {file.name} 成功但响应里没有 viewUrl")
    return url


def publish(spec):
    """本地路径 → 上传后拿到的公网 URL；已经是 URL 就原样返回。"""
    if not isinstance(spec, str) or not spec.strip():
        raise MediaError(f"素材不是有效路径或 URL: {spec!r}")
    return spec if is_url(spec) else _upload(spec)


def publish_many(specs, label, on_progress=None):
    urls = []
    for index, spec in enumerate(specs, 1):
        if not is_url(spec) and on_progress:
            on_progress(f"上传{label} {index}/{len(specs)}: {Path(str(spec)).name}")
        urls.append(publish(spec))
    return urls
