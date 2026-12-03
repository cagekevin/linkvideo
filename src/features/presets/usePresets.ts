import { useCallback, useState } from "react";
import {
  applyPreset,
  deletePreset,
  listPresets,
  savePreset,
  type ApplyPresetResult,
  type PresetsView,
  type Problem,
  type Spec,
} from "../../api";

/**
 * 预设面板的数据：清单（含坏条目提示）+ 保存 / 删除 / 套用。
 *
 * 清单的唯一来源是 `list_presets`；显示名由 Rust 给，这里不截字。
 */

export type PresetsState = {
  view: PresetsView | null;
  loading: boolean;
  reload: () => Promise<void>;
  save: (draft: {
    id?: string;
    name: string | null;
    text: string;
    images: Spec[];
  }) => Promise<{ id: string | null; problems: Problem[] }>;
  remove: (id: string) => Promise<Problem[]>;
  apply: (id: string) => Promise<ApplyPresetResult>;
};

export function usePresets(): PresetsState {
  const [view, setView] = useState<PresetsView | null>(null);
  const [loading, setLoading] = useState(false);

  const reload = useCallback(async () => {
    setLoading(true);
    try {
      setView(await listPresets());
    } finally {
      setLoading(false);
    }
  }, []);

  const save = useCallback<PresetsState["save"]>(
    async (draft) => {
      const result = await savePreset(draft);
      await reload();
      return { id: result.id, problems: result.problems };
    },
    [reload],
  );

  const remove = useCallback(
    async (id: string) => {
      try {
        await deletePreset(id);
        await reload();
        return [];
      } catch (failure) {
        return [
          {
            kind: "storage",
            message: (failure as { message?: string }).message ?? String(failure),
            detail: null,
            retryable: false,
            field: null,
            allowed: [],
            alternatives: [],
            subject: null,
            at: Date.now(),
          } satisfies Problem,
        ];
      }
    },
    [reload],
  );

  const apply = useCallback((id: string) => applyPreset(id), []);

  return { view, loading, reload, save, remove, apply };
}
