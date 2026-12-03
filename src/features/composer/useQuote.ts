import { useEffect, useState } from "react";
import { quote, type Problem, type Wish } from "../../api";

/**
 * 报价：输入变化 300ms 后问一次后端。
 *
 * 输入一变就先把 `points` 置空 —— 陈旧价格不能当成「可以入队」的依据。
 * 结果只来自 Rust：`points` 与 `problems` 是同一个 `collect` 的产物。
 */

const DEBOUNCE_MS = 300;

export type QuoteState = {
  points: number | null;
  problems: Problem[];
  pending: boolean;
};

export function useQuote(wish: Wish | null): QuoteState {
  const [state, setState] = useState<QuoteState>({
    points: null,
    problems: [],
    pending: false,
  });

  // 依赖按字段展开：`wish` 每次渲染都是新对象，直接当依赖会无限重拉。
  const key = wish ? JSON.stringify(wish) : "";

  useEffect(() => {
    if (!wish) {
      setState({ points: null, problems: [], pending: false });
      return;
    }
    let cancelled = false;
    setState((previous) => ({ ...previous, points: null, pending: true }));
    const timer = window.setTimeout(() => {
      void quote(wish)
        .then((response) => {
          if (cancelled) return;
          setState({ points: response.points, problems: response.problems, pending: false });
        })
        .catch((error: { message?: string }) => {
          if (cancelled) return;
          setState({
            points: null,
            problems: [
              {
                kind: "internal",
                message: error.message ?? "算价失败",
                detail: null,
                retryable: false,
                field: null,
                allowed: [],
                alternatives: [],
                subject: null,
                at: Date.now(),
              },
            ],
            pending: false,
          });
        });
    }, DEBOUNCE_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  return state;
}
