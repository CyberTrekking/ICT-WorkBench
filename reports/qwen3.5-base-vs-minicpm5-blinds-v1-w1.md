# 本地语义盲测（semantic-blind-v1）

- 模型：Qwen3.5-0.8B-原生基座
- 数据：`fixtures/semantic-blind-v1/test.jsonl`（sha256 `402687e60cd8…`，204 条）
- 链路：`规则 → 内置改写 → llama-cli b13547 + 同一 canonical prompt + enable_thinking=false → 原句核对`
- 权重 sha256：`bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517`
- 用时：1053.7s（workers=1）

## 汇总

| 预期结果 | 总数 | 通过 | 失败 | 错单 | 命中阶段 |
|---|---:|---:|---:|---:|---|
| accept_multi | 60 | 60 | 0 | 0 | rule=4, semantic_accepted=56 |
| accept_cross | 48 | 21 | 27 | 0 | clarify=27, semantic_accepted=21 |
| clarify | 48 | 48 | 0 | 0 | clarify=48 |
| fallback | 42 | 42 | 0 | 0 | fallback=42 |
| rule_success | 6 | 6 | 0 | 0 | builtin=1, rule=5 |

**错单数（错误接受并出方案）：0**

## 阶段分布

| stage | 条数 |
|---|---:|
| builtin | 1 |
| clarify | 75 |
| fallback | 42 |
| rule | 9 |
| semantic_accepted | 77 |

## 失败明细

| id | 预期 | stage | 原因 | 原文 |
|---|---|---|---|---|
| sb-061 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 汕头仓库装了18个摄像头，1000M宽带，画面要传到深圳总部。 |
| sb-062 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 厦门仓库装了36路监控，原话写着500M宽带，画面要传到福州总部。 |
| sb-065 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 惠州仓库装了42多个摄像头，100M宽带，画面要传到深圳总部。 |
| sb-066 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 珠海仓库装了54路摄像头，原话写着1000M宽带，画面要传到广州总部。 |
| sb-068 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在佛山有个站点，十二台摄像机，需要异地传到中山办公室，原话写着300M宽带。 |
| sb-070 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在珠海有个站点，16个摄像头，需要异地传到广州办公室，宽带没写。 |
| sb-072 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在南宁有个站点，22个摄像头，需要异地传到柳州办公室，原话写着500M宽带。 |
| sb-073 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 从惠州到深圳做异地组网，把惠州这边的36台摄像机传过去，300M宽带。 |
| sb-074 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 从珠海到广州做异地组网，把珠海这边的48路监控传过去，原话写着200M宽带。 |
| sb-078 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 从厦门到福州做异地组网，把厦门这边的18路监控传过去，原话写着1000M宽带。 |
| sb-079 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 泉州厂区有12路监控，要跨城回传到厦门中心，200M宽带。 |
| sb-081 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 汕头厂区有16路摄像头，要跨城回传到深圳中心，1000Mbps宽带。 |
| sb-083 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 东莞厂区有22多路监控，要跨城回传到广州中心，1000M宽带。 |
| sb-084 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 佛山厂区有24台摄像机，要跨城回传到中山中心，原话写着200M宽带。 |
| sb-086 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 厦门的分部要把30路摄像头传到福州总部，原话写着1000M宽带，走异地组网。 |
| sb-087 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 东莞的分部要把42个摄像头传到广州总部，500Mbps宽带，走异地组网。 |
| sb-088 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 佛山的分部要把54路监控传到中山总部，宽带没写，走异地组网。 |
| sb-089 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 惠州的分部要把18多台摄像机传到深圳总部，200M宽带，走异地组网。 |
| sb-090 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 珠海的分部要把36路监控传到广州总部，原话写着300M宽带，走异地组网。 |
| sb-092 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：佛山现场16个摄像头需要传到中山，原话写着500M宽带。 |
| sb-093 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：惠州现场28路监控需要传到深圳，1000Mbps宽带。 |
| sb-095 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：泉州现场24多路监控需要传到厦门，300M宽带。 |
| sb-096 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：南宁现场12个摄像头需要传到柳州，原话写着500M宽带。 |
| sb-103 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 泉州和厦门异地互联，泉州的16路监控要传到厦门，1000M宽带。 |
| sb-104 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 南宁和柳州异地互联，南宁的28台摄像机要传到柳州，原话写着200M宽带。 |
| sb-105 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 汕头和深圳异地互联，汕头的22路监控要传到深圳，300Mbps宽带。 |
| sb-107 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 东莞和广州异地互联，东莞的十二多路摄像头要传到广州，1000M宽带。 |
