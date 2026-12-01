# 设计

## 0. 一句话

用户给图和参数 → 校验 → 生成 → 下载到本地。

## 1. 原语

不可再分的东西。

| 原语 | 类型 | 含义 |
|---|---|---|
| `Code` | str | 目录里的模型标识，`SEED_MINI` |
| `ApiCode` | str | 接口要的模型值，`doubao-seedance-2-0-mini` |
| `Spec` | str | 素材来源：本地路径或公网 URL |
| `Url` | str | 公网 http(s) 地址 |
| `Points` | int | 算力点 |
| `TaskId` | str | 接口返回的任务号 |

## 2. 形状

### 2.1 Model — 模型能力（不可变）

来源：`GET /image/video/model/config/list?bizType=30`

| 字段 | 类型 | 不变量 |
|---|---|---|
| `code` | str | 非空 |
| `api_code` | str | 非空 |
| `name` | str | 非空 |
| `resolutions` | tuple[str] | 非空 |
| `ratios` | tuple[str] | **空 = 该模型不接受比例参数** |
| `durations` | tuple[str] | 非空，秒数字符串 |
| `max_images` | int | 0 = 不支持参考图 |
| `max_videos` | int | 0 = 不支持参考视频 |
| `max_audios` | int | 0 = 不支持参考音频 |
| `max_total_refs` | int | 0 = 无总数上限 |
| `has_voice` | bool | |
| `pricing` | dict | 见 2.5 |

维护中的模型不进入目录。

### 2.2 Wish — 用户想干什么

可能不完整，可能错。**不做任何假设，缺就是 None。**

| 字段 | 类型 |
|---|---|
| `images` | list[Spec] |
| `model` | str |
| `resolution` | str \| None |
| `ratio` | str \| None |
| `duration` | int \| None |
| `prompt` | str \| None |
| `videos` | list[Spec] |
| `audios` | list[Spec] |
| `voice` | bool |
| `output_num` | int \| None |

### 2.3 Plan — 校验后的执行计划

**只有 Wish 通过全部校验才存在。所有必填字段都是具体值，没有 None。**

| 字段 | 类型 | 不变量 |
|---|---|---|
| `model` | Model | |
| `resolution` | str | ∈ `model.resolutions` |
| `ratio` | str \| None | 模型接受比例 → ∈ `model.ratios`；不接受 → 必须 None |
| `duration` | int | ∈ `model.durations` |
| `prompt` | str | 非空 |
| `images` | list[Spec] | 1 ≤ len ≤ `model.max_images` |
| `videos` | list[Spec] | len ≤ `model.max_videos` |
| `audios` | list[Spec] | len ≤ `model.max_audios` |
| `voice` | bool | True 时 `model.has_voice` |
| `output_num` | int | 1–4 |
| `cost` | Points | 已查到的点数 |

### 2.4 Problem — 一条拒绝理由

| 字段 | 类型 | 含义 |
|---|---|---|
| `field` | str | 哪个字段 |
| `reason` | str | 为什么不行 |
| `allowed` | tuple | 该模型允许什么 |
| `alternatives` | tuple[str] | 哪些模型能满足 |

### 2.5 pricing 的三种形状

```
{res: {sec: points}}                     普通
{res: points}                            按条
{voice|noVoice: {res: {sec: points}}}    可灵2.6
```

`Model.price(resolution, duration) -> Points | None` 必须能处理全部三种。

### 2.6 Task — 接口返回的任务

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | str | |
| `status` | int \| None | 1 排队 / 2 生成中 / 3 成功 / 4 失败 |
| `error` | str | 失败原因 |
| `results` | list[dict] | 结果级 status 是 **0/1/2**，另一套 |

### 2.7 Artifact — 交付物

| 字段 | 类型 |
|---|---|
| `path` | Path |
| `bytes` | int |
| `task_id` | str |

## 3. 契约

### 3.1 `catalog.load() -> dict[Code, Model]`

