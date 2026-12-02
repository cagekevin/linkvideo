/**
 * 提示词里的图片引用：解析、越界检查、删图后的重排。
 *
 * 与 `domain::validate` 的规则**保持一致**（校验真相在 Rust，这里只做编辑期即时反馈）：
 * 只认 `[img=N]`，N 为十进制、无空格、无前导 `+`；大小写不敏感；N 从 1 数。
 */

const REFERENCE = /\[img=(\d+)\]/gi;

export type Chunk =
  | { type: "text"; text: string }
  | { type: "ref"; index: number; raw: string };

/** 把提示词切成文本与引用；不能识别的 `[img=…]` 原样留在文本里。 */
export function parse(text: string): Chunk[] {
  const chunks: Chunk[] = [];
  let cursor = 0;
  for (const match of text.matchAll(REFERENCE)) {
    const at = match.index ?? 0;
    if (at > cursor) chunks.push({ type: "text", text: text.slice(cursor, at) });
    chunks.push({ type: "ref", index: Number(match[1]), raw: match[0] });
    cursor = at + match[0].length;
  }
  if (cursor < text.length) chunks.push({ type: "text", text: text.slice(cursor) });
  return chunks;
}

/** 所有引用编号，按出现顺序、去重。 */
export function referencedIndexes(text: string): number[] {
  const seen = new Set<number>();
  for (const chunk of parse(text)) {
    if (chunk.type === "ref") seen.add(chunk.index);
  }
  return [...seen];
}

/**
 * 越界编号：`n < 1` 或 `n > imageCount`。
 *
 * 与 Rust `problem` 的 `SpecIndex(n-1)` 对齐：`[img=0]` 也算越界。
 */
export function outOfRange(text: string, imageCount: number): number[] {
  return referencedIndexes(text).filter((index) => index < 1 || index > imageCount);
}

/**
 * 删掉第 `removedIndex` 张图（从 1 数）后重排提示词，保证引用仍指向同一张图。
 *
 * - 指向被删那张的引用整段去掉；
 * - 大于它的编号整体减一；
 * - 小于它的不变。
 */
export function removeImage(text: string, removedIndex: number): string {
  const chunks = parse(text);
  const out: string[] = [];
  for (const chunk of chunks) {
    if (chunk.type === "text") {
      out.push(chunk.text);
      continue;
    }
    if (chunk.index === removedIndex) continue;
    if (chunk.index > removedIndex) {
      out.push(`[img=${chunk.index - 1}]`);
      continue;
    }
    out.push(chunk.raw);
  }
  return out.join("");
}

/** 在光标处插入引用；`selectionStart` 无效时追加到末尾。 */
export function insertReference(
  text: string,
  index: number,
  caret?: number | null,
): { text: string; caret: number } {
  const token = `[img=${index}]`;
  const at = caret == null || caret < 0 || caret > text.length ? text.length : caret;
  return { text: `${text.slice(0, at)}${token}${text.slice(at)}`, caret: at + token.length };
}
