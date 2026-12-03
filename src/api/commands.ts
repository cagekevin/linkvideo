/** 命令封装：`invoke` 只出现在这个目录（plan §5.1）。 */

import { invoke } from "@tauri-apps/api/core";
import type { Defaults, DraftParams, Problem, Spec, UiState, Wish } from "./types";

export function getState(): Promise<UiState> {
  return invoke<UiState>("get_state");
}

export function inspectAssets(paths: string[]): Promise<{ specs: Spec[]; problems: Problem[] }> {
  return invoke("inspect_assets", { paths });
}

export function pasteImage(): Promise<{ specs: Spec[]; problems: Problem[] }> {
  return invoke("paste_image");
}

export function quote(wish: Wish): Promise<{ points: number | null; problems: Problem[] }> {
  return invoke("quote", { wish });
}

export function convergeParams(
  model: string,
  defaults: Defaults,
): Promise<{ defaults: Defaults; hints: string[] }> {
  return invoke("converge_params", { model, defaults });
}

export function createTasks(
  tasks: Wish[],
): Promise<{ ids: string[]; problems: Problem[] }> {
  return invoke("create_tasks", { tasks });
}

/** 修改一条待发：改在原位。`problems` 非空时什么都没写，`id` 为 null。 */
export function updateDraft(
  id: string,
  task: Wish,
): Promise<{ id: string | null; problems: Problem[] }> {
  return invoke("update_draft", { id, task });
}

export function copyDraft(id: string): Promise<{ id: string }> {
  return invoke("copy_draft", { id });
}

/** `ids` 必须是当前全部待发（少传一条整批拒绝），顺序即新发布顺序。 */
export function reorderDrafts(ids: string[]): Promise<Record<string, never>> {
  return invoke("reorder_drafts", { ids });
}

export function applyDraftParams(
  ids: string[],
  params: DraftParams,
): Promise<{ updated: string[]; problems: Problem[] }> {
  return invoke("apply_draft_params", { ids, params });
}

/** 批量删除；占槽条目不删，进 `skipped`。 */
export function deleteTasks(
  ids: string[],
): Promise<{ deleted: string[]; skipped: string[] }> {
  return invoke("delete_tasks", { ids });
}

/** 发布预估：与发布共用同一个 `preflight`，算不出价时 `total` 为 null。 */
export function quotePublish(
  ids: string[],
): Promise<{ total: number | null; problems: Problem[] }> {
  return invoke("quote_publish", { ids });
}

/** 发布：后台逐条 draft → pending，进度只读 `UiState.publish`。 */
export function publishDrafts(ids: string[]): Promise<{ batchId: string }> {
  return invoke("publish_drafts", { ids });
}

/** 重试：同一条记录回 `pending`；会花钱，界面先确认。 */
export function retryTask(id: string): Promise<Record<string, never>> {
  return invoke("retry_task", { id });
}

/** 手动下载：免费；失败不改状态。 */
export function downloadTask(id: string): Promise<Record<string, never>> {
  return invoke("download_task", { id });
}

export function markTaskLost(id: string): Promise<Record<string, never>> {
  return invoke("mark_task_lost", { id });
}

export function revealTask(id: string): Promise<Record<string, never>> {
  return invoke("reveal_task", { id });
}

export function openOutputDir(): Promise<Record<string, never>> {
  return invoke("open_output_dir");
}

/** 保存 API Key（写 `data/.env`）并立刻刷一次目录；无效 key 直接报错。 */
export function setApiKey(key: string): Promise<Record<string, never>> {
  return invoke("set_api_key", { key });
}

export function refreshCatalog(): Promise<Record<string, never>> {
  return invoke("refresh_catalog");
}

/** 认证暂停后的继续。 */
export function resumeQueue(): Promise<Record<string, never>> {
  return invoke("resume_queue");
}
