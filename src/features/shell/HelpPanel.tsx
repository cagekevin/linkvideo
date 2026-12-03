import { useCallback, useEffect, useState } from "react";
import {
  about,
  diagnostics,
  openLogDir,
  openOutputDir,
  type AboutInfo,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { Modal } from "../../components/ui/Modal";
import { useToast } from "../../components/ui/Toast";

/**
 * 帮助弹窗：诊断信息（显示 + 复制）、打开日志目录、打开输出目录、关于（PRD §14）。
 *
 * 诊断文本由后端拼好，这里不做字符串拼接；四条路径都不自己拼路径、不自己算状态。
 */

function errorText(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return "操作失败";
}

export function HelpPanel({ open, onClose }: { open: boolean; onClose: () => void }) {
  const toast = useToast();
  const [text, setText] = useState<string | null>(null);
  const [info, setInfo] = useState<AboutInfo | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!open) return;
    let alive = true;
    setLoading(true);
    void Promise.all([diagnostics(), about()])
      .then(([next, aboutInfo]) => {
        if (!alive) return;
        setText(next.text);
        setInfo(aboutInfo);
      })
      .catch((error: unknown) => {
        if (alive) toast.push(errorText(error), "error");
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [open, toast]);

  const copy = useCallback(() => {
    if (!text) return;
    void navigator.clipboard
      .writeText(text)
      .then(() => toast.push("诊断信息已复制", "success"))
      .catch(() => toast.push("复制失败，请手动选择文本", "error"));
  }, [text, toast]);

  const openLog = useCallback(() => {
    void openLogDir().catch((error: unknown) => toast.push(errorText(error), "error"));
  }, [toast]);

  const openOutput = useCallback(() => {
    void openOutputDir().catch((error: unknown) => toast.push(errorText(error), "error"));
  }, [toast]);

  return (
    <Modal
      open={open}
      title="帮助"
      description="贴诊断信息就能开始排查；日志里每条记录都带 8 位短码。"
      onClose={onClose}
      width={560}
      footer={
        <>
          <Button variant="ghost" onClick={openOutput}>
            打开输出目录
          </Button>
          <Button variant="ghost" onClick={openLog}>
            打开日志目录
          </Button>
          <Button variant="primary" disabled={!text} onClick={copy}>
            复制诊断信息
          </Button>
        </>
      }
    >
      {loading && !text ? (
        <p className="py-6 text-center text-[12px] text-[var(--color-muted)]">正在收集…</p>
      ) : null}

      {text ? (
        <pre className="max-h-[320px] select-text overflow-auto rounded-[10px] border border-black/[0.06] bg-[var(--color-subtle)] p-3 text-[11.5px] leading-[17px] whitespace-pre-wrap text-[var(--color-ink)]">
          {text}
        </pre>
      ) : null}

      {info ? (
        <p className="mt-2 text-[11.5px] text-[var(--color-muted)]">
          {info.version} · {info.identifier} · {info.runtime}
        </p>
      ) : null}
    </Modal>
  );
}
