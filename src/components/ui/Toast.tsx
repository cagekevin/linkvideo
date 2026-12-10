import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { CheckCircle2, Info, TriangleAlert } from "lucide-react";

/**
 * 全应用唯一提示条容器。组件只调 `useToast().push(...)`，不自建浮层。
 * 上限 3 条、4.5 秒自动消失；同一文案重复触发只续期，不堆叠。
 */

export type ToastTone = "info" | "success" | "error";

type ToastItem = { id: number; message: string; tone: ToastTone };

type ToastApi = { push: (message: string, tone?: ToastTone) => void };

const ToastContext = createContext<ToastApi | null>(null);

const TONE = {
  info: { icon: Info, color: "text-[var(--color-muted)]" },
  success: { icon: CheckCircle2, color: "text-[var(--color-success)]" },
  error: { icon: TriangleAlert, color: "text-[var(--color-danger)]" },
} as const;

export function ToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<ToastItem[]>([]);
  const nextId = useRef(1);
  const timers = useRef(new Map<number, number>());

  const dismiss = useCallback((id: number) => {
    const timer = timers.current.get(id);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      timers.current.delete(id);
    }
    setItems((previous) => previous.filter((item) => item.id !== id));
  }, []);

  const push = useCallback(
    (message: string, tone: ToastTone = "info") => {
      setItems((previous) => {
        const existing = previous.find(
          (item) => item.message === message && item.tone === tone,
        );
        if (existing) {
          const timer = timers.current.get(existing.id);
          if (timer !== undefined) window.clearTimeout(timer);
          timers.current.set(
            existing.id,
            window.setTimeout(() => dismiss(existing.id), 4500),
          );
          return previous;
        }
        const item = { id: nextId.current++, message, tone };
        timers.current.set(
          item.id,
          window.setTimeout(() => dismiss(item.id), 4500),
        );
        return [...previous.slice(-2), item];
      });
    },
    [dismiss],
  );

  const api = useMemo(() => ({ push }), [push]);

  return (
    <ToastContext.Provider value={api}>
      {children}
      <div className="pointer-events-none fixed left-1/2 top-14 z-[60] flex -translate-x-1/2 flex-col items-center gap-2">
        {items.map((item) => {
          const { icon: Icon, color } = TONE[item.tone];
          return (
            <div
              key={item.id}
              className="pointer-events-auto flex max-w-[70ch] items-start gap-2 rounded-[10px] bg-[var(--color-ink)] px-3 py-2 text-[12px] text-white shadow-[var(--shadow-dialog)] backdrop-blur"
            >
              <Icon size={14} className={`mt-0.5 shrink-0 ${color}`} />
              <span className="leading-[17px]">{item.message}</span>
            </div>
          );
        })}
      </div>
    </ToastContext.Provider>
  );
}

export function useToast(): ToastApi {
  const api = useContext(ToastContext);
  if (!api) throw new Error("useToast 必须在 ToastProvider 内使用");
  return api;
}
