import { useCallback, useEffect, useMemo, useState } from "react";
import { RefreshCw } from "lucide-react";
import {
  inspectAssets,
  type LibraryItem,
  type Problem,
  type Spec,
} from "../../api";
import { LibraryGrid } from "../../components/media/LibraryGrid";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import { CONTROL_CLASS } from "../../components/ui/Field";
import { ConfirmFooter, Modal } from "../../components/ui/Modal";
import { useToast } from "../../components/ui/Toast";
import { useImageIntake } from "../../hooks/useImageIntake";
import { specPaths } from "../../lib/intake";
import { filterByName } from "../../lib/library";
import { useLibrary } from "./useLibrary";

/**
 * 素材库弹窗：网格 + 文件名过滤 + 加图 + 删文件 + 点一张进素材槽。
 *
 * 能不能点由后端 `usable` 决定；面板不判断格式、不 stat 文件。
 * 「库就是目录」——这里没有任何导入索引的动作。
 */

export type LibraryPanelProps = {
  open: boolean;
  onClose: () => void;
  /** 选中一张可用图片：交给编辑区塞进素材槽。 */
  onPickSpec: (spec: Spec) => void;
};

export function LibraryPanel({ open, onClose, onPickSpec }: LibraryPanelProps) {
  const toast = useToast();
  const library = useLibrary();
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [pendingDelete, setPendingDelete] = useState<LibraryItem | null>(null);

  useEffect(() => {
    if (open) void library.reload();
    // 每次打开重扫目录：文件管理器里加了图，重开就能看见。
  }, [open, library.reload]);

  const visible = useMemo(
    () => filterByName(library.items, query),
    [library.items, query],
  );

  const onSpecs = useCallback(
    async (specs: Spec[], problems: Problem[]) => {
      for (const problem of problems) toast.push(problem.message, "error");
      const paths = specPaths(specs);
      if (paths.length === 0) return;
      setBusy(true);
      try {
        const found = await library.add(paths);
        for (const problem of found) toast.push(problem.message, "error");
        if (found.length === 0) toast.push(`已加进素材库 ${paths.length} 张`, "success");
      } finally {
        setBusy(false);
      }
    },
    [library.add, toast],
  );
  const intakeSpecs = useCallback(
    (specs: Spec[], problems: Problem[]) => void onSpecs(specs, problems),
    [onSpecs],
  );

  // 素材库不显示「加图」块：只接粘贴与拖入，再由既有 library.add 复制进库。
  const { targetRef } = useImageIntake(intakeSpecs, { enabled: open });

  const use = async (item: LibraryItem) => {
    if (!item.usable) return;
    const { specs, problems } = await inspectAssets([item.absPath]);
    for (const problem of problems) toast.push(problem.message, "error");
    const spec = specs[0];
    if (spec) {
      onPickSpec(spec);
      onClose();
    }
  };

  const confirmDelete = async () => {
    if (!pendingDelete) return;
    const problems = await library.remove(pendingDelete.name);
    for (const problem of problems) toast.push(problem.message, "error");
    setPendingDelete(null);
  };

  return (
    <Modal
      open={open}
      title="素材库"
      description="放进去的图片，以后任何一条任务都能直接取。"
      onClose={onClose}
      size="panel"
      footer={
        <>
          <span className="mr-auto text-[11px] text-[var(--color-faint)]">
            {library.loading
              ? "正在读目录…"
              : `${library.items.length} 个文件 · 其中 ${library.items.filter((item) => item.usable).length} 张可用`}
          </span>
          <Button variant="secondary" onClick={() => void library.reload()} icon={<RefreshCw size={14} />}>
            重读
          </Button>
        </>
      }
    >
      <div ref={targetRef} className="flex flex-col gap-3">
        <input
          className={CONTROL_CLASS}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="按文件名过滤"
        />

        {library.error ? (
          <EmptyState
            tone="error"
            title="素材库读不出来"
            description={library.error}
            action={
              <Button variant="secondary" onClick={() => void library.reload()}>
                重试
              </Button>
            }
          />
        ) : visible.length === 0 ? (
          <EmptyState
            title={query ? "没有匹配的文件" : "素材库是空的"}
            description={
              query
                ? "换个关键词试试。"
                : "点「加图」选文件、粘贴剪贴板图片，或把图片拖进面板。"
            }
          />
        ) : (
          <div className="pr-1">
            <LibraryGrid
              items={visible}
              thumbs={library.thumbs}
              onPick={(item) => void use(item)}
              onDelete={(item) => setPendingDelete(item)}
              busy={busy}
            />
          </div>
        )}
      </div>

      <Modal
        open={pendingDelete !== null}
        title="从素材库删掉"
        description={
          pendingDelete
            ? `${pendingDelete.name} 会被删掉。正在用它编辑的那条会显示破图。`
            : ""
        }
        onClose={() => setPendingDelete(null)}
        footer={<ConfirmFooter confirmLabel="删掉" danger onCancel={() => setPendingDelete(null)} onConfirm={() => void confirmDelete()} />}
      >
        <p className="text-[13px] text-[var(--color-muted)]">
          不会检查还有没有任务在用 —— 编辑区里那张会变破图，你一眼能看见。
        </p>
      </Modal>
    </Modal>
  );
}
