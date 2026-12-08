# 决策日志（append-only）

> 只记「为什么有这个开关 / 这条门槛」，不重复 AGENTS.md 的条款正文；与 AGENTS.md 冲突时以 AGENTS.md 为准。
> 新增只追加，不删旧行；需要撤销就再写一行标注「已被 <编号> 取代」。

| 日期 | 编号 | 一句话 | 出处 |
|---|---|---|---|
| 2026-12-08 | A-001 | **批量抓取开关（`config/fetch.yaml: batch.enabled`）打开前，反爬覆盖率门禁必须 PASS**——即被挡页命中 ≥90%、正常页误判 =0，且正样本 ≥5 份；未达标时 `scripts/challenge_gate.py` 对开关打开态返回 FAIL 而非 SKIP。 | T12 第 132 轮 N-131-3 / 第 140 轮 R3；实现见 `scripts/challenge_gate.py`、`scripts/ci_local.sh` |
