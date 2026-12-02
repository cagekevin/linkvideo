import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { Inbox } from "lucide-react";
import { EmptyState } from "../../components/ui/EmptyState";

/**
 * 窗口骨架：顶栏 + 左右栏 + 可拖宽分隔条。
 * 只做布局与空态；数据、命令、事件在后续步骤接入（plan §8 第 2、3 步）。
 */

const MIN_WIDTH = 260;
const MAX_WIDTH = 520;
const DEFAULT_WIDTH = 360;

function clamp(width: number): number {
  return Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width));
}

export function AppShell() {
  const [sidebarWidth, setSidebarWidth] = useState(DEFAULT_WIDTH);
  const dragging = useRef(false);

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
        className="flex h-11 shrink-0 items-center gap-2 border-b border-black/[0.06] bg-[var(--color-surface)]/80 px-3"
      >
        <span data-tauri-drag-region className="text-[13px] font-semibold tracking-tight">
          link-video
        </span>
        <span data-tauri-drag-region className="flex-1" />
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
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">
            <EmptyState
              icon={<Inbox size={18} />}
              title="还没有待发任务"
              description="写好提示词并加入待发后，这里会按发布顺序列出。"
            />
          </div>
        </aside>

        <div
          role="separator"
          aria-orientation="vertical"
          onMouseDown={onMouseDown}
          className="w-px shrink-0 cursor-col-resize bg-black/[0.06] transition-colors hover:bg-[var(--color-primary)]/40"
        />

        <main className="flex min-w-0 flex-1 flex-col">
          <div className="flex h-9 shrink-0 items-center border-b border-black/[0.06] px-3">
            <span className="text-[11.5px] font-medium tracking-wide text-[var(--color-faint)]">
              任务中心
            </span>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto">
            <EmptyState
              title="还没有任务"
              description="发布后，生成进度和结果会出现在这里；断网时也能看历史记录。"
            />
          </div>
        </main>
      </div>
    </div>
  );
}
