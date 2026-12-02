import { describe, expect, it } from "vitest";
import { formatBytes, formatElapsed } from "./format";
import { toneOf } from "./status";

describe("formatBytes", () => {
  it("小于 1 KB 用字节", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1023)).toBe("1023 B");
  });

  it("1024 进制保留一位小数", () => {
    expect(formatBytes(1024)).toBe("1.0 KB");
    expect(formatBytes(1024 * 1024 * 1.5)).toBe("1.5 MB");
  });

  it("非法值不抛错", () => {
    expect(formatBytes(Number.NaN)).toBe("—");
    expect(formatBytes(-1)).toBe("—");
  });
});

describe("formatElapsed", () => {
  it("分秒与时分秒", () => {
    expect(formatElapsed(65)).toBe("1:05");
    expect(formatElapsed(3725)).toBe("1:02:05");
  });

  it("负数返回占位符", () => {
    expect(formatElapsed(-3)).toBe("—");
  });
});

describe("toneOf", () => {
  it("已知状态各归其位", () => {
    expect(toneOf("running")).toBe("running");
    expect(toneOf("done")).toBe("success");
    expect(toneOf("failed")).toBe("danger");
    expect(toneOf("timeout")).toBe("warn");
  });

  it("未知状态回落到 neutral，不猜语义", () => {
    expect(toneOf("something_new")).toBe("neutral");
  });
});
