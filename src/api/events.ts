/** 事件订阅：`listen` 只出现在这个目录；事件只当失效通知，收到即重拉 `get_state`。 */

import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** 与 `lib.rs` 的 `TauriSink` 通道表一一对应（plan §5.2）。 */
export const CHANNELS = [
  "task:changed",
  "task:deleted",
  "task:bulk_changed",
  "publish:progress",
  "publish:done",
  "queue:paused",
  "queue:resumed",
  "queue:storage_failed",
  "net:online_changed",
] as const;

export type Channel = (typeof CHANNELS)[number];

/** 订阅全部通道；返回一次性注销函数。 */
export async function subscribeEvents(
  onEvent: (channel: Channel, payload: unknown) => void,
): Promise<UnlistenFn> {
  const unlisten = await Promise.all(
    CHANNELS.map((channel) => listen(channel, (event) => onEvent(channel, event.payload))),
  );
  return () => unlisten.forEach((fn) => fn());
}
