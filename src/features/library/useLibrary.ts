import { useCallback, useState } from "react";
import {
  addToLibrary,
  deleteLibraryItem,
  libraryThumbs,
  listLibrary,
  type LibraryItem,
  type Problem,
} from "../../api";

/**
 * 素材库面板的数据：清单 + 缩略图（分批取）。
 *
 * 这里是会话态投影，不是第二份真值：清单的唯一来源是 `list_library`（目录本身）。
 * 分批常量只在这里 —— 它是滚动节奏，不是 invoke 契约。
 */

export const LIBRARY_THUMB_BATCH = 200;

export type LibraryState = {
  items: LibraryItem[];
  thumbs: Record<string, string | null>;
  loading: boolean;
  error: string | null;
  reload: () => Promise<void>;
  add: (paths: string[]) => Promise<Problem[]>;
  remove: (name: string) => Promise<Problem[]>;
};

export function useLibrary(): LibraryState {
  const [items, setItems] = useState<LibraryItem[]>([]);
  const [thumbs, setThumbs] = useState<Record<string, string | null>>({});
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const { items: scanned } = await listLibrary();
      setItems(scanned);

      const found: Record<string, string | null> = {};
      for (let start = 0; start < scanned.length; start += LIBRARY_THUMB_BATCH) {
        const names = scanned
          .slice(start, start + LIBRARY_THUMB_BATCH)
          .map((item) => item.name);
        const { thumbs: batch } = await libraryThumbs(names);
        for (const thumb of batch) found[thumb.name] = thumb.absPath;
      }
      setThumbs(found);
    } catch (failure) {
      setError((failure as { message?: string }).message ?? String(failure));
    } finally {
      setLoading(false);
    }
  }, []);

  const add = useCallback(
    async (paths: string[]) => {
      const { problems } = await addToLibrary(paths);
      await reload();
      return problems;
    },
    [reload],
  );

  const remove = useCallback(
    async (name: string) => {
      try {
        await deleteLibraryItem(name);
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

  return { items, thumbs, loading, error, reload, add, remove };
}
