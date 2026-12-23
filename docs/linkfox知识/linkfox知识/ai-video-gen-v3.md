# AI 生视频 V3（`POST /image/v3/make/aiVideoGen`）

> 来源：LinkFox 官方 V3 文档（用户 2026-12-23 提供）。
> 与本仓当前调用的 `POST /image/v3/make/imageToVideo` 是**两条并存入口**，不是替代关系。
> 接入本软件的写法见 `docs/plan/2026-12-23-接入aiVideoGen.md`。

## 缺陷与边界（先看）

- **不含 Omni Flash**：本接口的模型清单里没有 `gemini-omni-flash`（我们目录里的 `GEMINI_OMNI_FLASH_1_1`，`apiCode=LF_OM_1_1_FLASH`）。Omni 只能继续走 `POST /image/v3/make/imageToVideo`，那条的时长是枚举档位（目录写 5/10/15，网关文档写 5/10）。
- **连续时长只覆盖本页列出的模型**：Seedance 2.0 / 2.0 fast / 2.0 mini 为 4–15 秒；Seedance 2.5 / 2.5 Flash / 2.6 为 4–30 秒；MiniMax H3 为 4–15 秒；万相3.0 为 2–30 秒；可灵 4.0 为 5–30 秒；可灵 4.5 为 5–45 秒；HappyWan 为 2–45 秒；Magi-2 为 4–30 秒。其余仍是枚举：可灵Omni 5/10/15、可灵2.6 5/10、HappyHorse 5/10/15、海螺2.3 6/10、万相2.6 5/10/15。
- **计价按秒**：本页给的是 点/秒，和 `imageToVideo` 的按档位计价不是一套。实际仍以查询结果与费用响应头为准。
- `useAssetWhitelist` 默认 `true`，参考素材会先入库加白；`false` 才是直接按当前模型规格预检并提交 URL，但含人脸 / 真人肖像的素材可能被供应商审核拒绝。

## 接口

- `POST /image/v3/make/aiVideoGen`
- `Content-Type: application/json`
- 提交成功后返回 `data.id`（任务编号）；查询用该编号，每次至少间隔 10 秒。`data.status=3` 成功、`4` 失败；成功时取 `data.resultList[].url`。
- 创建中 / 生成中任务上限：100 个。

## 请求体

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `prompt` | string | 是 | 视频描述；长度上限按模型（多为 10000 字符，可灵 4.5 为 52000、HappyWan 为 20000、Magi-2 为 15000、可灵 4.0 为 26000）。 |
| `videoType` | string | 是 | 模型 API Code（见下表）。 |
| `videoTime` | integer | 否 | 视频时长（秒）。参考视频编辑模式可传 `-1`，按参考视频实际时长校验与扣费；文生视频不支持 `-1`。 |
| `resolution` | string | 否 | 分辨率；MiniMax H3 必须显式传。 |
| `aspectRatio` | string | 否 | 视频比例；MiniMax H3 纯文生视频必须显式传固定比例（不能 `adaptive`），参考素材生视频按模型选择。Seedance 2.5 的首帧 / 首尾帧 / 视频编辑延长场景只能 `adaptive` 或不传。 |
| `imageUrl` | string | 否 | 首帧图片地址。Seedance、MiniMax H3、WAN3 的纯文生视频不需要。 |
| `imageList` | array[string] | 否 | 参考图片列表，按模型和素材自动处理；上限与限制见模型表与素材规则。 |
| `video` | array[string] | 否 | 参考视频 URL 列表，仅支持参考视频的模型生效。 |
| `audio` | array[string] | 否 | 参考音频链接列表；MiniMax H3 必须配合 `imageList`（1–9 张）使用；数量与时长见模型表与素材规则。 |
| `lastFrameImageUrl` | string | 否 | 尾帧图片地址，仅支持首尾帧的模型生效。 |
| `voice` | boolean | 否 | 声音开关；仅对开放该参数的模型传入，不能用来静音。原生有声模型无需传。 |
| `promptOptimizer` | boolean | 否 | 是否优化视频描述；MiniMax H3 使用参考音频时默认开启，传 `false` 关闭。 |
| `useAssetWhitelist` | boolean | 否 | 默认 `true`。`true`：参考图 / 视频先入素材库再用资产 ID 提交；`false`：直接用素材 URL 提交，按当前模型规格预检。首帧 / 首尾帧即使为 `true` 也保留 URL 语义。 |

### Seedance 素材加白（`useAssetWhitelist`）

| 取值 | 提交方式 | 预检 |
|---|---|---|
| `true`（默认 / 省略 / `null`） | 参考图 / 视频先入库，用资产 ID 提交；适合需素材库人像加白的场景 | 入库参考图按素材库限制整组预检后上传；视频仍按现有业务约束。素材库图片：宽高 300–6000 px、宽高比 2:5–5:2、单张 < 30 MiB；支持 JPEG/JPG、PNG、WEBP、TIFF/TIF、GIF、HEIC/HEIF |
| `false` | 直接以 URL 提交 | 按当前模型尺寸、比例、大小、格式、时长等限制预检；含人脸 / 真人肖像可能被供应商拒绝 |

