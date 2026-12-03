import { describe, expect, it } from "vitest";

import type { LibraryItem } from "../api";
import { filterByName } from "./library";

function item(name: string): LibraryItem {
  return {
    name,
    absPath: `/library/${name}`,
    bytes: 1,
    modifiedAt: 0,
    kind: "image",
    usable: true,
  };
}

const items = [item("product-a.png"), item("Product-B.JPG"), item("开箱视频.mp4")];

describe("filterByName", () => {
  it("空查询原样返回", () => {
    expect(filterByName(items, "")).toBe(items);
    expect(filterByName(items, "   ")).toBe(items);
  });

  it("大小写不敏感地按子串匹配", () => {
    expect(filterByName(items, "product").map((entry) => entry.name)).toEqual([
      "product-a.png",
      "Product-B.JPG",
    ]);
  });

  it("中文文件名也能匹配", () => {
    expect(filterByName(items, "开箱").map((entry) => entry.name)).toEqual(["开箱视频.mp4"]);
  });

  it("没匹配返回空数组，不回退成全部", () => {
    expect(filterByName(items, "zzz")).toEqual([]);
  });
});
