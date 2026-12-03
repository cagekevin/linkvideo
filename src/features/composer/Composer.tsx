import { useCallback, useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ClipboardPaste, Plus } from "lucide-react";
import {
  convergeParams,
  createTasks,
  inspectAssets,
  pasteImage,
  quote,
  type Problem,
  type Spec,
  type UiState,
  type Wish,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { CONTROL_CLASS, Field } from "../../components/ui/Field";
import { useToast } from "../../components/ui/Toast";
import { ImageGrid } from "../../components/media/ImageGrid";
import { insertReference, outOfRange, parse, removeImage } from "../../lib/prompt";
import { formatBytes } from "../../lib/format";

/**
 * 编辑区：素材槽 + 提示词 + 参数 + 单价 + 加入待发。
 *
 * 校验与算价都来自 Rust：`quote` 返回 `points` 与 `problems`，界面只渲染。
 */

export type ComposerProps = {
  state: UiState;
  onQueued: () => void;
};

const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "webp"];

/**
 * 引用预览：把 `[img=n]` 显示成芯片，越界的标红。
 *
 * 红色只是即时提示（与 Rust 同一条规则）；**能不能入队不由它决定** ——
 * 按钮看 `quote` 返回的 `points` 与 `problems`。
 */
function PromptPreview({ prompt, imageCount }: { prompt: string; imageCount: number }) {
  const chunks = parse(prompt);
  const references = chunks.filter((chunk) => chunk.type === "ref");
  if (references.length === 0) return null;
  const invalid = new Set(outOfRange(prompt, imageCount));
  return (
    <div className="mt-1 flex flex-wrap items-center gap-1">
      {references.map((chunk, position) =>
        chunk.type === "ref" ? (
          <span
            key={`${chunk.index}-${position}`}
            className={`rounded-[6px] px-1.5 py-0.5 text-[11px] ${
              invalid.has(chunk.index)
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

function isImagePath(path: string): boolean {
  const extension = path.split(".").pop()?.toLowerCase() ?? "";
  return IMAGE_EXTENSIONS.includes(extension);
}

export function Composer({ state, onQueued }: ComposerProps) {
  const toast = useToast();
  const models = state.catalog.models;
  const available = models.filter((model) => model.available);

  const [model, setModel] = useState("");
  const [resolution, setResolution] = useState("");
  const [ratio, setRatio] = useState<string | null>(null);
  const [duration, setDuration] = useState(5);
  const [voice, setVoice] = useState(false);
  const [prompt, setPrompt] = useState("");
  const [images, setImages] = useState<Spec[]>([]);
  const [points, setPoints] = useState<number | null>(null);
  const [problems, setProblems] = useState<Problem[]>([]);
  const [hints, setHints] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  const promptRef = useRef<HTMLTextAreaElement>(null);
  const caret = useRef<number | null>(null);

  // 首次拿到目录后按配置默认值填一次；之后不再覆盖用户的修改。
  useEffect(() => {
    if (model || available.length === 0) return;
    const defaults = state.config.defaults;
    const picked =
      available.find((item) => item.code === defaults.model) ?? available[0];
    setModel(picked.code);
    setResolution(
      picked.resolutions.includes(defaults.resolution)
        ? defaults.resolution
        : (picked.resolutions[0] ?? ""),
    );
    setRatio(
      defaults.ratio && picked.ratios.includes(defaults.ratio)
        ? defaults.ratio
        : (picked.ratios[0] ?? null),
    );
    setDuration(
      picked.durations.includes(defaults.duration)
        ? defaults.duration
        : (picked.durations[0] ?? 5),
    );
  }, [available, model, state.config.defaults]);

  const currentModel = models.find((item) => item.code === model);

  const applyDefaults = useCallback(
    async (code: string) => {
      const response = await convergeParams(code, {
        model: code,
        resolution,
        ratio,
        duration,
      });
      setResolution(response.defaults.resolution);
      setRatio(response.defaults.ratio);
      setDuration(response.defaults.duration);
      setHints(response.hints);
    },
    [duration, ratio, resolution],
  );

  // 换模型：参数收敛与提示都来自 Rust，界面不自己判断支持不支持。
  const onModelChange = async (code: string) => {
    setModel(code);
    setHints([]);
    try {
      await applyDefaults(code);
    } catch (error) {
      const message = (error as { message?: string }).message ?? String(error);
      toast.push(message, "error");
    }
  };

  const addSpecs = useCallback((specs: Spec[], found: Problem[]) => {
    if (specs.length > 0) setImages((previous) => [...previous, ...specs]);
    if (found.length > 0) setProblems(found);
  }, []);

  const addPaths = useCallback(
    async (paths: string[]) => {
      const files = paths.filter(isImagePath);
      if (files.length === 0) return;
      const response = await inspectAssets(files);
      addSpecs(response.specs, response.problems);
    },
    [addSpecs],
  );

  const pickFiles = async () => {
    const picked = await open({
      multiple: true,
      filters: [{ name: "图片", extensions: IMAGE_EXTENSIONS }],
    });
    if (!picked) return;
    await addPaths(Array.isArray(picked) ? picked : [picked]);
  };

  const paste = async () => {
    const response = await pasteImage();
    addSpecs(response.specs, response.problems);
  };

  // 拖入：Tauri 的窗口级事件才拿得到真实路径；纯浏览器里没有这个 API。
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        const { getCurrentWebview } = await import("@tauri-apps/api/webview");
        unlisten = await getCurrentWebview().onDragDropEvent((event) => {
          if (event.payload.type === "drop") void addPaths(event.payload.paths);
        });
      } catch {
        // 浏览器预览：拖入不可用，文件框仍可加图。
      }
    })();
    return () => unlisten?.();
  }, [addPaths]);

  // 粘贴：只在编辑区挂载时接管 Cmd/Ctrl+V。
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "v") {
        const target = event.target as HTMLElement | null;
        if (target?.tagName === "INPUT" || target?.tagName === "SELECT") return;
        event.preventDefault();
        void paste();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const wish: Wish | null =
    model && resolution && duration > 0
      ? { prompt, model, resolution, ratio, duration, voice, images }
      : null;

  // 报价：输入变化 300ms 后问一次；结果只来自 Rust。
  useEffect(() => {
    if (!wish) {
      setPoints(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void quote(wish)
        .then((response) => {
          if (cancelled) return;
          setPoints(response.points);
          setProblems(response.problems);
        })
        .catch(() => {
          if (!cancelled) setPoints(null);
        });
    }, 300);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [prompt, model, resolution, ratio, duration, voice, images]);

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

  const canSubmit =
    !busy && wish !== null && prompt.trim() !== "" && images.length > 0 && points !== null;

  const submit = async () => {
    if (!wish || !canSubmit) return;
    setBusy(true);
    try {
      const response = await createTasks([wish]);
      if (response.problems.length > 0) {
        setProblems(response.problems);
        return;
      }
      setPrompt("");
      setImages([]);
      setProblems([]);
      setHints([]);
      toast.push("已加入待发", "success");
      onQueued();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mx-auto flex w-full max-w-[720px] flex-col gap-3 px-4 py-4">
      <Card className="flex flex-col gap-3 p-3">
        <Field label="素材" hint="点击槽位把图片引用插到提示词；拖入或粘贴也可加图。">
          <ImageGrid
            images={images}
            onRemove={removeAt}
            onInsert={insertAt}
            onPick={() => void pickFiles()}
            disabled={busy}
          />
        </Field>

        <Field label="提示词" error={problems.find((item) => item.field === "prompt")?.message}>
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

        <div className="flex flex-wrap items-end gap-2">
          <Field label="模型" hint={currentModel && !currentModel.available ? "该模型当前不可用" : undefined}>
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
              onChange={(event) => setResolution(event.target.value)}
              className={`${CONTROL_CLASS} min-w-[92px]`}
            >
              {(currentModel?.resolutions ?? []).map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </Field>

          <Field label="比例">
            <select
              value={ratio ?? ""}
              onChange={(event) => setRatio(event.target.value || null)}
              className={`${CONTROL_CLASS} min-w-[84px]`}
            >
              {(currentModel?.ratios ?? []).map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </Field>

          <Field label="时长">
            <select
              value={duration}
              onChange={(event) => setDuration(Number(event.target.value))}
              className={`${CONTROL_CLASS} min-w-[72px]`}
            >
              {(currentModel?.durations ?? []).map((item) => (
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
              disabled={!currentModel?.hasVoice}
              onChange={(event) => setVoice(event.target.checked)}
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
            <span className="text-[12px] text-[var(--color-muted)]">
              单价 {points == null ? "—" : `${points} 点`}
              {images.length > 0 ? (
                <span className="ml-2 text-[11px] text-[var(--color-faint)]">
                  素材合计 {formatBytes(images.reduce((sum, spec) => sum + (spec.sizeAtAdmit ?? 0), 0))}
                </span>
              ) : null}
            </span>
            {problems
              .filter((problem) => problem.field !== "prompt")
              .slice(0, 3)
              .map((problem) => (
                <span key={problem.message} className="text-[11.5px] text-[var(--color-danger)]">
                  {problem.message}
                </span>
              ))}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <Button variant="ghost" onClick={() => void paste()} icon={<ClipboardPaste size={13} />}>
              粘贴图片
            </Button>
            <Button
              variant="primary"
              disabled={!canSubmit}
              onClick={() => void submit()}
              icon={<Plus size={14} />}
            >
              加入待发
            </Button>
          </div>
        </div>
      </Card>
    </div>
  );
}
