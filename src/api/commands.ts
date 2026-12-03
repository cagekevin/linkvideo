/** 命令封装：`invoke` 只出现在这个目录（plan §5.1）。 */

import { invoke } from "@tauri-apps/api/core";
import type { Defaults, Problem, Spec, UiState, Wish } from "./types";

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
