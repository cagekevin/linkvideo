import { X } from "lucide-react";
import { resumeQueue } from "../../api";
import type { UiState } from "../../api";
import { Button } from "../../components/ui/Button";
import { pauseText } from "../../lib/status";
import { refresh } from "../../state/store";

/**
 * 顶栏下面那几条状态带：发布进度、离线、队列暂停、上次异常退出。
 *
 * 只读 `UiState`，不自己算进度、不缓存状态；关掉异常横幅是会话态（父组件的 `abnormalDismissed`）。
 * 从 `AppShell` 抽出来只为让骨架组件回到能一眼看完的体量（`TD-04-2`）。
 */
export function ShellBanners({
  state,
  abnormalDismissed,
  onDismissAbnormal,
}: {
  state: UiState | null;
  abnormalDismissed: boolean;
  onDismissAbnormal: () => void;
}) {
  return (
    <>
      {/* 发布进度：只读 `UiState.publish`（真源在 Runner），事件只触发重拉。 */}
      {state?.publish ? (
        <div className="h-0.5 w-full shrink-0 bg-black/[0.06]">
          <div
            className="h-full bg-[var(--color-primary)] transition-[width] duration-300"
            style={{
              width: `${(state.publish.done / Math.max(1, state.publish.total)) * 100}%`,
            }}
          />
        </div>
      ) : null}

      {/* 离线灰条：只读 `UiState.online`；目录 problems 不参与（plan 07 §0.7）。 */}
      {state && !state.online ? (
        <div className="flex shrink-0 items-center gap-2 bg-black/[0.04] px-3 py-1 text-[11.5px] text-[var(--color-muted)]">
          <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-faint)]" />
          离线 · 历史记录和待发正常可用，发布需要联网
        </div>
      ) : null}

      {/* 本机脚本接口没起来：界面照常，只是外部脚本连不上（PRD §17）。 */}
      {state && !state.localHttp.running ? (
        <div className="flex shrink-0 items-center gap-2 bg-black/[0.04] px-3 py-1 text-[11.5px] text-[var(--color-muted)]">
          <span>本地脚本接口未启动：{state.localHttp.problem ?? "未知原因"}</span>
        </div>
      ) : null}

      {state?.paused ? (
        <div className="flex shrink-0 items-center gap-2 bg-[var(--color-warning-soft)] px-3 py-1 text-[11.5px] text-[var(--color-warning)]">
          <span>队列已暂停：{pauseText(state.paused)}</span>
          <span className="flex-1" />
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void resumeQueue().then(refresh).catch(() => refresh())}
          >
            继续
          </Button>
        </div>
      ) : null}

      {state?.abnormalExit && !abnormalDismissed ? (
        <div className="flex shrink-0 items-center gap-2 bg-[var(--color-danger-soft)] px-3 py-1 text-[11.5px] text-[var(--color-danger)]">
          <span>
            上次运行异常结束：{state.abnormalExit.rolledBack} 条停在「提交中」，已回退为「排队中」
            {state.abnormalExit.mayDoubleCharge > 0
              ? `；其中 ${state.abnormalExit.mayDoubleCharge} 条可能已建单，重提会再扣一次`
              : ""}
          </span>
          <span className="flex-1" />
          <Button
            variant="icon"
            size="sm"
            icon={<X size={12} />}
            onClick={onDismissAbnormal}
          >
            关闭
          </Button>
        </div>
      ) : null}
    </>
  );
}
