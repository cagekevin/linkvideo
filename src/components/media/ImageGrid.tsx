import { ImagePlus, X } from "lucide-react";
import { assetUrl, type Spec } from "../../api";
import { Button } from "../ui/Button";

/**
 * 素材槽：缩略图 + 删除 + 右上角角标 + 「+」入口。
 * 只渲染 `Spec[]`；文件是否存在、格式、大小都来自 `inspect_assets` / `admit` 的结果。
 * 空槽与加图块同尺寸 —— 两种状态不各写一套视觉。
 */

export type ImageGridProps = {
  images: Spec[];
  onRemove: (index: number) => void;
  /** 点击槽位：把 `[img=n]` 插到光标处；不传就只是缩略图（预设编辑态没有光标）。 */
  onInsert?: (index: number) => void;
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

export function ImageGrid({ images, onRemove, onInsert, onPick, disabled = false }: ImageGridProps) {
  return (
    <div className="flex flex-wrap items-start gap-2">
      {images.map((spec, index) => {
        const path = localPath(spec);
        return (
          <div key={`${index}-${path ?? "url"}`} className="group relative">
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
            <span className="absolute right-1 top-1 opacity-0 transition-opacity group-hover:opacity-100">
              <Button
                variant="icon"
                size="sm"
                disabled={disabled}
                onClick={() => onRemove(index)}
                icon={<X size={12} />}
                className="h-5 w-5 rounded-full bg-black/55 text-white hover:bg-black/70 hover:text-white"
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
        className="flex h-16 w-16 flex-col items-center justify-center gap-0.5 rounded-[var(--radius-control)] border border-dashed border-[var(--color-line-strong)] text-caption text-[var(--color-faint)] transition-colors hover:border-[var(--color-primary)]/50 hover:bg-[var(--color-primary-soft)] hover:text-[var(--color-primary)] disabled:opacity-40"
      >
        <ImagePlus size={16} />
        加图
      </button>
    </div>
  );
}
