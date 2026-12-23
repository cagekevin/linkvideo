# 接入 `POST /image/v3/make/aiVideoGen`（施工图）

> 状态：**待落地**（本文件只写方案，未改代码）。
> 依据：`docs/linkfox知识/linkfox知识/ai-video-gen-v3.md`；线上 `bizType=30` 目录实测。
> 目的：让 Seedance / MiniMax H3 / 万相3.0 等模型能发**任意秒数**（如 6 秒），不再被上游 `5007 不支持时长` 打回。

## 0. 结论先行：改动比想象小

`aiVideoGen` 与我们现在调的 `imageToVideo` 是**同一套 V3**：

| 环节 | 现在 | 接 aiVideoGen | 要不要改 |
|---|---|---|---|
| host / 鉴权 | `ai-api.linkfox.com` + `Bearer` | 同 | 不改 |
| 目录 | `GET /image/video/model/config/list?bizType=30` | 同 | 不改 |
| 上传 | `/image/v2/uploadByBase64` → `data.viewUrl` | 同 | 不改 |
| 查询 | `/image/v2/make/info` `{id}` | 文档仍用 `data.id` + `resultList[].url` + `status=3/4`；查询路径未变 | **待一次真单验证**，先不改 |
| 响应 | `data.id` | 同 | 不改 |
| 业务码 | `code == 200` | 同（指南说 400 参数错，按现有 `Fault` 收敛） | 不改 |
| **建单路径** | `/image/v3/make/imageToVideo` | `/image/v3/make/aiVideoGen` | **唯一要分流的地方** |
| **请求体** | `create_body` | 多一个 `useAssetWhitelist: false` | **改一处** |

所以这不是「换 API」，是**给建单加一条按模型选端点的判据 + 一个字段**。

## 1. 为什么必须按模型分流，不能整个切

`aiVideoGen` 的模型清单**不含 Omni Flash**（`GEMINI_OMNI_FLASH_1_1` / `apiCode=LF_OM_1_1_FLASH`），而它是我们本地清单里的 5 个模型之一。整条切过去会让 Omni 直接建单失败。

本地 5 个模型的去向：

| 本地 code | apiCode | aiVideoGen 支持 | 时长 | 端点 |
|---|---|---|---|---|
| `SEED_MINI` | `doubao-seedance-2-0-mini` | 是 | 4–15 连续 | `aiVideoGen` |
| `SEED` | `doubao-seedance-2-0` | 是 | 4–15 连续 | `aiVideoGen` |
| `SEED_V25` | `doubao-seedance-2-5` | 是 | 4–30 连续 | `aiVideoGen` |
| `AIGC_MINIMAX_H3` | `minimax-h3` | 是 | 4–15 连续 | `aiVideoGen` |
| `GEMINI_OMNI_FLASH_1_1` | `LF_OM_1_1_FLASH` | **否** | 枚举 5/10/15、5/10 | `imageToVideo`（旧） |

## 2. 时长判据：本地其实已经放行，不用改校验

`catalog.rs:182 duration_range()` 取 `durations` 首尾当连续区间；`validate.rs:152 filter_duration` 只查 `min ≤ value ≤ max`；`Composer.tsx:150-161` 滑杆 `step=1`。也就是说 **6 秒现在本地已经能选、能过校验、能算出价**——它是在上游 `imageToVideo` 被 5007 拒的。

目录价格实测（2026-12-23）：

| 模型 | 价格键（秒） | 6 秒有价 |
|---|---|---|
| `SEED_MINI` / `SEED` / `AIGC_MINIMAX_H3` | 5–15 逐秒 | 有 |
| `SEED_V25` | 5–30 逐秒 | 有 |
| `GEMINI_OMNI_FLASH_1_1` | 5–15 逐秒 | 有（但上游只认枚举，见下） |

因此：

- **时长校验、收敛、滑杆、计价都不用改**。切到 `aiVideoGen` 后，4 个模型的 6 秒立刻能发出去且价算得出。
- 唯一残留的裂缝：**Omni 走旧端点却仍是区间判据**，会放行 6/7/8 秒然后被上游 5007 拒。这属于「旧端点的真值比本地清单严」，可选修法见 §6；本次接入不强制。
- 注意 4 秒：`aiVideoGen` 文档写 4–15，但目录价格表最小键是 5，所以 4 秒会「算不出价」而在入队前被拒（PRD §6 无价不入队）。要支持 4 秒得先确认目录补价，不在本次范围。

## 3. 接入步骤（只动 `http.rs`，一处判据）

### 3.1 常量与端点判据

在 `src-tauri/src/adapters/http.rs` 顶部常量区加：

```rust
const CREATE_AI_VIDEO_PATH: &str = "/image/v3/make/aiVideoGen";
const CREATE_PATH: &str = "/image/v3/make/imageToVideo"; // 保留给 Omni
```

新增**唯一**的端点判据纯函数（白名单 = `aiVideoGen` 文档列出的 apiCode，其余回落旧端点）：

