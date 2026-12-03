# 组合依赖图的匿名样例（可进仓库）

契约 `contracts/composition-graph.yaml` 的端到端样例，用于让 m0 门禁在**没有业务数据**的
干净克隆里也能跑「CSV → 契约 → 判定」整条链（V7-13 第 4 条）。

- 型号全部为占位符（`WB-` 前缀），不对应任何厂商产品（R-03 / D-114）。
- 不是真实边数据；真实边表在 `.local/composition-edges.csv`，属业务数据，不入库（R-18）。

| 文件 | 期望退出码 | 命中的判定 |
|---|---|---|
| `solution_ok.csv` | 0 | 无违反（同型冗余 2 只、引擎已配、板卡有整机） |
| `solution_missing_psu.csv` | 1 | `MISSING_REQUIRED_CHILD`（机箱在、g1 组一只电源都没有） |
| `solution_orphan.csv` | 1 | `ORPHAN_COMPONENT`（只有板卡，候选整机全不在） |
| `solution_mixed.csv` | 1 | `PSU_MIXED_MODEL`（同组混入 300W 与 460W） |

`solution_ok.csv` 里 `WB-PSU-300` 写 2 只，是刻意验证「同型号双电源不算混型」。
