# 组合依赖图的匿名样例（可进仓库）

契约 `contracts/composition-graph.yaml` 的端到端样例，用于让 m0 门禁在**没有业务数据**的
干净克隆里也能跑「CSV → 契约 → 判定」整条链（V7-13 第 4 条）。

- 型号全部为占位符（`WB-` 前缀），不对应任何厂商产品（R-03 / D-114）。
- 不是真实边数据；真实边表在 `.local/composition-edges.csv`，属业务数据，不入库（R-18）。

| 文件 | 期望退出码 | 命中的判定 |
|---|---|---|
| `solution_ok.csv` | 0 | 无违反（同型冗余 2 只、引擎已配、板卡有整机） |
| `solution_missing_psu.csv` | 1 | `MISSING_REQUIRED_CHILD`（机箱在、g1 组一只电源都没有） |
| `solution_orphan.csv` | 1 | `ORPHAN_BOARD`（只有板卡，候选整机全不在） |
| `solution_mixed.csv` | 1 | `PSU_MIXED_MODEL`（同组混入 300W 与 460W） |

`solution_ok.csv` 里 `WB-PSU-300` 写 2 只，是刻意验证「同型号双电源不算混型」。

## 方向敏感样例（V8-11）

`solution_psu_only.csv`（方案里只有一只电源、没有任何机箱）是**唯一**对组合图「方向」敏感的样例：

| 方向设定 | 判定 | 退出码 |
|---|---|---|
| 正确（`requires` = `parent_is_whole`） | `ORPHAN_PSU`：电源在，候选整机全不在方案里 | 1 |
| 被标反（`requires` = `parent_is_part`） | 电源不再被当成「缺父整机」，无违反 | 0 |

其余四例在方向翻转后退出码**逐一不变**（实测：0 / 1 / 1 / 1），因为它们的红是被别的码顶上的
——例如 `solution_missing_psu` 的红不只来自 `MISSING_REQUIRED_CHILD`。所以四个旧样例只覆盖
「红不红」，不覆盖「为什么红」；这一例补的是后者。

## 期望码登记（V9-4）

只比对退出码证明得了「红了」，证明不了「为什么红」：回归把判定码换掉、退出码照样是 1，
门禁会 PASS。所以门禁对**五例逐例登记期望命中的码**（`check_gate_override.py` 的
`fixture_cases`），跑 `check_consistency.py --json` 解析 `violations[].code` 断言该码出现：

| 样例 | 退出码 | 期望命中码 |
|---|---|---|
| `solution_ok.csv` | 0 | 无违反（`violations` 必须为空） |
| `solution_missing_psu.csv` | 1 | `MISSING_REQUIRED_CHILD` |
| `solution_orphan.csv` | 1 | `ORPHAN_BOARD` |
| `solution_mixed.csv` | 1 | `PSU_MIXED_MODEL` |
| `solution_psu_only.csv` | 1 | `ORPHAN_PSU` |

后三例同时钉住「孤儿按 `part_kind` 分型」：板卡孤儿报 `ORPHAN_BOARD`、电源孤儿报 `ORPHAN_PSU`，
掉回兜底码 `ORPHAN_COMPONENT` 即 FAIL。
