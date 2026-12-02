/**
 * 界面唯一任务投影：只消费 `get_state` 快照，不保存第二份任务表（plan §3）。
 *
 * 事件只当失效通知：同一次事件风暴合并成一帧一次重拉。
 */

import { useSyncExternalStore } from "react";
import { getState, subscribeEvents, type AppError, type UiState } from "../api";

export type StoreSnapshot = {
  state: UiState | null;
  error: AppError | null;
  loading: boolean;
};

let snapshot: StoreSnapshot = { state: null, error: null, loading: true };
const listeners = new Set<() => void>();

let started = false;
let refreshing = false;
let dirty = false;

function publish(next: StoreSnapshot): void {
  snapshot = next;
  for (const listener of listeners) listener();
}

function patch(partial: Partial<StoreSnapshot>): void {
  publish({ ...snapshot, ...partial });
}

async function load(): Promise<void> {
  if (refreshing) {
    dirty = true;
    return;
  }
  refreshing = true;
  try {
    const state = await getState();
    patch({ state, error: null, loading: false });
  } catch (error) {
    patch({ error: error as AppError, loading: false });
  } finally {
    refreshing = false;
    if (dirty) {
      dirty = false;
      void load();
    }
  }
}

/** 手动重拉（重试按钮、事件回调都走这里）。 */
export function refresh(): void {
  void load();
}

/** 挂载时调用一次；重复调用无副作用（StrictMode 双执行也只会订阅一次）。 */
export function startStore(): void {
  if (started) return;
  started = true;
  // 纯浏览器（`npm run dev` 不带 Tauri）里 listen 会失败：没有事件就算了，首屏仍靠 get_state。
  void subscribeEvents(() => refresh()).catch(() => undefined);
  refresh();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function getSnapshot(): StoreSnapshot {
  return snapshot;
}

export function useUiSnapshot(): StoreSnapshot {
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}
