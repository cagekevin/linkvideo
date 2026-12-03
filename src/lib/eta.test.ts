import { describe, expect, it } from "vitest";
import type { TaskView } from "../api";
import { estimateRemaining } from "./eta";

/** 只填 eta 用得到的字段；其余字段对估算无意义。 */
function task(status: string, submittedAt: number | null, stateSinceWall = 0): TaskView {
  return {
    viewVersion: 1,
    id: `${status}-${submittedAt}-${stateSinceWall}`,
    batchId: null,
    status,
    statusLabel: status,
    // eta 不读分组；给个合法值，映射本身由 Rust 的 11 行表负责。
    stage: "running",
    prompt: "",
    model: "SEED_MINI",
    modelName: "Seedance",
    resolution: "720P",
    ratio: null,
    duration: 5,
    voice: false,
    images: [],
    files: [],
    filesMissing: false,
    lost: false,
    unitCost: null,
    spent: 0,
    error: null,
    attemptCount: 0,
    downloadAttempts: 0,
    timeoutCount: 0,
    createdAt: 0,
    submittedAt,
    stateSinceWall,
    actions: {
      canEdit: false,
      canDelete: true,
      canLoadIntoEditor: false,
      canPlay: false,
      canOpenFolder: false,
      canSaveToLibrary: false,
      canDownload: false,
      canRetry: false,
      canMarkLost: false,
    },
  };
}

function doneAfter(seconds: number): TaskView {
  return task("done", 1_000, 1_000 + seconds * 1000);
}

describe("estimateRemaining", () => {
  it("没有剩余条数时不显示", () => {
    expect(estimateRemaining([doneAfter(60)], 2, 0)).toBeNull();
  });

  it("超时也算剩余：服务端还在跑", () => {
    const estimate = estimateRemaining([task("timeout", 0, 0)], 2, 0);
    expect(estimate).toEqual({ seconds: 150, basis: "default" });
  });

  it("已完成 0 条用默认 5 分钟", () => {
    expect(estimateRemaining([task("running", 0, 0)], 1, 0)).toEqual({
      seconds: 300,
      basis: "default",
    });
  });

  it("已完成 1–4 条仍用默认值", () => {
    const tasks = [
      task("running", 0, 0),
      doneAfter(600),
      doneAfter(600),
      doneAfter(600),
      doneAfter(600),
    ];
    expect(estimateRemaining(tasks, 2, 0)).toEqual({ seconds: 150, basis: "default" });
  });

  it("已完成 ≥5 条取中位数", () => {
    const tasks = [
      task("running", 0, 0),
      doneAfter(60),
      doneAfter(120),
      doneAfter(180),
      doneAfter(240),
      doneAfter(1_000),
    ];
    expect(estimateRemaining(tasks, 2, 0)).toEqual({ seconds: 90, basis: "median" });
  });

  it("缺 submittedAt 的样本被跳过", () => {
    const tasks = [
      task("running", 0, 0),
      doneAfter(600),
      doneAfter(600),
      doneAfter(600),
      doneAfter(600),
      task("done", null, 5_000),
    ];
    expect(estimateRemaining(tasks, 1, 0)).toEqual({ seconds: 300, basis: "default" });
  });

  it("并发数为 0 时按 1 算，不产生无限大", () => {
    expect(estimateRemaining([task("running", 0, 0)], 0, 0)).toEqual({
      seconds: 300,
      basis: "default",
    });
  });
});
