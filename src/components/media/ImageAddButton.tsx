import { ImagePlus } from "lucide-react";

/**
 * 加图图标：编辑区与预设编辑态共用的唯一一块。
 *
 * 点它走文件框；粘贴用 ⌘V 快捷键，拖进所在面板走 `useImageIntake` 的落点判定。
 * 这里只发意图，不读文件、不判断格式 —— 三条路最后都汇到 `onSpecs`。
 */

export type ImageAddButtonProps = {
  onPick: () => void;
  disabled?: boolean;
  className?: string;
};

export function ImageAddButton({ onPick, disabled = false, className = "" }: ImageAddButtonProps) {
  return (
    <button
      type="button"
      onClick={onPick}
      disabled={disabled}
      title="加图：选文件 / ⌘V 粘贴 / 拖进面板"
      className={`flex h-16 w-16 shrink-0 flex-col items-center justify-center gap-0.5 rounded-[var(--radius-control)] border border-dashed border-[var(--color-line-strong)] text-caption text-[var(--color-faint)] transition-colors hover:border-[var(--color-primary)]/50 hover:bg-[var(--color-primary-soft)] hover:text-[var(--color-primary)] disabled:opacity-40 ${className}`}
    >
      <ImagePlus size={16} />
      加图
    </button>
  );
}
