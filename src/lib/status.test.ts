import { describe, expect, it } from "vitest";
import { stageOf, toneOf } from "./status";

describe("stageOf", () => {
  it("11 个 wire 只落进四个阶段", () => {
    expect(stageOf("draft")).toBe("draft");
    expect(stageOf("pending")).toBe("queued");
    expect(stageOf("submitting")).toBe("running");
    expect(stageOf("running")).toBe("running");
    expect(stageOf("timeout")).toBe("running");
    expect(stageOf("unresolved")).toBe("finished");
    expect(stageOf("download_failed")).toBe("finished");
    expect(stageOf("done")).toBe("finished");
    expect(stageOf("no_artifact")).toBe("finished");
    expect(stageOf("failed")).toBe("finished");
    expect(stageOf("expired")).toBe("finished");
  });
});

describe("toneOf", () => {
  it("未知状态落到 neutral，不猜语义", () => {
    expect(toneOf("surprise")).toBe("neutral");
    expect(toneOf("done")).toBe("success");
    expect(toneOf("timeout")).toBe("warn");
  });
});
