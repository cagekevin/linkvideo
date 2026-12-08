import { describe, expect, it } from "vitest";
import type { Spec } from "../api";
import { moveItem, push, remove, specPaths, top } from "./intake";

describe("intake 栈", () => {
  it("后压的接粘贴", () => {
    const stack: string[] = [];
    push(stack, "composer");
    push(stack, "preset");
    expect(top(stack)).toBe("preset");
  });

  it("上层的走掉之后，落回下一个", () => {
    const stack: string[] = [];
    push(stack, "composer");
    push(stack, "preset");
    remove(stack, "preset");
    expect(top(stack)).toBe("composer");
  });

  it("只有一个时，它就是唯一目标", () => {
    const stack: string[] = [];
    push(stack, "composer");
    expect(top(stack)).toBe("composer");
  });

  it("谁都没注册时没有人接", () => {
    expect(top([])).toBeUndefined();
  });

  it("重复注册同一条，删一次只退一层", () => {
    const stack: string[] = [];
    push(stack, "a");
    push(stack, "a");
    remove(stack, "a");
    expect(top(stack)).toBe("a");
  });
});

describe("specPaths", () => {
  it("只取本地路径，远程图不算", () => {
    const specs: Spec[] = [
      { source: { type: "local", path: "D:/a.png" }, kind: "image", sizeAtAdmit: null },
      { source: { type: "url", url: "https://x/b.png" }, kind: "image", sizeAtAdmit: null },
    ];
    expect(specPaths(specs)).toEqual(["D:/a.png"]);
  });
});

describe("moveItem", () => {
  it("从前往后移，数组顺序跟着变", () => {
    expect(moveItem(["a", "b", "c"], 0, 2)).toEqual(["b", "c", "a"]);
  });

  it("越界和原位都不动", () => {
    const items = ["a", "b"];
    expect(moveItem(items, 0, 0)).toBe(items);
    expect(moveItem(items, -1, 1)).toBe(items);
    expect(moveItem(items, 0, 9)).toBe(items);
  });
});