```rust
/// 建单端点只在此处判：aiVideoGen 支持清单内的模型走新端点，
/// 其余（如 Omni Flash，新端点不含它）走旧 imageToVideo。
/// 白名单取自 docs/linkfox知识/linkfox知识/ai-video-gen-v3.md。
fn create_path_for(api_code: &str) -> &'static str {
    const AI_VIDEO: &[&str] = &[
        "minimax-h3",
        "doubao-seedance-2-0", "doubao-seedance-2-0-fast", "doubao-seedance-2-0-mini",
        "doubao-seedance-2-5", "doubao-seedance-2-5-flash", "doubao-seedance-2-6",
        "kling-4.0", "kling-4.5", "kling-v3-omni", "kling-v2-6",
        "wan3", "wan3-std", "wan-2-6",
        "magi-2", "happyhorse-v2", "happywan", "happywan-std", "hailuo-2-3",
    ];
    if AI_VIDEO.contains(&api_code) { CREATE_AI_VIDEO_PATH } else { CREATE_PATH }
}
```

> 为什么不放 `LocalModel` / `Model`：端点归属是**上游接口事实**，不是本地声明的能力；放本地清单要升 `schemaVersion` 并在 `data/models.json` 多维护一份，反而成第二真源。放 `http.rs` 与「上游 JSON 字段名只出现在本文件」一致。

### 3.2 请求体加一个字段

`create_body`（`http.rs:509`）末尾加：

```rust
// 我们上传拿到的是公网 viewUrl，直传 URL 必须显式关掉素材库加白；
// 默认 true 会触发素材库入库预检（300–6000px / 2:5–5:2 / <30MiB），可能误拦图片。
body.insert("useAssetWhitelist".into(), json!(false));
```

这个字段对旧端点 `imageToVideo` 是多余字段——为稳妥，**只在 `create_path_for` 命中新端点时插入**：

```rust
if create_path_for(&request.api_code) == CREATE_AI_VIDEO_PATH {
    body.insert("useAssetWhitelist".into(), json!(false));
}
```

其余字段（`videoType`/`videoTime`/`prompt`/`resolution`/`aspectRatio`/`imageList`/`voice`）两端点同名同义，不动。图片统一 `imageList` 的既有约定继续成立。

### 3.3 `create_task` 选路径

`http.rs:336`：

```rust
let (value, raw) = self.post_json(create_path_for(&request.api_code), &body)?;
```

`CreateTaskRequest`、`LinkfoxTransport`、`runner.rs` / `service.rs` 的构造点**全部不动**。

### 3.4 预览共用同一判据

`service.rs:1292 preview_request` 调 `create_body` 展示请求体；因为 `create_body` 内部已用 `create_path_for` 决定是否加 `useAssetWhitelist`，预览和真实建单天然同源，不需要第二处判断。

## 4. 测试

在 `http.rs` 的 `#[cfg(test)]` 补：

1. `create_path_for` 分流：4 个本地 `aiVideoGen` 模型 → `CREATE_AI_VIDEO_PATH`；`LF_OM_1_1_FLASH` → `CREATE_PATH`。
2. `create_body` 在新端点下带 `useAssetWhitelist: false`，旧端点下不带；并保留 `create_body_always_uses_image_list` 原断言（单张/多张都出 `imageList`、无 `imageUrl`）。
3. 集成层：`cargo test` 全绿；`npm run build` 绿。

## 5. 真单验证（要花积分，需用户点头）

单测只能证明请求形状对。上线前用一条最便宜的真单验证三件事：

1. `SEED_MINI` + 单图 + **6 秒**能建单成功（不再 5007）；
2. `useAssetWhitelist: false` 下我们的 `viewUrl` 图片被接受；
3. 查询 `/image/v2/make/info` 仍能拿到 `data.status` 与 `resultList[].url`（若新端点换了查询路径，这里会暴露）。

建议 `SEED_MINI` 480P 6 秒（目录 7 点/秒 × 6 ≈ 42 点，最便宜）。**不要自动重试**，失败就看 `run.log` 的 `upstream_error` 原文。

## 6. 待定 / 后续

- **Omni 区间判据**：旧端点只认枚举，而 `duration_range()` 放行区间。修法是把「端点是否连续」做成判据，对旧端点模型用 `durations` 精确匹配——但这会改 §2 的行为，且用户此前明确**禁止**把时长判据收敛成枚举，所以本次不动，先记债。
- **4 秒**：等目录价格补到 4 秒，或确认 `aiVideoGen` 4 秒的实际扣点后再谈。
- **PRD 同步**：落地时把 §参数边界「分辨率、比例、时长各模型不同」附近补一句「Seedance / MiniMax H3 / 万相3.0 等走 aiVideoGen 可按压秒选时长；Omni Flash 仍走 imageToVideo、时长为枚举档位」；以及 §花了多少 / §还要多久无需变。

## 7. 回执

改动文件仅 `src-tauri/src/adapters/http.rs`（+ `http.rs` 测试）与 `docs/PRD.md` 一句；无持久化格式变更、无迁移。按这两处反向撤销即可回退。
