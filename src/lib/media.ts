import { assetUrl } from "../api/files";
import type { Spec } from "../api";

/**
 * 一张垫图的可显示地址：本地走 `assetUrl`，远程原样；非图片返回 null。
 *
 * 卡片左上角那一列共用它，不在组件里各判一遍 `source.type`。
 */
export function imageSrc(spec: Spec): string | null {
  if (spec.kind !== "image") return null;
  return spec.source.type === "url" ? spec.source.url : assetUrl(spec.source.path);
}

/** 第一张能显示的垫图地址；没有图片返回 null。 */
export function firstImageSrc(specs: Spec[]): string | null {
  for (const spec of specs) {
    const src = imageSrc(spec);
    if (src) return src;
  }
  return null;
}
