import { useEffect, useState } from "react";
import { ImagePlus, Pencil, Plus, Trash2, X } from "lucide-react";
import {
  inspectAssets,
  pickImages,
  type PresetView,
  type Spec,
} from "../../api";
import { Thumb } from "../../components/media/Thumb";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import { CONTROL_CLASS, Field } from "../../components/ui/Field";
import { ConfirmFooter, Modal } from "../../components/ui/Modal";
import { useToast } from "../../components/ui/Toast";
import { usePresets } from "./usePresets";

/**
 * 预设弹窗：列表态 / 编辑态互斥。
 *
 * 列表态点一张 = 直接取用（编辑区非空时先确认）；编辑态填名字 + 正文 + 素材。
 * 显示名来自后端 `displayName`，这里不截字。
 */

export type PresetsPanelProps = {
  open: boolean;
  onClose: () => void;
  /** 编辑区此刻是否非空（读镜像，不持有副本）：非空时取用预设要先确认。 */
  editorNonEmpty: () => boolean;
  confirmOverwrite: boolean;
  onApply: (text: string, specs: Spec[]) => void;
  /** 非空 = 打开时直接进编辑态，用编辑区内容预填。 */
  seed: { text: string; images: Spec[] } | null;
};

type Editing = {
  id?: string;
  name: string;
  text: string;
  images: Spec[];
};

