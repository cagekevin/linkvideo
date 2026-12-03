import { useCallback, useEffect, useRef, useState } from "react";
import { Bookmark, Check, ClipboardPaste, Images, Plus } from "lucide-react";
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
import { CONTROL_CLASS, Field } from "../../components/ui/Field";
import { useToast } from "../../components/ui/Toast";
import { ImageGrid } from "../../components/media/ImageGrid";
import { insertReference, parse, removeImage } from "../../lib/prompt";
import { formatBytes } from "../../lib/format";
import { useWindowDrop } from "../../hooks/useWindowDrop";
import { useAssetIntake } from "./useAssetIntake";
import { initialParams, useParams } from "./useParams";
import { useQuote } from "./useQuote";

/**
 * 编辑区：素材槽 + 提示词 + 参数 + 单价 + 加入待发。
 *
 * 校验与算价都来自 Rust：`quote` 返回 `points` 与 `problems`，界面只渲染。
 * 素材入口（粘贴）在 `useAssetIntake`，报价防抖在 `useQuote`。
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
};

/** 引用预览：只负责显示；越界的红色提示与 Rust 的 `problems` 同源规则。 */
function PromptPreview({ prompt, imageCount }: { prompt: string; imageCount: number }) {
  const references = parse(prompt).filter((chunk) => chunk.type === "ref");
  if (references.length === 0) return null;
  return (
    <div className="mt-1 flex flex-wrap items-center gap-1">
      {references.map((chunk, position) =>
        chunk.type === "ref" ? (
          <span
            key={`${chunk.index}-${position}`}
            className={`rounded-[6px] px-1.5 py-0.5 text-[11px] ${
              chunk.index < 1 || chunk.index > imageCount
                ? "bg-[#ff3b30]/10 text-[var(--color-danger)]"
                : "bg-black/[0.05] text-[var(--color-muted)]"
            }`}
          >
            图 {chunk.index}
          </span>
        ) : null,
      )}
    </div>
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

  // 批量模式只改参数，素材与提示词各条保留原值。
  const wish: Wish | null =
    !isBatch && model && resolution && duration > 0
      ? { prompt, model, resolution, ratio, duration, voice, images }
      : null;

  const { points, problems, pending } = useQuote(wish);
  const shownProblems = problems.length > 0 ? problems : intakeProblems;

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

  const { onPasteImage } = useAssetIntake(addSpecs);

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
    <div
      ref={composerRef}
      className="mx-auto flex w-full max-w-[720px] flex-col gap-3 px-4 py-4"
    >
      {batch || editing ? (
        <div className="flex items-center justify-between gap-2 rounded-[10px] bg-[var(--color-primary)]/[0.06] px-3 py-1.5">
          <span className="text-[11.5px] text-[var(--color-muted)]">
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
      <div className="flex items-center gap-2">
        <Button variant="secondary" size="sm" onClick={onOpenLibrary} icon={<Images size={13} />}>
          素材库
        </Button>
        <Button variant="secondary" size="sm" onClick={onOpenPresets} icon={<Bookmark size={13} />}>
          预设
        </Button>
        {isBatch ? null : (
          <Button variant="ghost" size="sm" className="ml-auto" onClick={onSavePreset}>
            存为预设
          </Button>
        )}
      </div>

      <Card className="flex flex-col gap-3 p-3">
        {isBatch ? null : (
          <Field label="素材" hint="点击槽位把图片引用插到提示词；拖入或粘贴也可加图。">
            <ImageGrid
              images={images}
              onRemove={removeAt}
              onInsert={insertAt}
              onPick={() => void pickFiles()}
              disabled={busy}
            />
          </Field>
        )}

        {isBatch ? null : (
          <Field
            label="提示词"
            error={shownProblems.find((item) => item.field === "prompt")?.message}
          >
            <textarea
              ref={promptRef}
              value={prompt}
              rows={4}
              placeholder="用 [img=N] 引用第 N 张图，例如：商品主体是 [img=N]"
              onChange={(event) => setPrompt(event.target.value)}
              onSelect={(event) => {
                caret.current = event.currentTarget.selectionStart;
              }}
              className={`${CONTROL_CLASS} resize-none leading-[19px]`}
            />
            <PromptPreview prompt={prompt} imageCount={images.length} />
          </Field>
        )}

        <div className="flex flex-wrap items-end gap-2">
          <Field
            label="模型"
            hint={modelHint}
          >
            <select
              value={model}
              onChange={(event) => void onModelChange(event.target.value)}
              className={`${CONTROL_CLASS} min-w-[180px]`}
            >
              {models.map((item) => (
                <option key={item.code} value={item.code} disabled={!item.available}>
                  {item.name}
                  {item.available ? "" : `（${item.reason ?? "不可用"}）`}
                </option>
              ))}
            </select>
          </Field>

          <Field label="分辨率">
            <select
              value={resolution}
              onChange={(event) => setParam("resolution", event.target.value)}
              className={`${CONTROL_CLASS} min-w-[92px]`}
            >
              {(options.resolutions).map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </Field>

          <Field label="比例">
            <select
              value={ratio ?? ""}
              onChange={(event) => setParam("ratio", event.target.value || null)}
              className={`${CONTROL_CLASS} min-w-[84px]`}
            >
              {(options.ratios).map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </Field>

          <Field label="时长">
            <select
              value={duration}
              onChange={(event) => setParam("duration", Number(event.target.value))}
              className={`${CONTROL_CLASS} min-w-[72px]`}
            >
              {(options.durations).map((item) => (
                <option key={item} value={item}>
                  {item}s
                </option>
              ))}
            </select>
          </Field>

          <label className="flex h-8 items-center gap-1.5 text-[12px] text-[var(--color-muted)]">
            <input
              type="checkbox"
              checked={voice}
              disabled={!options.hasVoice}
              onChange={(event) => setParam("voice", event.target.checked)}
            />
            语音
          </label>
        </div>

        {hints.length > 0 ? (
          <ul className="flex flex-col gap-0.5 text-[11.5px] text-[#a35a00]">
            {hints.map((hint) => (
              <li key={hint}>· {hint}</li>
            ))}
          </ul>
        ) : null}

        <div className="flex items-center justify-between gap-3 border-t border-black/[0.06] pt-2.5">
          <div className="flex min-w-0 flex-col gap-1">
            {isBatch ? null : (
              <span className="text-[12px] text-[var(--color-muted)]">
                单价 {pending ? "…" : points == null ? "价格未知" : `${points} 点`}
                {images.length > 0 ? (
                  <span className="ml-2 text-[11px] text-[var(--color-faint)]">
                    素材合计{" "}
                    {formatBytes(images.reduce((sum, spec) => sum + (spec.sizeAtAdmit ?? 0), 0))}
                  </span>
                ) : null}
              </span>
            )}
            {shownProblems.some((problem) => problem.field !== "prompt") ? (
              <div className="flex max-h-24 flex-col gap-0.5 overflow-y-auto">
                {shownProblems
                  .filter((problem) => problem.field !== "prompt")
                  .map((problem) => (
                    <span
                      key={problem.message}
                      className="text-[11.5px] text-[var(--color-danger)]"
                    >
                      {problem.message}
                    </span>
                  ))}
              </div>
            ) : null}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {isBatch ? null : (
              <Button
                variant="ghost"
                onClick={() => void onPasteImage()}
                icon={<ClipboardPaste size={13} />}
              >
                粘贴图片
              </Button>
            )}
            <Button
              variant="primary"
              disabled={!canSubmit}
              onClick={() => void submit()}
              icon={isBatch || editing ? <Check size={14} /> : <Plus size={14} />}
            >
              {isBatch ? "应用到选中" : editing ? "保存修改" : "加入待发"}
            </Button>
          </div>
        </div>
      </Card>
    </div>
  );
}
