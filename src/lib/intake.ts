/**
 * 「谁接这一下粘贴」的栈：后打开的在上面。
 *
 * 纯函数，不碰 DOM、不碰 React —— 规则只有一条：
 * 弹窗打开时粘贴归弹窗，弹窗关掉才轮到下面的编辑区，两处绝不各收一份。
 */

import type { Spec } from "../api";

export function push<T>(stack: T[], item: T): void {
  stack.push(item);
}

/** 只删自己：同一条被压两次也不会误删别人的位置。 */
export function remove<T>(stack: T[], item: T): void {
  const index = stack.lastIndexOf(item);
  if (index >= 0) stack.splice(index, 1);
}

export function top<T>(stack: T[]): T | undefined {
  return stack.length > 0 ? stack[stack.length - 1] : undefined;
}

/** 素材库只收本地路径；远程图没有可复制的文件。 */
export function specPaths(specs: Spec[]): string[] {
  return specs.flatMap((spec) => (spec.source.type === "local" ? [spec.source.path] : []));
}

/** 拖拽排序：越界或原位不动返回原数组，不制造新副本。 */
export function moveItem<T>(items: T[], from: number, to: number): T[] {
  if (from === to || from < 0 || to < 0 || from >= items.length || to >= items.length) {
    return items;
  }
  const next = items.slice();
  const [item] = next.splice(from, 1);
  next.splice(to, 0, item);
  return next;
}
