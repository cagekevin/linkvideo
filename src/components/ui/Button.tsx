import type { ButtonHTMLAttributes, ReactNode } from "react";

/**
 * 全应用唯一的按钮。主色、圆角、hover / active / disabled / focus 只在这里写一次。
 * 页面里出现 `bg-[#007AFF] rounded-xl` 就是又长出一个变体（plan §6.6）。
 */

export type ButtonVariant =
  | "primary"
  | "secondary"
  | "ghost"
  | "danger"
  | "danger-solid"
  | "icon";
export type ButtonSize = "sm" | "md";

export type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: ButtonVariant;
  size?: ButtonSize;
  /** 图标按钮或「图标 + 文字」时的左图标。 */
  icon?: ReactNode;
  /** 撑满容器（编辑区底栏、确认框）。 */
  block?: boolean;
};

const BASE =
  "inline-flex items-center justify-center gap-1.5 font-medium transition-colors select-none " +
  "disabled:pointer-events-none disabled:opacity-40";

const SIZES: Record<ButtonSize, string> = {
  sm: "h-7 px-2.5 text-[12px] rounded-[8px]",
  md: "h-8 px-3.5 text-[13px] rounded-[10px]",
};

const VARIANTS: Record<ButtonVariant, string> = {
  primary:
    "bg-[var(--color-primary)] text-white hover:bg-[var(--color-primary-hover)] active:brightness-95",
  secondary:
    "bg-[var(--color-subtle)] text-[var(--color-ink)] hover:bg-[var(--color-hover)] active:brightness-95",
  ghost:
    "bg-transparent text-[var(--color-ink)] hover:bg-black/[0.05] active:bg-black/[0.08]",
  danger:
    "bg-transparent text-[var(--color-danger)] hover:bg-[var(--color-danger-soft)] active:brightness-95",
  "danger-solid": "bg-[var(--color-danger)] text-white hover:brightness-95 active:brightness-90",
  icon: "bg-transparent text-[var(--color-muted)] hover:bg-black/[0.05] hover:text-[var(--color-ink)] active:bg-black/[0.08]",
};

const ICON_SIZES: Record<ButtonSize, string> = {
  sm: "h-7 w-7 rounded-[8px]",
  md: "h-8 w-8 rounded-[10px]",
};

export function Button({
  variant = "secondary",
  size = "md",
  icon,
  block = false,
  className = "",
  children,
  type = "button",
  ...rest
}: ButtonProps) {
  const shape = variant === "icon" ? ICON_SIZES[size] : SIZES[size];
  const layout = block ? "w-full" : "";
  return (
    <button
      type={type}
      className={`${BASE} ${shape} ${VARIANTS[variant]} ${layout} ${className}`}
      {...rest}
    >
      {icon}
      {variant === "icon" ? <span className="sr-only">{children}</span> : children}
    </button>
  );
}
