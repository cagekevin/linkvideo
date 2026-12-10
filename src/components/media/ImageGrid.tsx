import { useRef, useState } from "react";
import { Maximize2, X } from "lucide-react";
import { assetUrl, type Spec } from "../../api";
import { imageSrc } from "../../lib/media";
import { ImageAddButton } from "./ImageAddButton";
import { useViewer } from "./Viewer";

/**
 * 素材槽：缩略图 + 删除 + 编号 + 拖拽排序 + 公共「加图」块。
 * 只渲染 `Spec[]`；文件是否存在、格式、大小都来自 `inspect_assets` / `admit` 的结果。
 * 空槽与加图块同尺寸 —— 两种状态不各写一套视觉。
 */

export type ImageGridProps = {
  images: Spec[];
  onRemove: (index: number) => void;
  /** 点击槽位：把 `[img=n]` 插到光标处；不传就只是缩略图（预设编辑态没有光标）。 */
  onInsert?: (index: number) => void;
  /** 拖拽排序：from / to 都是从 0 数的槽位；不传就不给拖。 */
  onReorder?: (from: number, to: number) => void;
  onPick: () => void;
  disabled?: boolean;
};

function localPath(spec: Spec): string | null {
  return spec.source.type === "local" ? spec.source.path : null;
}

/** 槽位里那张图（或「远程图」占位）：两条渲染路径共用同一份。 */
function SlotBody({ path }: { path: string | null }) {
  return path ? (
    <img
      src={assetUrl(path) ?? ""}
      alt=""
      className="h-full w-full object-cover"
      draggable={false}
    />
  ) : (
    <span className="flex h-full w-full items-center justify-center text-[10px] text-[var(--color-faint)]">
      远程图
    </span>
  );
}

export function ImageGrid({
  images,
  onRemove,
  onInsert,
  onReorder,
  onPick,
  disabled = false,
}: ImageGridProps) {
  const viewer = useViewer();
  const [dragging, setDragging] = useState<number | null>(null);
  const dragIndex = useRef<number | null>(null);
  const draggable = Boolean(onReorder) && !disabled;

  return (
    <div className="flex flex-wrap items-start gap-2">
      {images.map((spec, index) => {
        const path = localPath(spec);
        const src = imageSrc(spec);
        return (
          <div
            key={`${index}-${path ?? "url"}`}
            draggable={draggable}
            onDragStart={(event) => {
              dragIndex.current = index;
              setDragging(index);
              // Chromium 需要 dataTransfer 才稳定地把这次手势当拖拽。
              event.dataTransfer.effectAllowed = "move";
              event.dataTransfer.setData("text/plain", String(index));
            }}
            onDragEnd={() => {
              dragIndex.current = null;
              setDragging(null);
            }}
            onDragOver={(event) => {
              if (!draggable) return;
              event.preventDefault();
              event.dataTransfer.dropEffect = "move";
            }}
            onDrop={(event) => {
              if (!draggable) return;
              event.preventDefault();
              const from = dragIndex.current;
              dragIndex.current = null;
              setDragging(null);
              if (from !== null) onReorder?.(from, index);
            }}
            title={draggable ? "拖动排序" : undefined}
            className={`group relative ${dragging === index ? "opacity-40" : ""}`}
          >
            {onInsert ? (
              <button
                type="button"
                onClick={() => onInsert(index)}
                title={`插入第 ${index + 1} 张的引用`}
                className="block h-16 w-16 overflow-hidden rounded-[var(--radius-control)] border border-[var(--color-line)] bg-[var(--color-subtle)] transition-colors hover:border-[var(--color-primary)]/50"
              >
                <SlotBody path={path} />
              </button>
            ) : (
              <div className="block h-16 w-16 overflow-hidden rounded-[var(--radius-control)] border border-[var(--color-line)] bg-[var(--color-subtle)]">
                <SlotBody path={path} />
              </div>
            )}
            <span className="pointer-events-none absolute bottom-1 left-1 rounded-[4px] bg-black/55 px-1 text-[10px] leading-[14px] text-white">
              {index + 1}
            </span>
            {src ? (
              <span
                role="button"
                tabIndex={0}
                title={`看第 ${index + 1} 张大图`}
                onClick={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  viewer.open({ src, kind: "image", absPath: path });
                }}
                onKeyDown={(event) => {
                  if (event.key !== "Enter" && event.key !== " ") return;
                  event.preventDefault();
                  event.stopPropagation();
                  viewer.open({ src, kind: "image", absPath: path });
                }}
                className="absolute bottom-1 right-1 z-10 flex h-5 w-5 cursor-pointer items-center justify-center rounded-[6px] bg-black/55 text-white opacity-0 transition-opacity group-hover:opacity-100"
              >
                <Maximize2 size={11} />
              </span>
            ) : null}
            <button
              type="button"
              disabled={disabled}
              onClick={() => onRemove(index)}
              title={`删除第 ${index + 1} 张`}
              className="absolute -right-0.5 -top-0.5 z-10 flex h-4 w-4 items-center justify-center rounded-full bg-black/55 text-white opacity-0 transition-opacity hover:bg-black/70 group-hover:opacity-100 disabled:opacity-40"
            >
              <X size={10} />
              <span className="sr-only">删除第 {index + 1} 张</span>
            </button>
          </div>
        );
      })}

      <ImageAddButton onPick={onPick} disabled={disabled} />
    </div>
  );
}