export function PresetsPanel({
  open,
  onClose,
  editorNonEmpty,
  confirmOverwrite,
  onApply,
  seed,
}: PresetsPanelProps) {
  const toast = useToast();
  const presets = usePresets();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [pendingApply, setPendingApply] = useState<PresetView | null>(null);
  const [pendingDelete, setPendingDelete] = useState<PresetView | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!open) return;
    void presets.reload();
    setEditing(seed ? { name: "", text: seed.text, images: seed.images } : null);
    // seed 只在打开那一刻用一次。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(() => {
    if (open && presets.view?.notice) toast.push(presets.view.notice, "error");
    // 坏条目提示每次打开说一次。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, presets.view?.notice]);

  const usePreset = async (preset: PresetView) => {
    const result = await presets.apply(preset.id);
    onApply(result.text, result.specs);
    if (result.message) toast.push(result.message, "error");
    onClose();
  };

  const requestApply = (preset: PresetView) => {
    if (editorNonEmpty() && confirmOverwrite) {
      setPendingApply(preset);
      return;
    }
    void usePreset(preset);
  };

  const addImages = async () => {
    if (!editing) return;
    const paths = await pickImages();
    if (paths.length === 0) return;
    const { specs, problems } = await inspectAssets(paths);
    for (const problem of problems) toast.push(problem.message, "error");
    setEditing({ ...editing, images: [...editing.images, ...specs] });
  };

  const saveEditing = async () => {
    if (!editing) return;
    setBusy(true);
    try {
      const { id, problems } = await presets.save({
        id: editing.id,
        name: editing.name.trim() === "" ? null : editing.name,
        text: editing.text,
        images: editing.images,
      });
      for (const problem of problems) toast.push(problem.message, "error");
      if (id) {
        toast.push("预设已保存", "success");
        setEditing(null);
      }
    } finally {
      setBusy(false);
    }
  };

  const confirmDelete = async () => {
    if (!pendingDelete) return;
    const problems = await presets.remove(pendingDelete.id);
    for (const problem of problems) toast.push(problem.message, "error");
    setPendingDelete(null);
  };

  return (
    <Modal
      open={open}
      title={editing ? (editing.id ? "修改预设" : "新建预设") : "预设"}
      description={editing ? "正文必填；名字可以留空。" : "点一张 = 把正文和素材一起填进编辑区。"}
      onClose={onClose}
      footer={
        editing ? (
          <>
            <Button variant="ghost" onClick={() => setEditing(null)} className="mr-auto">
              返回列表
            </Button>
            <Button variant="secondary" onClick={onClose}>
              取消
            </Button>
            <Button variant="primary" onClick={() => void saveEditing()} disabled={busy}>
              保存
            </Button>
          </>
        ) : (
          <>
            <span className="mr-auto text-[11px] text-[var(--color-faint)]">
              {presets.loading ? "正在读清单…" : `${presets.view?.presets.length ?? 0} 条预设`}
            </span>
            <Button
              variant="primary"
              icon={<Plus size={14} />}
              onClick={() => setEditing({ name: "", text: "", images: [] })}
            >
              新建
            </Button>
          </>
        )
      }
    >
      {editing ? (
        <div className="flex flex-col gap-3">
          <Field label="名字" hint="留空时用正文首行前 16 字">
            <input
              className={CONTROL_CLASS}
              value={editing.name}
              onChange={(event) => setEditing({ ...editing, name: event.target.value })}
              placeholder="开箱视频"
            />
          </Field>
          <Field label="正文">
            <textarea
              className={`${CONTROL_CLASS} min-h-[120px] resize-y`}
              value={editing.text}
              onChange={(event) => setEditing({ ...editing, text: event.target.value })}
              placeholder="镜头缓慢推进，人物转头看镜头，自然光"
            />
          </Field>
          <Field label="素材" hint="跟提示词一起存；套用时缺的会跳过">
            <div className="flex flex-wrap items-center gap-2">
              {editing.images.map((spec, index) => (
                <div key={`${index}-${spec.source.type}`} className="relative">
                  <Thumb
                    absPath={spec.source.type === "local" ? spec.source.path : null}
                    kind="image"
                    className="h-14 w-14 rounded-[8px]"
                  />
                  <Button
                    variant="icon"
                    size="sm"
                    className="absolute -right-1 -top-1 h-5 w-5 bg-black/60 text-white"
                    icon={<X size={11} />}
                    onClick={() =>
                      setEditing({
                        ...editing,
                        images: editing.images.filter((_, position) => position !== index),
                      })
                    }
                  >
                    移除
                  </Button>
                </div>
              ))}
              <Button variant="secondary" icon={<ImagePlus size={14} />} onClick={() => void addImages()}>
                加图
              </Button>
            </div>
          </Field>
        </div>
      ) : presets.view && presets.view.presets.length > 0 ? (
        <div className="grid grid-cols-4 gap-3">
          {presets.view.presets.map((preset) => (
            <div key={preset.id} className="group relative">
              <button
                type="button"
                onClick={() => requestApply(preset)}
                title={preset.text}
                className="block w-full overflow-hidden rounded-[10px] border border-black/[0.08] text-left transition-colors hover:border-[var(--color-primary)]/40"
              >
                <Thumb
                  absPath={preset.thumb}
                  kind="image"
                  className="h-16 w-full"
                />
                <span className="block truncate px-1.5 py-1 text-[11px] text-[var(--color-muted)]">
                  {preset.displayName}
                </span>
                {preset.missing > 0 ? (
                  <span className="block px-1.5 pb-1 text-[10px] text-[var(--color-danger)]">
                    缺 {preset.missing} 个素材
                  </span>
                ) : null}
              </button>
              <span className="absolute right-1 top-1 flex gap-1 opacity-0 transition-opacity group-hover:opacity-100">
                <Button
                  variant="icon"
                  size="sm"
                  className="h-6 w-6 bg-black/55 text-white hover:bg-black/70"
                  icon={<Pencil size={11} />}
                  onClick={() =>
                    setEditing({
                      id: preset.id,
                      name: preset.name ?? "",
                      text: preset.text,
                      images: [],
                    })
                  }
                >
                  修改
                </Button>
                <Button
                  variant="icon"
                  size="sm"
                  className="h-6 w-6 bg-black/55 text-white hover:bg-black/70"
                  icon={<Trash2 size={11} />}
                  onClick={() => setPendingDelete(preset)}
                >
                  删除
                </Button>
              </span>
            </div>
          ))}
        </div>
      ) : (
        <EmptyState
          title="还没有预设"
          description="把常用的镜头语言存下来，下次一键取用。"
          action={
            <Button variant="primary" onClick={() => setEditing({ name: "", text: "", images: [] })}>
              新建
            </Button>
          }
        />
      )}

      <Modal
        open={pendingApply !== null}
        title="覆盖编辑区？"
        description="编辑区现在有内容，取用预设会把它替换掉。"
        onClose={() => setPendingApply(null)}
        footer={
          <ConfirmFooter
            confirmLabel="覆盖"
            onCancel={() => setPendingApply(null)}
            onConfirm={() => {
              const preset = pendingApply;
              setPendingApply(null);
              if (preset) void usePreset(preset);
            }}
          />
        }
      >
        <p className="text-[13px] text-[var(--color-muted)]">
          可以在设置里关掉这个确认。
        </p>
      </Modal>

      <Modal
        open={pendingDelete !== null}
        title="删除预设"
        description={pendingDelete ? `「${pendingDelete.displayName}」会被删掉，素材副本一起删。` : ""}
        onClose={() => setPendingDelete(null)}
        footer={
          <ConfirmFooter
            confirmLabel="删除"
            danger
            onCancel={() => setPendingDelete(null)}
            onConfirm={() => void confirmDelete()}
          />
        }
      >
        <p className="text-[13px] text-[var(--color-muted)]">
          已经加进待发或发布过的任务不受影响。
        </p>
      </Modal>
    </Modal>
  );
}
