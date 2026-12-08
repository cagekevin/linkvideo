import { useEffect, useState } from "react";
import { FolderOpen } from "lucide-react";
import {
  clearThumbCache,
  convergeParams,
  openOutputDir,
  pickDirectory,
  refreshCatalog,
  resumeQueue,
  setApiKey,
  updateSettings,
  type AppError,
  type Defaults,
  type SettingsPatch,
  type UiState,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { CONTROL_CLASS, Field } from "../../components/ui/Field";
import { Modal } from "../../components/ui/Modal";
import { useToast } from "../../components/ui/Toast";
import { pauseText } from "../../lib/status";
import { refresh } from "../../state/store";

/**
 * 设置：凭据 / 默认参数 / 输出 / 队列 / 界面 / 缓存。
 *
 * 写入只有一条路：`update_settings`（后端 `ConfigStore::save`）。
 * 参数收敛复用 `converge_params`，与编辑区同一套规则 —— 不在这里另算一遍。
 */

export type SettingsPanelProps = {
  open: boolean;
  state: UiState;
  onClose: () => void;
};

type Draft = {
  defaults: Defaults;
  outputDir: string;
  dateSubdir: boolean;
  nameFormat: "summary_id" | "id_only" | "custom";
  nameTemplate: string;
  concurrency: number;
  maxAttempts: number;
  clearEditorAfterQueue: boolean;
  confirmBeforePublish: boolean;
  confirmPresetOverwrite: boolean;
};

function draftFrom(state: UiState): Draft {
  return {
    defaults: state.config.defaults,
    outputDir: state.config.outputDir,
    dateSubdir: state.config.dateSubdir,
    nameFormat: state.config.nameFormat,
    nameTemplate: state.config.nameTemplate ?? "",
    concurrency: state.config.concurrency,
    maxAttempts: state.config.maxAttempts,
    clearEditorAfterQueue: state.config.clearEditorAfterQueue,
    confirmBeforePublish: state.config.confirmBeforePublish,
    confirmPresetOverwrite: state.config.confirmPresetOverwrite,
  };
}

export function SettingsPanel({ open, state, onClose }: SettingsPanelProps) {
  const toast = useToast();
  const [key, setKey] = useState("");
  const [problems, setProblems] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [draft, setDraft] = useState<Draft>(() => draftFrom(state));

  useEffect(() => {
    if (open) {
      setDraft(draftFrom(state));
      setProblems([]);
    }
  }, [open, state]);

  const run = async (action: () => Promise<unknown>, done: string) => {
    setBusy(true);
    setProblems([]);
    try {
      await action();
      toast.push(done, "success");
      refresh();
    } catch (error) {
      const appError = error as AppError;
      setProblems(
        [appError.message, appError.details].filter(
          (item): item is string => typeof item === "string" && item.length > 0,
        ),
      );
    } finally {
      setBusy(false);
    }
  };

  const saveKey = () =>
    void run(async () => {
      await setApiKey(key);
      setKey("");
    }, "已保存并刷新目录");
  const reload = () => void run(() => refreshCatalog(), "目录已重新拉取");
  const resume = () => void run(() => resumeQueue(), "已继续队列");
  const openDir = () => void run(() => openOutputDir(), "已打开输出目录");
  const clearThumbs = () => void run(() => clearThumbCache(), "缩略图缓存已清空");

  const saveSettings = () => {
    const patch: SettingsPatch = {
      defaults: draft.defaults,
      outputDir: draft.outputDir,
      dateSubdir: draft.dateSubdir,
      nameFormat: draft.nameFormat,
      nameTemplate: draft.nameTemplate.trim() === "" ? null : draft.nameTemplate,
      concurrency: draft.concurrency,
      maxAttempts: draft.maxAttempts,
      clearEditorAfterQueue: draft.clearEditorAfterQueue,
      confirmBeforePublish: draft.confirmBeforePublish,
      confirmPresetOverwrite: draft.confirmPresetOverwrite,
    };
    void run(() => updateSettings(patch), "设置已保存");
  };

  const changeModel = async (model: string) => {
    try {
      const result = await convergeParams(model, draft.defaults);
      setDraft((previous) => ({ ...previous, defaults: result.defaults }));
      for (const hint of result.hints) toast.push(hint, "info");
    } catch (error) {
      toast.push((error as AppError).message, "error");
    }
  };

  const selected = state.catalog.models.find(
    (model) => model.code === draft.defaults.model.toUpperCase(),
  );

  const pause = state.paused ? pauseText(state.paused) : null;

  return (
    <Modal
      open={open}
      title="设置"
      description="key 只写进 data/.env，界面不回显；其余写入 data/config.json。"
      dismissible={!busy}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} className="mr-auto">
            关闭
          </Button>
          <Button variant="primary" disabled={busy} onClick={saveSettings}>
            保存设置
          </Button>
        </>
      }
    >
      <div className="flex max-h-[520px] flex-col gap-4 overflow-y-auto pr-1">
        <section className="flex flex-col gap-2">
          <h3 className="text-[12px] font-medium text-[var(--color-muted)]">一、凭据</h3>
          <div className="text-[11.5px] text-[var(--color-muted)]">
            {state.hasApiKey ? "已配置 API Key" : "还没有 API Key"}
          </div>
          <Field label="API Key" hint="粘贴后点「保存并验证」；无效 key 会当场报错。">
            <input
              type="password"
              value={key}
              onChange={(event) => setKey(event.target.value)}
              placeholder={state.hasApiKey ? "输入新 key 以替换" : "粘贴 API Key"}
              className={CONTROL_CLASS}
              autoComplete="off"
            />
          </Field>
          <div className="flex items-center gap-2">
            <Button variant="primary" size="sm" disabled={busy || !key.trim()} onClick={saveKey}>
              保存并验证
            </Button>
            <Button variant="secondary" size="sm" disabled={busy} onClick={reload}>
              重拉目录
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={busy}
              onClick={openDir}
              icon={<FolderOpen size={13} />}
            >
              打开输出目录
            </Button>
          </div>
        </section>

        <section className="flex flex-col gap-2 border-t border-black/[0.06] pt-3">
          <h3 className="text-[12px] font-medium text-[var(--color-muted)]">二、默认参数</h3>
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              默认模型
              <select
                className={CONTROL_CLASS}
                value={draft.defaults.model}
                onChange={(event) => void changeModel(event.target.value)}
              >
                {state.catalog.models.map((model) => (
                  <option key={model.code} value={model.code} disabled={!model.available}>
                    {model.name}
                    {model.available ? "" : "（不可用）"}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              默认分辨率
              <select
                className={CONTROL_CLASS}
                value={draft.defaults.resolution}
                onChange={(event) =>
                  setDraft((previous) => ({
                    ...previous,
                    defaults: { ...previous.defaults, resolution: event.target.value },
                  }))
                }
              >
                {(selected?.resolutions ?? [draft.defaults.resolution]).map((value) => (
                  <option key={value} value={value}>
                    {value}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              默认比例
              <select
                className={CONTROL_CLASS}
                value={draft.defaults.ratio ?? ""}
                onChange={(event) =>
                  setDraft((previous) => ({
                    ...previous,
                    defaults: {
                      ...previous.defaults,
                      ratio: event.target.value === "" ? null : event.target.value,
                    },
                  }))
                }
              >
                {(selected?.ratios ?? []).map((value) => (
                  <option key={value} value={value}>
                    {value}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              默认时长
              <select
                className={CONTROL_CLASS}
                value={draft.defaults.duration}
                onChange={(event) =>
                  setDraft((previous) => ({
                    ...previous,
                    defaults: { ...previous.defaults, duration: Number(event.target.value) },
                  }))
                }
              >
                {(selected?.durations ?? [draft.defaults.duration]).map((value) => (
                  <option key={value} value={value}>
                    {value} 秒
                  </option>
                ))}
              </select>
            </label>
          </div>
          <Button
            variant="secondary"
            size="sm"
            onClick={() =>
              setDraft((previous) => ({ ...previous, defaults: draftFrom(state).defaults }))
            }
          >
            重置为默认参数
          </Button>
        </section>

        <section className="flex flex-col gap-2 border-t border-black/[0.06] pt-3">
          <h3 className="text-[12px] font-medium text-[var(--color-muted)]">三、输出</h3>
          <Field label="输出目录">
            <div className="flex gap-2">
              <input
                className={CONTROL_CLASS}
                value={draft.outputDir}
                onChange={(event) =>
                  setDraft((previous) => ({ ...previous, outputDir: event.target.value }))
                }
              />
              <Button
                variant="secondary"
                onClick={async () => {
                  const picked = await pickDirectory();
                  if (picked) setDraft((previous) => ({ ...previous, outputDir: picked }));
                }}
              >
                选目录
              </Button>
            </div>
          </Field>
          <label className="flex items-center gap-2 text-[12px] text-[var(--color-muted)]">
            <input
              type="checkbox"
              checked={draft.dateSubdir}
              onChange={(event) =>
                setDraft((previous) => ({ ...previous, dateSubdir: event.target.checked }))
              }
            />
            按日期分文件夹
          </label>
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              文件名格式
              <select
                className={CONTROL_CLASS}
                value={draft.nameFormat}
                onChange={(event) =>
                  setDraft((previous) => ({
                    ...previous,
                    nameFormat: event.target.value as Draft["nameFormat"],
                  }))
                }
              >
                <option value="summary_id">摘要_短码</option>
                <option value="id_only">短码</option>
                <option value="custom">自定义模板</option>
              </select>
            </label>
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              自定义模板
              <input
                className={CONTROL_CLASS}
                value={draft.nameTemplate}
                disabled={draft.nameFormat !== "custom"}
                placeholder="{date}_{prompt}_{id}"
                onChange={(event) =>
                  setDraft((previous) => ({ ...previous, nameTemplate: event.target.value }))
                }
              />
            </label>
          </div>
        </section>

        <section className="flex flex-col gap-2 border-t border-black/[0.06] pt-3">
          <h3 className="text-[12px] font-medium text-[var(--color-muted)]">四、队列</h3>
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              并发数（1–10）
              <input
                type="number"
                min={1}
                max={10}
                className={CONTROL_CLASS}
                value={draft.concurrency}
                onChange={(event) =>
                  setDraft((previous) => ({
                    ...previous,
                    concurrency: Number(event.target.value),
                  }))
                }
              />
            </label>
            <label className="flex flex-col gap-1 text-[11.5px] text-[var(--color-muted)]">
              失败重试次数（0–10）
              <input
                type="number"
                min={0}
                max={10}
                className={CONTROL_CLASS}
                value={draft.maxAttempts}
                onChange={(event) =>
                  setDraft((previous) => ({
                    ...previous,
                    maxAttempts: Number(event.target.value),
                  }))
                }
              />
            </label>
          </div>
        </section>

        <section className="flex flex-col gap-2 border-t border-black/[0.06] pt-3">
          <h3 className="text-[12px] font-medium text-[var(--color-muted)]">五、界面</h3>
          {(
            [
              ["clearEditorAfterQueue", "加入待发后清空编辑区"],
              ["confirmBeforePublish", "发布前二次确认"],
              ["confirmPresetOverwrite", "取用预设时确认覆盖编辑区"],
            ] as const
          ).map(([field, label]) => (
            <label key={field} className="flex items-center gap-2 text-[12px] text-[var(--color-muted)]">
              <input
                type="checkbox"
                checked={draft[field]}
                onChange={(event) =>
                  setDraft((previous) => ({ ...previous, [field]: event.target.checked }))
                }
              />
              {label}
            </label>
          ))}
        </section>

        <section className="flex flex-col gap-2 border-t border-black/[0.06] pt-3">
          <h3 className="text-[12px] font-medium text-[var(--color-muted)]">六、缓存</h3>
          <div className="flex items-center gap-2">
            <Button variant="secondary" size="sm" disabled={busy} onClick={clearThumbs}>
              清空缩略图缓存
            </Button>
            <span className="text-[11px] text-[var(--color-faint)]">随时可清，程序会重建。</span>
          </div>
        </section>

        {problems.length > 0 ? (
          <ul className="flex flex-col gap-1 text-[11.5px] text-[var(--color-danger)]">
            {problems.map((problem) => (
              <li key={problem}>· {problem}</li>
            ))}
          </ul>
        ) : null}

        <div className="border-t border-black/[0.06] pt-2 text-[11.5px] text-[var(--color-muted)]">
          <div>
            模型目录：
            {state.catalog.hasCatalog
              ? `已拉取 ${state.catalog.models.length} 个模型`
              : "未拉取"}
            {state.catalog.fetchedAt
              ? ` · ${new Date(state.catalog.fetchedAt).toLocaleString()}`
              : ""}
          </div>
          <div className="mt-0.5">模型清单：改 data/models.json 可增删，重启生效。</div>
          <div className="mt-0.5 break-all font-mono text-[10.5px] text-[var(--color-faint)]">
            输出：{state.config.outputDir}
          </div>
        </div>

        {pause ? (
          <div className="flex items-center justify-between gap-2 border-t border-black/[0.06] pt-2">
            <span className="text-[11.5px] text-[var(--color-danger)]">{pause}</span>
            <Button variant="secondary" size="sm" disabled={busy} onClick={resume}>
              继续队列
            </Button>
          </div>
        ) : null}
      </div>
    </Modal>
  );
}
