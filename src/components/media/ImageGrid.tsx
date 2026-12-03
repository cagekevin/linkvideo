import { convertFileSrc } from "@tauri-apps/api/core";
import { ImagePlus, X } from "lucide-react";
import type { Spec } from "../../api";
import { Button } from "../ui/Button";

/**
 * 素材槽：缩略图 + 删除 + 右上角角标 + 「+」入口。
 * 只渲染 `Spec[]`；文件是否存在、格式、大小都来自 `inspect_assets` / `admit` 的结果。
 */

export type ImageGridProps = {
  images: Spec[];
  onRemove: (index: number) => void;
  /** 点击槽位：把 `[img=n]` 插到光标处。 */
  onInsert: (index: number) => void;
  onPick: () => void;
  disabled?: boolean;
};

function localPath(spec: Spec): string | null {
  return spec.source.type === "local" ? spec.source.path : null;
}

export function ImageGrid({ images, onRemove, onInsert, onPick, disabled = false }: ImageGridProps) {
  return (
    <div className="flex flex-wrap items-start gap-2">
      {images.map((spec, index) => {
        const path = localPath(spec);
        return (
          <div key={`${index}-${path ?? "url"}`} className="group relative">
            <button
              type="button"
              onClick={() => onInsert(index)}
              title={`插入第 ${index + 1} 张的引用`}
              className="block h-16 w-16 overflow-hidden rounded-[10px] border border-black/[0.08] bg-[var(--color-subtle)]"
            >
              {path ? (
                <img
                  src={convertFileSrc(path)}
                  alt=""
                  className="h-full w-full object-cover"
                  draggable={false}
                />
              ) : (
                <span className="flex h-full w-full items-center justify-center text-[10px] text-[var(--color-faint)]">
                  远程图
                </span>
              )}
            </button>
            <span className="pointer-events-none absolute bottom-0.5 left-0.5 rounded bg-black/55 px-1 text-[10px] leading-[14px] text-white">
              {index + 1}
            </span>
            <span className="absolute right-0.5 top-0.5 opacity-0 transition-opacity group-hover:opacity-100">
              <Button
                variant="icon"
                size="sm"
                disabled={disabled}
                onClick={() => onRemove(index)}
                icon={<X size={12} />}
                className="h-5 w-5 bg-black/55 text-white hover:bg-black/70 hover:text-white"
              >
                删除第 {index + 1} 张
              </Button>
            </span>
          </div>
        );
      })}

      <button
        type="button"
        onClick={onPick}
        disabled={disabled}
        className="flex h-16 w-16 flex-col items-center justify-center gap-0.5 rounded-[10px] border border-dashed border-black/[0.15] text-[10px] text-[var(--color-faint)] transition-colors hover:border-[var(--color-primary)]/50 hover:text-[var(--color-primary)] disabled:opacity-40"
      >
        <ImagePlus size={16} />
        加图
      </button>
    </div>
  );
}
