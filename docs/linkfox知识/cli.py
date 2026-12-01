"""入口层：解析参数、组装 Wish、按顺序调各层、打印结果。

母体 B：所有输出走同一个 report，不在分支里各打各的。
不写业务逻辑。
"""

import argparse
import sys
from pathlib import Path

from . import catalog, deliver, media, task, transport
from .validate import Invalid, Wish, plan

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "out"


# ---------- 输出 ----------

def _models_table(models):
    header = f"{'code':<22} {'apiCode':<32} {'模型':<18} {'图':>3} {'视频':>4} {'音频':>4}  分辨率"
    lines = [header, "-" * len(header)]
    for model in sorted(models.values(), key=lambda m: m.name):
        lines.append(
            f"{model.code:<22} {model.api_code:<32} {model.name:<18} "
            f"{model.max_images:>3} {model.max_videos:>4} {model.max_audios:>4}  "
            f"{','.join(model.resolutions) or '-'}")
    return "\n".join(lines)


def _plan_lines(ready):
    params = [ready.resolution]
    if ready.ratio:
        params.append(ready.ratio)
    params.append(f"{ready.duration}s")
    return [
        f"模型   : {ready.model.name}（{ready.model.code} → {ready.model.api_code}）",
        f"参数   : {' / '.join(params)} / {len(ready.images)} 张图",
        f"预估   : {ready.cost} 点",
    ]


def _task_line(current):
    return f"status : {task.STATUS_TEXT.get(current.status, current.status)}"


def report(lines):
    """所有正常输出都从这里走。"""
    print("\n".join(lines))


def report_problems(problems):
    for problem in problems:
        print(problem.render(), file=sys.stderr)


def tick(error, current):
    """轮询进度。加不加 --poll 都走这个。"""
    if current is not None:
        print(f"  {task.STATUS_TEXT.get(current.status, current.status)}")
    elif error:
        print(f"  {error}")


# ---------- 交付 ----------

def _deliver(current, target):
    try:
        artifact = deliver.fetch(current, target)
    except deliver.DeliverError as exc:
        sys.exit(f"下载失败（任务已扣费，用 --query {current.id} 续查，不要重建）: {exc}")
    report([f"\n完成   : {artifact.path}  ({artifact.bytes:,} bytes)",
            f"taskId : {artifact.task_id}"])


def _resolve_target(args, record, task_id):
    return args.out or (record or {}).get("out") or str(OUT_DIR / f"{task_id}.mp4")


# ---------- 子命令 ----------

def cmd_list(_args):
    report([_models_table(catalog.load())])


def cmd_query(args):
    record = task.load_last() if not args.query else task.load_state(args.query)
    task_id = args.query or (record or {}).get("taskId")
    if not task_id:
        sys.exit("没有历史任务。用 --query <taskId> 指定。")
    if not args.query:
        print(f"续查最近任务: {task_id}")

    record = task.load_state(task_id) or record or {}

    try:
        current = task.poll(task_id, on_tick=tick) if args.poll else task.query(task_id)
    except task.TaskError as exc:
        sys.exit(str(exc))

    report([f"taskId : {task_id}", _task_line(current)])

    if current.status == task.FAILED:
        report([f"失败   : {current.error}"])
        return
    if not current.succeeded:
        report(["还在处理。稍后再查，不要重建任务。"])
        return

    delivered = record.get("delivered")
    if delivered and not args.redownload:
        existing = Path(str(delivered.get("path") or ""))
        if existing.is_file():
            report([f"已交付 : {existing}  ({existing.stat().st_size:,} bytes)"])
            return
        print(f"记录的成片不见了: {existing}，重新下载。")

    _deliver(current, _resolve_target(args, record, task_id))


