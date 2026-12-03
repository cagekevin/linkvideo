import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { Inbox, KeyRound, ListChecks, RefreshCw } from "lucide-react";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { EmptyState } from "../../components/ui/EmptyState";
import { StatusBadge } from "../../components/ui/StatusBadge";
import { startStore, refresh, useUiSnapshot } from "../../state/store";
import { Composer } from "../composer/Composer";
import type { UiState } from "../../api";

/**
 * 窗口骨架：顶栏 + 左右栏 + 可拖宽分隔条。
 * 数据只从 `store` 读；这一屏不做编辑与动作，那些在后续步骤接（plan §8）。
 */

const MIN_WIDTH = 260;
const MAX_WIDTH = 520;
const DEFAULT_WIDTH = 360;

function clamp(width: number): number {
  return Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width));
}

function Counts({ state }: { state: UiState }) {
  const { counts } = state;
  return (
    <span className="flex items-center gap-2 text-[11.5px] text-[var(--color-muted)]">
      <span>{counts.total} 条</span>
      <span className="text-[var(--color-faint)]">·</span>
      <span>{counts.running} 在跑</span>
      <span className="text-[var(--color-faint)]">·</span>
      <span>{counts.queued} 排队</span>
      <span className="text-[var(--color-faint)]">·</span>
      <span>{counts.finished} 已结束</span>
    </span>
  );
}

export function AppShell() {
  const [sidebarWidth, setSidebarWidth] = useState(DEFAULT_WIDTH);
  const dragging = useRef(false);
  const { state, error, loading } = useUiSnapshot();

  useEffect(() => {
    startStore();
  }, []);

  const onMouseDown = useCallback((event: ReactMouseEvent) => {
    event.preventDefault();
    dragging.current = true;
    document.body.style.cursor = "col-resize";
  }, []);

  useEffect(() => {
    const onMouseMove = (event: MouseEvent) => {
      if (!dragging.current) return;
      setSidebarWidth(clamp(event.clientX));
    };
    const onMouseUp = () => {
      if (!dragging.current) return;
      dragging.current = false;
      document.body.style.cursor = "";
    };
    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };
  }, []);

  return (
    <div className="flex h-full flex-col bg-[var(--color-page)]">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-3 border-b border-black/[0.06] bg-[var(--color-surface)]/80 px-3"
      >
        <span data-tauri-drag-region className="text-[13px] font-semibold tracking-tight">
          link-video
        </span>
        <span data-tauri-drag-region className="flex-1">
          {state ? <Counts state={state} /> : null}
        </span>
        <Button
          variant="icon"
          size="sm"
          onClick={refresh}
          icon={<RefreshCw size={14} />}
        >
          刷新
        </Button>
      </header>

      <div className="flex min-h-0 flex-1">
        <aside
          className="flex min-h-0 shrink-0 flex-col border-r border-black/[0.06] bg-[var(--color-surface)]"
          style={{ width: sidebarWidth }}
        >
          <div className="flex h-9 shrink-0 items-center justify-between px-3">
            <span className="text-[11.5px] font-medium tracking-wide text-[var(--color-faint)]">
              待发
            </span>
            {state && state.drafts.length > 0 ? (
              <span className="text-[11px] text-[var(--color-faint)]">
                {state.drafts.length}
              </span>
            ) : null}
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
            {state && state.drafts.length > 0 ? (
              <div className="flex flex-col gap-1.5">
                {state.drafts.map((draft) => (
                  <Card key={draft.id} className="px-2.5 py-2">
                    <div className="flex items-center justify-between gap-2">
                      <StatusBadge
                        tone="neutral"
                        label={draft.statusLabel}
                        variant="plain"
                      />
                      <span className="text-[11px] text-[var(--color-faint)]">
                        {draft.modelName} · {draft.resolution} · {draft.duration}s
                      </span>
                    </div>
                    <p className="mt-1 line-clamp-2 text-[12px] leading-[17px] text-[var(--color-ink)]">
                      {draft.prompt}
                    </p>
                  </Card>
                ))}
              </div>
            ) : (
              <EmptyState
                icon={<Inbox size={18} />}
                title="还没有待发任务"
                description="写好提示词并加入待发后，这里会按发布顺序列出。"
              />
            )}
          </div>
        </aside>

        <div
          role="separator"
          aria-orientation="vertical"
          onMouseDown={onMouseDown}
          className="w-px shrink-0 cursor-col-resize bg-black/[0.06] transition-colors hover:bg-[var(--color-primary)]/40"
        />

        <main className="flex min-w-0 flex-1 flex-col">
          <div className="flex h-9 shrink-0 items-center gap-2 border-b border-black/[0.06] px-3">
            <span className="text-[11.5px] font-medium tracking-wide text-[var(--color-faint)]">
              任务中心
            </span>
            {state?.publish ? (
              <span className="text-[11px] text-[var(--color-muted)]">
                发布中 {state.publish.done}/{state.publish.total}
              </span>
            ) : null}
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">
            {error ? (
              <EmptyState
                tone="error"
                icon={<ListChecks size={18} />}
                title="读不到任务列表"
                description={error.message}
                action={
                  <Button variant="secondary" onClick={refresh} icon={<RefreshCw size={13} />}>
                    重试
                  </Button>
                }
              />
            ) : loading || !state ? (
              <EmptyState title="正在载入…" />
            ) : !state.hasApiKey ? (
              <EmptyState
                icon={<KeyRound size={18} />}
                title="先填 API Key"
                description="填好之后就能拉取模型目录、开始生成；历史记录仍然可以看。"
              />
            ) : state.catalog.models.length === 0 ? (
              <EmptyState
                icon={<ListChecks size={18} />}
                title="目录还没拉到"
                description="模型列表来自上游，稍等自动刷新，或点右上角重试。"
                action={
                  <Button variant="secondary" onClick={refresh} icon={<RefreshCw size={13} />}>
                    重试
                  </Button>
                }
              />
            ) : (
              <Composer state={state} onQueued={refresh} />
            )}
          </div>
        </main>
      </div>
    </div>
  );
}
