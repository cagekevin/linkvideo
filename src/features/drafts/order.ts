/**
 * 待发顺序的纯函数：只算 id 列表，不读快照、不调命令。
 *
 * 后端要求 `reorder_drafts` 的 `ids` 恰好是当前全部待发，所以这里只做「同一个集合的换位」，
 * 不增删 id、不去重。
 */

/** 把 `from` 位的元素移到 `to` 位；索引非法或原地不动时返回同顺序的新数组。 */
export function moveId(ids: string[], from: number, to: number): string[] {
  if (from < 0 || from >= ids.length || to < 0 || to >= ids.length || from === to) {
    return [...ids];
  }
  const next = [...ids];
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved);
  return next;
}

/** 置顶：已在队首或不存在时原样返回。 */
export function moveToTop(ids: string[], id: string): string[] {
  const from = ids.indexOf(id);
  if (from <= 0) return [...ids];
  return moveId(ids, from, 0);
}

/** 顺序是否真的变了：没变就不发请求。 */
export function isSameOrder(left: string[], right: string[]): boolean {
  return (
    left.length === right.length && left.every((id, index) => id === right[index])
  );
}
