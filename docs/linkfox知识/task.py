"""任务层：建任务、查状态、轮询。

母体 D：一个事实只存一处。logs/<taskId>.json 是唯一事实源，last.json 只存指针。
母体 C：落盘是副作用，失败只警告，不影响主结果。
钱在这里花出去，所以 TaskId 一律先落盘再返回。
"""

import json
import time
from dataclasses import dataclass
from pathlib import Path

from . import transport

CREATE_PATH = "/image/v3/make/imageToVideo"
QUERY_PATH = "/image/v2/make/info"

POLL_INITIAL = 60
POLL_INTERVAL = 10
POLL_MAX = 1200
MAX_QUERY_FAILURES = 5
MAX_UNKNOWN_STATUSES = 3

ROOT = Path(__file__).resolve().parent.parent
STATE_DIR = ROOT / "logs"
POINTER_PATH = STATE_DIR / "last.json"

QUEUED, RUNNING, DONE, FAILED = 1, 2, 3, 4
STATUS_TEXT = {QUEUED: "排队中", RUNNING: "生成中", DONE: "成功", FAILED: "失败"}

RESULT_OK = 1  # 结果级状态，和任务级不是一套


class TaskError(Exception):
    """接口出错。可能已经扣费。"""


@dataclass(frozen=True)
class Task:
    id: str
    status: int
    error: str
    results: tuple
    raw: dict

    @property
    def finished(self):
        return self.status in (DONE, FAILED)

    @property
    def succeeded(self):
        return self.status == DONE

    def video_url(self):
        """第一条成功的视频。按 outputIndex 排序。"""
        items = [x for x in self.results
                 if isinstance(x, dict)
                 and x.get("status") == RESULT_OK
                 and isinstance(x.get("url"), str)
                 and x["url"]]
        if not items:
            return None
        items.sort(key=lambda x: x.get("outputIndex") or 0)
        return items[0]["url"]


def _parse(payload):
    """任意响应 → Task。形状不对也不崩。"""
    data = payload.get("data") if isinstance(payload, dict) else None
    data = data if isinstance(data, dict) else {}
    try:
        status = int(data.get("status"))
    except (TypeError, ValueError):
        status = 0
    results = data.get("resultList")
    return Task(
        id=str(data.get("id") or ""),
        status=status,
        error=str(data.get("errorMsg") or data.get("errorCode") or ""),
        results=tuple(results) if isinstance(results, list) else (),
        raw=data,
    )


# ---------- 持久化（单一事实源） ----------

def state_path(task_id):
    return STATE_DIR / f"{task_id}.json"


def _write_json(path, record):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(record, ensure_ascii=False, indent=1), encoding="utf-8")


def save_state(task_id, **fields):
    """建任务成功后调用。主状态写成功后，指针写失败只警告。"""
    task_id = str(task_id)
    record = {"taskId": task_id,
              "created": time.strftime("%Y-%m-%dT%H:%M:%S"),
              **fields}
    _write_json(state_path(task_id), record)      # 主状态，失败要抛出
    try:
        _write_json(POINTER_PATH, {"taskId": task_id})
    except OSError:
        pass                                       # 指针只是方便，失败不影响


def load_state(task_id):
    try:
        record = json.loads(state_path(task_id).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return record if isinstance(record, dict) else None


def load_last():
    """返回最近一次成功建任务的记录（从指针读主状态）。"""
    try:
        pointer = json.loads(POINTER_PATH.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(pointer, dict):
        return None
    task_id = pointer.get("taskId")
    return load_state(task_id) if task_id else None


def mark_delivered(task_id, path, size):
    record = load_state(task_id) or {"taskId": str(task_id)}
    record["delivered"] = {"path": str(path), "bytes": size,
                           "at": time.strftime("%Y-%m-%dT%H:%M:%S")}
    _write_json(state_path(task_id), record)


# ---------- 接口 ----------

def build_body(ready, image_urls, video_urls, audio_urls):
    """构造建任务请求体。Plan 保证必填字段都是具体值。"""
    body = {
        "videoType": ready.model.api_code,
        "videoTime": ready.duration,
        "prompt": ready.prompt,
        "resolution": ready.resolution,
    }
    if len(image_urls) == 1:
        body["imageUrl"] = image_urls[0]
    elif image_urls:
        body["imageList"] = list(image_urls)
    if ready.ratio:
        body["aspectRatio"] = ready.ratio
    if video_urls:
        body["video"] = list(video_urls)
    if audio_urls:
        body["audio"] = list(audio_urls)
    if ready.voice:
        body["voice"] = True
    if ready.output_num != 1:
        body["outputNum"] = ready.output_num
    return body


def create(ready, image_urls, video_urls, audio_urls):
    """建任务，返回 TaskId。失败抛 TaskError。"""
    body = build_body(ready, image_urls, video_urls, audio_urls)
    response, status = transport.post(CREATE_PATH, body)

    if not transport.ok(response):
        detail = transport.error_text(response)
        if transport.not_accepted(status):
            raise TaskError(
                f"建任务未被受理（{detail}）。任务没有创建，可以修正后重试。")
        raise TaskError(
            f"建任务失败（结果未知，不要重提，用 --query 检查）: {detail}")

    data = response.get("data")
    task_id = data.get("id") if isinstance(data, dict) else None
    if not task_id:
        raise TaskError("建任务响应缺少 data.id（结果未知，不要重提）")
    return str(task_id)


def query(task_id):
    """查一次。失败抛 TaskError。"""
    response, _ = transport.post(QUERY_PATH, {"id": str(task_id)})
    if not transport.ok(response):
        raise TaskError(transport.error_text(response))
    return _parse(response)


def poll(task_id, initial=POLL_INITIAL, interval=POLL_INTERVAL,
         max_wait=POLL_MAX, on_tick=None):
    """轮询到结束或超时。

    超时不算失败：返回最后一次拿到的 Task（可能还是 RUNNING）。
    连续查询失败或连续收到不同的未知状态 → 抛 TaskError。
    """
    deadline = time.monotonic() + max_wait
    if initial > 0:
        time.sleep(min(initial, max_wait))

    current = None
    failures = 0
    unknown = set()

    while time.monotonic() < deadline:
        try:
            current = query(task_id)
            failures = 0
        except TaskError as exc:
            failures += 1
            if on_tick:
                on_tick(str(exc), None)
            if failures >= MAX_QUERY_FAILURES:
                raise TaskError(
                    f"连续 {failures} 次查询失败，停止轮询: {exc}") from exc
            time.sleep(min(interval, max(1, int(deadline - time.monotonic()))))
            continue

        if on_tick:
            on_tick(None, current)

        if current.finished:
            return current

        if current.status not in STATUS_TEXT:
            unknown.add(str(current.raw.get("status")))
            if len(unknown) >= MAX_UNKNOWN_STATUSES:
                raise TaskError(f"连续收到无法识别的状态: {sorted(unknown)}")

        time.sleep(min(interval, max(1, int(deadline - time.monotonic()))))

    if current is None:
        raise TaskError(f"轮询 {max_wait}s 内一次都没查成功，用 --query {task_id} 续查")
    return current
