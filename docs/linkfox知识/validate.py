"""校验层：把用户想干的（Wish）变成能执行的（Plan）。

母体 B（契约没被结构强制）：collect 只收集问题，plan 只负责抛。
中间没有别的逻辑，所以不可能"先抛后算"。
母体 A：Wish 的字段可能是任何形状，参与运算前先收敛。
纯函数：不联网、不写盘、不花钱。
"""

from dataclasses import dataclass, field

MIN_OUTPUT_NUM = 1
MAX_OUTPUT_NUM = 4


@dataclass
class Wish:
    """用户想干什么。可能不完整、可能错。缺就是 None。"""

    images: list = field(default_factory=list)
    resolution: str = None
    ratio: str = None
    duration: int = None
    prompt: str = None
    videos: list = field(default_factory=list)
    audios: list = field(default_factory=list)
    voice: bool = False
    output_num: int = 1


@dataclass(frozen=True)
class Plan:
    """校验通过后的执行计划。必填字段都是具体值，没有 None。"""

    model: object
    resolution: str
    duration: int
    prompt: str
    images: tuple
    ratio: str = None
    videos: tuple = ()
    audios: tuple = ()
    voice: bool = False
    output_num: int = 1
    cost: int = 0


@dataclass(frozen=True)
class Problem:
    """一条拒绝理由。必须回答：哪里错、允许什么、换谁行。"""

    field: str
    reason: str
    allowed: tuple = ()
    alternatives: tuple = ()

    def render(self):
        lines = [self.reason]
        if self.allowed:
            lines.append("  可选值: " + ", ".join(str(x) for x in self.allowed))
        if self.alternatives:
            lines.append("  能满足的模型: " + ", ".join(self.alternatives))
        return "\n".join(lines)


class Invalid(Exception):
    """用户输入不合法。problems 里是全部问题。"""

    def __init__(self, problems):
        problems = list(problems)
        super().__init__("; ".join(p.reason for p in problems))
        self.problems = problems


# ---------- 收敛：任意输入 → 已知形状 ----------

def _clean_text(value):
    return value.strip() if isinstance(value, str) else ""


def _clean_items(value):
    if not isinstance(value, (list, tuple)):
        return ()
    return tuple(str(x) for x in value if str(x).strip())


def _clean_int(value):
    if isinstance(value, bool):
        return None
    try:
        return int(value)
    except (TypeError, ValueError):
        return None


# ---------- 收集 ----------

def _names(models, predicate):
    return tuple(m.name for m in models.values() if predicate(m))


def _choice_problem(value, allowed, label, model, models, unit=""):
    """一个参数 vs 模型档位。"""
    if not allowed:
        if value is not None:
            return Problem(
                field=label,
                reason=f"{model.name} 不接受 {label} {value}。",
                alternatives=_names(models, lambda m: bool(_values(m, label))),
            )
        return None

    if value is None:
        return Problem(field=label, reason=f"缺少 {label}。", allowed=tuple(allowed))

    if value not in allowed:
        return Problem(
            field=label,
            reason=f"{model.name} 不支持 {label} {value}{unit}。",
            allowed=tuple(allowed),
            alternatives=_names(models, lambda m: value in _values(m, label)),
        )
    return None


def _values(model, label):
    if label == "resolution":
        return model.resolutions
    if label == "ratio":
        return model.ratios
    if label == "duration":
        return tuple(_clean_int(x) for x in model.durations)
    return ()


def _count_problem(count, limit, label, model, models, what):
    if count == 0:
        return None
    if limit == 0:
        return Problem(
            field=label,
            reason=f"{model.name} 不支持{what}。",
            alternatives=_names(models, lambda m: _limit_of(m, label) > 0),
        )
    if count > limit:
        return Problem(
            field=label,
            reason=f"{model.name} 最多 {limit} 个{what}，你给了 {count} 个。",
            alternatives=_names(models, lambda m: _limit_of(m, label) >= count),
        )
    return None


def _limit_of(model, label):
    if label == "videos":
        return model.max_videos
    if label == "audios":
        return model.max_audios
    return 0


