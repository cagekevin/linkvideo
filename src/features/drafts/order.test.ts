import { describe, expect, it } from "vitest";
import { isSameOrder, moveId, moveToTop } from "./order";

const IDS = ["a", "b", "c"];

describe("moveId", () => {
  it("把中间一条移到队首", () => {
    expect(moveId(IDS, 1, 0)).toEqual(["b", "a", "c"]);
  });

  it("把队首移到队尾", () => {
    expect(moveId(IDS, 0, 2)).toEqual(["b", "c", "a"]);
  });

  it("原地不动、索引越界都返回同顺序", () => {
    expect(moveId(IDS, 1, 1)).toEqual(IDS);
    expect(moveId(IDS, -1, 0)).toEqual(IDS);
    expect(moveId(IDS, 0, 3)).toEqual(IDS);
  });

  it("不改入参", () => {
    const input = [...IDS];
    moveId(input, 2, 0);
    expect(input).toEqual(IDS);
  });

  it("元素集合不变", () => {
    expect([...moveId(IDS, 2, 0)].sort()).toEqual([...IDS].sort());
  });
});

describe("moveToTop", () => {
  it("移到队首", () => {
    expect(moveToTop(IDS, "c")).toEqual(["c", "a", "b"]);
  });

  it("已在队首或不存在时原样", () => {
    expect(moveToTop(IDS, "a")).toEqual(IDS);
    expect(moveToTop(IDS, "z")).toEqual(IDS);
  });
});

describe("isSameOrder", () => {
  it("顺序相同为真，长度或顺序不同为假", () => {
    expect(isSameOrder(IDS, ["a", "b", "c"])).toBe(true);
    expect(isSameOrder(IDS, ["b", "a", "c"])).toBe(false);
    expect(isSameOrder(IDS, ["a", "b"])).toBe(false);
  });
});
