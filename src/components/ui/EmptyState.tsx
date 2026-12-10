import type { ReactNode } from "react";

/**
 * 空态 / 错误态 / 加载态的唯一形状：标题 + 说明 + 可选动作。
 * 文案由调用方给（后端 `Problem.message` 或 PRD 文案），组件不判断业务。
 */

export type EmptyStateProps = {
  icon?: ReactNode;
  title: string;
  description?: string;
  /** 说明下面的结构化内容：例如目录失败的三条原因。 */
  children?: ReactNode;
  action?: ReactNode;
  /** `error` 只换图标与标题色，不改变布局。 */
  tone?: "neutral" | "error";
};

export function EmptyState({
  icon,
  title,
  description,
  children,
  action,
  tone = "neutral",
}: EmptyStateProps) {
  return (
    <div className="flex h-full flex-col items-center justify-center px-6 py-10 text-center">
      {icon ? (
        <div
          className={`mb-3 flex h-10 w-10 items-center justify-center rounded-[12px] ${
            tone === "error" ? "bg-[var(--color-danger-soft)] text-[var(--color-danger)]" : "bg-black/[0.04] text-[var(--color-faint)]"
          }`}
        >
          {icon}
        </div>
      ) : null}
      <p className="text-[13px] font-medium text-[var(--color-ink)]">{title}</p>
      {description ? (
        <p className="mt-1 max-w-[36ch] text-[12px] leading-[18px] text-[var(--color-muted)]">
          {description}
        </p>
      ) : null}
      {children ? <div className="mt-2 text-left">{children}</div> : null}
      {action ? <div className="mt-4 flex items-center gap-2">{action}</div> : null}
    </div>
  );
}
