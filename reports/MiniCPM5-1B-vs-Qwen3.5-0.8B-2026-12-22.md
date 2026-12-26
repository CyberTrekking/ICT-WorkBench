# MiniCPM5-1B vs 当前 Qwen3.5-0.8B LoRA 盲测对比（2026-12-22）

## 对比口径

- 数据：`fixtures/semantic-blind-v1/test.jsonl`，204 条，sha256 `402687e60cd892ba64a3a3a583af02026c3309184d6bccc1d0158e8f87228890`
- 链路：完全相同的生产二进制 `target/debug/parse_demand_text`（sha256 `a899025d…762546`）、同一 `llama-cli b13547`（sha256 `0fa2b521…dfdb02`）、同一 canonical prompt（sha256 `8baed923…5dd1`）、`enable_thinking=false`、`--temp 0 --top-k 1 -s 0`、workers=1、timeout=45s、原句确定性核对不变
- Qwen 侧：当前生产窄域 LoRA Q4_K_M，529,303,168 B，sha256 `65b5d1af…41d157`；报告 `reports/semantic-lora-v1b-q4-blind-w1.{json,md}`
- MiniCPM 侧：OpenBMB `MiniCPM5-1B-Q4_K_M.gguf` 原生权重（无本项目 LoRA），688,065,920 B，sha256 `81b64d05a23b17b34c475f42b3e72fbde62d4b92cc34541f7a8031d0752deafa`；报告 `reports/minicpm5-vs-qwen3.5-blinds-v1-w1.{json,md}`，用时 1285.8s
- 注意：MiniCPM 运行日志中 `model=qwen3.5-0.8b-q4_k_m` 是生产代码固定显示的模型标识，不是实际加载文件名；实际权重哈希见上/JSON。

## 结果对比

| 类别 | 门槛 | Qwen3.5-0.8B LoRA（当前生产） | MiniCPM5-1B 原生 Q4_K_M |
|---|---:|---:|---:|
| accept_multi | ≥57/60 | 58/60（54 模型 + 4 规则，2 追问） | 18/60（14 模型 + 4 规则，42 追问） |
| accept_cross | ≥44/48 | 48/48 | 1/48（1 模型正确，46 追问，1 错单） |
| clarify | ≥46/48 | 48/48 | 48/48 |
| fallback | =42/42 | 42/42 | 42/42 |
| rule_success | =6/6 | 6/6 | 6/6 |
| wrong_accept | 0 | 0 | **1**（sb-075） |
| 应接收类合计 | — | 106/108 | 19/108 |

阶段分布：Qwen semantic_accepted 102 / clarify 50 / fallback 42 / rule 9 / builtin 1；MiniCPM semantic_accepted 16 / clarify 136 / fallback 42 / rule 9 / builtin 1。

## 主要观察

1. MiniCPM5-1B 原生权重在当前同一 canonical prompt 下大量复读示例值：大量 multi 样本输出 `stores=5, cameras_per_store=4`，与示例「5家门店，每店4路」逐字一致，随后被原句核对丢弃并转追问。
2. 跨城类几乎全部转追问（46/48），且 `sb-075` 出现错单：原句写 100Mbps，模型给 1000Mbps，原句核对丢弃 `wan_mbps` 后仍以 `wan_mbps=null` 接受了方案；说明「模型给错宽带值但同句摄像头数正确」时，现有核对只丢字段、没有把该行转追问，存在错单暴露面（该风险不是 MiniCPM 独有，需单独审查）。
3. clarify / fallback / rule_success 三类两者都满分；差异集中在需要模型真正抽取数字的 accept_multi / accept_cross。

## 公平性与限制（需独立审查）

- 主要对比是「当前生产 LoRA 专精模型 vs MiniCPM 原生零样本」：两者起跑线不公平，不能据此断言 MiniCPM5-1B 作为基座经过窄域训练后不如 Qwen3.5-0.8B。
- 仅跑一套 canonical prompt、一套 204 条集；未对 MiniCPM 做去示例/提示词消融或 MiniCPM 官方模板适配，也未训练 MiniCPM LoRA。
- 结论只针对「当前生产链路下直接替换 MiniCPM5-1B 原生 Q4_K_M 是否更优」；不能外推为 MiniCPM 模型固有能力和微调潜力更差。
- Qwen W1 JSON 中记录的旧候选路径 `.local/semantic-sft/flat-v1b-q4_k_m.gguf` 已按清理规则删除，当前生产路径 `.local/local-model/share/qwen3.5-0.8b-q4_k_m.gguf` 哈希相同（`65b5d1af…41d157`）。

## R-30 独立对抗审查（2026-12-22，o_000oxT3B4Ac）

**窄结论：PASS（成立）**：在当前 canonical prompt、同一 runner、同一 llama-cli、同一 204 条盲测集、workers=1 下，把当前生产 Qwen3.5-0.8B 窄域 LoRA 直接替换成 MiniCPM5-1B 原生 Q4_K_M，抽取表现明显退化。

**外推结论：FAIL（证据不足）**：不能据此说 MiniCPM5-1B 模型本身更差、或微调后不会更好。

- 数字/哈希/文件一致性经独立重算通过；Qwen 旧候选路径已删但当前生产路径同哈希。
- 示例复读事实：117/204 条同时出现 `模型5`、`模型4` 被拒；42/42 条 `accept_multi` 失败含 5/4；43/47 条 `accept_cross` 失败含 5/4。
- 归因不足：示例复读只能证明「当前协议下失败」，不能唯一归因于模型能力；prompt 自带示例、原始 stdout 未保留、MiniCPM chat template/运行时适配未验证。
- **sb-075 确认是独立生产链路缺陷**：原句 `100Mbps`、模型给 `1000Mbps`，`wan_mbps` 被核对丢弃成 `null` 后仍被接受；根因在 `semantic.rs::verify_against_text` → `text_request.rs` 跨城分支 → `nlq.rs` 对 `None` 不收 WAN 端口门槛，非 MiniCPM 独有；`2000Mbps/10000Mbps` 场景可能漏掉 2.5G/万兆口硬约束。需补回归：原文有明确宽带但模型值不符时，不得以 `wan_mbps=null` 接受，应使用原句核对值或转追问。

若要把结论扩展到「MiniCPM5-1B 是否更优」，需补：Qwen 基座 vs MiniCPM 原生同协议对照、去示例/prompt 消融、同数据同超参的 MiniCPM 窄域 LoRA、以及保存原始模型 stdout。
