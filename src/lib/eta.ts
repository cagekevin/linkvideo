/**
 * 预计剩余（PRD §还要多久）。纯函数：给定任务列表、并发数与当前时间，算出还要多久。
 *
 * 口径：剩余条数 = 排队 + 提交中 + 生成中 + 超时；已完成 0 条算不出；1–4 条按 5 分钟；
 * ≥5 条取 `stateSinceWall - submittedAt` 的中位数。
 */

import type { TaskView } from "../api";

/** 已完成条数不足时用的单条估算。 */
const DEFAULT_SECONDS = 5 * 60;
/** 少于这么多已完成，样本不够，用默认值。 */
const MIN_SAMPLES = 5;

const REMAINING = new Set(["pending", "submitting", "running", "timeout"]);

export type Estimate = { seconds: number; basis: "median" | "default" };

/** 单条耗时样本：从提交到进入当前状态；缺 `submittedAt` 的跳过。 */
function sampleSeconds(task: TaskView): number | null {
  if (task.submittedAt == null) return null;
  const seconds = (task.stateSinceWall - task.submittedAt) / 1000;
  return seconds > 0 ? seconds : null;
}

function median(values: number[]): number {
  const sorted = [...values].sort((left, right) => left - right);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1
    ? sorted[middle]
    : (sorted[middle - 1] + sorted[middle]) / 2;
}

export function estimateRemaining(
  tasks: TaskView[],
  concurrency: number,
  now: number,
): Estimate | null {
  void now;
  const remaining = tasks.filter((task) => REMAINING.has(task.status)).length;
  if (remaining === 0) return null;

  const samples = tasks
    .filter((task) => task.status === "done")
    .map(sampleSeconds)
    .filter((value): value is number => value != null);

  const basis: Estimate["basis"] =
    samples.length >= MIN_SAMPLES ? "median" : "default";
  const perTask = basis === "median" ? median(samples) : DEFAULT_SECONDS;
  const slots = concurrency > 0 ? concurrency : 1;

  return { seconds: Math.round((remaining / slots) * perTask), basis };
}
