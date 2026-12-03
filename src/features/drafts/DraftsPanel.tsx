import { useEffect, useState } from "react";
import { ArrowUpToLine, Copy, GripVertical, Inbox, Pencil, Trash2 } from "lucide-react";
import {
  copyDraft,
  deleteTasks,
  publishDrafts,
  quotePublish,
  reorderDrafts,
  type Problem,
  type TaskView,
} from "../../api";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { EmptyState } from "../../components/ui/EmptyState";
import { ConfirmFooter, Modal } from "../../components/ui/Modal";
import { StatusBadge } from "../../components/ui/StatusBadge";
import { useToast } from "../../components/ui/Toast";
import { toneOf } from "../../lib/status";
import { refresh } from "../../state/store";
import { isSameOrder, moveId, moveToTop } from "./order";

/**
 * 待发列表：勾选、展开详情、拖拽排序、置顶、复制、删除、批量改参数。
 *
 * 顺序只来自 `get_state.drafts`（Rust 已按 seq 排好），这里不排序；
 * 拖拽只算 id 列表，提交的永远是完整集合（后端要求集合相等）。
 */

export type DraftsPanelProps = {
  drafts: TaskView[];
  editingId: string | null;
  /** 设置里的「发布前二次确认」；关掉时算得出价就直接发。 */
  confirmBeforePublish: boolean;
  onEdit: (id: string) => void;
  /** 批量改参数复用编辑区的表单：把选中的 id 交给外层。 */
  onApplyParams: (ids: string[]) => void;
};

