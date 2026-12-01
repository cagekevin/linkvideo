"""HTTP 层：发请求、判断成败。不关心业务。

母体 A（边界不收敛）：外部响应可能是任何形状。
本模块的唯一职责就是把它收敛成 (dict, status)，任何形状都不崩。
"""

import json
import os
import urllib.error
import urllib.request
from pathlib import Path

BASE = "https://ai-api.linkfox.com"
DEFAULT_TIMEOUT = 150

KEY_NAMES = ("LINKFOX_API_KEY", "LINKFOX_AGENT_API_KEY", "LINKFOXAGENT_API_KEY")

ROOT = Path(__file__).resolve().parent.parent
ENV_FILE = ROOT / ".env"

# 这些状态码可以安全重试；任务未必创建成功
RETRYABLE_STATUS = frozenset({0, 408, 429, 500, 502, 503, 504})

# 这些状态码表示"请求根本没被受理"，可以安全重试
NOT_ACCEPTED_STATUS = frozenset({401, 402, 403, 429})


class AuthError(Exception):
    """没有 API Key。"""


def _load_env_file():
    """把 .env 里的 KEY=VALUE 读进 os.environ（已存在的不覆盖）。"""
    try:
        lines = ENV_FILE.read_text(encoding="utf-8").splitlines()
    except OSError:
        return
    for line in lines:
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, _, value = line.partition("=")
        key = key.strip()
        value = value.strip().strip("'\"")
        if key and value and not os.environ.get(key):
            os.environ[key] = value


def api_key():
    _load_env_file()
    for name in KEY_NAMES:
        value = os.environ.get(name, "").strip()
        if value:
            return value
    raise AuthError(
        "未配置 API Key。在项目根目录建 .env 写入 LINKFOX_API_KEY=sk-... 后重试。\n"
        "  获取地址: https://ai.linkfox.com/usercenter/team/api-guide")


def _as_dict(raw):
    """任意字节 → dict。解析不了就返回带 error 的 dict。"""
    if not raw:
        return {"error": "响应为空"}
    try:
        payload = json.loads(raw)
    except (json.JSONDecodeError, ValueError):
        text = raw.decode("utf-8", "replace")[:200] if isinstance(raw, bytes) else str(raw)[:200]
        return {"error": f"响应不是 JSON: {text}"}
    if not isinstance(payload, dict):
        return {"error": f"响应不是对象: {type(payload).__name__}"}
    return payload


def post(path, payload, timeout=DEFAULT_TIMEOUT):
    """POST JSON。返回 (dict, status)；status=0 表示网络层失败。永不抛。"""
    request = urllib.request.Request(
        BASE + path,
        data=json.dumps(payload).encode(),
        method="POST",
        headers={
            "Authorization": "Bearer " + api_key(),
            "Content-Type": "application/json",
            "User-Agent": "LinkFox-Skill/2.0",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return _as_dict(response.read()), response.status
    except urllib.error.HTTPError as exc:
        raw = exc.read() if exc.fp else b""
        return _as_dict(raw), exc.code
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        return {"error": f"网络错误: {exc}"}, 0


def ok(response):
    """官方约定：code 为 200（字符串或整数）表示成功。"""
    if not isinstance(response, dict) or "error" in response:
        return False
    try:
        return int(response.get("code")) == 200
    except (TypeError, ValueError):
        return False


def error_text(response):
    if not isinstance(response, dict):
        return "响应格式异常"
    for key in ("error", "msg", "msgKey"):
        value = response.get(key)
        if value:
            return str(value)
    return f"code={response.get('code')}"


def retryable(status, response):
    """这次失败值不值得重试。"""
    if status in RETRYABLE_STATUS:
        return True
    return isinstance(response, dict) and response.get("errorCode") == "TRANSPORT"


def not_accepted(status):
    """请求根本没被受理 → 任务没创建 → 可以安全重提。"""
    return status in NOT_ACCEPTED_STATUS
