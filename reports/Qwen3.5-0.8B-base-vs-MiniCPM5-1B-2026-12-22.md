# Qwen3.5-0.8B 原生基座 vs MiniCPM5-1B 原生基座盲测对比（2026-12-22）

## 口径

- 同一 204 条盲测集：`fixtures/semantic-blind-v1/test.jsonl`，sha256 `402687e60cd892ba64a3a3a583af02026c3309184d6bccc1d0158e8f87228890`
- 同一生产二进制 `target/debug/parse_demand_text`（sha256 `a899025d…762546`）、同一 `llama-cli b13547`（sha256 `0fa2b521…dfdb02`）、同一 canonical prompt（2 条示例，sha256 `8baed923…5dd1`）、`enable_thinking=false`、`--temp 0 --top-k 1 -s 0`、workers=1、timeout=45s、原句核对与建单链路一致
- 两侧均为**原生基座、未做本项目窄域 LoRA**，均为 Q4_K_M：
  - Qwen3.5-0.8B 原生基座：532,517,120 B，sha256 `bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517`；报告 `reports/qwen3.5-base-vs-minicpm5-blinds-v1-w1.{json,md}`，1053.7s
  - MiniCPM5-1B 原生基座：688,065,920 B，sha256 `81b64d05a23b17b34c475f42b3e72fbde62d4b92cc34541f7a8031d0752deafa`；报告 `reports/minicpm5-vs-qwen3.5-blinds-v1-w1.{json,md}`，1285.8s

## 结果

| 类别 | 门槛 | Qwen3.5-0.8B 原生基座 | MiniCPM5-1B 原生基座 |
|---|---:|---:|---:|
| accept_multi | ≥57/60 | **60/60**（56 模型 + 4 规则） | 18/60（14 模型 + 4 规则，42 追问） |
| accept_cross | ≥44/48 | **21/48**（27 追问） | 1/48（1 正确，46 追问，1 错单） |
| clarify | ≥46/48 | 48/48 | 48/48 |
| fallback | =42/42 | 42/42 | 42/42 |
| rule_success | =6/6 | 6/6 | 6/6 |
| wrong_accept | 0 | **0** | **1**（sb-075） |
| 应接收类合计 | — | **81/108** | 19/108 |

阶段分布：Qwen 基座 semantic_accepted 77 / clarify 75 / fallback 42 / rule 9 / builtin 1；MiniCPM semantic_accepted 16 / clarify 136 / fallback 42 / rule 9 / builtin 1。

对照：本次 Qwen 基座结果与既有 `reports/semantic-baseline-v1.{json,md}`（同权重哈希、同数据）逐类完全一致，说明重跑可复现。当前生产 Qwen3.5-0.8B LoRA 为 accept_multi 58/60、accept_cross 48/48、wrong_accept=0；即 LoRA 主要补强了跨城抽取（21/48 → 48/48），多门店基座本身已 60/60。

## 观察

- 在完全同样的「原生基座 + 同一 canonical 2-shot prompt」下，Qwen3.5-0.8B 基座明显优于 MiniCPM5-1B：应接收类 81/108 vs 19/108，且 MiniCPM 有 1 个错单、Qwen 0 错单。
- MiniCPM 的主要失败模式是大量复读示例里的 `stores=5 / cameras_per_store=4`，随后被原句核对丢弃并转追问；Qwen 基座未出现这种示例复读，多门店类全对，跨城类仍有 27 条转追问。
- `sb-075` 仍暴露生产链路独立缺陷：原句 100Mbps、MiniCPM 报 1000Mbps，`wan_mbps` 被丢弃为 null 后仍被接受。Qwen 基座在该条正确输出 100Mbps，未触发。
- 限制：只测一套 canonical prompt（含 2-shot）与一套 204 条集；不评价两者去示例、官方模板适配或再训练后的表现；本结论仅针对当前协议下的原生基座。

## R-30 独立复核（2026-12-22，o_000oxT3B4Ac）

**复核结论：PASS**——当前协议下「Qwen3.5-0.8B 原生基座明显优于 MiniCPM5-1B 原生基座」成立。

- 204 条逐条重算与报告一致：Qwen 基座 81/108、wrong_accept=0；MiniCPM 基座 19/108、wrong_accept=1（sb-075）。
- 与旧 `reports/semantic-baseline-v1.json` 逐条比较，204 条 `stage / pass / wrong_accept / actual / reason` 全 0 差异；Qwen 基座哈希与旧基座一致。
- sb-075 在 Qwen 基座正确输出 `wan_mbps=100`，未触发；MiniCPM 的 1000Mbps 被丢为 null 后接受，仍是独立生产链路缺陷，未解决。
- 限制：结论仅限当前 canonical 2-shot prompt 与统一运行协议，不外推到去示例、官方模板适配或再训练后；Qwen 基座跨城类 21/48 仍低于 44/48 门槛，当前 LoRA 跨城补强仍有必要；两个 probe 临时权重已按清理规则删除，哈希以运行前实测记录在 JSON 为准。
