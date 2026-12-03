/** 文件 URL：`convertFileSrc` 只在 `src/api/` 出现，组件只拿结果。 */

import { convertFileSrc } from "@tauri-apps/api/core";

/** 绝对路径 → asset:// URL；空路径返回 null（调用方按不可播处理）。 */
export function assetUrl(absPath: string | null): string | null {
  if (!absPath) return null;
  return convertFileSrc(absPath);
}
