"""模型目录：一个模型能做什么，以及多少钱。

母体 A：目录响应可能是任何形状，先收敛再使用。
母体 E：只保留被调用的成员。
"""

import json
import time
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path

BASE = "https://ai-api.linkfox.com"
BIZ_TYPE = 30
CACHE_SECONDS = 600

ROOT = Path(__file__).resolve().parent.parent
CACHE_PATH = ROOT / "logs" / "catalog.json"


class CatalogError(Exception):
    """目录拉不到或数据不可用。"""


@dataclass(frozen=True)
class Model:
    """一个模型的全部能力。字段名是内部名字，不是接口名字。"""

    code: str
    api_code: str
    name: str
    resolutions: tuple = ()
    ratios: tuple = ()
    durations: tuple = ()
    max_images: int = 0
    max_videos: int = 0
    max_audios: int = 0
    max_total_refs: int = 0
    has_voice: bool = False
    pricing: dict = field(default_factory=dict, compare=False, hash=False)

    def price(self, resolution, duration):
        """这个分辨率+时长的点数。查不到返回 None。"""
        if not resolution or duration is None:
            return None
        table = self.pricing.get(resolution)
        if table is None:
            # 可灵2.6 多包一层 {voice|noVoice: {分辨率: {秒: 点}}}
            for wrapper in ("noVoice", "voice"):
                inner = self.pricing.get(wrapper)
                if isinstance(inner, dict) and resolution in inner:
                    table = inner[resolution]
                    break
        if isinstance(table, int):
            return table
        if isinstance(table, dict):
            value = table.get(str(duration))
            return value if isinstance(value, int) else None
        return None


def _text(value, default=""):
    return value if isinstance(value, str) and value else default


def _int(value):
    try:
        return int(value)
    except (TypeError, ValueError):
        return 0


def _tuple_of_str(value):
    if not isinstance(value, (list, tuple)):
        return ()
    return tuple(str(x) for x in value if str(x).strip())


def _fetch():
    url = f"{BASE}/image/video/model/config/list?bizType={BIZ_TYPE}"
    request = urllib.request.Request(url, headers={
        "Referer": "https://wiki.linkfox.com/",
        "User-Agent": "Mozilla/5.0",
    })
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            raw = response.read()
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        raise CatalogError(f"拉取模型目录失败: {exc}") from exc

    try:
        payload = json.loads(raw)
    except (json.JSONDecodeError, ValueError) as exc:
        raise CatalogError(f"模型目录返回的不是 JSON: {raw[:200]!r}") from exc

    if not isinstance(payload, dict):
        raise CatalogError(f"模型目录返回的不是对象: {type(payload).__name__}")
    if str(payload.get("code")) != "200":
        raise CatalogError(
            f"模型目录返回异常: {payload.get('msg') or payload.get('code')}")

    rows = payload.get("data")
    if not isinstance(rows, list) or not rows:
        raise CatalogError("模型目录返回空列表")
    return rows


def _read_cache():
    try:
        record = json.loads(CACHE_PATH.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(record, dict):
        return None
    if time.time() - record.get("fetched_at", 0) > CACHE_SECONDS:
        return None
    rows = record.get("rows")
    return rows if isinstance(rows, list) else None


def _write_cache(rows):
    try:
        CACHE_PATH.parent.mkdir(parents=True, exist_ok=True)
        CACHE_PATH.write_text(
            json.dumps({"fetched_at": time.time(), "rows": rows}, ensure_ascii=False),
            encoding="utf-8")
    except OSError:
        pass


def _build(raw):
    """一条接口记录 → Model。形状不对就返回 None。"""
    if not isinstance(raw, dict):
        return None

    code = _text(raw.get("code"))
    api_code = _text(raw.get("apiCode"))
    if not code or not api_code:
        return None

    extra = raw.get("extraConfig")
    extra = extra if isinstance(extra, dict) else {}
    materials = extra.get("referenceMaterials")
    materials = materials if isinstance(materials, dict) else {}
    video = materials.get("video")
    video = video if isinstance(video, dict) else {}
    audio = materials.get("audio")
    audio = audio if isinstance(audio, dict) else {}
    pricing = raw.get("pricing")

    return Model(
        code=code,
        api_code=api_code,
        name=_text(raw.get("name"), code),
        resolutions=_tuple_of_str(raw.get("supportedResolutions")),
        ratios=_tuple_of_str(raw.get("supportedRatios")),
        durations=_tuple_of_str(raw.get("supportedDurations")),
        max_images=_int(raw.get("refImageCount")),
        max_videos=_int(video.get("maxCount")),
        max_audios=_int(audio.get("maxCount")),
        max_total_refs=_int(materials.get("maxTotalCount")),
        has_voice=bool(raw.get("supportVoice")),
        pricing=pricing if isinstance(pricing, dict) else {},
    )


def load(use_cache=True):
    """返回 {CODE: Model}，已排除维护中的模型。"""
    rows = _read_cache() if use_cache else None
    if rows is None:
        rows = _fetch()
        _write_cache(rows)

    models = {}
    for raw in rows:
        if not isinstance(raw, dict) or raw.get("isMaintenance"):
            continue
        model = _build(raw)
        if model is not None:
            models[model.code.upper()] = model

    if not models:
        raise CatalogError("没有可用模型（可能全部在维护中，或数据格式变了）")
    return models


def find(models, code):
    """按 code 找模型。找不到抛 CatalogError 并列出可选值。"""
    if not models:
        raise CatalogError("模型目录为空")
    model = models.get(str(code or "").upper())
    if model is None:
        raise CatalogError(f"未知模型 {code}。可选: {', '.join(sorted(models))}")
    return model
