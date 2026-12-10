import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { ChevronRight, Copy, EllipsisVertical } from "lucide-react";
import {
  assetUrl,
  deleteTasks,
  downloadTask,
  retryTask,
  revealTask,
  saveTaskToLibrary,
  type TaskView,
} from "../../api";
import { CardRefs, ResultThumb } from "../../components/media/CardMedia";
import { useViewer } from "../../components/media/Viewer";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import { ConfirmFooter, Modal } from "../../components/ui/Modal";
import { useToast } from "../../components/ui/Toast";
import { estimateRemaining } from "../../lib/eta";
import { formatElapsed } from "../../lib/format";
import { TONE_CLASS, toneOf } from "../../lib/status";
import { refresh } from "../../state/store";

/**
 * 任务中心：按 lovart 的层级——顶栏只留标题/计数/菜单，正文分处理中 / 排队中 / 已结束。
 *
 * 动作资格只读后端 `actions`；分组只读后端 `stage`；异常只渲染已有的 `error` 一份，
 * 不另造 `abnormal`。颜色只走 `TONE_CLASS`，文字一律用 `statusLabel`。
 */

export type TaskCenterProps = {
  /** 已发布记录（`tasks` 减去 `drafts` 的 id），由外层算好。 */
  tasks: TaskView[];
  /** 顶部计数：全部已发布记录（不含待发）。 */
  total: number;
  spentTotal: number;
  concurrency: number;
  onLoadIntoEditor: (id: string) => void;
  /** 空工作区的「看一个示例」；只在没有记录时给（PRD §第一次打开 三）。 */
  onLoadExample?: () => void;
};

/** 异常块用黄还是红：内容审核 / 未产出 / 失效 / 上游 4xx 用警示色，其余用危险色。 */
const WARN_KINDS = new Set(["content_review", "no_artifact", "expired", "upstream4xx"]);

function elapsedSeconds(task: TaskView, now: number, finished: boolean): number | null {
  if (task.submittedAt == null) return null;
  const end = finished ? task.stateSinceWall : now;
  return Math.max(0, (end - task.submittedAt) / 1000);
}

