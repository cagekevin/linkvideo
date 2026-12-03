import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { KeyRound, ListChecks, RefreshCw, Settings, X } from "lucide-react";
import {
  exportDrafts,
  importDrafts,
  loadExample,
  pickJsonl,
  resumeQueue,
  saveJsonl,
  type Spec,
  type UiState,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import { useToast } from "../../components/ui/Toast";
import { pauseText } from "../../lib/status";
import { startStore, refresh, useUiSnapshot } from "../../state/store";
import { Composer, type EditorParams } from "../composer/Composer";
import { DraftsPanel } from "../drafts/DraftsPanel";
import { LibraryPanel } from "../library/LibraryPanel";
import { PresetsPanel } from "../presets/PresetsPanel";
import { SettingsPanel } from "../settings/SettingsPanel";
import { TaskCenter } from "../tasks/TaskCenter";

/**
 * 窗口骨架：顶栏 + 三块区域（左任务中心 / 右上编辑区 / 右下待发，PRD §界面）。
 *
 * 数据只从 `store` 读；任务中心只显示 `tasks` 减去 `drafts` 的部分，不按状态判断。
 */

const MIN_WIDTH = 280;
const MAX_WIDTH = 600;
const DEFAULT_WIDTH = 380;

const MIN_EDITOR = 200;
const DEFAULT_EDITOR = 440;

function clampWidth(width: number): number {
  return Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width));
}

function clampEditor(height: number, total: number): number {
  const max = Math.max(MIN_EDITOR, total - 180);
  return Math.min(max, Math.max(MIN_EDITOR, height));
}

function Counts({ state }: { state: UiState }) {
  const { counts } = state;
  return (
    <span className="flex items-center gap-2 text-[11.5px] text-[var(--color-muted)]">
      <span>{counts.total} 条</span>
      <span className="text-[var(--color-faint)]">·</span>
      <span>{counts.running} 在跑</span>
      <span className="text-[var(--color-faint)]">·</span>
      <span>{counts.queued} 排队</span>
      <span className="text-[var(--color-faint)]">·</span>
      <span>{counts.finished} 已结束</span>
    </span>
  );
}

