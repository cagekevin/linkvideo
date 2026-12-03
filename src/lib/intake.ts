/**
 * 「谁接这一下粘贴」的栈：后打开的在上面。
 *
 * 纯函数，不碰 DOM、不碰 React —— 规则只有一条：
 * 弹窗打开时粘贴归弹窗，弹窗关掉才轮到下面的编辑区，两处绝不各收一份。
 */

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