function clockText(wallMs: number): string {
  const date = new Date(wallMs);
  const pad = (value: number) => value.toString().padStart(2, "0");
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function fileName(path: string): string {
  return path.split("/").pop() ?? path;
}

/** 固定定位菜单：右对齐贴按钮，下方不够就翻到上方。 */
function menuStyle(rect: DOMRect, width: number): CSSProperties {
  const below = window.innerHeight - rect.bottom;
  return {
    position: "fixed",
    right: Math.max(8, window.innerWidth - rect.right),
    width,
    zIndex: 60,
    ...(below > 240
      ? { top: rect.bottom + 4 }
      : { bottom: window.innerHeight - rect.top + 4 }),
  };
}

export function TaskCenter({
  tasks,
  total,
  spentTotal,
  concurrency,
  onLoadIntoEditor,
  onLoadExample,
}: TaskCenterProps) {
  const toast = useToast();
  const viewer = useViewer();
  const [retryId, setRetryId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const [queuedOpen, setQueuedOpen] = useState(false);
  const [doneOpen, setDoneOpen] = useState(false);
  const [bulkKind, setBulkKind] = useState<"done" | "failed" | null>(null);
  const [boardMenu, setBoardMenu] = useState<DOMRect | null>(null);
  const [cardMenu, setCardMenu] = useState<{ task: TaskView; rect: DOMRect } | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const running = tasks.filter((task) => task.stage === "running");
  const queued = tasks.filter((task) => task.stage === "queued");
  const finished = tasks.filter((task) => task.stage === "finished");
  const doneIds = tasks.filter((task) => task.status === "done").map((task) => task.id);
  const failedIds = tasks.filter((task) => task.status === "failed").map((task) => task.id);
  const bulkIds = bulkKind === "done" ? doneIds : bulkKind === "failed" ? failedIds : [];

  // 耗时与 ETA 每 30 秒重算一次，不每秒跳（plan §6.5）。
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);

  const closeMenus = () => {
    setBoardMenu(null);
    setCardMenu(null);
  };

  // 菜单点外部关闭；滚动 / 改窗宽 / Esc 也关。
  useEffect(() => {
    if (boardMenu === null && cardMenu === null) return;
    const onDown = (event: MouseEvent) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      closeMenus();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") closeMenus();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    window.addEventListener("scroll", closeMenus, true);
    window.addEventListener("resize", closeMenus);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
      window.removeEventListener("scroll", closeMenus, true);
      window.removeEventListener("resize", closeMenus);
    };
  });

  const eta = estimateRemaining(tasks, concurrency, now);

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    try {
      await action();
    } catch (error) {
      toast.push((error as { message?: string }).message ?? String(error), "error");
    } finally {
      setBusy(false);
      refresh();
    }
  };

  const copyPrompt = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast.push("已复制提示词", "success");
    } catch {
      toast.push("复制失败", "error");
    }
  };

  const confirmBulkDelete = () => {
    if (bulkIds.length === 0) return;
    void run(async () => {
      const result = await deleteTasks(bulkIds);
      const skipped = result.skipped.length;
      toast.push(
        skipped > 0
          ? `已删除 ${result.deleted.length} 条，跳过 ${skipped} 条（上游还在跑）`
          : `已删除 ${result.deleted.length} 条`,
        skipped > 0 ? "error" : "success",
      );
      setBulkKind(null);
      closeMenus();
    });
  };

  const confirmRetry = () => {
    const id = retryId;
    if (!id) return;
    void run(async () => {
      await retryTask(id);
      setRetryId(null);
      toast.push("已放回队列", "success");
    });
  };

  const item = (label: string, onClick: () => void, danger = false) => (
    <button
      type="button"
      onClick={onClick}
      className={`block w-full px-2 py-1.5 text-left text-[12px] hover:bg-[var(--color-hover)] ${
        danger ? "text-[var(--color-danger)]" : "text-[var(--color-ink)]"
      }`}
    >
      {label}
    </button>
  );

  const renderCard = (task: TaskView) => {
    const elapsed = elapsedSeconds(task, now, task.stage === "finished");
    const tone = toneOf(task.status);
    const facts: ReactNode[] = [];

    if (task.stage === "finished") {
      facts.push(<span key="end">结束 {clockText(task.stateSinceWall)}</span>);
    } else if (elapsed != null) {
      facts.push(
        <span key="since" className="tabular-nums">
          已持续 {formatElapsed(elapsed)}
        </span>,
      );
    }
    if (task.attemptCount > 1) {
      facts.push(<span key="attempt">第 {task.attemptCount} 次尝试</span>);
    }
    if (task.timeoutCount > 0) {
      facts.push(<span key="timeout">超时 {task.timeoutCount} 次</span>);
    }
    for (const file of task.files) {
      facts.push(
        <span key={`file-${file.path}`} className={file.present ? "" : "text-[var(--color-danger)]"}>
          {fileName(file.path)}
          {file.present ? "" : "（缺失）"}
        </span>,
      );
    }
    const warn = task.error ? WARN_KINDS.has(task.error.kind) : false;

    return (
      <article
        key={task.id}
        className="flex flex-col gap-1.5 rounded-[12px] border border-[var(--color-line)] bg-[var(--color-surface)] p-3 [content-visibility:auto] [contain-intrinsic-size:auto_220px]"
      >
        <div className="flex items-stretch gap-2">
          <CardRefs images={task.images} prompt={task.prompt} />
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            <div className="flex min-w-0 items-center gap-1.5">
              <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${TONE_CLASS[tone].dot}`} />
              <span className="shrink-0 text-[11px] font-medium text-[var(--color-ink)]">
                {task.statusLabel}
              </span>
              <span className="shrink-0 text-[11px] text-[var(--color-faint)]">·</span>
              <span className="min-w-0 truncate text-[11px] text-[var(--color-faint)]">
                {task.modelName} · {task.resolution}
                {task.ratio ? ` ${task.ratio}` : ""}
              </span>
              <div className="ml-auto flex shrink-0 items-center gap-0.5">
                <Button
                  variant="icon"
                  size="sm"
                  className="h-[26px] w-[26px]"
                  icon={<Copy size={13} />}
                  onClick={() => void copyPrompt(task.prompt)}
                >
                  复制提示词
                </Button>
                <Button
                  variant="icon"
                  size="sm"
                  className="h-[26px] w-[26px]"
                  icon={<EllipsisVertical size={13} />}
                  onClick={(event) => {
                    const rect = event.currentTarget.getBoundingClientRect();
                    setBoardMenu(null);
                    setCardMenu({ task, rect });
                  }}
                >
                  更多
                </Button>
              </div>
            </div>

            <p className="min-h-[3em] flex-1 overflow-hidden text-[12px] leading-[1.5] whitespace-pre-wrap text-[var(--color-ink)]">
              {task.prompt}
            </p>

            {facts.length > 0 ? (
              <div className="flex flex-wrap gap-x-3 gap-y-1.5 text-[11px] text-[var(--color-faint)]">
                {facts}
              </div>
            ) : null}
          </div>
        </div>

        {task.error ? (
          <>
            <div
              className={`flex items-center gap-2 rounded-[8px] px-2 py-1.5 text-[11px] leading-[1.5] ${
                warn
                  ? "bg-[var(--color-warning-soft)] text-[var(--color-warning)]"
                  : "bg-[var(--color-danger-soft)] text-[var(--color-danger)]"
              }`}
            >
              {task.error.message}
            </div>
            {task.error.detail ? (
              <details className="group text-[11px] leading-[1.5]">
                <summary className="flex cursor-pointer list-none select-none items-center gap-1 text-[var(--color-faint)] [&::-webkit-details-marker]:hidden">
                  <ChevronRight size={10} className="transition-transform group-open:rotate-90" />
                  上游原文
                </summary>
                <pre className="mt-0.5 max-h-40 select-text overflow-auto rounded-[6px] bg-[var(--color-subtle)] p-1.5 text-[10.5px] leading-[15px] break-all whitespace-pre-wrap">
                  {task.error.detail}
                </pre>
              </details>
            ) : null}
          </>
        ) : null}

        <ResultThumb
          files={task.files}
          onPlay={
            task.actions.canPlay
              ? () => {
                  const src = assetUrl(
                    task.files.find((file) => file.present)?.absPath ?? null,
                  );
                  if (src) viewer.open({ src, kind: "video", prompt: task.prompt });
                }
              : undefined
          }
        />
      </article>
    );
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-[46px] shrink-0 items-center gap-2 border-b border-[var(--color-line)] px-3">
        <span className="text-[13px] font-semibold text-[var(--color-ink)]">任务中心</span>
        <span className="text-[11px] tabular-nums text-[var(--color-faint)]">{total} 条</span>
        <div className="ml-auto">
          <Button
            variant="icon"
            size="sm"
            className="h-[26px] w-[26px]"
            icon={<EllipsisVertical size={14} />}
            aria-label="任务中心菜单"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setCardMenu(null);
              setBoardMenu(rect);
            }}
          >
            更多
          </Button>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-4 pt-2">
        {tasks.length === 0 ? (
          <EmptyState
            title="还没有任务"
            action={
              onLoadExample ? (
                <Button variant="secondary" onClick={onLoadExample}>
                  看一个示例
                </Button>
              ) : undefined
            }
          />
        ) : (
          <>
            <div className="flex items-center gap-1.5 pb-2 pl-1.5 pr-1 pt-3 text-[11px] font-semibold text-[var(--color-muted)]">
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  running.length > 0 ? "bg-[var(--color-primary)]" : "bg-[var(--color-faint)]"
                }`}
              />
              <span>{running.length > 0 ? "处理中" : "未完成"}</span>
              <span className="ml-auto font-normal tabular-nums text-[var(--color-faint)]">
                {running.length} 在跑 · {queued.length} 排队
              </span>
            </div>
            <div className="flex flex-col gap-2">
              {running.map(renderCard)}
              {running.length === 0 ? (
                <div className="py-5 text-center text-[12px] text-[var(--color-faint)]">
                  无进行中任务
                </div>
              ) : null}
            </div>

            {queued.length > 0 ? (
              <button
                type="button"
                onClick={() => setQueuedOpen((value) => !value)}
                className="mt-2 flex w-full items-center gap-2 rounded-[12px] border border-dashed border-[var(--color-line)] p-3 text-left text-[12px] text-[var(--color-faint)] hover:border-[var(--color-faint)] hover:text-[var(--color-muted)]"
              >
                <ChevronRight
                  size={12}
                  className={`shrink-0 transition-transform ${queuedOpen ? "rotate-90" : ""}`}
                />
                <span className="flex-1">
                  排队中 <b className="font-medium text-[var(--color-muted)]">{queued.length}</b> 条
                </span>
                <span>{queuedOpen ? "收起" : "展开"}</span>
              </button>
            ) : null}
            {queuedOpen ? (
              <div className="mt-2 flex flex-col gap-2">{queued.map(renderCard)}</div>
            ) : null}

            <div className="mt-3 flex items-center gap-2 border-t border-[var(--color-line)] pr-1">
              <button
                type="button"
                onClick={() => setDoneOpen((value) => !value)}
                className="flex flex-1 items-center gap-1.5 pb-2 pl-1.5 pr-1 pt-3 text-left text-[11px] font-semibold text-[var(--color-muted)] hover:text-[var(--color-ink)]"
              >
                <ChevronRight
                  size={12}
                  className={`shrink-0 transition-transform ${doneOpen ? "rotate-90" : ""}`}
                />
                <span>已结束</span>
                <span className="rounded-full bg-[var(--color-subtle)] px-1.5 text-[11px] font-normal tabular-nums text-[var(--color-faint)]">
                  {finished.length}
                </span>
              </button>
            </div>
            {doneOpen ? (
              <div className="flex flex-col gap-2">
                {finished.length === 0 ? (
                  <div className="py-5 text-center text-[12px] text-[var(--color-faint)]">
                    暂无已结束任务
                  </div>
                ) : (
                  finished.map(renderCard)
                )}
              </div>
            ) : null}
          </>
        )}
      </div>

      {boardMenu ? (
        <div
          ref={menuRef}
          className="rounded-[8px] border border-[var(--color-line)] bg-[var(--color-surface)] py-1.5 shadow-[var(--shadow-dialog)]"
          style={menuStyle(boardMenu, 190)}
        >
          <div className="px-2 py-1 text-[11px] tabular-nums text-[var(--color-faint)]">
            已花约 {spentTotal} 点
          </div>
          <div className="px-2 pb-1 text-[11px] tabular-nums text-[var(--color-faint)]">
            预计剩余 {eta ? formatElapsed(eta.seconds) : "—"}
          </div>
          <div className="my-1 border-t border-[var(--color-line)]" />
          <button
            type="button"
            disabled={doneIds.length === 0}
            onClick={() => {
              setBulkKind("done");
              closeMenus();
            }}
            className="block w-full px-2 py-1.5 text-left text-[12px] text-[var(--color-danger)] hover:bg-[var(--color-hover)] disabled:opacity-45"
          >
            删除已完成
          </button>
          <button
            type="button"
            disabled={failedIds.length === 0}
            onClick={() => {
              setBulkKind("failed");
              closeMenus();
            }}
            className="block w-full px-2 py-1.5 text-left text-[12px] text-[var(--color-danger)] hover:bg-[var(--color-hover)] disabled:opacity-45"
          >
            删除失败
          </button>
        </div>
      ) : null}

      {cardMenu ? (
        <div
          ref={menuRef}
          className="rounded-[8px] border border-[var(--color-line)] bg-[var(--color-surface)] py-1.5 shadow-[var(--shadow-dialog)]"
          style={menuStyle(cardMenu.rect, 168)}
        >
          {cardMenu.task.actions.canOpenFolder
            ? item("打开所在位置", () => {
                closeMenus();
                void run(async () => void (await revealTask(cardMenu.task.id)));
              })
            : null}
          {item("复制提示词", () => {
            closeMenus();
            void copyPrompt(cardMenu.task.prompt);
          })}
          <div className="my-1 border-t border-[var(--color-line)]" />
          {cardMenu.task.actions.canLoadIntoEditor
            ? item("载入编辑区", () => {
                closeMenus();
                onLoadIntoEditor(cardMenu.task.id);
              })
            : null}
          {cardMenu.task.actions.canSaveToLibrary
            ? item("存进素材库", () => {
                closeMenus();
                void run(async () => {
                  const saved = await saveTaskToLibrary(cardMenu.task.id);
                  toast.push(`已存进素材库：${saved.name}`, "success");
                });
              })
            : null}
          {cardMenu.task.actions.canDownload
            ? item("下载", () => {
                closeMenus();
                void run(async () => {
                  await downloadTask(cardMenu.task.id);
                  toast.push("下载完成", "success");
                });
              })
            : null}
          {cardMenu.task.actions.canRetry
            ? item("重试", () => {
                closeMenus();
                setRetryId(cardMenu.task.id);
              })
            : null}
          {cardMenu.task.actions.canDelete
            ? item(
                "删除",
                () => {
                  closeMenus();
                  void run(async () => {
                    await deleteTasks([cardMenu.task.id]);
                    toast.push("已删除", "success");
                  });
                },
                true,
              )
            : null}
        </div>
      ) : null}

      <Modal
        open={retryId !== null}
        title="重试这条任务"
        description="会再提交一次，再扣一次点数。"
        dismissible={!busy}
        onClose={() => setRetryId(null)}
        footer={
          <ConfirmFooter
            confirmLabel="重试"
            disabled={busy}
            onCancel={() => setRetryId(null)}
            onConfirm={confirmRetry}
          />
        }
      />

      <Modal
        open={bulkKind !== null}
        title={bulkKind === "done" ? "删除已完成任务" : "删除失败任务"}
        description={`将删除 ${bulkIds.length} 条记录（产物文件保留）；上游还在跑的会跳过。`}
        dismissible={!busy}
        onClose={() => setBulkKind(null)}
        footer={
          <ConfirmFooter
            confirmLabel="删除"
            disabled={busy}
            onCancel={() => setBulkKind(null)}
            onConfirm={confirmBulkDelete}
          />
        }
      />
    </div>
  );
}
