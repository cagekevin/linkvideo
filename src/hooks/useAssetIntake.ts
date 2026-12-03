import { useCallback, useEffect, useRef } from "react";
import { pasteImage, type Problem, type Spec } from "../api";
import { push, remove, top } from "../lib/intake";

/**
 * 图片粘贴的唯一入口。编辑区与预设编辑态都用它，**同一时刻只有一个生效**。
 *
 * 后台规则：所有调用方按挂载顺序进栈，Cmd/Ctrl+V 只交给最后注册的那个 ——
 * 预设弹窗盖在编辑区上时，粘贴进预设而不是同时进两处。
 *
 * 文本粘贴不拦：`INPUT` / `TEXTAREA` / `SELECT` / `contentEditable` 里的 Cmd+V
 * 交给浏览器与系统，只有焦点不在这些位置时才当成「加图」。
 */

const TEXT_ENTRY = new Set(["INPUT", "TEXTAREA", "SELECT"]);

function isTextEntry(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element) return false;
  if (element.isContentEditable) return true;
  return TEXT_ENTRY.has(element.tagName);
}

type Handler = (specs: Spec[], problems: Problem[]) => void;

/** 注册栈：后挂载的在上层，优先接粘贴。 */
const stack: Handler[] = [];
let listening = false;

async function pasteInto(handler: Handler): Promise<void> {
  const response = await pasteImage();
  handler(response.specs, response.problems);
}

function onKeyDown(event: KeyboardEvent): void {
  if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "v") return;
  if (isTextEntry(event.target)) return;
  const handler = top(stack);
  if (!handler) return;
  event.preventDefault();
  void pasteInto(handler);
}

function listen(): void {
  if (listening) return;
  listening = true;
  window.addEventListener("keydown", onKeyDown);
}

function unlisten(): void {
  if (!listening || stack.length > 0) return;
  listening = false;
  window.removeEventListener("keydown", onKeyDown);
}

export type AssetIntake = {
  /** 顶栏「粘贴」入口用；没有注册者时什么都不做。 */
  onPasteImage: () => Promise<void>;
};

/**
 * `enabled` 决定要不要参与抢粘贴。
 *
 * 弹窗类组件是常驻挂载的（`open` 只是 prop），不能按挂载顺序判断谁在上层；
 * 必须由调用方按「现在是不是我在最上面」传 `enabled`：
 * 编辑区恒 true，弹窗 `open` 时才 true。
 */
export function useAssetIntake(onSpecs: Handler, enabled = true): AssetIntake {
  // 用 ref 拿最新回调：栈里存的是稳定函数，重渲染不会重复入栈。
  const latest = useRef(onSpecs);
  latest.current = onSpecs;

  const handler = useCallback<Handler>((specs, problems) => {
    latest.current(specs, problems);
  }, []);

  useEffect(() => {
    if (!enabled) return;
    push(stack, handler);
    listen();
    return () => {
      remove(stack, handler);
      unlisten();
    };
  }, [handler, enabled]);

  const onPasteImage = useCallback(async () => {
    const handler = top(stack);
    if (handler) await pasteInto(handler);
  }, []);

  return { onPasteImage };
}
