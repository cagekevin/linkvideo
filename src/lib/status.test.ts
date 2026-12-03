import { describe, expect, it } from "vitest";
import { toneOf } from "./status";

describe("toneOf", () => {
  it("未知状态落到 neutral，不猜语义", () => {
    expect(toneOf("surprise")).toBe("neutral");
    expect(toneOf("done")).toBe("success");
    expect(toneOf("timeout")).toBe("warn");
  });
});