export function DraftsPanel({
  drafts,
  editingId,
  confirmBeforePublish,
  onEdit,
  onApplyParams,
}: DraftsPanelProps) {
  const toast = useToast();
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [dragging, setDragging] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [publishOpen, setPublishOpen] = useState(false);
  const [publishTotal, setPublishTotal] = useState<number | null>(null);
  const [publishProblems, setPublishProblems] = useState<Problem[]>([]);
  const [busy, setBusy] = useState(false);

  const ids = drafts.map((draft) => draft.id);
  const selectedIds = drafts
    .filter((draft) => selected.has(draft.id))
    .map((draft) => draft.id);

  // 记录被发布或删除后，勾选与展开跟着收掉，不留指向不存在条目的 id。
  useEffect(() => {
    const alive = new Set(drafts.map((draft) => draft.id));
    setSelected((previous) => {
      const next = new Set([...previous].filter((id) => alive.has(id)));
      return next.size === previous.size ? previous : next;
    });
    setExpanded((previous) => {
      const next = new Set([...previous].filter((id) => alive.has(id)));
      return next.size === previous.size ? previous : next;
    });
  }, [drafts]);

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    try {
      await action();
    } catch (error) {
      toast.push((error as { message?: string }).message ?? String(error), "error");
    } finally {
      setBusy(false);
      refresh();
    }
  };

  const toggleSelected = (id: string) => {
    setSelected((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const toggleExpanded = (id: string) => {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const submitOrder = (next: string[]) => {
    if (isSameOrder(next, ids)) return;
    void run(async () => {
      await reorderDrafts(next);
    });
  };

  const copy = (id: string) =>
    void run(async () => {
      await copyDraft(id);
      toast.push("已复制", "success");
    });

  const top = (id: string) => submitOrder(moveToTop(ids, id));

  const drop = (targetId: string) => {
    const source = dragging;
    setDragging(null);
    setOver(null);
    if (!source || source === targetId) return;
    submitOrder(moveId(ids, ids.indexOf(source), ids.indexOf(targetId)));
  };

  const remove = (id: string) =>
    void run(async () => {
      const result = await deleteTasks([id]);
      setSelected((previous) => {
        const next = new Set(previous);
        next.delete(id);
        return next;
      });
      const skipped = result.skipped.length > 0;
      toast.push(skipped ? "这条还在跑，已跳过" : "已移出待发", skipped ? "error" : "success");
    });

  const removeSelected = () => {
    const target = selectedIds;
    void run(async () => {
      const result = await deleteTasks(target);
      setConfirmDelete(false);
      setSelected(new Set());
      const skipped = result.skipped.length > 0;
      toast.push(
        skipped
          ? `已删 ${result.deleted.length} 条，跳过 ${result.skipped.length} 条（还在跑）`
          : `已删 ${result.deleted.length} 条`,
        skipped ? "error" : "success",
      );
    });
  };

  /** 发布前先要预估：算不出价就只弹问题、不给确认按钮（PRD §8 整批拒绝）。 */
  const startPublish = () =>
    void run(async () => {
      const response = await quotePublish(ids);
      setPublishTotal(response.total);
      setPublishProblems(response.problems);
      if (response.problems.length > 0 || response.total === null) {
        setPublishOpen(true);
        return;
      }
      if (!confirmBeforePublish) {
        const result = await publishDrafts(ids);
        toast.push(`已开始发布（${result.batchId}）`, "success");
        return;
      }
      setPublishOpen(true);
    });

  const confirmPublish = () =>
    void run(async () => {
      const result = await publishDrafts(ids);
      setPublishOpen(false);
      setSelected(new Set());
      toast.push(`已开始发布（${result.batchId}）`, "success");
    });

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {selected.size > 0 ? (
        <div className="mx-2 mb-1.5 flex items-center gap-1.5 rounded-[8px] bg-[var(--color-subtle)] px-2 py-1.5">
          <span className="text-[11.5px] text-[var(--color-muted)]">
            已选 {selected.size} 条
          </span>
          <span className="flex-1" />
          <Button
            variant="secondary"
            size="sm"
            onClick={() => onApplyParams(selectedIds)}
          >
            改参数
          </Button>
          <Button
            variant="danger"
            size="sm"
            disabled={busy}
            onClick={() => setConfirmDelete(true)}
          >
            删除
          </Button>
          <Button variant="ghost" size="sm" onClick={() => setSelected(new Set())}>
            取消选择
          </Button>
        </div>
      ) : null}

      <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
        {drafts.length === 0 ? (
          <EmptyState
            icon={<Inbox size={18} />}
            title="待发为空"
            description="在右边填好一条，点「加入待发」。"
          />
        ) : (
          <div className="flex flex-col gap-1.5">
            {drafts.map((draft) => {
              const state =
                editingId === draft.id
                  ? "editing"
                  : selected.has(draft.id) || (over === draft.id && dragging !== null)
                    ? "selected"
                    : "normal";
              return (
                <Card
                  key={draft.id}
                  state={state}
                  draggable
                  onDragStart={() => setDragging(draft.id)}
                  onDragEnd={() => {
                    setDragging(null);
                    setOver(null);
                  }}
                  onDragOver={(event) => {
                    event.preventDefault();
                    setOver(draft.id);
                  }}
                  onDragLeave={() => setOver((current) => (current === draft.id ? null : current))}
                  onDrop={(event) => {
                    event.preventDefault();
                    drop(draft.id);
                  }}
                  onDoubleClick={() => onEdit(draft.id)}
                  className={`group cursor-grab px-2.5 py-2 ${
                    dragging === draft.id ? "opacity-60" : ""
                  }`}
                >
                  <div className="flex items-start gap-1.5">
                    <GripVertical
                      size={13}
                      className="mt-1 shrink-0 text-[var(--color-faint)]"
                      aria-hidden="true"
                    />
                    <input
                      type="checkbox"
                      checked={selected.has(draft.id)}
                      onChange={() => toggleSelected(draft.id)}
                      aria-label="选择这条待发"
                      className="mt-1 shrink-0"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center justify-between gap-2">
                        <StatusBadge
                          tone={toneOf(draft.status)}
                          label={draft.statusLabel}
                          variant="plain"
                        />
                        <span className="truncate text-[11px] text-[var(--color-faint)]">
                          {draft.modelName} · {draft.resolution} · {draft.duration}s
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() => toggleExpanded(draft.id)}
                        className="mt-1 block w-full text-left"
                      >
                        <p
                          className={`text-[12px] leading-[17px] text-[var(--color-ink)] ${
                            expanded.has(draft.id) ? "whitespace-pre-wrap" : "line-clamp-2"
                          }`}
                        >
                          {draft.prompt}
                        </p>
                      </button>
                      {expanded.has(draft.id) ? (
                        <p className="mt-1 text-[11px] text-[var(--color-muted)]">
                          {draft.images.length} 张图 · 语音 {draft.voice ? "开" : "关"}
                        </p>
                      ) : null}
                    </div>
                  </div>

                  <div className="mt-1.5 flex items-center justify-end gap-0.5 opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100">
                    <Button
                      variant="icon"
                      size="sm"
                      icon={<Pencil size={13} />}
                      onClick={() => onEdit(draft.id)}
                    >
                      编辑
                    </Button>
                    <Button
                      variant="icon"
                      size="sm"
                      disabled={busy}
                      icon={<Copy size={13} />}
                      onClick={() => copy(draft.id)}
                    >
                      复制
                    </Button>
                    <Button
                      variant="icon"
                      size="sm"
                      disabled={busy}
                      icon={<ArrowUpToLine size={13} />}
                      onClick={() => top(draft.id)}
                    >
                      置顶
                    </Button>
                    <Button
                      variant="danger"
                      size="sm"
                      disabled={busy}
                      icon={<Trash2 size={13} />}
                      onClick={() => remove(draft.id)}
                    >
                      删除
                    </Button>
                  </div>
                </Card>
              );
            })}
          </div>
        )}
      </div>

      <div className="shrink-0 border-t border-black/[0.06] px-2 py-1.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-[11.5px] text-[var(--color-muted)]">
            待发 {drafts.length} 条
          </span>
          <Button
            variant="primary"
            size="sm"
            disabled={busy || drafts.length === 0}
            onClick={startPublish}
          >
            发布
          </Button>
        </div>
      </div>

      <Modal
        open={confirmDelete}
        title="删除待发"
        description={`将删除选中的 ${selectedIds.length} 条待发；还在跑的条目会跳过。删除后不可撤销。`}
        dismissible={!busy}
        onClose={() => setConfirmDelete(false)}
        footer={
          <ConfirmFooter
            confirmLabel="删除"
            danger
            disabled={busy}
            onCancel={() => setConfirmDelete(false)}
            onConfirm={removeSelected}
          />
        }
      />

      <Modal
        open={publishOpen}
        title="发布待发"
        description={
          publishProblems.length > 0
            ? "这批里有算不出价或素材不在的条目，整批不能发布。"
            : `共 ${drafts.length} 条，预估 ${publishTotal ?? 0} 点。发布后待发清空，开始逐条提交。`
        }
        dismissible={!busy}
        onClose={() => setPublishOpen(false)}
        footer={
          publishProblems.length > 0 ? (
            <Button variant="ghost" onClick={() => setPublishOpen(false)}>
              关闭
            </Button>
          ) : (
            <ConfirmFooter
              confirmLabel="发布"
              disabled={busy}
              onCancel={() => setPublishOpen(false)}
              onConfirm={confirmPublish}
            />
          )
        }
      >
        {publishProblems.length > 0 ? (
          <ul className="flex max-h-56 flex-col gap-1 overflow-y-auto text-[11.5px] text-[var(--color-danger)]">
            {publishProblems.slice(0, 8).map((problem) => (
              <li key={problem.message}>· {problem.message}</li>
            ))}
            {publishProblems.length > 8 ? (
              <li>… 还有 {publishProblems.length - 8} 条</li>
            ) : null}
          </ul>
        ) : null}
      </Modal>
    </div>
  );
}
