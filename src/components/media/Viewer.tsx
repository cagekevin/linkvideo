import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { Maximize2, X } from "lucide-react";

/**
 * 全局看图：任何组件拿到图片地址就能 `useViewer().open({ src })`。
 *
 * 唯一入口在 `ViewerProvider`：Esc / 点遮罩关闭，「适应窗口 / 原始大小」切换。
 * 各组件不再各写一个弹层（plan §6.6：弹层只在 Modal 与这里）。
 */

export type ViewerItem = {
  src: string;
  title?: string;
};

type ViewerApi = { open: (item: ViewerItem) => void };

const ViewerContext = createContext<ViewerApi | null>(null);

export function useViewer(): ViewerApi {
  const api = useContext(ViewerContext);
  if (!api) throw new Error("useViewer 必须在 ViewerProvider 内使用");
  return api;
}

export function ViewerProvider({ children }: { children: ReactNode }) {
  const [item, setItem] = useState<ViewerItem | null>(null);
  const [actual, setActual] = useState(false);

  const open = useCallback((next: ViewerItem) => {
    setActual(false);
    setItem(next);
  }, []);

  const api = useMemo(() => ({ open }), [open]);

  useEffect(() => {
    if (!item) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setItem(null);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [item]);

  return (
    <ViewerContext.Provider value={api}>
      {children}
      {item ? (
        <div
          className="fixed inset-0 z-[70] flex flex-col bg-black/85"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) setItem(null);
          }}
        >
          <div className="flex shrink-0 items-center justify-between gap-3 px-4 py-2 text-white/80">
            <span className="truncate text-[12px]">{item.title ?? ""}</span>
            <div className="flex items-center gap-1">
              <button
                type="button"
                onClick={() => setActual((value) => !value)}
                className="flex h-7 items-center gap-1.5 rounded-[8px] px-2 text-[12px] text-white/80 hover:bg-white/10 hover:text-white"
              >
                <Maximize2 size={14} />
                {actual ? "适应窗口" : "原始大小"}
              </button>
              <button
                type="button"
                onClick={() => setItem(null)}
                className="flex h-7 items-center gap-1.5 rounded-[8px] px-2 text-[12px] text-white/80 hover:bg-white/10 hover:text-white"
              >
                <X size={14} />
                关闭
              </button>
            </div>
          </div>
          <div className="flex min-h-0 flex-1 items-center justify-center overflow-auto p-4">
            <img
              src={item.src}
              alt=""
              draggable={false}
              className={actual ? "max-w-none" : "max-h-full max-w-full object-contain"}
            />
          </div>
        </div>
      ) : null}
    </ViewerContext.Provider>
  );
}
