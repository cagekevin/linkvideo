/**
 * 系统文件框的唯一封装。
 *
 * 为什么在这里：`@tauri-apps/plugin-dialog` 的 `open` / `save` 本质也是 `invoke`，
 * 组件直接 import 就等于绕开契约层（P4 的 `Composer` 就这么干的，P5 收口）。
 * 边界：只做「选什么」的收窄，不读文件内容、不拼业务规则。
 */

import { open, save } from "@tauri-apps/plugin-dialog";

/**
 * 只是文件框的过滤器：决定「对话框里能选什么」，**不是判据**。
 * 能不能用、格式对不对由 Rust 的 `admit` 判（plan 09 §0.1）。
 */
const PICKER_EXTENSIONS = ["png", "jpg", "jpeg", "webp"];

/** 选图片（可多选）；取消返回空数组。 */
export async function pickImages(): Promise<string[]> {
  const picked = await open({
    multiple: true,
    filters: [{ name: "图片", extensions: PICKER_EXTENSIONS }],
  });
  if (picked === null) return [];
  return Array.isArray(picked) ? picked : [picked];
}

/** 选一个 `.jsonl`；取消返回 null。 */
export async function pickJsonl(): Promise<string | null> {
  const picked = await open({
    multiple: false,
    filters: [{ name: "JSONL", extensions: ["jsonl", "json"] }],
  });
  return typeof picked === "string" ? picked : null;
}

/** 选一个目录（输出目录）；取消返回 null。 */
export async function pickDirectory(): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === "string" ? picked : null;
}

/** 选导出到哪；取消返回 null。 */
export async function saveJsonl(defaultName: string): Promise<string | null> {
  return save({
    defaultPath: defaultName,
    filters: [{ name: "JSONL", extensions: ["jsonl"] }],
  });
}
