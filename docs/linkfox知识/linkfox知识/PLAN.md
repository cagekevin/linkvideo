# 实施计划

> 形状、契约、数据流见 `DESIGN.md`。本文只讲怎么建、什么顺序、怎么验收。
> 目标：6 个模块，每个模块一个文件，每个文件一个职责。

## 一、建设顺序

按依赖顺序建，每层建完立刻能独立验证，不依赖上层。

```
第 1 步  transport.py    无依赖，可独立测
第 2 步  catalog.py      无依赖，可独立测
第 3 步  validate.py     无依赖，纯函数，可独立测
第 4 步  media.py        依赖 transport
第 5 步  task.py         依赖 transport
第 6 步  deliver.py      依赖 task
第 7 步  cli.py          依赖全部，只做编排
```

前 3 步不碰网络也不需要 Key，建完就能验。第 4 步起需要 Key，但上传不扣点。

## 二、每步交付什么

### 第 1 步 `transport.py`

| 函数 | 签名 | 契约 |
|---|---|---|
| `api_key` | `() -> str` | 找不到抛 `AuthError` |
| `post` | `(path, payload, timeout) -> (dict, int)` | 不抛网络异常，失败返回 status=0 |
| `ok` | `(dict) -> bool` | `code == 200` |
| `error_text` | `(dict) -> str` | 总能返回一句人话 |
| `retryable` | `(int, dict) -> bool` | 判断值不值得重试 |

**验收**：断网时 `post` 返回 `({...}, 0)` 而不是抛异常；`ok({"code":"200"})` 为 True；`ok({"code":500})` 为 False。

### 第 2 步 `catalog.py`

| 函数 | 签名 | 契约 |
|---|---|---|
| `load` | `(use_cache=True) -> dict[str, Model]` | 排除维护中模型 |
| `find` | `(models, code) -> Model` | 找不到抛 `CatalogError` 并列出可选值 |
| `Model.price` | `(resolution, duration) -> int \| None` | 处理三种 pricing 形状 |

**验收**：

- 13 个模型全部加载，`code` 和 `api_code` 都非空
- 每个模型的每个 `分辨率 × 时长` 都能算出价，0 个取不到
- 可灵2.6 的 `noVoice` 嵌套能正确取价（720P/5s = 200）
- 传不存在的 code 报错并列出全部可选值

### 第 3 步 `validate.py`

| 函数 | 签名 | 契约 |
|---|---|---|
| `plan` | `(model, wish) -> Plan` | 不通过抛 `Invalid(problems)` |

**验收**（全部不花钱）：

| 用例 | 期望 |
|---|---|
| 缺 `--resolution` | `Invalid`，列出该模型分辨率 |
| `--resolution 4K` 但模型不支持 | `Invalid`，列出可选值 + 支持 4K 的模型 |
| 模型不接受比例却传了 | `Invalid`，列出接受比例的模型 |
| 模型接受比例但没传 | `Invalid`，列出可选比例 |
| 图超过 `max_images` | `Invalid`，指出哪个模型能收更多 |
| 参考视频超过 `max_videos` | `Invalid` |
| `output_num` 不在 1–4 | `Invalid` |
| `prompt` 为空 | `Invalid`（服务端要求 prompt 和 templateKey 至少一个，我们不做 template） |
| 全部合法 | 返回 `Plan`，字段无 None |

**关键**：一次返回**所有**问题。缺三个参数就报三条，不是报一条改一条。

### 第 4 步 `media.py`

| 函数 | 签名 | 契约 |
|---|---|---|
| `publish` | `(spec) -> Url` | URL 原样返回，本地路径上传 |
| `publish_many` | `(specs, label, on_progress) -> list[Url]` | |

**验收**：传 URL 不上传直接返回；传不存在的文件报错；传超过上限的文件报错；传不支持的后缀报错。

**不缓存**：上传地址 8 小时过期，缓存必然拿到死链。

