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

/** 任务分组：Rust `Stage` 的 wire，前端只读，不自己归类（plan 09 §0.3）。 */
export type TaskStage = "draft" | "queued" | "running" | "finished";

export type TaskView = {
  viewVersion: 1;
  id: string;
  batchId: string | null;
  status: string;
  statusLabel: string;
  /** 在跑 / 排队 / 待发 / 已结束，与顶部 counts 同源。 */
  stage: TaskStage;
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
  /** 文件名格式：后端 `NameFormat` 的 wire（snake_case）。 */
  nameFormat: "summary_id" | "id_only" | "custom";
  nameTemplate: string | null;
  concurrency: number;
  maxAttempts: number;
  notifyOnFinish: boolean;
  clearEditorAfterQueue: boolean;
  confirmBeforePublish: boolean;
  confirmPresetOverwrite: boolean;
};

/** 设置写入：缺省 = 这一项不动；内部字段不许出现（后端 `deny_unknown_fields`）。 */
export type SettingsPatch = {
  defaults?: Defaults;
  outputDir?: string;
  dateSubdir?: boolean;
  nameFormat?: "summary_id" | "id_only" | "custom";
  nameTemplate?: string | null;
  concurrency?: number;
  maxAttempts?: number;
  clearEditorAfterQueue?: boolean;
  confirmBeforePublish?: boolean;
  confirmPresetOverwrite?: boolean;
};

// ---------- 素材库 ----------

export type LibraryKind = "image" | "video" | "audio" | "other";

export type LibraryItem = {
  name: string;
  /** 库里的绝对路径；加进素材槽时交给 `inspectAsset` 校验。 */
  absPath: string;
  bytes: number;
  modifiedAt: number;
  /** 按扩展名派生，只决定占位图样式。 */
  kind: LibraryKind;
  /** 能不能进素材槽：本期只有图片。前端只读它，不写 `kind ===`。 */
  usable: boolean;
};

export type LibraryThumb = {
  name: string;
  /** 生成失败（视频 / 坏图 / 超大）时为 null，界面给占位图。 */
  absPath: string | null;
};

// ---------- 预设 ----------

export type PresetAssetView = {
  file: string;
  present: boolean;
  /** 素材副本的绝对路径；卡片缩略图直接用它。 */
  absPath: string;
};

export type PresetView = {
  id: string;
  name: string | null;
  /** Rust 算好：名字 → 正文首行前 16 字 → 「未命名」。 */
  displayName: string;
  text: string;
  images: PresetAssetView[];
  /** 已缺几个素材。 */
  missing: number;
};

export type BadPreset = { index: number; reason: string };

export type PresetsView = {
  presets: PresetView[];
  bad: BadPreset[];
  /** 清单整体坏掉时的备份文件名。 */
  brokenBackup: string | null;
  /** 「有 N 条预设读不出来」的那句话。 */
  notice: string | null;
};

export type ApplyPresetResult = {
  text: string;
  specs: Spec[];
  missing: string[];
  /** 缺素材时的提示文案；没有缺就是空串。 */
  message: string;
};

// ---------- 导入导出 ----------

export type ImportFormat = "prompts" | "tasks";

export type ImportResult = {
  /** 为空 = 一条都没导（整份被拒）。 */
  ids: string[];
  format: ImportFormat;
  problems: Problem[];
};

export type ExportRequest = {
  ids: string[];
  path: string;
  format: "tasks" | "prompts";
};

// ---------- 请求体预览 / 示例 ----------

export type PreviewRequest = {
  request: unknown;
  /** 提交时才解析的字段，例如 `["imageList, #1"]`。 */
  unresolved: string[];
};

export type ExampleSeed = {
  specs: Spec[];
  prompt: string;
  defaults: Defaults;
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
  /** 本机脚本接口状态；未运行时 `problem` 给原因，界面只显示不判断。 */
  localHttp: { running: boolean; problem: string | null };
};

/** 帮助 → 诊断信息：服务端拼好的整段文本，前端只显示与复制。 */
export type DiagnosticsInfo = { text: string };

/** 帮助 → 关于：标识符取自 `tauri.conf.json`，这里不重复定义。 */
export type AboutInfo = { version: string; identifier: string; runtime: string };
