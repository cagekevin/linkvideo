import { useEffect, type RefObject } from "react";

/**
 * 窗口级拖入：只有 Tauri 的 `onDragDropEvent` 拿得到真实路径。
 *
 * 只认落在 `target` 里的那次 drop —— 拖到任务列表不该往编辑区加图。
 * 落点是物理像素，`elementFromPoint` 要逻辑像素，按 `devicePixelRatio` 换算。
 */

function elementAt(position: { x: number; y: number }): Element | null {
  const scale = window.devicePixelRatio || 1;
  const x = position.x / scale;
  const y = position.y / scale;
  if (x < 0 || y < 0 || x > window.innerWidth || y > window.innerHeight) return null;
  return document.elementFromPoint(x, y);
}

export function useWindowDrop(
  target: RefObject<Element | null>,
  onPaths: (paths: string[]) => void,
): void {
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      try {
        const { getCurrentWebview } = await import("@tauri-apps/api/webview");
        const stop = await getCurrentWebview().onDragDropEvent((event) => {
          if (event.payload.type !== "drop") return;
          if (!target.current?.contains(elementAt(event.payload.position))) return;
          onPaths(event.payload.paths);
        });
        // 订阅返回前组件已卸载：立刻退订，避免复活一个死订阅。
        if (cancelled) stop();
        else unlisten = stop;
      } catch {
        // 浏览器预览没有这个 API：文件框仍可加图。
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [target, onPaths]);
}
