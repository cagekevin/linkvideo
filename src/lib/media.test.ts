import { describe, expect, it, vi } from "vitest";
import type { Spec } from "../api";

vi.mock("../api/files", () => ({
  assetUrl: (path: string | null) => (path ? `asset://${path}` : null),
}));

import { firstImageSrc } from "./media";

const local = (path: string): Spec => ({
  source: { type: "local", path },
  kind: "image",
  sizeAtAdmit: null,
});
const remote = (url: string): Spec => ({
  source: { type: "url", url },
  kind: "image",
  sizeAtAdmit: null,
});

describe("firstImageSrc", () => {
  it("本地图走 assetUrl，远程图原样返回", () => {
    expect(firstImageSrc([local("D:/a.png")])).toBe("asset://D:/a.png");
    expect(firstImageSrc([remote("https://x/b.png")])).toBe("https://x/b.png");
  });

  it("跳过非图片，取第一张能显示的", () => {
    const audio: Spec = {
      source: { type: "local", path: "D:/a.mp3" },
      kind: "audio",
      sizeAtAdmit: null,
    };
    expect(firstImageSrc([audio, local("D:/b.png"), local("D:/c.png")])).toBe(
      "asset://D:/b.png",
    );
  });

  it("没有可显示的图片返回 null", () => {
    expect(firstImageSrc([])).toBeNull();
  });
});
