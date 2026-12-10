import { useState } from "react";
import { Film } from "lucide-react";
import { assetUrl } from "../../api/files";
import type { FileView, Spec } from "../../api";
import { imageSrc } from "../../lib/media";
import { justPulled, startSpecPull } from "../../lib/refPull";
import { useViewer } from "./Viewer";

/**
 * 任务中心 / 待发卡片共用的媒体区：左上角垫图竖排 + 下方产物缩略图。
 *
 * 垫图：看板全部竖排（每张 56px）；待发固定行高，`compact` 只画第一张，其余折成 `+N`。
 * 产物：有产物才出现；文件在就放 `<video preload="metadata">` 首帧，文件丢了给占位。
 * 还没生成（含待发）什么都不显示 —— 不拿占位冒充产物。
 */

export function CardRefs({
  images,
  compact = false,
  prompt,
}: {
  images: Spec[];
  compact?: boolean;
  /** 有提示词时，大图工具栏多一个「复制提示词」。 */
  prompt?: string;
}) {
  const viewer = useViewer();
  const [broken, setBroken] = useState<Record<number, boolean>>({});
  const shown = compact ? images.slice(0, 1) : images;
  if (shown.length === 0) return null;
  const hidden = images.length - shown.length;
  const box =
    "relative block h-14 w-14 shrink-0 overflow-hidden rounded-[6px] border border-[var(--color-line)] bg-[var(--color-subtle)]";

  return (
    <div className="flex flex-none flex-col gap-1.5">
      {shown.map((spec, index) => {
        const src = imageSrc(spec);
        const label = `垫图 ${index + 1}`;
        return (
          <button
            key={`${index}-${spec.source.type}`}
            type="button"
            title={src ? `${label}（点击看大图，拖到编辑区可复用）` : label}
            onPointerDown={(event) => startSpecPull(event, spec)}
            onClick={() => {
              if (justPulled() || !src) return;
              viewer.open({
                src,
                kind: "image",
                prompt,
                absPath: spec.source.type === "local" ? spec.source.path : null,
              });
            }}
            className={box}
          >
            {src && !broken[index] ? (
              <img
                src={src}
                alt=""
                draggable={false}
                onError={() => setBroken((previous) => ({ ...previous, [index]: true }))}
                className="h-full w-full object-cover"
              />
            ) : (
              <span className="flex h-full w-full items-center justify-center text-[10px] text-[var(--color-faint)]">
                无图
              </span>
            )}
            {compact && hidden > 0 && index === shown.length - 1 ? (
              <span className="absolute bottom-0 right-0 rounded-tl-[6px] bg-black/60 px-1 text-[11px] leading-[14px] text-white">
                +{hidden}
              </span>
            ) : null}
          </button>
        );
      })}
    </div>
  );
}

export function ResultThumb({
  files,
  onPlay,
}: {
  /** 产物列表；空 = 还没生成，不渲染。 */
  files: FileView[];
  onPlay?: () => void;
}) {
  if (files.length === 0) return null;

  const present = files.find((file) => file.present && file.absPath);
  const src = present?.absPath ? assetUrl(present.absPath) : null;
  const box =
    "h-[72px] w-full overflow-hidden rounded-[8px] border border-[var(--color-line)] bg-[var(--color-subtle)]";

  if (!src) {
    return (
      <div
        className={`${box} flex items-center justify-center gap-1.5 text-[11px] text-[var(--color-faint)]`}
        title="视频文件不在"
      >
        <Film size={14} />
        视频缺失
      </div>
    );
  }

  const content = (
    <video
      src={src}
      preload="metadata"
      muted
      playsInline
      className="pointer-events-none h-full w-full object-cover"
    />
  );

  return onPlay ? (
    <button
      type="button"
      onClick={onPlay}
      className={`${box} cursor-pointer hover:border-[var(--color-primary)]/40`}
      aria-label="播放视频"
    >
      {content}
    </button>
  ) : (
    <div className={box}>{content}</div>
  );
}