export function AppShell() {
  const [sidebarWidth, setSidebarWidth] = useState(DEFAULT_WIDTH);
  const [editorHeight, setEditorHeight] = useState(DEFAULT_EDITOR);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [batchIds, setBatchIds] = useState<string[] | null>(null);
  const [seedId, setSeedId] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [abnormalDismissed, setAbnormalDismissed] = useState(false);
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [presetsOpen, setPresetsOpen] = useState(false);
  const [presetSeed, setPresetSeed] = useState<{ text: string; images: Spec[] } | null>(null);
  const [libraryPick, setLibraryPick] = useState<Spec | null>(null);
  const [presetApply, setPresetApply] = useState<{ text: string; specs: Spec[] } | null>(null);
  const resizingWidth = useRef(false);
  const resizingHeight = useRef(false);
  const rightRef = useRef<HTMLDivElement>(null);
  const toast = useToast();
  const { state, error, loading } = useUiSnapshot();

  // 编辑区仍是参数的唯一持有者：这两个 ref 只是让「导入 / 存预设 / 覆盖确认」
  // 在点击那一刻读到最新值，不参与渲染，也不是第二份真值。
  const editorParams = useRef<EditorParams | null>(null);
  const editorContent = useRef<{ text: string; images: Spec[] }>({ text: "", images: [] });

  const onParamsChange = useCallback((params: EditorParams) => {
    editorParams.current = params;
  }, []);
  const onContentChange = useCallback((content: { text: string; images: Spec[] }) => {
    editorContent.current = content;
  }, []);
  const onLibraryPicked = useCallback(() => setLibraryPick(null), []);
  const onPresetApplied = useCallback(() => setPresetApply(null), []);
  const editorNonEmpty = useCallback(
    () => editorContent.current.text.trim() !== "" || editorContent.current.images.length > 0,
    [],
  );

  const importPath = useCallback(
    async (path: string) => {
      const params = editorParams.current;
      try {
        const result = await importDrafts(path, {
          model: params?.model,
          resolution: params?.resolution,
          ratio: params?.ratio ?? undefined,
          duration: params?.duration,
          voice: params?.voice,
        });
        if (result.problems.length > 0) {
          for (const problem of result.problems.slice(0, 6)) toast.push(problem.message, "error");
          toast.push("整份被拒绝，一条都没导入", "error");
          return;
        }
        toast.push(`已导入 ${result.ids.length} 条（${result.format}）`, "success");
        refresh();
      } catch (failure) {
        toast.push((failure as { message?: string }).message ?? String(failure), "error");
      }
    },
    [toast],
  );

  const pickImport = useCallback(async () => {
    const path = await pickJsonl();
    if (path) await importPath(path);
  }, [importPath]);

  const exportIds = useCallback(
    async (ids: string[]) => {
      if (ids.length === 0) return;
      const path = await saveJsonl("queue.jsonl");
      if (!path) return;
      try {
        const result = await exportDrafts({ ids, path, format: "tasks" });
        toast.push(`已导出 ${result.count} 条`, "success");
      } catch (failure) {
        toast.push((failure as { message?: string }).message ?? String(failure), "error");
      }
    },
    [toast],
  );

  const loadExampleIntoEditor = useCallback(async () => {
    try {
      const seed = await loadExample();
      // 后端已经建好待发；这里只是把同一份内容填进编辑区给人看（不发布）。
      setPresetApply({ text: seed.prompt, specs: seed.specs });
      refresh();
      toast.push("示例已加进待发，可以改完再发布", "success");
    } catch (failure) {
      toast.push((failure as { message?: string }).message ?? String(failure), "error");
    }
  }, [toast]);

  useEffect(() => {
    startStore();
  }, []);

  // 被修改的那条一旦离开待发（发布 / 删除），修改模式自动退出。
  useEffect(() => {
    if (!state || !editingId) return;
    if (!state.drafts.some((draft) => draft.id === editingId)) setEditingId(null);
  }, [state, editingId]);

  // 批量改参数的条目里有任何一条不见了，也退出，避免对旧集合再应用一次。
  useEffect(() => {
    if (!state || !batchIds) return;
    const alive = new Set(state.drafts.map((draft) => draft.id));
    if (batchIds.some((id) => !alive.has(id))) setBatchIds(null);
  }, [state, batchIds]);

  // 载入编辑区的那条被删了，种子失效。
  useEffect(() => {
    if (!state || !seedId) return;
    if (!state.tasks.some((task) => task.id === seedId)) setSeedId(null);
  }, [state, seedId]);

  const editingDraft =
    state && editingId
      ? (state.drafts.find((draft) => draft.id === editingId) ?? null)
      : null;
  const seedTask =
    state && seedId ? (state.tasks.find((task) => task.id === seedId) ?? null) : null;

  const draftIds = new Set((state?.drafts ?? []).map((draft) => draft.id));
  const published = (state?.tasks ?? []).filter((task) => !draftIds.has(task.id));

  const startEdit = (id: string) => {
    setBatchIds(null);
    setSeedId(null);
    setEditingId(id);
  };

  const startBatch = (ids: string[]) => {
    setEditingId(null);
    setSeedId(null);
    setBatchIds(ids);
  };

  const loadIntoEditor = (id: string) => {
    setEditingId(null);
    setBatchIds(null);
    setSeedId(id);
  };

  const cancelMode = () => {
    setEditingId(null);
    setBatchIds(null);
    setSeedId(null);
  };

  const onWidthHandle = useCallback((event: ReactMouseEvent) => {
    event.preventDefault();
    resizingWidth.current = true;
    document.body.style.cursor = "col-resize";
  }, []);

  const onHeightHandle = useCallback((event: ReactMouseEvent) => {
    event.preventDefault();
    resizingHeight.current = true;
    document.body.style.cursor = "row-resize";
  }, []);

  useEffect(() => {
    const onMouseMove = (event: MouseEvent) => {
      if (resizingWidth.current) {
        setSidebarWidth(clampWidth(event.clientX));
      }
      if (resizingHeight.current) {
        const rect = rightRef.current?.getBoundingClientRect();
        if (rect) setEditorHeight(clampEditor(event.clientY - rect.top, rect.height));
      }
    };
    const onMouseUp = () => {
      if (!resizingWidth.current && !resizingHeight.current) return;
      resizingWidth.current = false;
      resizingHeight.current = false;
      document.body.style.cursor = "";
    };
    window.addEventListener("mousemove", onMouseMove);
    window.addEventListener("mouseup", onMouseUp);
    return () => {
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseup", onMouseUp);
    };
  }, []);

  return (
    <div className="flex h-full flex-col bg-[var(--color-page)]">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-3 border-b border-black/[0.06] bg-[var(--color-surface)]/80 px-3"
      >
        <span data-tauri-drag-region className="text-[13px] font-semibold tracking-tight">
          link-video
        </span>
        <span data-tauri-drag-region className="flex-1">
          {state ? <Counts state={state} /> : null}
        </span>
        <Button
          variant="icon"
          size="sm"
          onClick={() => setSettingsOpen(true)}
          icon={<Settings size={14} />}
        >
          设置
        </Button>
        <Button
          variant="icon"
          size="sm"
          onClick={refresh}
          icon={<RefreshCw size={14} />}
        >
          刷新
        </Button>
      </header>

      {/* 发布进度：只读 `UiState.publish`（真源在 Runner），事件只触发重拉。 */}
      {state?.publish ? (
        <div className="h-0.5 w-full shrink-0 bg-black/[0.06]">
          <div
            className="h-full bg-[var(--color-primary)] transition-[width] duration-300"
            style={{
              width: `${(state.publish.done / Math.max(1, state.publish.total)) * 100}%`,
            }}
          />
        </div>
      ) : null}

      {/* 离线灰条：只读 `UiState.online`；目录 problems 不参与（plan §0.7）。 */}
      {state && !state.online ? (
        <div className="flex shrink-0 items-center gap-2 bg-black/[0.04] px-3 py-1 text-[11.5px] text-[var(--color-muted)]">
          <span className="h-1.5 w-1.5 rounded-full bg-[#8e8e93]" />
          离线 · 历史记录和待发正常可用，发布需要联网
        </div>
      ) : null}

      {state?.paused ? (
        <div className="flex shrink-0 items-center gap-2 bg-[#ff9f0a]/10 px-3 py-1 text-[11.5px] text-[#a35a00]">
          <span>队列已暂停：{pauseText(state.paused)}</span>
          <span className="flex-1" />
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void resumeQueue().then(refresh).catch(() => refresh())}
          >
            继续
          </Button>
        </div>
      ) : null}

      {state?.abnormalExit && !abnormalDismissed ? (
        <div className="flex shrink-0 items-center gap-2 bg-[var(--color-danger)]/[0.08] px-3 py-1 text-[11.5px] text-[var(--color-danger)]">
          <span>
            上次运行异常结束：{state.abnormalExit.rolledBack} 条停在「提交中」，已回退为「排队中」
            {state.abnormalExit.mayDoubleCharge > 0
              ? `；其中 ${state.abnormalExit.mayDoubleCharge} 条可能已建单，重提会再扣一次`
              : ""}
          </span>
          <span className="flex-1" />
          <Button
            variant="icon"
            size="sm"
            icon={<X size={12} />}
            onClick={() => setAbnormalDismissed(true)}
          >
            关闭
          </Button>
        </div>
      ) : null}

      <div className="flex min-h-0 flex-1">
        <aside
          className="flex min-h-0 shrink-0 flex-col border-r border-black/[0.06] bg-[var(--color-surface)]"
          style={{ width: sidebarWidth }}
        >
          <div className="flex h-9 shrink-0 items-center justify-between px-3">
            <span className="text-[11.5px] font-medium tracking-wide text-[var(--color-faint)]">
              任务中心
            </span>
            {state?.publish ? (
              <span className="text-[11px] text-[var(--color-muted)]">
                发布中 {state.publish.done}/{state.publish.total}
              </span>
            ) : null}
          </div>
          <TaskCenter
            tasks={published}
            spentTotal={state?.counts.spentTotal ?? 0}
            concurrency={state?.config.concurrency ?? 1}
            onLoadIntoEditor={loadIntoEditor}
            onLoadExample={() => void loadExampleIntoEditor()}
          />
        </aside>

        <div
          role="separator"
          aria-orientation="vertical"
          onMouseDown={onWidthHandle}
          className="w-px shrink-0 cursor-col-resize bg-black/[0.06] transition-colors hover:bg-[var(--color-primary)]/40"
        />

        <div ref={rightRef} className="flex min-h-0 min-w-0 flex-1 flex-col">
          <section className="flex min-h-0 shrink-0 flex-col" style={{ height: editorHeight }}>
            <div className="flex h-9 shrink-0 items-center gap-2 border-b border-black/[0.06] px-3">
              <span className="text-[11.5px] font-medium tracking-wide text-[var(--color-faint)]">
                {seedTask ? "编辑区 · 从任务载入" : editingId ? "编辑区 · 修改待发" : batchIds ? "编辑区 · 批量改参数" : "编辑区"}
              </span>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto">
              {error ? (
                <EmptyState
                  tone="error"
                  icon={<ListChecks size={18} />}
                  title="读不到任务列表"
                  description={error.message}
                  action={
                    <Button variant="secondary" onClick={refresh} icon={<RefreshCw size={13} />}>
                      重试
                    </Button>
                  }
                />
              ) : loading || !state ? (
                <EmptyState title="正在载入…" />
              ) : !state.hasApiKey ? (
                <EmptyState
                  icon={<KeyRound size={18} />}
                  title="先填 API Key"
                  description="填好之后就能拉取模型目录、开始生成；历史记录仍然可以看。"
                  action={
                    <Button
                      variant="primary"
                      onClick={() => setSettingsOpen(true)}
                      icon={<KeyRound size={13} />}
                    >
                      填 API Key
                    </Button>
                  }
                />
              ) : state.catalog.models.length === 0 ? (
                <div className="flex flex-col gap-2 p-4">
                  <EmptyState
                    icon={<ListChecks size={18} />}
                    title="目录还没拉到"
                    description="模型列表来自上游；下面是这次拉取的问题，可点重试。"
                    action={
                      <Button variant="secondary" onClick={refresh} icon={<RefreshCw size={13} />}>
                        重试
                      </Button>
                    }
                  />
                  {state.catalog.problems.length > 0 ? (
                    <ul className="mx-auto flex w-full max-w-[520px] flex-col gap-1 text-[11.5px] text-[var(--color-danger)]">
                      {state.catalog.problems.map((problem) => (
                        <li key={`${problem.at}-${problem.message}`}>· {problem.message}</li>
                      ))}
                    </ul>
                  ) : null}
                </div>
              ) : (
                <Composer
                  key={editingId ?? (batchIds ? "batch" : (seedId ?? "new"))}
                  state={state}
                  editing={editingDraft}
                  batch={batchIds}
                  seed={seedTask}
                  onQueued={refresh}
                  onSaved={() => {
                    setEditingId(null);
                    refresh();
                  }}
                  onApplied={() => {
                    setBatchIds(null);
                    refresh();
                  }}
                  onCancelEdit={cancelMode}
                  onParamsChange={onParamsChange}
                  onContentChange={onContentChange}
                  libraryPick={libraryPick}
                  onLibraryPicked={onLibraryPicked}
                  presetApply={presetApply}
                  onPresetApplied={onPresetApplied}
                  onOpenLibrary={() => setLibraryOpen(true)}
                  onOpenPresets={() => {
                    setPresetSeed(null);
                    setPresetsOpen(true);
                  }}
                  onSavePreset={() => {
                    const content = editorContent.current;
                    setPresetSeed({ text: content.text, images: content.images });
                    setPresetsOpen(true);
                  }}
                />
              )}
            </div>
          </section>

          <div
            role="separator"
            aria-orientation="horizontal"
            onMouseDown={onHeightHandle}
            className="h-px shrink-0 cursor-row-resize bg-black/[0.06] transition-colors hover:bg-[var(--color-primary)]/40"
          />

          <section className="flex min-h-0 flex-1 flex-col">
            <div className="flex h-9 shrink-0 items-center justify-between px-3">
              <span className="text-[11.5px] font-medium tracking-wide text-[var(--color-faint)]">
                待发
              </span>
              {state && state.drafts.length > 0 ? (
                <span className="text-[11px] text-[var(--color-faint)]">
                  {state.drafts.length}
                </span>
              ) : null}
            </div>
            <DraftsPanel
              drafts={state?.drafts ?? []}
              editingId={editingId}
              confirmBeforePublish={state?.config.confirmBeforePublish ?? true}
              onEdit={startEdit}
              onApplyParams={startBatch}
              onImport={() => void pickImport()}
              onImportPath={(path) => void importPath(path)}
              onExport={(ids) => void exportIds(ids)}
            />
          </section>
        </div>
      </div>

      {state ? (
        <SettingsPanel
          open={settingsOpen}
          state={state}
          onClose={() => setSettingsOpen(false)}
        />
      ) : null}

      <LibraryPanel
        open={libraryOpen}
        onClose={() => setLibraryOpen(false)}
        onPickSpec={(spec) => setLibraryPick(spec)}
      />

      <PresetsPanel
        open={presetsOpen}
        onClose={() => {
          setPresetsOpen(false);
          setPresetSeed(null);
        }}
        editorNonEmpty={editorNonEmpty}
        confirmOverwrite={state?.config.confirmPresetOverwrite ?? true}
        onApply={(text, specs) => setPresetApply({ text, specs })}
        seed={presetSeed}
      />
    </div>
  );
}
