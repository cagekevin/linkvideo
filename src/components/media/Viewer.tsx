import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { addToLibrary } from "../../api";

/**
 * 全局媒体查看器：图片和视频共用一套外壳，用 `kind` 分。
 *
 * 外壳照 lovart（stage + 右上 × + 底部胶囊工具栏 + 右下尺寸）：
 * · image → 适应窗口 / 实际大小两档，实际大小靠容器原生滚动；
 * · video → 原生控件 + 空格暂停，没有缩放档位。
 * 各组件不再各写弹层；唯一入口是 `useViewer().open({ src, kind })`。
 */

export type ViewerKind = "image" | "video";

export type ViewerItem = {
  src: string;
  kind: ViewerKind;
  /** 有提示词时才出「复制提示词」。 */
  prompt?: string;
  /** 本机绝对路径；有才能「添加到素材库」。 */
  absPath?: string | null;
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
  const [dims, setDims] = useState("");
  const [copied, setCopied] = useState<"" | "已复制" | "复制失败">("");
  const [added, setAdded] = useState<"" | "已添加" | "添加失败">("");
  const videoRef = useRef<HTMLVideoElement>(null);

  const open = useCallback((next: ViewerItem) => {
    setActual(false);
    setDims("");
    setCopied("");
    setAdded("");
    setItem(next);
  }, []);

  const api = useMemo(() => ({ open }), [open]);

  const close = useCallback(() => {
    setItem(null);
    setDims("");
    setCopied("");
  }, []);

  useEffect(() => {
    if (!item) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        close();
        return;
      }
      if (event.code !== "Space" || item.kind !== "video") return;
      const tag = (event.target as HTMLElement | null)?.tagName;
      // 按钮/输入框自己的空格语义不抢。
      if (tag === "BUTTON" || tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      event.preventDefault();
      const element = videoRef.current;
      if (!element) return;
      if (element.paused) void element.play();
      else element.pause();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [item, close]);

  const copyPrompt = async () => {
    try {
      await navigator.clipboard.writeText(item?.prompt ?? "");
      setCopied("已复制");
    } catch {
      setCopied("复制失败");
    }
    window.setTimeout(() => setCopied(""), 1500);
  };

  // 「添加到素材库」= 把这张复制进 data/library/。没有本机路径（网址图）时按钮灰着。
  const add = async () => {
    if (!item?.absPath) return;
    try {
      const { problems } = await addToLibrary([item.absPath]);
      setAdded(problems.length > 0 ? "添加失败" : "已添加");
    } catch {
      setAdded("添加失败");
    }
    window.setTimeout(() => setAdded(""), 1500);
  };

  const isImage = item?.kind === "image";

  return (
    <ViewerContext.Provider value={api}>
      {children}
      {item ? (
        <div
          className="fixed inset-0 z-[70] flex flex-col bg-black/85"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) close();
          }}
        >
          <div
            className={`flex min-h-0 w-full flex-1 items-center justify-center p-[22px] ${
              isImage && actual ? "items-start justify-start overflow-auto" : "overflow-hidden"
            }`}
            onMouseDown={(event) => {
              if (event.target === event.currentTarget) close();
            }}
          >
            {isImage ? (
              <img
                src={item.src}
                alt=""
                draggable={false}
                onLoad={(event) => {
                  const img = event.currentTarget;
                  if (img.naturalWidth) setDims(`${img.naturalWidth}×${img.naturalHeight}`);
                }}
                className={actual ? "max-w-none" : "max-h-full max-w-full object-contain"}
              />
            ) : (
              <video
                ref={videoRef}
                src={item.src}
                controls
                autoPlay
                playsInline
                onLoadedMetadata={(event) => {
                  const video = event.currentTarget;
                  if (video.videoWidth) setDims(`${video.videoWidth}×${video.videoHeight}`);
                }}
                className="max-h-full max-w-full bg-black"
              />
            )}
          </div>

          {dims ? (
            <span
              className={`absolute rounded-[6px] bg-black/70 px-2 py-0.5 text-[11px] tabular-nums text-white ${
                isImage ? "bottom-4 right-4" : "left-4 top-4"
              }`}
            >
              {dims}
            </span>
          ) : null}

          <button
            type="button"
            aria-label="关闭"
            onClick={close}
            className="absolute right-4 top-4 flex h-8 w-8 items-center justify-center rounded-[8px] bg-black/60 text-[20px] leading-none text-white hover:bg-black/80"
          >
            ×
          </button>

          <div
            className={`flex items-center gap-1.5 rounded-full bg-black/55 px-2 py-1.5 backdrop-blur-[6px] ${
              isImage
                ? "absolute bottom-[22px] left-1/2 -translate-x-1/2"
                : "relative mx-auto mb-[22px] shrink-0"
            }`}
          >
            {isImage ? (
              <>
                <button
                  type="button"
                  onClick={() => setActual(false)}
                  className={`rounded-full px-3 py-1.5 text-[12px] whitespace-nowrap text-white hover:bg-white/[0.15] ${
                    actual ? "" : "bg-white/[0.22]"
                  }`}
                >
                  适应窗口
                </button>
                <button
                  type="button"
                  onClick={() => setActual(true)}
                  className={`rounded-full px-3 py-1.5 text-[12px] whitespace-nowrap text-white hover:bg-white/[0.15] ${
                    actual ? "bg-white/[0.22]" : ""
                  }`}
                >
                  实际大小
                </button>
                <span className="h-4 w-px bg-white/25" />
              </>
            ) : null}
            {item.prompt ? (
              <button
                type="button"
                onClick={() => void copyPrompt()}
                className="rounded-full px-3 py-1.5 text-[12px] whitespace-nowrap text-white hover:bg-white/[0.15]"
              >
                {copied || "复制提示词"}
              </button>
            ) : null}
            {isImage ? (
              <button
                type="button"
                disabled={!item.absPath}
                onClick={() => void add()}
                title={item.absPath ? "复制这张进素材库" : "网址图没有本机文件，不能复制"}
                className="rounded-full px-3 py-1.5 text-[12px] whitespace-nowrap text-white hover:bg-white/[0.15] disabled:cursor-not-allowed disabled:opacity-35 disabled:hover:bg-transparent"
              >
                {added || "添加到素材库"}
              </button>
            ) : null}
          </div>
        </div>
      ) : null}
    </ViewerContext.Provider>
  );
}
