import { useEffect, useState } from "react";
import {
  Archive,
  Copy,
  Download,
  FolderOpen,
  Pencil,
  Play,
  RotateCcw,
  Trash2,
} from "lucide-react";
import {
  assetUrl,
  deleteTasks,
  downloadTask,
  retryTask,
  revealTask,
  saveTaskToLibrary,
  type TaskView,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { EmptyState } from "../../components/ui/EmptyState";
import { ConfirmFooter, Modal } from "../../components/ui/Modal";
import { StatusBadge } from "../../components/ui/StatusBadge";
import { useToast } from "../../components/ui/Toast";
import { estimateRemaining } from "../../lib/eta";
import { formatElapsed } from "../../lib/format";
import { toneOf } from "../../lib/status";
import type { TaskStage } from "../../api";
import { refresh } from "../../state/store";
import { Player } from "./Player";

/**
 * 任务中心：已发布记录的状态、耗时、花费、ETA 与动作。
 *
 * 动作资格只读后端给的 `actions`，不在这里按状态推；分组只读 `task.stage`，
 * 颜色只走 `toneOf`，文字一律用 `statusLabel`（plan 09 §0.3）。
 */

export type TaskCenterProps = {
  /** 已发布记录（`tasks` 减去 `drafts` 的 id），由外层算好。 */
  tasks: TaskView[];
  spentTotal: number;
  concurrency: number;
  onLoadIntoEditor: (id: string) => void;
  /** 空工作区的「看一个示例」；只在没有记录时给（PRD §第一次打开 三）。 */
  onLoadExample?: () => void;
};

type Filter = "all" | TaskStage;

const FILTERS: { key: Filter; label: string }[] = [
  { key: "all", label: "全部" },
  { key: "running", label: "在跑" },
  { key: "queued", label: "排队" },
  { key: "finished", label: "已结束" },
];

function elapsedSeconds(task: TaskView, now: number, finished: boolean): number | null {
  if (task.submittedAt == null) return null;
  const end = finished ? task.stateSinceWall : now;
  return Math.max(0, (end - task.submittedAt) / 1000);
}

export function TaskCenter({
  tasks,
  spentTotal,
  concurrency,
  onLoadIntoEditor,
  onLoadExample,
}: TaskCenterProps) {
  const toast = useToast();
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [retryId, setRetryId] = useState<string | null>(null);
  const [playing, setPlaying] = useState<TaskView | null>(null);
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(() => Date.now());

  // 耗时与 ETA 每 30 秒重算一次，不每秒跳（plan §6.5）。
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);

  const keyword = query.trim().toLowerCase();
  const visible = tasks.filter((task) => {
    if (filter !== "all" && task.stage !== filter) return false;
    if (!keyword) return true;
    return (
      task.prompt.toLowerCase().includes(keyword) ||
      task.id.toLowerCase().includes(keyword) ||
      task.modelName.toLowerCase().includes(keyword)
    );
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

  // 复制提示词：剪贴板写失败要明确报错，不能静默当成功。
  const copyPrompt = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast.push("已复制提示词", "success");
    } catch {
      toast.push("复制失败", "error");
    }
  };

  const toggle = (id: string) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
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

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-1.5 border-b border-black/[0.06] px-3 py-2">
        <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--color-muted)]">
          <span>已花约 {spentTotal} 点（估算）</span>
          <span>
            {eta ? `预计剩余 ${formatElapsed(eta.seconds)}` : "预计时间暂时算不出"}
          </span>
        </div>
        <div className="flex items-center gap-1">
          {FILTERS.map((item) => (
            <Button
              key={item.key}
              size="sm"
              variant={filter === item.key ? "secondary" : "ghost"}
              onClick={() => setFilter(item.key)}
            >
              {item.label}
            </Button>
          ))}
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="搜索提示词 / 短码 / 模型"
            className="ml-auto w-36 rounded-[8px] border border-black/[0.1] bg-white px-2 py-1 text-[11.5px] placeholder:text-[var(--color-faint)] focus:border-[var(--color-primary)]/60 focus:outline-none"
          />
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-2 py-2">
        {visible.length === 0 ? (
          <EmptyState
            title={tasks.length === 0 ? "还没有任务" : "没有匹配的任务"}
            description={
              tasks.length === 0
                ? "在右边填好一条，点「发布」后会出现在这里。"
                : "换个筛选或关键词试试。"
            }
            action={
              tasks.length === 0 && onLoadExample ? (
                <Button variant="secondary" onClick={onLoadExample}>
                  看一个示例
                </Button>
              ) : undefined
            }
          />
        ) : (
          <div className="flex flex-col gap-1.5">
            {visible.map((task) => {
              const elapsed = elapsedSeconds(task, now, task.stage === "finished");
              const open = expanded.has(task.id);
              return (
                <Card key={task.id} className="group px-2.5 py-2">
                  <div className="flex items-center justify-between gap-2">
                    <StatusBadge
                      tone={toneOf(task.status)}
                      label={task.statusLabel}
                      variant="plain"
                    />
                    <span className="shrink-0 text-[11px] text-[var(--color-faint)]">
                      {elapsed == null ? "—" : formatElapsed(elapsed)} · {task.spent} 点
                    </span>
                  </div>

                  <button
                    type="button"
                    onClick={() => toggle(task.id)}
                    className="mt-1 block w-full text-left"
                  >
                    <p
                      className={`text-[12px] leading-[17px] text-[var(--color-ink)] ${
                        open ? "whitespace-pre-wrap" : "line-clamp-2"
                      }`}
                    >
                      {task.prompt}
                    </p>
                  </button>

                  <div className="mt-1 flex items-center justify-between gap-2 text-[11px] text-[var(--color-faint)]">
                    <span className="truncate">
                      {task.modelName} · {task.resolution} · {task.duration}s
                    </span>
                    <span className="flex shrink-0 items-center gap-0.5">
                      <span className="font-mono">{task.id}</span>
                      <Button
                        variant="icon"
                        size="sm"
                        className="h-5 w-5"
                        icon={<Copy size={12} />}
                        onClick={() => void copyPrompt(task.prompt)}
                      >
                        复制提示词
                      </Button>
                    </span>
                  </div>

                  {open ? (
                    <div className="mt-1.5 flex flex-col gap-0.5 text-[11px] text-[var(--color-muted)]">
                      <span>
                        尝试 {task.attemptCount} 次 · 下载 {task.downloadAttempts} 次 · 超时{" "}
                        {task.timeoutCount} 次
                      </span>
                      <span>
                        {task.images.length} 张图 · 比例 {task.ratio ?? "默认"} · 语音{" "}
                        {task.voice ? "开" : "关"}
                      </span>
                      {task.error ? (
                        <div className="flex flex-col gap-0.5">
                          <span className="text-[var(--color-danger)]">{task.error.message}</span>
                          {/* 人话在卡片上，原文是证据（PRD §14）：默认收起，等宽显示。 */}
                          {task.error.detail ? (
                            <details>
                              <summary className="cursor-pointer select-none">查看上游原文</summary>
                              <pre className="mt-0.5 max-h-40 select-text overflow-auto rounded-[6px] bg-[var(--color-subtle)] p-1.5 text-[10.5px] leading-[15px] break-all whitespace-pre-wrap">
                                {task.error.detail}
                              </pre>
                            </details>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                  ) : null}

                  <div className="mt-1.5 flex flex-wrap items-center justify-end gap-0.5 opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100">
                    {task.actions.canPlay ? (
                      <Button
                        variant="icon"
                        size="sm"
                        icon={<Play size={13} />}
                        onClick={() => setPlaying(task)}
                      >
                        播放
                      </Button>
                    ) : null}
                    {task.actions.canOpenFolder ? (
                      <Button
                        variant="icon"
                        size="sm"
                        disabled={busy}
                        icon={<FolderOpen size={13} />}
                        onClick={() => void run(async () => void (await revealTask(task.id)))}
                      >
                        打开文件夹
                      </Button>
                    ) : null}
                    {task.actions.canLoadIntoEditor ? (
                      <Button
                        variant="icon"
                        size="sm"
                        icon={<Pencil size={13} />}
                        onClick={() => onLoadIntoEditor(task.id)}
                      >
                        载入编辑区
                      </Button>
                    ) : null}
                    {task.actions.canDownload ? (
                      <Button
                        variant="icon"
                        size="sm"
                        disabled={busy}
                        icon={<Download size={13} />}
                        onClick={() =>
                          void run(async () => {
                            await downloadTask(task.id);
                            toast.push("下载完成", "success");
                          })
                        }
                      >
                        下载
                      </Button>
                    ) : null}
                    {task.actions.canRetry ? (
                      <Button
                        variant="icon"
                        size="sm"
                        disabled={busy}
                        icon={<RotateCcw size={13} />}
                        onClick={() => setRetryId(task.id)}
                      >
                        重试
                      </Button>
                    ) : null}
                    {task.actions.canSaveToLibrary ? (
                      <Button
                        variant="icon"
                        size="sm"
                        disabled={busy}
                        icon={<Archive size={13} />}
                        onClick={() =>
                          void run(async () => {
                            const saved = await saveTaskToLibrary(task.id);
                            toast.push(`已存进素材库：${saved.name}`, "success");
                          })
                        }
                      >
                        存进素材库
                      </Button>
                    ) : null}
                    {task.actions.canDelete ? (
                      <Button
                        variant="danger"
                        size="sm"
                        disabled={busy}
                        icon={<Trash2 size={13} />}
                        onClick={() =>
                          void run(async () => {
                            await deleteTasks([task.id]);
                            toast.push("已删除", "success");
                          })
                        }
                      >
                        删除
                      </Button>
                    ) : null}
                  </div>
                </Card>
              );
            })}
          </div>
        )}
      </div>

      <Player
        open={playing !== null}
        src={
          playing
            ? assetUrl(playing.files.find((file) => file.present)?.absPath ?? null)
            : null
        }
        title={playing?.prompt ?? "播放"}
        onClose={() => setPlaying(null)}
      />

      <Modal
        open={retryId !== null}
        title="重试这条任务"
        description="重试会再提交一次、再扣一次点数。已完成但文件没了的任务也走这里。"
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
    </div>
  );
}