- 保证：不含维护中模型；每个都有 `code` + `api_code`
- 抛：`CatalogError`

### 3.2 `validate.plan(model, wish) -> Plan`

- **纯函数**：不联网、不写盘、不花钱
- 抛：`Invalid(problems)` —— 一次返回**全部**问题，不是第一个
- 保证：Plan 的必填字段都是具体值

### 3.3 `media.publish(spec) -> Url`

- `Spec` 是 URL → 原样返回
- `Spec` 是本地路径 → 上传，返回新 `Url`
- **绝不缓存**：上传地址 8 小时过期，缓存必然拿到死链

### 3.4 `task.create(plan, urls) -> TaskId`

- **花钱**
- 抛：`TaskError`
- 调用方必须立刻持久化 `TaskId`

### 3.5 `task.poll(task_id) -> Task`

- 超时**不抛异常**，返回最后一次 `Task`（可能还是 RUNNING）
- 只在不可重试的查询失败时抛 `TaskError`

### 3.6 `deliver.fetch(task, path) -> Artifact`

- 三道校验：Content-Type 非文本、大小 > 0、mp4 头 `ftyp`
- 抛：`DeliverError`，且**不留残文件**

## 4. 数据流

```
argv
  │
  ↓
Wish ──validate.plan──→ Plan
  │                       │
  └─→ problems            │ media.publish
      (打印退出)           ↓
                     image_urls
                     video_urls
                     audio_urls
                          │
                          ↓
                    task.create  ← 钱在这里
                          │
                          ↓
                      TaskId ──→ 落盘
                          │
                          ↓
                     task.poll
                          │
                          ↓
                        Task
                          │
                          ↓
                   deliver.fetch
                          │
                          ↓
                      Artifact
```

**关键约束：`Plan` 存在之前，不碰网络、不花钱。**

## 5. 花钱边界

| 动作 | 扣点 | 前置条件 |
|---|---|---|
| 查目录 | 否 | 无 |
| 报价 | 否 | 有 Model |
| 上传 | 否（只花时间） | 有 Plan |
| 建任务 | **是** | 有 Plan + 全部 Url |
| 查状态 | 否 | 有 TaskId |
| 下载 | 否 | 任务成功 |

**校验失败 = 一分钱不花。**

## 6. 错误分类

| 异常 | 含义 | 钱 |
|---|---|---|
| `AuthError` | 没配 API Key | 没花 |
| `CatalogError` | 目录拉不到 | 没花 |
| `Invalid` | 用户输入不对 | 没花 |
| `MediaError` | 文件有问题 | 没花 |
| `TaskError` | 接口出错 | **可能已花** |
| `DeliverError` | 下载失败 | 已花，任务成功 |

**只有 `TaskError` 和 `DeliverError` 要提示"用 --query 续查，不要重建"。**

## 7. 两套状态码，不许混

任务级：
```
1 排队 → 2 生成中 → 3 成功
                  → 4 失败
```

结果级：
```
0 生成中 → 1 成功
         → 2 失败
```

## 8. 轮询规则

| 项 | 值 |
|---|---|
| 首查等待 | 60s |
| 间隔 | 10s（官方要求 ≥10s） |
| 总上限 | 1200s，**首查等待计入** |
| 超时 | 不算失败，返回当前 Task |
| 未知状态 | 记录；连续 3 个不同未知值 → 判异常 |

## 9. 模块与依赖

| 模块 | 职责 | 依赖 |
|---|---|---|
| `transport` | 发 HTTP，判断成败 | 无 |
| `catalog` | 模型能力 + 价格 | 无 |
| `validate` | Wish → Plan | 无（纯函数） |
| `media` | Spec → Url | transport |
| `task` | 建任务、查状态、轮询 | transport |
| `deliver` | 下载 + 校验 | task（记 delivered） |
| `cli` | 解析参数、编排、打印 | 全部 |

**依赖单向，无循环。**
