import { Trash2 } from "lucide-react";
import type { LibraryItem } from "../../api";
import { formatBytes } from "../../lib/format";
import { Thumb } from "./Thumb";

/**
 * 素材库网格：一格一个条目。
 *
 * 只渲染后端给的 `items` 与 `thumbs`；能不能点由 `usable` 决定，`kind` 只决定占位图。
 * 与编辑区 `ImageGrid` 是两种东西：这里是「可选池 + 删除」，那里是「有序槽 + 拖拽」。
 */

export type LibraryGridProps = {
  items: LibraryItem[];
  thumbs: Record<string, string | null>;
  onPick: (item: LibraryItem) => void;
  onDelete: (item: LibraryItem) => void;
  busy?: boolean;
};

export function LibraryGrid({ items, thumbs, onPick, onDelete, busy = false }: LibraryGridProps) {
  return (
    <div className="grid grid-cols-[repeat(auto-fill,minmax(120px,1fr))] gap-3">
      {items.map((item) => (
        <div key={item.name} className="group relative">
          <button
            type="button"
            onClick={() => onPick(item)}
            disabled={!item.usable || busy}
            title={item.usable ? item.name : "本期只能用图片做素材"}
            className="block w-full overflow-hidden rounded-[10px] border border-black/[0.08] text-left transition-colors hover:border-[var(--color-primary)]/40 disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:border-black/[0.08]"
          >
            <Thumb
              absPath={thumbs[item.name] ?? null}
              kind={item.kind}
              className="h-24 w-full"
            />
            <span className="block truncate px-1.5 py-1 text-[11px] text-[var(--color-muted)]">
              {item.name}
            </span>
            <span className="block px-1.5 pb-1 text-[10px] text-[var(--color-faint)]">
              {formatBytes(item.bytes)}
              {item.usable ? "" : " · 仅归档"}
            </span>
          </button>
          <span className="absolute right-1 top-1 opacity-0 transition-opacity group-hover:opacity-100">
            <button
              type="button"
              onClick={() => onDelete(item)}
              disabled={busy}
              title="从库里删掉这个文件"
              className="flex h-6 w-6 items-center justify-center rounded-[6px] bg-black/55 text-white hover:bg-black/70 disabled:opacity-40"
            >
              <Trash2 size={12} />
            </button>
          </span>
        </div>
      ))}
    </div>
  );
}
