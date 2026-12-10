/**
 * 状态到视觉的唯一一张表。文字一律用后端给的 `statusLabel`，这里只决定颜色与圆点。
 * 页面里不许出现 `status === 'done' ? ... : ...` 这类判断（plan §6.6）。
 */

import type { PauseReason } from "../api";

export type StatusTone =
  | "neutral"
  | "info"
  | "running"
  | "warn"
  | "danger"
  | "success";

/** 后端 wire 状态名 → tone。未知状态落到 neutral，不猜语义。 */
const TONES: Record<string, StatusTone> = {
  draft: "neutral",
  pending: "neutral",
  submitting: "info",
  running: "running",
  timeout: "warn",
  unresolved: "warn",
  download_failed: "warn",
  done: "success",
  no_artifact: "danger",
  failed: "danger",
  expired: "danger",
};

export function toneOf(status: string): StatusTone {
  return TONES[status] ?? "neutral";
}

/** 暂停原因 → 一句话；横幅与设置页共用这一份文案。 */
export function pauseText(reason: PauseReason): string {
  if (reason.type === "user_requested") return "已手动暂停";
  if (reason.type === "auth_failed") return `认证失败：${reason.problem.message}`;
  return `写盘失败：${reason.problem.message}`;
}

/** tone → 圆点 / 文字颜色。只有 `StatusBadge` 与 `toneOf` 的消费者用它。 */
export const TONE_CLASS: Record<StatusTone, { dot: string; text: string }> = {
  neutral: { dot: "bg-[var(--color-faint)]", text: "text-[var(--color-muted)]" },
  info: { dot: "bg-[var(--color-primary)]", text: "text-[var(--color-primary)]" },
  // 运行 = lovart 的 --run 蓝；成功才是 --ok 绿。
  running: { dot: "bg-[var(--color-primary)]", text: "text-[var(--color-primary)]" },
  warn: { dot: "bg-[var(--color-warning)]", text: "text-[var(--color-warning)]" },
  danger: { dot: "bg-[var(--color-danger)]", text: "text-[var(--color-danger)]" },
  success: { dot: "bg-[var(--color-success)]", text: "text-[var(--color-success)]" },
};
