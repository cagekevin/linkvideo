import { useCallback, useState } from "react";
import { convergeParams, type Defaults, type ModelView, type TaskView } from "../../api";

/**
 * 编辑区参数：模型、分辨率、比例、时长、语音。
 *
 * 换模型后支持哪些值由 Rust 的 `converge_params` 决定，界面不自己判断。
 */

export type Params = {
  model: string;
  resolution: string;
  ratio: string | null;
  duration: number;
  voice: boolean;
};

/**
 * 首次进入落一次初值：新建按配置默认值，修改按待发原值（PRD §7「载入编辑区」）。
 * 不支持的项退回模型列表首项。
 */
export function initialParams(
  models: ModelView[],
  defaults: Defaults,
  draft?: TaskView | null,
): Params | null {
  const available = models.filter((item) => item.available);
  const wanted = draft ? draft.model : defaults.model;
  const model = available.find((item) => item.code === wanted) ?? available[0];
  if (!model) return null;

  const resolution = draft ? draft.resolution : defaults.resolution;
  const ratio = draft ? draft.ratio : defaults.ratio;
  const duration = draft ? draft.duration : defaults.duration;
  return {
    model: model.code,
    resolution: model.resolutions.includes(resolution)
      ? resolution
      : (model.resolutions[0] ?? ""),
    ratio: ratio && model.ratios.includes(ratio) ? ratio : (model.ratios[0] ?? null),
    duration: model.durations.includes(duration) ? duration : (model.durations[0] ?? 5),
    voice: draft ? draft.voice && model.hasVoice : false,
  };
}

export type ParamsApi = {
  params: Params;
  set: <K extends keyof Params>(key: K, value: Params[K]) => void;
  /** 换模型：参数收敛与提示都来自 Rust；失败把原因交给调用方显示。 */
  changeModel: (code: string, current: Params) => Promise<string[]>;
};

export function useParams(start: Params | null): ParamsApi {
  const [params, setParams] = useState<Params>(
    start ?? { model: "", resolution: "", ratio: null, duration: 5, voice: false },
  );

  const set = useCallback(<K extends keyof Params>(key: K, value: Params[K]) => {
    setParams((previous) => ({ ...previous, [key]: value }));
  }, []);

  const changeModel = useCallback(async (code: string, current: Params) => {
    const response = await convergeParams(code, {
      model: code,
      resolution: current.resolution,
      ratio: current.ratio,
      duration: current.duration,
    });
    setParams((previous) => ({
      ...previous,
      model: code,
      resolution: response.defaults.resolution,
      ratio: response.defaults.ratio,
      duration: response.defaults.duration,
    }));
    return response.hints;
  }, []);

  return { params, set, changeModel };
}