### 第 5 步 `task.py`

| 函数 | 签名 | 契约 |
|---|---|---|
| `create` | `(plan, urls) -> TaskId` | **花钱**，失败抛 `TaskError` |
| `query` | `(task_id) -> Task` | |
| `poll` | `(task_id, ...) -> Task` | 超时不抛异常 |
| `save_state` | `(task_id, **fields)` | 建任务成功后立刻调 |
| `load_state` / `load_last` | | |
| `mark_delivered` | `(task_id, path, size)` | |

**验收**：

- `create` 的请求体里 `videoTime` 一定是 int，不是 None
- `create` 的请求体里 `prompt` 一定非空
- 轮询超时返回 RUNNING 的 Task，不抛异常
- 连续 3 个不同的未知状态值 → 抛 `TaskError`
- 首查等待计入 1200s 总时长

### 第 6 步 `deliver.py`

| 函数 | 签名 | 契约 |
|---|---|---|
| `fetch` | `(task, path) -> Artifact` | 三道校验，失败不留残文件 |

**验收**：任务无成功视频 → `DeliverError`；下载到 XML → `DeliverError`；下载到非 mp4 → `DeliverError`；成功 → 文件存在且 `ftyp` 正确。

### 第 7 步 `cli.py`

只做四件事：解析参数、组装 `Wish`、按顺序调各层、把结果打印成人话。

**验收**：

- `--list-models` 打印 13 个模型
- `--dry-run` 打印模型/参数/价格，不建任务
- 校验失败时打印全部问题并退出码 1
- 建任务失败时提示"不要重提"
- `--query` 已交付的不重复下载

## 三、旧代码的 bug，这次不许再犯

| # | 旧 bug | 这次怎么防 |
|---|---|---|
| 1 | `prompt` 没发出去，服务端报"prompt和templateKey至少传一个" | `Plan.prompt` 必填，`validate` 保证非空 |
| 2 | `videoTime` 可能是 None | `Plan.duration` 是 int，不是 `int \| None` |
| 3 | `poll` 里 `TaskError` 无限重试 | 记次数，连续失败超过阈值就抛 |
| 4 | 超时后 `return query()` 可能抛异常 | 超时返回最后一次 Task |
| 5 | 查不到价格还继续建任务 | 价格查不到 = `Invalid`，在校验阶段拦 |
| 6 | `output_num` 无校验 | `validate` 检查 1–4 |
| 7 | 参考视频/音频没查数量上限 | `validate` 读 `max_videos` / `max_audios` |
| 8 | 上传缓存 8 小时后失效 | 不缓存 |
| 9 | `download` 异常直接 traceback | 全部转成 `DeliverError` |
| 10 | 未知状态空转到超时 | 记未知值，连续 3 个不同就抛 |
| 11 | 首查等待不计入总时长 | `deadline` 在 sleep 之前算 |
| 12 | `last.json` 被失败任务覆盖 | 只在建任务成功后写 |
| 13 | 死代码（`RES_ORDER`、`supports_ratio`、`usable`、`best_for_images`） | 不写没用的东西 |
| 14 | `price_of` 放在 cli 里 | 价格是模型属性，放 `Model.price` |

## 四、验收标准

全部满足才算做完：

- [ ] 6 个文件，每个只做一件事
- [ ] 单文件不超过 200 行
- [ ] `validate` 是纯函数，不 import transport / media / task
- [ ] 依赖单向，无循环 import
- [ ] 14 个旧 bug 全部不复现
- [ ] 不花钱的验收全过（第 1、2、3、5、6 步的验收项）
- [ ] 没有任何需要 Key 的测试混在验收里

## 五、不做什么

- 不做首尾帧（前端没这个开关）
- 不做模板模式（`templateKey`）
- 不读 bizType 30 以外的目录
- 不自动补参数、不挑默认、不猜意图
- 不在没有 `Plan` 的情况下碰网络
