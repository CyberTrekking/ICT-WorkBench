# 决策日志（append-only）

> 只记「为什么有这个开关 / 这条门槛」，不重复 AGENTS.md 的条款正文；与 AGENTS.md 冲突时以 AGENTS.md 为准。
> 新增只追加，不删旧行；需要撤销就再写一行标注「已被 <编号> 取代」。

| 日期 | 编号 | 一句话 | 出处 |
|---|---|---|---|
| 2026-12-08 | A-002 | **反爬门禁口径改为 fail-closed**（取代 A-001 的「正样本 ≥5」）：判据 = ① 非参数表应答（被挡页 / 接口报错体）无一落入 `Fetched`；② 正常 step2 参数页误判 = 0；③ 两类样本各 ≥1 份（谓词不许为空）；④ status 从 manifest 读、已定性状态码优先于文案。不再存在「样本不足所以 SKIP」。**用户 2026-12-08 当场拍板**（三选一中选「漏一个都不行」）。 | 用户拍板；实现 `scripts/challenge_gate.py`、`scripts/ci_local.sh` |
| 2026-12-08 | A-001 → **已被 A-002 取代** | **批量抓取开关（`config/fetch.yaml: batch.enabled`）打开前，反爬覆盖率门禁必须 PASS**——即被挡页命中 ≥90%、正常页误判 =0，且正样本 ≥5 份；未达标时 `scripts/challenge_gate.py` 对开关打开态返回 FAIL 而非 SKIP。 | T12 第 132 轮 N-131-3 / 第 140 轮 R3；实现见 `scripts/challenge_gate.py`、`scripts/ci_local.sh` |