## 模型参数

| 名称 | API Code | 时长（秒） | 分辨率 | 比例 | 图片上限 | 尾帧 | 参考视频 | 声音 / 音频 |
|---|---|---|---|---|---|---|---|---|
| MiniMax H3 | `minimax-h3` | 4–15（默认 5） | 720P / 768P / 1080P（默认 720P） | adaptive / 9:16 / 16:9 / 1:1 / 4:3 / 3:4 / 21:9 | 9 | 不支持 | 不支持 | 默认有声、不可关（不传 `voice`）；参考音频最多 3 段，每段 2–15 秒、合计 ≤ 15 秒，须配合 `imageList`，仅开放的 480P/720P/768P |
| Seedance 2.5 Flash | `doubao-seedance-2-5-flash` | 5–30（默认 10） | 480P / 720P（默认 720P） | 9:16 / 16:9 / 1:1 / 4:3 / 3:4 / 21:9 | 10 | 支持 | 不支持 | 音频每段 ≥ 2 秒；可传 `voice` |
| Seedance 2.0 fast | `doubao-seedance-2-0-fast` | 4–15（默认 5） | 480P / 720P / 1080P（默认 720P） | 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / 21:9 | 9 | 支持 | 支持 | 音频最多 3 段、需配图或视频、每段 ≥ 2 秒；可传 `voice` |
| Seedance 2.0 mini | `doubao-seedance-2-0-mini` | 4–15（默认 5） | 480P / 720P / 1080P（默认 720P） | 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / 21:9 | 9 | 支持 | 支持 | 同 Seedance 2.0 fast |
| Seedance 2.0 | `doubao-seedance-2-0` | 4–15（默认 5） | 480P / 720P / 1080P（默认 720P） | 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / 21:9 | 9 | 支持 | 支持 | 同 Seedance 2.0 fast |
| Seedance 2.5 | `doubao-seedance-2-5` | 4–30（默认 5） | 480P / 720P / 1080P（默认 720P） | 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / 21:9 / adaptive | 30 | 支持 | 支持 | 音频最多 10 段，可只传参考音频；可传 `voice` |
| Seedance 2.6 | `doubao-seedance-2-6` | 4–30（默认 5） | 720P / 1080P（默认 720P） | 21:9 / 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / adaptive | 30 | 支持 | 支持 | 音频每段 ≥ 2 秒；可传 `voice` |
| 可灵 4.0 | `kling-4.0` | 5–30（默认 10） | 720P / 1080P（默认 720P） | adaptive / 9:16 / 16:9 / 1:1 / 21:9 | 10 | 不支持 | 不支持 | 默认有声（不传 `voice`） |
| 可灵 4.5 | `kling-4.5` | 5–45（默认 10） | 480P / 1080P（默认 1080P） | adaptive | 不支持参考图 | 支持 | 不支持 | 默认有声（不传 `voice`） |
| 可灵Omni | `kling-v3-omni` | 5 / 10 / 15（默认 5） | 720P / 1080P（默认 720P） | 1:1 / 9:16 / 16:9 | 7 | 支持 | 不支持 | 默认有声（不传 `voice`） |
| 可灵2.6 | `kling-v2-6` | 5 / 10（默认 5） | 720P / 1080P（默认 720P） | 自适应 | 不支持参考图 | 支持 | 不支持 | 仅 1080P 有声；传尾帧时无声；可传 `voice` |
| 万相3.0 | `wan3` | 2–30（默认 10） | 480P / 720P / 1080P（默认 480P） | 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / 21:9 / adaptive | 10 | 支持 | 支持 | 支持参考音频，需配图或视频；默认有声（不传 `voice`） |
| 万相3.0 标准 | `wan3-std` | 2–30（默认 10） | 480P / 720P / 1080P（默认 480P） | 同万相3.0 | 10 | 支持 | 支持 | 同万相3.0 |
| Magi-2 | `magi-2` | 4–30（默认 15） | 1080P（默认 1080P） | 21:9 / 16:9 / 4:3 / 1:1 / 3:4 / 9:16 | 10 | 支持 | 支持 | 音频最多 5 段、需配图或视频；可传 `voice` |
| HappyHorse 1.1 | `happyhorse-v2` | 5 / 10 / 15（默认 5） | 720P / 1080P（默认 720P） | 9:16 / 16:9 | 9 | 不支持 | 不支持 | 原生音频；不传 `voice` |
| HappyWan | `happywan` | 2–45（默认 10） | 480P / 720P / 1080P（默认 480P） | adaptive / 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / 21:9 | 50 | 支持 | 支持 | 音频最多 10 段、可只传参考音频；可传 `voice` |
| HappyWan 标准 | `happywan-std` | 2–45（默认 10） | 480P / 720P / 1080P（默认 480P） | 同 HappyWan | 50 | 支持 | 支持 | 同 HappyWan |
| 万相2.6 | `wan-2-6` | 5 / 10 / 15（默认 5） | 未配置范围（默认 720P） | 自适应 | 不支持参考图 | 不支持 | 不支持 | 可传 `voice` |
| 海螺2.3 | `hailuo-2-3` | 6 / 10（须显式传 `videoTime`） | 768P / 1080P（须显式传 `resolution`） | 自适应 | 不支持参考图 | 不支持 | 不支持 | 未开放 `voice` |

