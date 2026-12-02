import type { ReactNode } from "react";

/**
 * 表单一行：label + 控件 + 提示 / 错误。编辑区与设置页共用，间距与字号只在这里定。
 */

export type FieldProps = {
  label: string;
  hint?: string;
  /** 错误优先于 hint；内容来自后端 `Problem.message`。 */
  error?: string;
  htmlFor?: string;
  /** label 右侧的附加信息（如单价）。 */
  trailing?: ReactNode;
  children: ReactNode;
};

export function Field({ label, hint, error, htmlFor, trailing, children }: FieldProps) {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-baseline justify-between gap-2">
        <label
          htmlFor={htmlFor}
          className="text-[11.5px] font-medium tracking-wide text-[var(--color-faint)]"
        >
          {label}
        </label>
        {trailing}
      </div>
      {children}
      {error ? (
        <p className="text-[11.5px] leading-[16px] text-[var(--color-danger)]">{error}</p>
      ) : hint ? (
        <p className="text-[11.5px] leading-[16px] text-[var(--color-faint)]">{hint}</p>
      ) : null}
    </div>
  );
}

/** 输入框 / 文本域 / 下拉共用的外观，避免每个控件各写一套边框。 */
export const CONTROL_CLASS =
  "w-full rounded-[var(--radius-control)] border border-black/[0.1] bg-white px-2.5 py-1.5 " +
  "text-[13px] text-[var(--color-ink)] placeholder:text-[var(--color-faint)] " +
  "focus:border-[var(--color-primary)]/60 focus:outline-none disabled:bg-[#f5f5f7] disabled:opacity-60";
