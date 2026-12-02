import type { HTMLAttributes } from "react";

/**
 * 唯一卡片容器：任务卡、待发行、素材卡、预设卡、设置区块。
 * 圆角 / 边框 / 阴影只在这里定义，`state` 表达选中与编辑态（plan §6.6）。
 */

export type CardState = "normal" | "selected" | "editing";

export type CardProps = HTMLAttributes<HTMLDivElement> & {
  state?: CardState;
  /** 设置页那种「按行分隔」的区块。 */
  divided?: boolean;
};

const STATES: Record<CardState, string> = {
  normal: "border-black/[0.07] bg-[var(--color-surface)]",
  selected: "border-[var(--color-primary)]/45 bg-[var(--color-primary)]/[0.04]",
  editing: "border-[var(--color-primary)]/60 bg-white",
};

export function Card({
  state = "normal",
  divided = false,
  className = "",
  children,
  ...rest
}: CardProps) {
  return (
    <div
      className={`rounded-[var(--radius-card)] border shadow-[0_1px_3px_rgba(0,0,0,0.04)] ${
        STATES[state]
      } ${divided ? "divide-y divide-black/[0.06]" : ""} ${className}`}
      {...rest}
    >
      {children}
    </div>
  );
}