> `viduq4-preview` 只出现在文档的「Vidu Q4 参考图 + 参考音频」示例和素材规则里（「Vidu Q4 必须传图片」），模型参数表没有它的规格，使用前要另行确认。

## 素材规则

- **纯文生视频**（只传 `prompt`，不传参考素材）：Seedance 2.0 / 2.0 Fast / 2.0 Mini / 2.5 / 2.6、MiniMax H3（`minimax-h3`）、WAN3 支持。其他模型仍需至少一项参考素材；Vidu Q4 必须传图片。
- Seedance 2.0 系列的**音频**须配图片或视频；Seedance 2.5 支持只传参考音频。
- **MiniMax H3 参考音频**：`audio` 须配 1–9 张 `imageList`，不能只传音频或搭配尾帧；最多 3 段，每段 2–15 秒、合计 ≤ 15 秒；每段 ≤ 15 MiB；仅已开放的 480P / 720P / 768P。
- MiniMax H3 需填写 `resolution`；仅传尾帧不属于文生视频；文生视频不支持 `videoTime=-1`（只有传了参考视频才可按模型规则用）。
- **Seedance 2.5 比例限制**：首帧生视频、首尾帧生视频、视频编辑 / 延长三类任务只支持 `adaptive` 或不传 `aspectRatio`，输出跟随首帧 / 原视频；文生视频与普通参考图生成仍按模型比例选项。参考图 ≠ 首帧图。

## 请求示例

```json
{
  "videoType": "doubao-seedance-2-0-fast",
  "videoTime": 8,
  "prompt": "镜头缓慢推进，展示海边城市的日出，海面波光粼粼，画面写实自然",
  "resolution": "720P",
  "aspectRatio": "16:9",
  "voice": false
}
```

```json
{
  "videoType": "minimax-h3",
  "videoTime": 5,
  "prompt": "镜头缓慢推进，展示海边城市的日出，海面波光粼粼，画面写实自然",
  "resolution": "768P",
  "aspectRatio": "16:9"
}
```

```json
{
  "videoType": "minimax-h3",
  "prompt": "保持商品外观，参考音频的节奏与声音展示商品细节",
  "imageList": ["https://example.com/product.jpg"],
  "audio": ["https://example.com/beat.mp3"],
  "videoTime": 5,
  "resolution": "768P",
  "aspectRatio": "9:16"
}
```

## 扣费标准（点/秒）

| 模型 | 分辨率与单价 |
|---|---|
| MiniMax H3 | 720P 6；768P 6；1080P 8 |
| Seedance 2.5 Flash | 480P 55；720P 124 |
| Seedance 2.0 fast | 480P 21；720P 43；1080P 47 |
| Seedance 2.0 mini | 480P 7；720P 14；1080P 17 |
| Seedance 2.0 | 480P 45；720P 85；1080P 300 |
| Seedance 2.5 | 480P 53；720P 119；1080P 324 |
| Seedance 2.6 | 720P 143；1080P 389 |
| 可灵 4.0 | 720P 80；1080P 120 |
| 可灵 4.5 | 480P 35；1080P 125 |
| 可灵Omni | 720P 60；1080P 120 |
| 可灵2.6 | 720P 40；1080P 80 |
| 万相3.0 | 480P 21；720P 42；1080P 85 |
| 万相3.0 标准 | 480P 12；720P 25；1080P 50 |
| Magi-2 | 1080P 67 |
| HappyHorse 1.1 | 720P 60；1080P 70 |
| HappyWan | 480P 输入 25 / 输出 40；720P 45 / 75；1080P 90 / 150 |
| HappyWan 标准 | 480P 25 / 25；720P 50 / 50；1080P 100 / 100 |
| 万相2.6 | 720P 60；1080P 80 |
| 海螺2.3 | 768P 35；1080P 50 |

- 按模型、分辨率、输出时长计价：每秒价 × 输出秒数（按次价或时长档位价则直接作为基础点数）。
- **WAN3 参考视频**：总扣点 = 输出扣点 + 向上取整（参考视频总秒数 × 当前分辨率每秒点数）。参考视频支持小数秒；图片、音频不额外收费。
- **Seedance 2.0 / 2.0 Fast / 2.0 Mini / 2.5 参考视频**：总扣点 = 输出扣点 + 向上取整（参考视频真实总秒数 × 同模型同分辨率的 AI 生视频每秒点数）。参考视频时长由服务端读取，保留小数秒；多段先合计，只对附加点数向上取整一次。有团队专属价时按专属价。
- 费用在创建前统一计算并扣除，失败沿用原退款规则；没有参考视频时费用不变。
