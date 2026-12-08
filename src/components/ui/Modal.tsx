import { useEffect, type ReactNode } from "react";
import { X } from "lucide-react";
import { Button } from "./Button";

/**
 * 唯一弹层：overlay、居中、Esc 关闭、点遮罩关闭都由这里负责。
 * 页面里不许再出现 `fixed inset-0`（plan §6.6）。
 */

/**
 * 弹层尺寸：`default` 是确认/小表单；`panel` 是全屏级工作面板。
 *
 * `panel` 只有一个尺寸，素材库、预设、以后任何工作面板都用它 ——
 * 各处各写一个数字就会出现 840/880 这种拍脑袋差异。
 */
export type ModalSize = "default" | "panel";

export type ModalProps = {
  open: boolean;
  title: string;
  description?: string;
  children?: ReactNode;
  footer?: ReactNode;
  /** 确认类弹窗不许点遮罩误关。 */
  dismissible?: boolean;
  onClose: () => void;
  /** `default` 时的宽度；`panel` 忽略它。 */
  width?: number;
  size?: ModalSize;
};

export function Modal({
  open,
  title,
  description,
  children,
  footer,
  dismissible = true,
  onClose,
  width = 420,
  size = "default",
}: ModalProps) {
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && dismissible) onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, dismissible, onClose]);

  if (!open) return null;

  const panel = size === "panel";

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/30 p-4 backdrop-blur-[2px]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && dismissible) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className={
          panel
            ? "flex min-h-[75vh] min-w-[75vw] max-h-[calc(100vh-64px)] w-[min(1040px,calc(100vw-64px))] flex-col overflow-hidden rounded-[14px] bg-[var(--color-surface)] shadow-[0_18px_50px_rgba(0,0,0,0.22)]"
            : "w-full overflow-hidden rounded-[14px] bg-[var(--color-surface)] shadow-[0_18px_50px_rgba(0,0,0,0.22)]"
        }
        style={panel ? undefined : { maxWidth: width }}
      >
        <div className="flex items-start gap-3 px-4 pt-3.5 pb-2">
          <div className="min-w-0 flex-1">
            <h2 className="text-[13.5px] font-semibold text-[var(--color-ink)]">{title}</h2>
            {description ? (
              <p className="mt-1 text-[12px] leading-[18px] text-[var(--color-muted)]">
                {description}
              </p>
            ) : null}
          </div>
          {dismissible ? (
            <Button variant="icon" size="sm" onClick={onClose} icon={<X size={14} />}>
              关闭
            </Button>
          ) : null}
        </div>
        {children ? (
          <div className={panel ? "min-h-0 flex-1 overflow-y-auto px-4 pb-3" : "px-4 pb-3"}>
            {children}
          </div>
        ) : null}
        {footer ? (
          <div className="flex justify-end gap-2 border-t border-black/[0.06] bg-[var(--color-subtle)] px-4 py-2.5">
            {footer}
          </div>
        ) : null}
      </div>
    </div>
  );
}

/** 确认框底栏：取消在左、确认在右，危险动作用 `danger`。 */
export function ConfirmFooter({
  confirmLabel = "确定",
  danger = false,
  disabled = false,
  onCancel,
  onConfirm,
}: {
  confirmLabel?: string;
  danger?: boolean;
  disabled?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  return (
    <>
      <Button variant="ghost" onClick={onCancel}>
        取消
      </Button>
      <Button
        variant={danger ? "danger-solid" : "primary"}
        disabled={disabled}
        onClick={onConfirm}
      >
        {confirmLabel}
      </Button>
    </>
  );
}
