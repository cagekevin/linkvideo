/**
 * 后端契约的唯一 TS 副本：字段名与 `Service::ui_state` / `view()` 一一对应。
 * 组件不许自己发明类型；新增字段先改 Rust 再改这里（plan §5.1）。
 */

export type ProblemKind =
  | "invalid"
  | "missing"
  | "not_found"
  | "too_large"
  | "network"
  | "upstream5xx"
  | "upstream4xx"
  | "auth"
  | "content_review"
  | "no_artifact"
  | "expired"
  | "upload"
  | "download"
  | "verify"
  | "storage"
  | "internal"
  | "unknown";

export type Problem = {
  kind: ProblemKind;
  message: string;
  detail: string | null;
  retryable: boolean;
  field: string | null;
  allowed: string[];
  alternatives: string[];
  /** `{ type: 'task' | 'request_index' | 'draft_order' | 'spec_index', ... }` */
  subject: unknown;
  at: number;
};

/** 命令失败的唯一形状（`AppError` 序列化后）。 */
export type AppError = {
  code: string;
  message: string;
  details: string | null;
};

export type Actions = {
  canEdit: boolean;
  canDelete: boolean;
  canLoadIntoEditor: boolean;
  canPlay: boolean;
  canOpenFolder: boolean;
  canSaveToLibrary: boolean;
  canDownload: boolean;
  canRetry: boolean;
  canMarkLost: boolean;
};

export type SpecSource =
  | { type: "local"; path: string }
  | { type: "url"; url: string };

export type Spec = {
  source: SpecSource;
  kind: "image" | "video" | "audio";
  sizeAtAdmit: number | null;
};

export type FileView = {
  path: string;
  name: string;
  bytes: number;
  present: boolean;
  /** 播放 / 打开文件夹用的绝对路径；空路径为 null。 */
  absPath: string | null;
};

export type TaskView = {
  viewVersion: 1;
  id: string;
  batchId: string | null;
  status: string;
  statusLabel: string;
  prompt: string;
  model: string;
  modelName: string;
  resolution: string;
  ratio: string | null;
  duration: number;
  voice: boolean;
  images: Spec[];
  files: FileView[];
  filesMissing: boolean;
  lost: boolean;
  unitCost: number | null;
  spent: number;
  error: Problem | null;
  attemptCount: number;
  downloadAttempts: number;
  timeoutCount: number;
  createdAt: number;
  submittedAt: number | null;
  stateSinceWall: number;
  actions: Actions;
};

export type ModelView = {
  code: string;
  name: string;
  available: boolean;
  reason: string | null;
  resolutions: string[];
  ratios: string[];
  durations: number[];
  maxImages: number;
  hasVoice: boolean;
};

export type PauseReason =
  | { type: "user_requested" }
  | { type: "auth_failed"; problem: Problem }
  | { type: "storage_failure"; problem: Problem };

export type PublishProgress = {
  batchId: string;
  done: number;
  total: number;
};

export type Counts = {
  total: number;
  running: number;
  queued: number;
  finished: number;
  spentTotal: number;
  ready: boolean;
};

export type Defaults = {
  model: string;
  resolution: string;
  ratio: string | null;
  duration: number;
};

/** 编辑区提交给后端的原始输入；与 Rust 的 `Wish` 对应。 */
export type Wish = {
  prompt: string;
  model: string;
  resolution: string;
  ratio: string | null;
  duration: number;
  voice: boolean;
  images: Spec[];
};

/** 批量改参数：`null` = 这一项不动，不传就不改。 */
export type DraftParams = {
  model?: string;
  resolution?: string;
  ratio?: string;
  duration?: number;
  voice?: boolean;
};

export type FeedConfig = {
  defaults: Defaults;
  outputDir: string;
  dateSubdir: boolean;
  concurrency: number;
  maxAttempts: number;
  notifyOnFinish: boolean;
  clearEditorAfterQueue: boolean;
  confirmBeforePublish: boolean;
  confirmPresetOverwrite: boolean;
};

export type CatalogView = {
  hasCatalog: boolean;
  fetchedAt: number | null;
  models: ModelView[];
  /** 只描述目录；不参与 `online`。 */
  problems: Problem[];
};

export type UiState = {
  counts: Counts;
  /** 看板顺序，含待发。 */
  tasks: TaskView[];
  /** 待发，已按 seq 排好；组件不许再排序。 */
  drafts: TaskView[];
  publish: PublishProgress | null;
  online: boolean;
  catalog: CatalogView;
  config: FeedConfig;
  hasApiKey: boolean;
  paused: PauseReason | null;
  abnormalExit: { rolledBack: number; mayDoubleCharge: number } | null;
};
