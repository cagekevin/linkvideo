import type { PointerEvent as ReactPointerEvent } from "react";
import type { Spec } from "../api";

/**
 * 垫图拖入：从任意缩略图按住拖到编辑区，松手就加进垫图。
 *
 * 照 lovart 的 `RefStrip.startPointerDrag`：webview 开着窗口拖放，
 * 内部 HTML5 dragstart/drop 会被吃掉 —— 所以用 pointer 事件，不用 `draggable`。
 * 落点是「编辑区整块」（垫图条为空时高度为 0，只认它等于拖不进去）。
 */

type Zone = { element: Element; add: (specs: Spec[]) => void };

let zone: Zone | null = null;
/** 刚拖过一下：紧随其后的 click 是拖拽的余波，别再开大图。 */
let swallowUntil = 0;

const RING = ["ring-2", "ring-[var(--color-primary)]"];

export function registerRefZone(
  element: Element | null,
  add: (specs: Spec[]) => void,
): () => void {
  if (!element) return () => {};
  zone = { element, add };
  return () => {
    if (zone?.element === element) zone = null;
  };
}

export function justPulled(): boolean {
  return performance.now() < swallowUntil;
}

export function startSpecPull(event: ReactPointerEvent, spec: Spec): void {
  if (event.button !== 0 || !zone) return;
  const target = zone.element;
  const fromX = event.clientX;
  const fromY = event.clientY;
  let moved = false;

  const setActive = (active: boolean) => {
    target.classList.toggle(RING[0], active);
    target.classList.toggle(RING[1], active);
  };

  const onMove = (moveEvent: PointerEvent) => {
    if (!moved) {
      if (Math.hypot(moveEvent.clientX - fromX, moveEvent.clientY - fromY) < 4) return;
      moved = true;
      document.body.classList.add("cursor-grabbing");
    }
    const element = document.elementFromPoint(moveEvent.clientX, moveEvent.clientY);
    setActive(element ? target.contains(element) : false);
  };

  const onEnd = (endEvent: Event) => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onEnd);
    window.removeEventListener("pointercancel", onEnd);
    window.removeEventListener("blur", onEnd);
    setActive(false);
    document.body.classList.remove("cursor-grabbing");
    if (!moved) return;
    swallowUntil = performance.now() + 300;
    // blur 不是指针事件：取消这次拖拽，不补图。
    if (!(endEvent instanceof PointerEvent)) return;
    const element = document.elementFromPoint(endEvent.clientX, endEvent.clientY);
    if (element && target.contains(element)) zone?.add([spec]);
  };

  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onEnd);
  window.addEventListener("pointercancel", onEnd);
  window.addEventListener("blur", onEnd);
}
