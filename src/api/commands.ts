/** 命令封装：`invoke` 只出现在这个目录（plan §5.1）。 */

import { invoke } from "@tauri-apps/api/core";
import type { UiState } from "./types";

export function getState(): Promise<UiState> {
  return invoke<UiState>("get_state");
}
