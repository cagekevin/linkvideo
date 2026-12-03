import { describe, expect, it } from "vitest";
import { push, remove, top } from "./intake";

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
