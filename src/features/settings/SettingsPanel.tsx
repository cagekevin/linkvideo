import { useState } from "react";
import { FolderOpen } from "lucide-react";
import {
  openOutputDir,
  refreshCatalog,
  resumeQueue,
  setApiKey,
  type AppError,
  type UiState,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { CONTROL_CLASS, Field } from "../../components/ui/Field";
import { Modal } from "../../components/ui/Modal";
import { useToast } from "../../components/ui/Toast";
import { pauseText } from "../../lib/status";
import { refresh } from "../../state/store";

/**
 * 设置（P4 只做凭据）：填/换 API Key，保存即验证；目录失败可手动重拉；
 * 暂停时可继续队列。key 只进 `.env`，界面不回显（PRD §16 一）。
 */

export type SettingsPanelProps = {
  open: boolean;
  state: UiState;
  onClose: () => void;
};

export function SettingsPanel({ open, state, onClose }: SettingsPanelProps) {
  const toast = useToast();
  const [key, setKey] = useState("");
  const [problems, setProblems] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  const run = async (action: () => Promise<unknown>, done: string) => {
    setBusy(true);
    setProblems([]);
    try {
      await action();
      toast.push(done, "success");
      setKey("");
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

  const save = () => void run(() => setApiKey(key), "已保存并刷新目录");
  const reload = () => void run(() => refreshCatalog(), "目录已重新拉取");
  const resume = () => void run(() => resumeQueue(), "已继续队列");
  const openDir = () => void run(() => openOutputDir(), "已打开输出目录");

  const pause = state.paused ? pauseText(state.paused) : null;

  return (
    <Modal
      open={open}
      title="设置 · API Key"
      description="key 只写进 data/.env，界面不回显；保存后立刻拉一次目录验证。"
      dismissible={!busy}
      onClose={onClose}
      footer={
        <Button variant="ghost" onClick={onClose}>
          关闭
        </Button>
      }
    >
      <div className="flex flex-col gap-3">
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

        {problems.length > 0 ? (
          <ul className="flex flex-col gap-1 text-[11.5px] text-[var(--color-danger)]">
            {problems.map((problem) => (
              <li key={problem}>· {problem}</li>
            ))}
          </ul>
        ) : null}

        <div className="flex items-center gap-2">
          <Button variant="primary" size="sm" disabled={busy || !key.trim()} onClick={save}>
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
