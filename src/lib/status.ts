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

/** 任务中心分组：在跑 / 排队 / 已结束 / 待发。页面只读这一个函数，不写 `status ===`。 */
export type TaskStage = "draft" | "running" | "queued" | "finished";

export function stageOf(status: string): TaskStage {
  switch (status) {
    case "draft":
      return "draft";
    case "pending":
      return "queued";
    case "submitting":
    case "running":
    case "timeout":
      return "running";
    default:
      // 与 `view::counts` 同口径：finished = total - running - queued，含 unresolved / download_failed。
      return "finished";
  }
}

/** 暂停原因 → 一句话；横幅与设置页共用这一份文案。 */
export function pauseText(reason: PauseReason): string {
  if (reason.type === "user_requested") return "已手动暂停";
  if (reason.type === "auth_failed") return `认证失败：${reason.problem.message}`;
  return `写盘失败：${reason.problem.message}`;
}

/** tone → 圆点 / 文字颜色。只有 `StatusBadge` 与 `toneOf` 的消费者用它。 */
export const TONE_CLASS: Record<StatusTone, { dot: string; text: string }> = {
  neutral: { dot: "bg-[#8e8e93]", text: "text-[#6e6e73]" },
  info: { dot: "bg-[#007aff]", text: "text-[#007aff]" },
  running: { dot: "bg-[#34c759]", text: "text-[#1d8f3d]" },
  warn: { dot: "bg-[#ff9f0a]", text: "text-[#a35a00]" },
  danger: { dot: "bg-[#ff3b30]", text: "text-[#c4271d]" },
  success: { dot: "bg-[#34c759]", text: "text-[#1d8f3d]" },
};
