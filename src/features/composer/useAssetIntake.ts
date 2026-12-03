import { useCallback, useEffect } from "react";
import { pasteImage, type Problem, type Spec } from "../../api";

/**
 * 编辑区的素材入口：图片粘贴（Cmd/Ctrl+V）与返回值整理。
 *
 * 文本粘贴不拦：`TEXTAREA` / `INPUT` / `SELECT` / `contentEditable` 里的 Cmd+V 交给浏览器与系统，
 * 只有焦点不在这些位置时才当成「加图」。
 */

const TEXT_ENTRY = new Set(["INPUT", "TEXTAREA", "SELECT"]);

function isTextEntry(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element) return false;
  if (element.isContentEditable) return true;
  return TEXT_ENTRY.has(element.tagName);
}

export type AssetIntake = {
  onPasteImage: () => Promise<void>;
};

export function useAssetIntake(
  onSpecs: (specs: Spec[], problems: Problem[]) => void,
): AssetIntake {
  const onPasteImage = useCallback(async () => {
    const response = await pasteImage();
    onSpecs(response.specs, response.problems);
  }, [onSpecs]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "v") return;
      if (isTextEntry(event.target)) return;
      event.preventDefault();
      void onPasteImage();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onPasteImage]);

  return { onPasteImage };
}
