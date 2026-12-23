# 模型能力（bizType 30）

> 数据源：`GET /image/video/model/config/list?bizType=30`（只用这个值，原因见 `PRINCIPLES.md` §一）
> 要查任意时长的准确价格，跑 `--dry-run`。
>
> 另有一条 `POST /image/v3/make/aiVideoGen` 入口，支持 Seedance / MiniMax H3 / 万相3.0 等模型的**按秒连续时长**，但**不含 Omni Flash**；见 `ai-video-gen-v3.md`。

## 能力

| 模型 | code | apiCode | 最多图数 | 参考视频 | 参考音频 | 声音 | 分辨率 | 比例 | 时长(秒) |
|---|---|---|---|---|---|---|---|---|---|
| HappyHorse 1.1 | `HAPPY_HORSE` | `happyhorse-v2` | 9 | — | — | — | 720P,1080P | 9:16,16:9,1:1,4:3,3:4,21:9 | 5,10,15 |
| MiniMax H3 | `AIGC_MINIMAX_H3` | `minimax-h3-lite` | 9 | — | — | — | 720P,768P,1080P | adaptive,9:16,16:9,1:1,4:3,3:4,21:9 | 5,10,15 |
| Omni Flash 1.2 | `GEMINI_OMNI_FLASH_1_1` | `LF_OM_1_1_FLASH` | 10 | — | — | — | 720P,1080P,4K | 16:9,9:16 | 5,10,15 |
| Seedance 2.0 | `SEED` | `doubao-seedance-2-0` | 9 | — | — | ✅ | 480P,720P,1080P | 9:16,16:9,1:1,4:3,3:4,21:9 | 5,10,15 |
| Seedance 2.0 fast | `SEED_FAST` | `doubao-seedance-2-0-fast` | 9 | — | — | ✅ | 480P,720P,1080P | 9:16,16:9,1:1,4:3,3:4,21:9 | 5,10,15 |
| Seedance 2.0 mini | `SEED_MINI` | `doubao-seedance-2-0-mini` | 9 | — | — | ✅ | 480P,720P,1080P | 9:16,16:9,1:1,4:3,3:4,21:9 | 5,10,15 |
| Seedance 2.5 | `SEED_V25` | `doubao-seedance-2-5` | 30 | — | — | ✅ | 480P,720P,1080P | 9:16,16:9,1:1,4:3,3:4,21:9 | 5,10,15,20,25,30 |
| Seedance 2.5 Flash | `SEED_V25_FLASH` | `doubao-seedance-2-5-flash` | 10 | — | — | ✅ | 480P,720P | 9:16,16:9,1:1,4:3,3:4,21:9 | 5,7,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30 |
| Vidu Q4 | `VIDU_Q4_PREVIEW` | `viduq4-preview` | 15 | — | — | — | 720P,1080P,2K | 9:16,16:9,1:1,3:4,4:3 | 5,10,15 |
| 万相3.0 | `WAN3` | `wan3` | 10 | ✅ | ✅ | — | 480P,720P,1080P | 16:9,4:3,1:1,3:4,9:16 | 5,10,15,20,25,30 |
| 可灵 4.0 | `KLING_V4` | `kling-4.0` | 10 | — | — | — | 720P,1080P | adaptive,21:9,16:9,9:16,1:1 | 5,10,15,20,25,30 |
| 可灵2.6 | `MODEL_V2_6` | `kling-v2-6` | 2 | — | — | ✅ | 720P,1080P | — | 5,10 |
| 可灵Omni | `MODEL` | `kling-v3-omni` | 7 | — | — | — | 720P,1080P | 1:1,9:16,16:9 | 5,10,15 |

## 起步价（该分辨率下最短时长，单位：点）

| 模型 | 480P | 720P | 768P | 1080P | 2K | 4K |
|---|---|---|---|---|---|---|
| HappyHorse 1.1 | — | 185 (5s) | — | 240 (5s) | — | — |
| MiniMax H3 | — | 30 (5s) | 30 (5s) | 40 (5s) | 40 (5s) | — |
| Omni Flash 1.2 | — | 165 (5s) | — | 245 (5s) | — | 490 (5s) |
| Seedance 2.0 | 200 (5s) | 400 (5s) | — | 1500 (5s) | — | — |
| Seedance 2.0 fast | 105 (5s) | 215 (5s) | — | 235 (5s) | — | — |
| Seedance 2.0 mini | 35 (5s) | 70 (5s) | — | 85 (5s) | — | — |
| Seedance 2.5 | 265 (5s) | 595 (5s) | — | 1620 (5s) | — | — |
| Seedance 2.5 Flash | 275 (5s) | 620 (5s) | — | — | — | — |
| Vidu Q4 | — | 80 (5s) | — | 105 (5s) | 165 (5s) | — |
| 万相3.0 | 105 (5s) | 210 (5s) | — | 425 (5s) | — | — |
| 可灵 4.0 | — | 400 (5s) | — | 600 (5s) | — | — |
| 可灵2.6 | — | 200 (5s) | — | 300 (5s) | — | — |
| 可灵Omni | — | 300 (5s) | — | 400 (5s) | — | — |

传参考视频时按基础扣点 ×2。

## 建任务参数对应

| 用途 | 字段 |
|---|---|
| 建任务传的模型值 | `apiCode`（不是 `code`） |
| 参考图张数上限 | `refImageCount` |
| 参考视频 / 音频 | `extraConfig.referenceMaterials` |
| 分辨率 / 比例 / 时长档位 | `supportedResolutions` / `supportedRatios` / `supportedDurations` |
