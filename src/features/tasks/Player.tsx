import { useEffect, useRef } from "react";
import { Modal } from "../../components/ui/Modal";

/**
 * 播放器：一条已完成产物的预览。
 *
 * Esc 由 `Modal` 负责；空格在本组件里切播放/暂停（plan §8 第 10 行）。
 * `<video>` 只吃 `asset://` URL，URL 由 `src/api/files.ts` 生成。
 */

export type PlayerProps = {
  open: boolean;
  src: string | null;
  title?: string;
  onClose: () => void;
};

export function Player({ open, src, title = "播放", onClose }: PlayerProps) {
  const video = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.code !== "Space") return;
      const tag = (event.target as HTMLElement | null)?.tagName;
      // 按钮/输入框自己的空格语义不抢。
      if (tag === "BUTTON" || tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
        return;
      }
      event.preventDefault();
      const element = video.current;
      if (!element) return;
      if (element.paused) void element.play();
      else element.pause();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open]);

  return (
    <Modal open={open} title={title} width={880} onClose={onClose}>
      {src ? (
        <video
          ref={video}
          src={src}
          controls
          autoPlay
          playsInline
          className="max-h-[70vh] w-full rounded-[8px] bg-black"
        />
      ) : (
        <p className="text-[12px] text-[var(--color-muted)]">这条没有可播放的产物。</p>
      )}
    </Modal>
  );
}
