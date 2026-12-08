import { describe, expect, it } from "vitest";
import type { Spec } from "../api";
import {
  insertReference,
  outOfRange,
  parse,
  referencedIndexes,
  removeImage,
  reorderImages,
} from "./prompt";

describe("parse", () => {
  it("文本与引用交替，顺序不变", () => {
    expect(parse("主体是 [img=1]，背景 [img=2]")).toEqual([
      { type: "text", text: "主体是 " },
      { type: "ref", index: 1, raw: "[img=1]" },
      { type: "text", text: "，背景 " },
      { type: "ref", index: 2, raw: "[img=2]" },
    ]);
  });

  it("没法识别的写法原样留在文本里", () => {
    expect(parse("[img= ] [img=x] [img=+1]")).toEqual([
      { type: "text", text: "[img= ] [img=x] [img=+1]" },
    ]);
  });

  it("大小写不敏感", () => {
    expect(parse("[IMG=3]")).toEqual([{ type: "ref", index: 3, raw: "[IMG=3]" }]);
  });

  it("纯文本没有引用", () => {
    expect(parse("镜头推进")).toEqual([{ type: "text", text: "镜头推进" }]);
  });
});

describe("referencedIndexes", () => {
  it("按出现顺序去重", () => {
    expect(referencedIndexes("[img=2] 与 [img=1] 还有 [img=2]")).toEqual([2, 1]);
  });
});

describe("outOfRange", () => {
  it("越界与 0 都算越界，等于张数不算", () => {
    expect(outOfRange("[img=1] [img=2]", 2)).toEqual([]);
    expect(outOfRange("[img=3]", 2)).toEqual([3]);
    expect(outOfRange("[img=0]", 2)).toEqual([0]);
  });

  it("张数只数实际图片，不数模型上限", () => {
    expect(outOfRange("[img=3]", 2)).toEqual([3]);
    expect(outOfRange("[img=3]", 9)).toEqual([]);
  });
});

describe("removeImage", () => {
  it("指向被删那张的引用整段去掉", () => {
    expect(removeImage("主体 [img=1] 背景 [img=2]", 1)).toBe("主体  背景 [img=1]");
  });

  it("后面的编号整体减一，前面的不动", () => {
    expect(removeImage("[img=1] [img=2] [img=3]", 2)).toBe("[img=1]  [img=2]");
  });

  it("被删编号不存在时原样返回", () => {
    expect(removeImage("[img=1]", 5)).toBe("[img=1]");
  });

  it("重排后引用仍指向同一张图", () => {
    const before = "[img=1] A [img=2] B [img=3]";
    const after = removeImage(before, 2);
    expect(referencedIndexes(after)).toEqual([1, 2]);
  });
});

describe("reorderImages", () => {
  const images: Spec[] = [1, 2, 3].map((index) => ({
    source: { type: "local", path: `D:/${index}.png` },
    kind: "image",
    sizeAtAdmit: null,
  }));

  it("数组顺序和引用编号一起重排", () => {
    const result = reorderImages("[img=1] A [img=2] B [img=3]", images, 0, 2);
    expect(result.text).toBe("[img=3] A [img=1] B [img=2]");
    expect(result.images.map((spec) => spec.source.type === "local" && spec.source.path)).toEqual([
      "D:/2.png",
      "D:/3.png",
      "D:/1.png",
    ]);
  });

  it("越界引用原样保留", () => {
    expect(reorderImages("[img=9]", images, 0, 1).text).toBe("[img=9]");
  });

  it("没有引用时只动数组", () => {
    expect(reorderImages("镜头推进", images, 0, 1).text).toBe("镜头推进");
  });

  it("原位拖动返回原对象", () => {
    expect(reorderImages("[img=1]", images, 1, 1)).toEqual({ text: "[img=1]", images });
  });
});

describe("insertReference", () => {
  it("在光标处插入并返回新光标", () => {
    expect(insertReference("ab", 1, 1)).toEqual({ text: "a[img=1]b", caret: 8 });
  });

  it("光标无效时追加到末尾", () => {
    expect(insertReference("ab", 2, null)).toEqual({ text: "ab[img=2]", caret: 9 });
    expect(insertReference("ab", 2, 99)).toEqual({ text: "ab[img=2]", caret: 9 });
  });
});
