import type { ReactNode } from "react";

/**
 * 表单一行：label + 控件 + 提示 / 错误。编辑区与设置页共用，字号与间距只在这里定。
 */

export type FieldProps = {
  label: string;
  hint?: string;
  /** 错误优先于 hint；内容来自后端 `Problem.message`。 */
  error?: string;
  htmlFor?: string;
  /** label 右侧的附加信息（如单价）。 */
  trailing?: ReactNode;
  /** 宽度由外层布局给（编辑区参数行用 flex basis 分配）。 */
  className?: string;
  children: ReactNode;
};

export function Field({ label, hint, error, htmlFor, trailing, className = "", children }: FieldProps) {
  return (
    <div className={`flex min-w-0 flex-col gap-1 ${className}`}>
      <div className="flex items-baseline justify-between gap-2">
        <label
          htmlFor={htmlFor}
          className="text-label font-medium text-[var(--color-muted)]"
        >
          {label}
        </label>
        {trailing}
      </div>
      {children}
      {error ? (
        <p className="text-caption text-[var(--color-danger)]">{error}</p>
      ) : hint ? (
        <p className="text-caption text-[var(--color-faint)]">{hint}</p>
      ) : null}
    </div>
  );
}

/**
 * 控件（input / select / textarea）的唯一外观：8px 圆角、一条 focus 环。
 * 高度由 `py-1.5` + `leading-[20px]` 决定（单行 = 34px），文本域靠 rows / min-h 长高。
 */
export const CONTROL_CLASS =
  "w-full min-w-0 rounded-[var(--radius-control)] border border-[var(--color-line-strong)] " +
  "bg-white px-2 py-1.5 text-body leading-[20px] text-[var(--color-ink)] " +
  "placeholder:text-[var(--color-faint)] transition-colors " +
  "focus:border-[var(--color-primary)] focus:outline-none focus:ring-2 " +
  "focus:ring-[var(--color-primary)]/15 focus-visible:outline-none " +
  "disabled:bg-[var(--color-subtle)] disabled:opacity-60";
