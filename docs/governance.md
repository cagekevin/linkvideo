# 长期准则

> 这里放项目的制度资产：文档怎么分层、ADR 和债务账本怎么维护。
> 每次任务的动作流程和沟通规范在 [AGENTS.md](../AGENTS.md)；技术约定在 [conventions.md](conventions.md)。

## 文档体系分层

约定按**变化速度**分层，慢的改得少、是快的依据：

- 意图：`docs/context.md`
- 行为：`docs/spec/`
- 实现：`docs/architecture.md`（代码的摘要）
- 准则：`docs/adr/`（见下方 ADR 章节）
- 施工图：`docs/plan/`（一次性，落地即作废）
- 账本：`daily/架构日志/债务.md`

谁优先、什么时候读哪份，见 `docs/README.md` 的表。

## ADR（`docs/adr/`）

`docs/adr/` 下现有 9 条 ADR 是项目必须遵守的准则：只读不改、不删、不新增，开工和改码都以它们为准。

- 新的约定写进 [conventions.md](conventions.md)，不新增 ADR。
- `node scripts/adr.mjs` 只用来读（`list` / `show` / `refs` / `audit`），不用写操作；索引 `docs/adr/README.md` 保持现状，禁手改。

```bash
node scripts/adr.mjs list --all
node scripts/adr.mjs show 0001
node scripts/adr.mjs audit
```

## 债务账本（`daily/架构日志/债务.md`）

碰到既有代码违反 conventions / ADR / spec 或 architecture：**先登记债，继续手上的活**，不许顺手改，也不许只在回答里提一句。

- 唯一账本 `daily/架构日志/债务.md`，唯一写入口 `scripts/debt.mjs`；**禁手写表格行**。
- 摘要 ≤120 字，禁裸 `|`，引号用「」。审计可以结论「无债」，不许为凑数登记假债。
- 回答里只给债号（`TD-<区号>-<序号>`），不复述全文。

区号（`scripts/arch-index.mjs` 的 `AREAS` 必须与这张表一致）：

| 区号 | 区域           |
| ---- | -------------- |
| 01   | 领域与业务规则 |
| 02   | 数据与持久化   |
| 03   | 接口与装配     |
| 04   | UI 与交互      |
| 05   | 测试与验收     |
| 06   | 构建与发布     |
| 07   | 文档与治理     |

```bash
node scripts/debt.mjs add --area 03 --summary "…" --class 增债 --rate 中
node scripts/debt.mjs list
node scripts/debt.mjs show TD-03-1
node scripts/debt.mjs resolve TD-03-1 --note "销账证据"
node scripts/debt.mjs archive
```

区域日志 `daily/架构日志/<NN>-<区域>-<主题>-<日期>.md` 是明细真源：探到了什么、证据、结论。`债务.md` 只登记一行摘要，`index.md` 由 `node scripts/arch-index.mjs` 生成。三者不互相复述；起头复制 `_template.md`。
