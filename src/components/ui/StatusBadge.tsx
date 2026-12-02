import { TONE_CLASS, type StatusTone } from "../../lib/status";

/**
 * 状态徽章：圆点 + 文字。文字来自后端 `statusLabel`，颜色来自 `toneOf`。
 * 离线条、模型「已启用」这类状态感也用同一个组件，不再各写一套圆点。
 */

export type StatusBadgeProps = {
  tone: StatusTone;
  label: string;
  /** `dot` 是默认胶囊；`plain` 只有文字 + 圆点，用于紧凑位置。 */
  variant?: "dot" | "plain";
};

export function StatusBadge({ tone, label, variant = "dot" }: StatusBadgeProps) {
  const { dot, text } = TONE_CLASS[tone];
  if (variant === "plain") {
    return (
      <span className={`inline-flex items-center gap-1.5 text-[12px] ${text}`}>
        <span className={`h-1.5 w-1.5 rounded-full ${dot}`} />
        {label}
      </span>
    );
  }
  return (
    <span
      className={`inline-flex items-center gap-1.5 rounded-full bg-black/[0.04] px-2 py-0.5 text-[11.5px] ${text}`}
    >
      <span className={`h-1.5 w-1.5 rounded-full ${dot}`} />
      {label}
    </span>
  );
}
