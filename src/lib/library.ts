/**
 * 素材库面板的纯逻辑：只按文件名过滤，不建索引、不读文件内容。
 *
 * 过滤是显示问题，不是业务判据：能不能进槽由后端给的 `usable` 决定。
 */

import type { LibraryItem } from "../api";

export function filterByName(items: LibraryItem[], query: string): LibraryItem[] {
  const needle = query.trim().toLowerCase();
  if (needle === "") return items;
  return items.filter((item) => item.name.toLowerCase().includes(needle));
}
