import { useState } from "react";
import { FileQuestion, ImageOff, Maximize2, Video } from "lucide-react";
import { assetUrl, type LibraryKind, type Spec } from "../../api";
import { justPulled, startSpecPull } from "../../lib/refPull";
import { useViewer } from "./Viewer";

/**
 * 库条目 / 预设素材的缩略图：有图就显示，解不出来给占位；右下角可点看大图。
 *
 * 为什么单独一个组件：破图占位要在三处一致（库网格、预设卡、预设编辑态），
 * 各写一遍就会出现三种「裂图」。
 */

export type ThumbProps = {
  /** 绝对路径；null = 没生成缩略图（视频 / 坏图 / 超大）。 */
  absPath: string | null;
  kind: LibraryKind;
  className?: string;
};

export function Thumb({ absPath, kind, className = "" }: ThumbProps) {
  const viewer = useViewer();
  const [broken, setBroken] = useState(false);
  const url = absPath ? assetUrl(absPath) : null;
  const box = `flex items-center justify-center overflow-hidden bg-[var(--color-subtle)] ${className}`;

  if (!url || broken) {
    return (
      <div className={box} title={placeholderLabel(kind)}>
        {placeholderIcon(kind)}
      </div>
    );
  }

  const zoom = (event: { preventDefault: () => void; stopPropagation: () => void }) => {
    if (justPulled()) return;
    event.preventDefault();
    event.stopPropagation();
    viewer.open({ src: url, kind: "image", absPath });
  };

  const spec: Spec | null =
    kind === "image" && absPath
      ? { source: { type: "local", path: absPath }, kind: "image", sizeAtAdmit: null }
      : null;

  return (
    <div className={`group/thumb relative ${box}`}>
      <img
        src={url}
        alt=""
        draggable={false}
        className="h-full w-full object-cover"
        onError={() => setBroken(true)}
        onPointerDown={(event) => {
          if (spec) startSpecPull(event, spec);
        }}
      />
      <span
        role="button"
        tabIndex={0}
        title="看大图"
        onClick={zoom}
        onKeyDown={(event) => {
          if (event.key === "Enter" || event.key === " ") zoom(event);
        }}
        className="absolute bottom-1 right-1 flex h-6 w-6 cursor-pointer items-center justify-center rounded-[6px] bg-black/55 text-white opacity-0 transition-opacity group-hover/thumb:opacity-100"
      >
        <Maximize2 size={12} />
      </span>
    </div>
  );
}

// 这里按 `kind` 只决定占位图长什么样；「能不能用」由后端 `usable` 决定，不在这里判断。
function placeholderIcon(kind: LibraryKind) {
  const size = 18;
  switch (kind) {
    case "video":
      return <Video size={size} className="text-[var(--color-faint)]" />;
    case "image":
      return <ImageOff size={size} className="text-[var(--color-faint)]" />;
    default:
      return <FileQuestion size={size} className="text-[var(--color-faint)]" />;
  }
}

function placeholderLabel(kind: LibraryKind): string {
  switch (kind) {
    case "video":
      return "视频（本期不生成首帧）";
    case "audio":
      return "音频";
    case "image":
      return "图片读不出来";
    default:
      return "不认识的文件";
  }
}
