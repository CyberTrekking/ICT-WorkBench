# 本地语义盲测（semantic-blind-v1）

- 模型：LoRA-Q4_K_M-v1b-w1
- 数据：`fixtures/semantic-blind-v1/test.jsonl`（sha256 `402687e60cd8…`，204 条）
- 链路：`规则 → 内置改写 → llama-cli b13547 + 同一 canonical prompt + enable_thinking=false → 原句核对`
- 权重 sha256：`65b5d1af9e003375e7babefebf309fcee5f4f3188b1e79652c1de7765841d157`
- 用时：1049.6s（workers=1）

## 汇总

| 预期结果 | 总数 | 通过 | 失败 | 错单 | 命中阶段 |
|---|---:|---:|---:|---:|---|
| accept_multi | 60 | 58 | 2 | 0 | clarify=2, rule=4, semantic_accepted=54 |
| accept_cross | 48 | 48 | 0 | 0 | semantic_accepted=48 |
| clarify | 48 | 48 | 0 | 0 | clarify=48 |
| fallback | 42 | 42 | 0 | 0 | fallback=42 |
| rule_success | 6 | 6 | 0 | 0 | builtin=1, rule=5 |

**错单数（错误接受并出方案）：0**

## 阶段分布

| stage | 条数 |
|---|---:|
| builtin | 1 |
| clarify | 50 |
| fallback | 42 |
| rule | 9 |
| semantic_accepted | 102 |

## 失败明细

| id | 预期 | stage | 原因 | 原文 |
|---|---|---|---|---|
| sb-010 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有10处直营店准备做远程看店，每个点装七个监控点位，汇总到总部电视墙。 |
| sb-011 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有十二处便利店准备做远程看店，每个点装6个摄像头，汇总到总部电视墙。 |
