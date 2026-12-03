import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Bookmark, Check, ChevronDown, ChevronUp, Ellipsis, Images, Plus } from "lucide-react";
import {
  applyDraftParams,
  createTasks,
  inspectAssets,
  pickImages,
  updateDraft,
  type Problem,
  type Spec,
  type TaskView,
  type UiState,
  type Wish,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { CONTROL_CLASS } from "../../components/ui/Field";
import { useToast } from "../../components/ui/Toast";
import { ImageGrid } from "../../components/media/ImageGrid";
import { insertReference, removeImage } from "../../lib/prompt";
import { useWindowDrop } from "../../hooks/useWindowDrop";
import { useAssetIntake } from "../../hooks/useAssetIntake";
import { initialParams, useParams } from "./useParams";
import { useQuote } from "./useQuote";

/**
 * 编辑区：素材 + 提示词 + 参数，底栏一行收口。
 *
 * 校验与算价都来自 Rust：`quote` 返回 `points` 与 `problems`，界面只渲染。
 * 素材入口（粘贴）在 `useAssetIntake`，报价防抖在 `useQuote`。
 * 版面只有三层：素材行（固定 64）、提示词（吃掉剩余高度）、底栏（固定一行）。
 */

/** 编辑区此刻的参数：导入提示词清单要用它（PRD：不是设置里的默认值）。 */
export type EditorParams = {
  model: string;
  resolution: string;
  ratio: string | null;
  duration: number;
  voice: boolean;
};

export type ComposerProps = {
  state: UiState;
  /** 非空 = 修改模式：保存回原条，不新增（PRD §7）。 */
  editing: TaskView | null;
  /** 非空 = 批量改参数：复用这份表单，底部变成「应用到选中」（PRD §7）。 */
  batch: string[] | null;
  /** 非空 = 从任务载入：只当新建的初值，保存仍是新增一条（PRD §15）。 */
  seed: TaskView | null;
  onQueued: () => void;
  onSaved: () => void;
  onApplied: () => void;
  onCancelEdit: () => void;
  /** 参数一改就通知外层（导入用），不落盘、不另存一份。 */
  onParamsChange: (params: EditorParams) => void;
  /** 正文/素材一改就通知外层（存为预设、覆盖确认用），同样只是读镜像。 */
  onContentChange: (content: { text: string; images: Spec[] }) => void;
  /** 素材库点了「用这张」：塞进素材槽后由外层清空。 */
  libraryPick: Spec | null;
  onLibraryPicked: () => void;
  /** 套用预设：替换正文与素材后由外层清空。 */
  presetApply: { text: string; specs: Spec[] } | null;
  onPresetApplied: () => void;
  onOpenLibrary: () => void;
  onOpenPresets: () => void;
  /** 把编辑区当前内容存成预设（外层打开预设编辑态）。 */
  onSavePreset: () => void;
  /**
   * 弹窗打开时传 false：粘贴归弹窗，不能让背后的编辑区也接一份。
   * 拖入仍按落点判断（真的拖到编辑区上，才算编辑区）。
   */
  intakeEnabled?: boolean;
};

/** 底栏里的行内参数：标签在左，控件吃掉该格剩余宽度。 */
function InlineParam({ label, width, children }: { label: string; width: number; children: ReactNode }) {
  return (
    <label
      className="flex min-w-0 items-center gap-1.5 text-caption text-[var(--color-muted)]"
      style={{ width }}
    >
      <span className="shrink-0">{label}</span>
      {children}
    </label>
  );
}

export function Composer({
  state,
  editing,
  batch,
  seed,
  onQueued,
  onSaved,
  onApplied,
  onCancelEdit,
  onParamsChange,
  onContentChange,
  libraryPick,
  onLibraryPicked,
  presetApply,
  intakeEnabled = true,
  onPresetApplied,
  onOpenLibrary,
  onOpenPresets,
  onSavePreset,
}: ComposerProps) {
  const toast = useToast();
  const models = state.catalog.models;
  // 修改 / 载入模式由外层用 `key` 重挂，这里只读挂载那一刻的初值。
  const initial = editing ?? seed;
  const startup = useRef(initialParams(models, state.config.defaults, initial));

  const { params, set: setParam, changeModel } = useParams(startup.current);
  const { model, resolution, ratio, duration, voice } = params;
  const [prompt, setPrompt] = useState(initial?.prompt ?? "");
  const [images, setImages] = useState<Spec[]>(initial?.images ?? []);
  const [intakeProblems, setIntakeProblems] = useState<Problem[]>([]);
  const [hints, setHints] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const isBatch = batch !== null;

  const promptRef = useRef<HTMLTextAreaElement>(null);
  const caret = useRef<number | null>(null);
  const composerRef = useRef<HTMLDivElement>(null);

  const currentModel = models.find((item) => item.code === model);
  // 没有模型时参数无从渲染；外层已挡掉「目录为空」，这里只兜底。
  const options = currentModel ?? {
    resolutions: [] as string[],
    ratios: [] as string[],
    durations: [] as number[],
    hasVoice: false,
    available: false,
    reason: null as string | null,
    code: model,
    name: model,
  };
  // 目录里不可用的模型也要能显示原因，所以模型下拉读的是 `models` 而不是 `available`。
  const modelHint = options.available ? undefined : "该模型当前不可用";

  // 时长是连续区间：上游价格表按秒逐档覆盖，`durations` 只取首尾当范围。
  const durationMin = options.durations.length > 0 ? Math.min(...options.durations) : 0;
  const durationMax = options.durations.length > 0 ? Math.max(...options.durations) : 0;
  const durationPercent =
    durationMax > durationMin ? ((duration - durationMin) / (durationMax - durationMin)) * 100 : 0;
  const stepDuration = (delta: number) => {
    setParam("duration", Math.min(durationMax, Math.max(durationMin, duration + delta)));
  };
  // 刻度是标尺：档位少时全标，多了只标最小值 / 数值中点 / 最大值。
  const durationTicks =
    options.durations.length <= 6
      ? options.durations
      : [durationMin, Math.round((durationMin + durationMax) / 2), durationMax];

  // 批量模式只改参数，素材与提示词各条保留原值。
  const wish: Wish | null =
    !isBatch && model && resolution && duration > 0
      ? { prompt, model, resolution, ratio, duration, voice, images }
      : null;

  const { points, problems, pending } = useQuote(wish);
  const shownProblems = problems.length > 0 ? problems : intakeProblems;

  // 「必填」类（kind = missing）不常驻显示：按钮已经灰着，红字只是噪音。
  // 超限、越界、格式错照常显示；提交判据仍读原始 `shownProblems`，不因隐藏而放宽。
  const visibleProblems = shownProblems.filter((problem) => problem.kind !== "missing");
  const promptError = visibleProblems.find((problem) => problem.field === "prompt")?.message;
  const otherProblems = visibleProblems.filter((problem) => problem.field !== "prompt");

  const onModelChange = async (code: string) => {
    setHints([]);
    try {
      setHints(await changeModel(code, params));
    } catch (error) {
      toast.push((error as { message?: string }).message ?? String(error), "error");
    }
  };

  const addSpecs = useCallback((specs: Spec[], found: Problem[]) => {
    if (specs.length > 0) setImages((previous) => [...previous, ...specs]);
    setIntakeProblems(found);
  }, []);

  const addPaths = useCallback(
    async (paths: string[]) => {
      if (paths.length === 0) return;
      // 不过滤扩展名：能不能用由 Rust 的 `admit` 判（plan 09 §0.1）。
      // 前端自己筛会把「拖错了」变成静默丢弃，比报错更坏。
      const response = await inspectAssets(paths);
      addSpecs(response.specs, response.problems);
    },
    [addSpecs],
  );

  // 粘贴的唯一入口是窗口级 Cmd/Ctrl+V（焦点不在输入框时），不再额外放一个按钮。
  useAssetIntake(addSpecs, intakeEnabled);

  const pickFiles = async () => {
    const picked = await pickImages();
    if (picked.length === 0) return;
    await addPaths(picked);
  };

  useWindowDrop(composerRef, addPaths);

  // 编辑区是参数的唯一持有者；外层只在导入那一刻读一次。
  useEffect(() => {
    onParamsChange({ model, resolution, ratio, duration, voice });
  }, [onParamsChange, model, resolution, ratio, duration, voice]);

  useEffect(() => {
    onContentChange({ text: prompt, images });
  }, [onContentChange, prompt, images]);

  useEffect(() => {
    if (!libraryPick) return;
    setImages((previous) => [...previous, libraryPick]);
    onLibraryPicked();
  }, [libraryPick, onLibraryPicked]);

  useEffect(() => {
    if (!presetApply) return;
    setPrompt(presetApply.text);
    setImages(presetApply.specs);
    setIntakeProblems([]);
    onPresetApplied();
  }, [presetApply, onPresetApplied]);

  const removeAt = (index: number) => {
    setImages((previous) => previous.filter((_, position) => position !== index));
    setPrompt((previous) => removeImage(previous, index + 1));
  };

  const insertAt = (index: number) => {
    const at = promptRef.current?.selectionStart ?? caret.current;
    const next = insertReference(prompt, index + 1, at);
    setPrompt(next.text);
    requestAnimationFrame(() => {
      promptRef.current?.focus();
      promptRef.current?.setSelectionRange(next.caret, next.caret);
    });
  };

  // 入队的唯一判据是 Rust 的 `collect` + `admit`（problems）；价算不出来只挡发布，不挡入队（PRD §7）。
  const blocked = shownProblems.filter((problem) => problem.field !== "price");
  const canSubmit = isBatch
    ? !busy && Boolean(model) && Boolean(resolution) && duration > 0
    : !busy && wish !== null && prompt.trim() !== "" && images.length > 0 && blocked.length === 0;

  const submit = async () => {
    if (!canSubmit) return;
    setBusy(true);
    try {
      if (batch) {
        const response = await applyDraftParams(batch, {
          model,
          resolution,
          ratio: ratio ?? undefined,
          duration,
          voice,
        });
        setIntakeProblems(response.problems);
        if (response.problems.length > 0) {
          toast.push(
            `改了 ${response.updated.length} 条，${response.problems.length} 条没改`,
            "error",
          );
          return;
        }
        toast.push(`已改 ${response.updated.length} 条`, "success");
        onApplied();
        return;
      }
      if (!wish) return;
      if (editing) {
        const response = await updateDraft(editing.id, wish);
        if (response.problems.length > 0) {
          setIntakeProblems(response.problems);
          return;
        }
        setIntakeProblems([]);
        toast.push("已保存修改", "success");
        onSaved();
        return;
      }
      const response = await createTasks([wish]);
      if (response.problems.length > 0) {
        setIntakeProblems(response.problems);
        return;
      }
      if (state.config.clearEditorAfterQueue) {
        setPrompt("");
        setImages([]);
        setHints([]);
      }
      setIntakeProblems([]);
      toast.push("已加入待发", "success");
      onQueued();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div ref={composerRef} className="flex h-full w-full flex-col gap-2 p-2">
      {batch || editing ? (
        <div className="flex shrink-0 items-center justify-between gap-2 rounded-[var(--radius-control)] bg-[var(--color-primary-soft)] px-2.5 py-1">
          <span className="flex min-w-0 items-center gap-1.5 text-caption text-[var(--color-ink)]">
            <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--color-primary)]" />
            {batch ? (
              <>正在批量改选中的 {batch.length} 条的参数</>
            ) : (
              <>
                正在修改待发 <span className="font-mono">{editing?.id}</span>
              </>
            )}
          </span>
          <Button variant="ghost" size="sm" onClick={onCancelEdit}>
            取消
          </Button>
        </div>
      ) : null}

      <Card className="flex min-h-0 flex-1 flex-col overflow-hidden">
        {isBatch ? null : (
          <div className="flex shrink-0 items-start gap-2 px-3 pt-3">
            <div className="min-w-0 flex-1">
              <ImageGrid
                images={images}
                onRemove={removeAt}
                onInsert={insertAt}
                onPick={() => void pickFiles()}
                disabled={busy}
              />
            </div>
            <div className="flex shrink-0 items-center">
              <Button variant="ghost" size="sm" onClick={onOpenLibrary} icon={<Images size={13} />}>
                素材库
              </Button>
              <Button variant="ghost" size="sm" onClick={onOpenPresets} icon={<Bookmark size={13} />}>
                预设
              </Button>
              <Button
                variant="icon"
                size="sm"
                onClick={onSavePreset}
                title="存为预设"
                icon={<Ellipsis size={15} />}
              >
                存为预设
              </Button>
            </div>
          </div>
        )}

        {isBatch ? null : (
          <div className="flex min-h-0 flex-1 flex-col gap-1 px-3 py-2">
            <textarea
              ref={promptRef}
              value={prompt}
              placeholder="用 [img=N] 引用第 N 张图，例如：商品主体是 [img=1]"
              onChange={(event) => setPrompt(event.target.value)}
              onSelect={(event) => {
                caret.current = event.currentTarget.selectionStart;
              }}
              className="min-h-[96px] w-full flex-1 resize-none border-0 bg-transparent p-0 text-body leading-[22px] text-[var(--color-ink)] placeholder:text-[var(--color-faint)] focus:outline-none focus-visible:outline-none"
            />
            {promptError ? (
              <p className="shrink-0 text-caption text-[var(--color-danger)]">{promptError}</p>
            ) : null}
          </div>
        )}

        {otherProblems.length > 0 ? (
          <div className="flex shrink-0 flex-col gap-0.5 px-3 pb-1">
            {otherProblems.map((problem) => (
              <span key={problem.message} className="text-caption text-[var(--color-danger)]">
                {problem.message}
              </span>
            ))}
          </div>
        ) : null}

        {hints.length > 0 ? (
          <ul className="flex shrink-0 flex-col gap-0.5 px-3 pb-1 text-caption text-[var(--color-warning)]">
            {hints.map((hint) => (
              <li key={hint}>· {hint}</li>
            ))}
          </ul>
        ) : null}

        <div className="flex shrink-0 flex-col gap-1.5 border-t border-[var(--color-line)] px-3 py-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-caption text-[var(--color-muted)]">拖动选择时长</span>
            <div className="flex items-stretch overflow-hidden rounded-[6px] border border-[var(--color-line-strong)] bg-white">
              <span className="flex min-w-[56px] items-center justify-center px-2 text-label text-[var(--color-ink)]">
                {duration} 秒
              </span>
              <div className="flex flex-col border-l border-[var(--color-line)]">
                <button
                  type="button"
                  onClick={() => stepDuration(-1)}
                  disabled={duration <= durationMin}
                  className="flex h-3.5 w-6 items-center justify-center text-[var(--color-muted)] hover:bg-black/[0.04] disabled:opacity-30"
                >
                  <ChevronUp size={11} />
                </button>
                <button
                  type="button"
                  onClick={() => stepDuration(1)}
                  disabled={duration >= durationMax}
                  className="flex h-3.5 w-6 items-center justify-center border-t border-[var(--color-line)] text-[var(--color-muted)] hover:bg-black/[0.04] disabled:opacity-30"
                >
                  <ChevronDown size={11} />
                </button>
              </div>
            </div>
          </div>
          <input
            type="range"
            min={durationMin}
            max={durationMax}
            step={1}
            value={duration}
            disabled={durationMax <= durationMin}
            onChange={(event) => setParam("duration", Number(event.target.value))}
            className="slider w-full"
            style={{
              background: `linear-gradient(to right, var(--color-primary) ${durationPercent}%, var(--color-line-strong) ${durationPercent}%)`,
            }}
          />
          <div className="flex justify-between text-[10px] leading-[14px] text-[var(--color-faint)]">
            {durationTicks.map((item) => (
              <span key={item}>{item}</span>
            ))}
          </div>
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-2 border-t border-[var(--color-line)] px-3 py-2">
          <InlineParam label="模型" width={168}>
            <select
              value={model}
              onChange={(event) => void onModelChange(event.target.value)}
              title={modelHint}
              className={`${CONTROL_CLASS} min-w-0 flex-1`}
            >
              {models.map((item) => (
                <option key={item.code} value={item.code} disabled={!item.available}>
                  {item.name}
                  {item.available ? "" : `（${item.reason ?? "不可用"}）`}
                </option>
              ))}
            </select>
          </InlineParam>

          <InlineParam label="分辨率" width={120}>
            <select
              value={resolution}
              onChange={(event) => setParam("resolution", event.target.value)}
              className={`${CONTROL_CLASS} min-w-0 flex-1`}
            >
              {options.resolutions.map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </InlineParam>

          <InlineParam label="比例" width={100}>
            <select
              value={ratio ?? ""}
              onChange={(event) => setParam("ratio", event.target.value || null)}
              className={`${CONTROL_CLASS} min-w-0 flex-1`}
            >
              {options.ratios.map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </InlineParam>

          <label className="flex shrink-0 items-center gap-1 text-caption text-[var(--color-muted)]">
            <input
              type="checkbox"
              checked={voice}
              disabled={!options.hasVoice}
              onChange={(event) => setParam("voice", event.target.checked)}
              className="h-3.5 w-3.5 accent-[var(--color-primary)]"
            />
            语音
          </label>

          <Button
            variant="primary"
            className="ml-auto"
            disabled={!canSubmit}
            onClick={() => void submit()}
            icon={isBatch || editing ? <Check size={14} /> : <Plus size={14} />}
          >
            {isBatch ? "应用到选中" : editing ? "保存修改" : "加入待发"}
            {isBatch || editing ? null : (
              <span className="flex items-center gap-1.5 tabular-nums opacity-80">
                <span className="h-3 w-px bg-white/40" />
                {pending ? "…" : points == null ? "价格未知" : `${points} 点`}
              </span>
            )}
          </Button>
        </div>
      </Card>
    </div>
  );
}
