/**
 * 窗口级拖放的唯一封装。
 *
 * 为什么在这里：`@tauri-apps/api/webview` 也是 `invoke` 的另一张皮，
 * 组件直接 import 会绕过契约层（plan §0.7）。这里只把「拖进来的路径 + 落点」交出去。
 * 边界：不判断文件类型、不读文件、不算「落在哪个元素」—— 判定在调用方与 Rust。
 */

export type DropPosition = { x: number; y: number };

/** 订阅「文件拖进窗口」；只回调 drop 那一刻，不回调 hover / leave。 */
export async function onFileDrop(
  handler: (paths: string[], position: DropPosition) => void,
): Promise<() => void> {
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  return getCurrentWebview().onDragDropEvent((event) => {
    if (event.payload.type !== "drop") return;
    handler(event.payload.paths, event.payload.position);
  });
}
