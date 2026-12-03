/** 命令封装：`invoke` 只出现在这个目录（plan §5.1）。 */

import { invoke } from "@tauri-apps/api/core";
import type {
  AboutInfo,
  ApplyPresetResult,
  Defaults,
  DiagnosticsInfo,
  DraftParams,
  ExampleSeed,
  ExportRequest,
  FeedConfig,
  ImportResult,
  LibraryItem,
  LibraryKind,
  LibraryThumb,
  PresetsView,
  PreviewRequest,
  Problem,
  SettingsPatch,
  Spec,
  UiState,
  Wish,
} from "./types";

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

export function revealTask(id: string): Promise<Record<string, never>> {
  return invoke("reveal_task", { id });
}

export function openOutputDir(): Promise<Record<string, never>> {
  return invoke("open_output_dir");
}

/** 打开日志目录：与另外两条打开命令同形，路径由后端给。 */
export function openLogDir(): Promise<Record<string, never>> {
  return invoke("open_log_dir");
}

/** 诊断文本：服务端拼好的一整段，前端只显示与复制（plan 12 §0.3）。 */
export function diagnostics(): Promise<DiagnosticsInfo> {
  return invoke("diagnostics");
}

export function about(): Promise<AboutInfo> {
  return invoke("about");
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

// ---------- 素材库 ----------

export function listLibrary(): Promise<{ items: LibraryItem[] }> {
  return invoke("list_library");
}

/** 一次最多 200 个（后端整批拒绝）。分批节奏见 `useLibrary`。 */
export function libraryThumbs(names: string[]): Promise<{ thumbs: LibraryThumb[] }> {
  return invoke("library_thumbs", { names });
}

export function addToLibrary(
  paths: string[],
): Promise<{ added: string[]; problems: Problem[] }> {
  return invoke("add_to_library", { paths });
}

export function deleteLibraryItem(name: string): Promise<Record<string, never>> {
  return invoke("delete_library_item", { name });
}

/** 存进素材库：归档产物（`Done` 时是 mp4），回复核 `canSaveToLibrary`。 */
export function saveTaskToLibrary(
  id: string,
): Promise<{ name: string; kind: LibraryKind }> {
  return invoke("save_task_to_library", { id });
}

export function clearThumbCache(): Promise<{ removed: number; bytes: number }> {
  return invoke("clear_thumb_cache");
}

// ---------- 预设 ----------

export function listPresets(): Promise<PresetsView> {
  return invoke("list_presets");
}

/** 保存（新建或改）；`problems` 非空时 `id` 为 null，什么都没写。 */
export function savePreset(
  preset: { id?: string; name: string | null; text: string; images: Spec[] },
): Promise<{ id: string | null; displayName: string; problems: Problem[] }> {
  return invoke("save_preset", preset);
}

export function deletePreset(id: string): Promise<Record<string, never>> {
  return invoke("delete_preset", { id });
}

export function applyPreset(id: string): Promise<ApplyPresetResult> {
  return invoke("apply_preset", { id });
}

// ---------- 导入导出 ----------

/** 导入：`params` 来自编辑区此刻的值（提示词清单用）；整份失败时 `ids` 为空。 */
export function importDrafts(
  path: string,
  params: DraftParams,
): Promise<ImportResult> {
  return invoke("import_drafts", { path, params });
}

export function exportDrafts(payload: ExportRequest): Promise<{ count: number }> {
  return invoke("export_drafts", payload);
}

// ---------- 设置 / 预览 / 示例 ----------

/** 写配置：只含 PRD 暴露的字段，成功后返回新配置（与 `UiState.config` 同形状）。 */
export function updateSettings(patch: SettingsPatch): Promise<FeedConfig> {
  return invoke("update_settings", { patch });
}

/** 查看将发出的请求体：与提交共用 `create_body`，图片位置在 `unresolved` 里。 */
export function previewRequest(id: string): Promise<PreviewRequest> {
  return invoke("preview_request", { id });
}

/** 先看示例：复制示例图进库 + 建一条待发（不发布），返回预填内容。 */
export function loadExample(): Promise<ExampleSeed> {
  return invoke("load_example");
}