def cmd_create(args):
    models = catalog.load()
    model = catalog.find(models, args.model)

    wish = Wish(
        images=args.images,
        resolution=args.resolution,
        ratio=args.ratio,
        duration=args.duration,
        prompt=args.prompt,
        videos=args.video or [],
        audios=args.audio or [],
        voice=args.voice,
        output_num=args.output_num,
    )

    try:
        ready = plan(model, wish, models)
    except Invalid as exc:
        report_problems(exc.problems)
        sys.exit(1)

    report(_plan_lines(ready))
    if args.dry_run:
        report(["\n--dry-run：未建任务，未扣点。"])
        return

    try:
        image_urls = media.publish_many(ready.images, "商品图", print)
        video_urls = media.publish_many(ready.videos, "参考视频", print)
        audio_urls = media.publish_many(ready.audios, "参考音频", print)
    except media.MediaError as exc:
        sys.exit(f"素材准备失败，未建任务: {exc}")

    print("建任务 ...")
    try:
        task_id = task.create(ready, image_urls, video_urls, audio_urls)
    except task.TaskError as exc:
        sys.exit(str(exc))

    try:
        task.save_state(
            task_id,
            code=ready.model.code,
            videoType=ready.model.api_code,
            resolution=ready.resolution,
            ratio=ready.ratio,
            duration=ready.duration,
            prompt=ready.prompt,
            out=args.out,
            imageUrl=image_urls[0] if len(image_urls) == 1 else None,
            imageList=list(image_urls) if len(image_urls) > 1 else None,
            video=list(video_urls) or None,
            audio=list(audio_urls) or None,
            cost=ready.cost,
        )
    except OSError as exc:
        print(f"!! taskId {task_id} 落盘失败: {exc}", file=sys.stderr)
        print(f"!! 请立刻手动记下: {task_id}", file=sys.stderr)

    report([f"taskId : {task_id}", f"已存   : {task.state_path(task_id)}"])

    if not args.poll:
        report(["\n已提交。续查: --query"])
        return

    try:
        current = task.poll(task_id, on_tick=tick)
    except task.TaskError as exc:
        sys.exit(f"{exc}\n任务已提交，用 --query {task_id} 续查，不要重建。")

    if current.status == task.FAILED:
        sys.exit(f"生成失败: {current.error}（taskId {task_id}）")
    if not current.succeeded:
        sys.exit(f"轮询超时，不是失败。用 --query {task_id} 续查。")

    _deliver(current, _resolve_target(args, None, task_id))


# ---------- 参数 ----------

def build_parser():
    parser = argparse.ArgumentParser(prog="linkfox", description="Linkfox 商品视频")
    parser.add_argument("--image", "--image-list", dest="images", nargs="+",
                        metavar="IMG", help="商品图，一张或多张")
    parser.add_argument("--model", help="模型 code")
    parser.add_argument("--resolution", help="分辨率")
    parser.add_argument("--ratio", help="比例")
    parser.add_argument("--duration", type=int, help="时长（秒）")
    parser.add_argument("--prompt", help="提示词")
    parser.add_argument("--video", nargs="+", help="参考视频")
    parser.add_argument("--audio", nargs="+", help="参考音频")
    parser.add_argument("--voice", action="store_true", help="开启语音")
    parser.add_argument("--output-num", type=int, default=1, help="生成条数 1-4")
    parser.add_argument("--out", help="输出路径")
    parser.add_argument("--list-models", action="store_true", help="列出模型")
    parser.add_argument("--dry-run", action="store_true", help="只报价")
    parser.add_argument("--poll", action="store_true", help="轮询到完成")
    parser.add_argument("--query", nargs="?", const="", default=None, help="续查任务")
    parser.add_argument("--redownload", action="store_true", help="强制重新下载")
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)

    try:
        if args.list_models:
            return cmd_list(args)
        if args.query is not None:
            return cmd_query(args)
        if not args.images:
            sys.exit("需要 --image（或用 --list-models / --query）")
        if not args.model:
            sys.exit("需要 --model（用 --list-models 查看）")
        return cmd_create(args)
    except transport.AuthError as exc:
        sys.exit(str(exc))
    except catalog.CatalogError as exc:
        sys.exit(str(exc))


if __name__ == "__main__":
    main()
