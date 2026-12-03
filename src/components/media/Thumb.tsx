import { useState } from "react";
import { FileQuestion, ImageOff, Video } from "lucide-react";
import { assetUrl, type LibraryKind } from "../../api";

/**
 * 库条目 / 预设素材的缩略图：有图就显示，解不出来给占位。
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

  return (
    <div className={box}>
      <img
        src={url}
        alt=""
        draggable={false}
        className="h-full w-full object-cover"
        onError={() => setBroken(true)}
      />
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
