# 缺陷母体

12 个缺陷背后只有 5 个母体。修母体，不修症状。

## A. 边界不收敛

**症状**：JSON 解析失败崩溃、`None` 参与比较、空集合 `max()` 崩溃、402 被误判。

**本质**：每一层都假定"输入形状是对的"。外部世界（HTTP 响应、用户输入、目录数据）的形状可能是任何样子，代码却直接拿去运算。

**修法**：每个模块入口做一次收敛。任意形状 → 已知形状，收敛失败就抛该层的错误类型。

```python
# 收敛前：假定响应是 JSON
return json.loads(response.read().decode()), response.status

# 收敛后：任何响应都变成 dict
def _as_dict(raw):
    try:
        return json.loads(raw)
    except (json.JSONDecodeError, ValueError):
        return {"error": f"响应不是 JSON: {raw[:200]}"}
```

`validate` 同理：`Wish` 是未校验输入，任何字段在参与运算前先收敛成已知类型。

## B. 契约没被结构强制

**症状**：价格问题被参数问题挡住、"一次报全部"只在文档里、输出点分散。

**本质**：契约是口头承诺，代码结构不阻止违反。

**修法**：把"收集"和"抛出"拆成两个阶段，中间不许有其它逻辑。

```python
def collect(model, wish, models) -> list[Problem]:
    """只收集，绝不抛。"""
    ...

def plan(model, wish, models) -> Plan:
    problems = collect(model, wish, models)
    if problems:
        raise Invalid(problems)
    return _build_plan(...)
```

价格检查属于 `collect`，不放在抛出之后。

输出同理：所有结果走一个 `report()`，两个分支不各自打印。

## C. 副作用污染主流程

**症状**：`mark_delivered` 写盘失败，导致下载成功被报成失败。

**本质**：主流程的返回值依赖次要副作用的成败。

**修法**：主流程返回结果，副作用单独兜住，失败只警告。

```python
size = out.stat().st_size
try:
    task_mod.mark_delivered(task.id, out, size)
except OSError as exc:
    print(f"警告: 交付状态记录失败 {exc}", file=sys.stderr)
return Artifact(...)          # 主结果不受影响
```

## D. 一个事实存两处

**症状**：`last.json` 和 `<taskId>.json` 内容完全相同，写两次，第二次失败会污染第一次。

**本质**：同一份事实有两个副本，没有主次。

**修法**：单一事实源。`last.json` 只存指针。

```json
// logs/last.json —— 只是指针
{"taskId": "2127602706487586816"}

// logs/<taskId>.json —— 唯一事实源
{"taskId": "...", "code": "...", "delivered": {...}}
```

## E. 预先加"可能有用"的东西

**症状**：`accepts_ratio` 死代码、`Wish.model` 死字段、变量遮蔽、解包未使用值。

**本质**：写代码时猜"以后可能用"，结果没人用，还增加阅读负担。

**修法**：只写当下被调用的东西。命名避开模块名。

```python
# 删掉：没人调用的属性
# 删掉：没人读的字段
# 改掉：task = query() → current = query()
```

## 母体与症状的对应

| 母体 | 症状编号 |
|---|---|
| A 边界不收敛 | 1, 2, 3, 5 |
| B 契约没被结构强制 | 4, 12 |
| C 副作用污染 | 6 |
| D 一个事实存两处 | 7 |
| E 预先加没用的 | 8, 9, 10, 11 |

## 检查清单

改代码后问五个问题：

1. 这个函数收到的输入，可能是任意形状吗？收敛了吗？
2. 这个契约，代码结构能阻止违反吗？还是只写在注释里？
3. 这里有次要副作用吗？它失败会污染主结果吗？
4. 同一个事实存了几处？哪处是主？
5. 这个东西现在有人调用吗？没有就删。