def collect(model, wish, models):
    """收集全部问题。绝不抛异常，绝不提前返回。"""
    problems = []

    resolution = _clean_text(wish.resolution) or None
    ratio = _clean_text(wish.ratio) or None
    duration = _clean_int(wish.duration)
    prompt = _clean_text(wish.prompt)
    images = _clean_items(wish.images)
    videos = _clean_items(wish.videos)
    audios = _clean_items(wish.audios)
    output_num = _clean_int(wish.output_num)

    for value, allowed, label, unit in (
            (resolution, model.resolutions, "resolution", ""),
            (ratio, model.ratios, "ratio", ""),
            (duration, _values(model, "duration"), "duration", "s")):
        problem = _choice_problem(value, allowed, label, model, models, unit)
        if problem:
            problems.append(problem)

    # 服务端要求 prompt 和 templateKey 至少一个；本工具不做模板
    if not prompt:
        problems.append(Problem(
            field="prompt",
            reason="缺少 prompt。服务端要求 prompt 和 templateKey 至少一个，本工具不支持模板。",
        ))

    if not images:
        problems.append(Problem(field="images", reason="至少需要一张商品图。"))
    elif model.max_images and len(images) > model.max_images:
        capable = [m for m in models.values() if m.max_images >= len(images)]
        most = max(models.values(), key=lambda m: m.max_images) if models else None
        alternatives = tuple(m.name for m in capable) or (
            (f"{most.name} 能收 {most.max_images} 张",) if most else ())
        problems.append(Problem(
            field="images",
            reason=f"{model.name} 最多收 {model.max_images} 张图，你给了 {len(images)} 张。",
            alternatives=alternatives,
        ))

    for label, items, what in (("videos", videos, "参考视频"),
                               ("audios", audios, "参考音频")):
        problem = _count_problem(len(items), _limit_of(model, label),
                                 label, model, models, what)
        if problem:
            problems.append(problem)

    total = len(images) + len(videos) + len(audios)
    if model.max_total_refs and total > model.max_total_refs:
        problems.append(Problem(
            field="refs",
            reason=f"{model.name} 参考素材总共最多 {model.max_total_refs} 个，你给了 {total} 个。",
        ))

    if wish.voice and not model.has_voice:
        problems.append(Problem(
            field="voice",
            reason=f"{model.name} 不支持语音。",
            alternatives=_names(models, lambda m: m.has_voice),
        ))

    if output_num is None:
        problems.append(Problem(
            field="output_num",
            reason=f"生成条数不是整数: {wish.output_num!r}。",
            allowed=tuple(range(MIN_OUTPUT_NUM, MAX_OUTPUT_NUM + 1)),
        ))
    elif not (MIN_OUTPUT_NUM <= output_num <= MAX_OUTPUT_NUM):
        problems.append(Problem(
            field="output_num",
            reason=f"生成条数必须在 {MIN_OUTPUT_NUM}–{MAX_OUTPUT_NUM}，你给了 {output_num}。",
            allowed=tuple(range(MIN_OUTPUT_NUM, MAX_OUTPUT_NUM + 1)),
        ))

    # 价格也在这里查。只在分辨率和时长本身有效时才有意义 ——
    # 那两个参数错了就不必再报"查不到价格"，否则是噪音。
    duration_ok = duration is not None and duration in _values(model, "duration")
    resolution_ok = resolution is not None and resolution in model.resolutions
    if duration_ok and resolution_ok:
        if model.price(resolution, duration) is None:
            problems.append(Problem(
                field="cost",
                reason=f"查不到 {model.name} 在 {resolution}/{duration}s 的价格，不建任务。",
            ))

    return problems


def plan(model, wish, models):
    """Wish → Plan。有问题抛 Invalid（含全部问题）。"""
    problems = collect(model, wish, models)
    if problems:
        raise Invalid(problems)

    return Plan(
        model=model,
        resolution=_clean_text(wish.resolution),
        duration=_clean_int(wish.duration),
        prompt=_clean_text(wish.prompt),
        images=_clean_items(wish.images),
        ratio=_clean_text(wish.ratio) or None,
        videos=_clean_items(wish.videos),
        audios=_clean_items(wish.audios),
        voice=bool(wish.voice),
        output_num=_clean_int(wish.output_num),
        cost=model.price(_clean_text(wish.resolution), _clean_int(wish.duration)),
    )
