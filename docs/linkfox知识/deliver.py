"""交付层：下载并校验成片。

母体 A：下载内容可能是任何东西，三道校验收敛成"确定是 mp4"。
母体 C：记录交付状态是副作用，失败只警告，不影响下载结果。
"""

import sys
import urllib.request
from dataclasses import dataclass
from pathlib import Path

from . import task as task_mod

DOWNLOAD_TIMEOUT = 300
CHUNK = 1 << 16


class DeliverError(Exception):
    """下载或校验失败。任务已扣费，可用 --query 重试。"""


@dataclass(frozen=True)
class Artifact:
    path: Path
    bytes: int
    task_id: str


def _download(url, target):
    try:
        with urllib.request.urlopen(url, timeout=DOWNLOAD_TIMEOUT) as response:
            ctype = (response.headers.get("Content-Type") or "").lower()
            if "xml" in ctype or "text/" in ctype:
                raise DeliverError(f"返回的不是视频（Content-Type: {ctype}）")
            written = 0
            with open(target, "wb") as out:
                while True:
                    chunk = response.read(CHUNK)
                    if not chunk:
                        break
                    out.write(chunk)
                    written += len(chunk)
    except DeliverError:
        raise
    except Exception as exc:
        raise DeliverError(f"下载失败: {exc}") from exc

    if written == 0:
        raise DeliverError("下载到 0 字节")


def _check_mp4(path):
    try:
        with open(path, "rb") as file:
            head = file.read(12)
    except OSError as exc:
        raise DeliverError(f"读不到下载的文件: {exc}") from exc
    if len(head) < 8:
        raise DeliverError(f"文件太短（{len(head)} 字节），不是视频")
    if head[4:8] != b"ftyp":
        raise DeliverError(f"不是 mp4（文件头 {head[:8]!r}）")


def fetch(current, out_path):
    """下载 current 的第一条成功视频。失败抛 DeliverError，不留残文件。"""
    url = current.video_url()
    if not url:
        raise DeliverError("任务成功但没有可下载的视频条目")

    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    partial = out.with_suffix(out.suffix + ".part")

    try:
        _download(url, partial)
        _check_mp4(partial)
        partial.replace(out)
    except Exception:
        try:
            partial.unlink(missing_ok=True)
        except OSError:
            pass
        raise

    size = out.stat().st_size

    # 副作用：记录交付状态。失败只警告，不影响"文件已经下载好了"这个事实。
    try:
        task_mod.mark_delivered(current.id, out, size)
    except OSError as exc:
        print(f"警告: 交付状态记录失败（文件已下载）: {exc}", file=sys.stderr)

    return Artifact(path=out, bytes=size, task_id=current.id)
