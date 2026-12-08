import { useCallback, useRef, type ClipboardEvent, type RefObject } from "react";
import { inspectAssets, pickImages, type Problem, type Spec } from "../api";
import { useAssetIntake } from "./useAssetIntake";
import { useWindowDrop } from "./useWindowDrop";

/**
 * 加图的唯一汇合点：文件框、剪贴板、拖进窗口三条入口都落到同一个 `onSpecs`。
 *
 * 不做什么：不判断文件能不能用（Rust `admit` 判），不决定加到哪里（调用方给 `onSpecs`），
 * 不抢别人的粘贴（弹性由 `enabled` 决定，栈规则在 `useAssetIntake`）。
 * 边界：`dropTarget` 不传时用返回的 `targetRef`；落点判定在 `useWindowDrop`。
 */

type Options = {
  /** 弹窗关着时传 false：粘贴归下面的编辑区。 */
  enabled?: boolean;
  /** 已有的容器 ref（编辑区 / 预设编辑态）；不传就用内部 ref。 */
  dropTarget?: RefObject<HTMLDivElement | null>;
};

export type ImageIntake = {
  targetRef: RefObject<HTMLDivElement | null>;
  onPick: () => Promise<void>;
  /** 文本框里按 ⌘V：剪贴板有图片时改成加图，纯文字照常粘贴。 */
  onPasteInText: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
};

export function useImageIntake(
  onSpecs: (specs: Spec[], problems: Problem[]) => void,
  options: Options = {},
): ImageIntake {
  const { enabled = true, dropTarget } = options;
  const fallbackRef = useRef<HTMLDivElement>(null);

  const addPaths = useCallback(
    async (paths: string[]) => {
      if (paths.length === 0) return;
      const { specs, problems } = await inspectAssets(paths);
      onSpecs(specs, problems);
    },
    [onSpecs],
  );

  const { onPasteImage } = useAssetIntake(onSpecs, enabled);
  const onPick = useCallback(async () => {
    await addPaths(await pickImages());
  }, [addPaths]);

  useWindowDrop(dropTarget ?? fallbackRef, (paths) => {
    if (enabled) void addPaths(paths);
  });

  const onPasteInText = useCallback(
    (event: ClipboardEvent<HTMLTextAreaElement>) => {
      if (!enabled) return;
      const items = Array.from(event.clipboardData?.items ?? []);
      if (!items.some((item) => item.kind === "file" && item.type.startsWith("image/"))) return;
      event.preventDefault();
      void onPasteImage();
    },
    [enabled, onPasteImage],
  );

  return { targetRef: dropTarget ?? fallbackRef, onPick, onPasteInText };
}
