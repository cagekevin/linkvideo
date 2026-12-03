import { useCallback } from "react";
import {
  exportDrafts,
  importDrafts,
  loadExample as loadExampleCommand,
  pickJsonl,
  saveJsonl,
  type DraftParams,
  type Spec,
} from "../../api";
import { useToast } from "../../components/ui/Toast";
import { refresh } from "../../state/store";

/**
 * 导入 / 导出 / 示例：三个跟「编辑区内容」无关的动作，各自带提示。
 *
 * 导入用的参数是编辑区此刻的值（不是设置里的默认值，PRD）。
 * 提示只按后端给的 `ids.length` 说：写了几条就是几条；中途失败的那部分由后端算好。
 */

export type TransferState = {
  /** 导入一个 `.jsonl`（拖进来的路径或文件框选的路径）。 */
  importPath: (path: string) => Promise<void>;
  /** 弹文件框选 `.jsonl` 再导入。 */
  pickImport: () => Promise<void>;
  /** 导出勾选（或全部）的条目。 */
  exportIds: (ids: string[]) => Promise<void>;
  /** 载入示例：后端已经建好待发，这里把同一份内容填进编辑区。 */
  loadExample: () => Promise<void>;
};

export function useTransfer(
  /** 编辑区此刻的参数；导入提示词清单要用它。 */
  params: () => DraftParams,
  /** 示例载入后把内容交给外层填进编辑区。 */
  onExample: (seed: { text: string; specs: Spec[] }) => void,
): TransferState {
  const toast = useToast();

  const importPath = useCallback(
    async (path: string) => {
      const draft = params();
      try {
        const result = await importDrafts(path, {
          model: draft.model,
          resolution: draft.resolution,
          ratio: draft.ratio ?? undefined,
          duration: draft.duration,
          voice: draft.voice,
        });
        for (const problem of result.problems.slice(0, 6)) toast.push(problem.message, "error");
        if (result.ids.length === 0) {
          toast.push("整份被拒绝，一条都没导入", "error");
          return;
        }
        // 说「写了几条」而不是「导入成功」：中途 IO 失败时后端给的是已写入的那部分。
        if (result.problems.length > 0) {
          toast.push(`已写入 ${result.ids.length} 条，其余失败`, "error");
        } else {
          toast.push(`已导入 ${result.ids.length} 条（${result.format}）`, "success");
        }
        refresh();
      } catch (failure) {
        toast.push((failure as { message?: string }).message ?? String(failure), "error");
      }
    },
    [params, toast],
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

  const loadExample = useCallback(async () => {
    try {
      const seed = await loadExampleCommand();
      onExample({ text: seed.prompt, specs: seed.specs });
      refresh();
      toast.push("示例已加进待发，可以改完再发布", "success");
    } catch (failure) {
      toast.push((failure as { message?: string }).message ?? String(failure), "error");
    }
  }, [onExample, toast]);

  return { importPath, pickImport, exportIds, loadExample };
}
