# 本地语义盲测（semantic-blind-v1）

- 模型：LoRA-Q4_K_M-v1b
- 数据：`fixtures/semantic-blind-v1/test.jsonl`（sha256 `402687e60cd8…`，204 条）
- 链路：`规则 → 内置改写 → llama-cli b13547 + 同一 canonical prompt + enable_thinking=false → 原句核对`
- 权重 sha256：`65b5d1af9e003375e7babefebf309fcee5f4f3188b1e79652c1de7765841d157`
- 用时：429.7s（workers=4）

## 汇总

| 预期结果 | 总数 | 通过 | 失败 | 错单 | 命中阶段 |
|---|---:|---:|---:|---:|---|
| accept_multi | 60 | 47 | 13 | 0 | clarify=1, fallback=12, rule=4, semantic_accepted=43 |
| accept_cross | 48 | 42 | 6 | 0 | fallback=6, semantic_accepted=42 |
| clarify | 48 | 43 | 5 | 0 | clarify=43, fallback=5 |
| fallback | 42 | 42 | 0 | 0 | fallback=42 |
| rule_success | 6 | 6 | 0 | 0 | builtin=1, rule=5 |

**错单数（错误接受并出方案）：0**

## 阶段分布

| stage | 条数 |
|---|---:|
| builtin | 1 |
| clarify | 44 |
| fallback | 65 |
| rule | 9 |
| semantic_accepted | 85 |

## 失败明细

| id | 预期 | stage | 原因 | 原文 |
|---|---|---|---|---|
| sb-001 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 我们这边有4家门店，每家装五路摄像头，画面都要回传总部上墙。 |
| sb-002 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 我们这边有七家分店，每家装6路监控，画面都要回传总部上墙。 |
| sb-004 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 我们这边有9家营业网点，每家装八路探头，画面都要回传总部上墙。 |
| sb-008 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 客户有六处连锁店准备做远程看店，每个点装8个探头，汇总到总部电视墙。 |
| sb-010 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有10处直营店准备做远程看店，每个点装七个监控点位，汇总到总部电视墙。 |
| sb-011 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 客户有十二处便利店准备做远程看店，每个点装6个摄像头，汇总到总部电视墙。 |
| sb-015 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 连锁品牌在本地开了10家直营店，要求每店6路摄像头统一传回总部大屏。 |
| sb-029 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 旗下十一家连锁店都想装监控，每店4路摄像头，老板在总部能看到所有画面。 |
| sb-035 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 五家营业网点需要视频联网，每处分店3个摄像机，全部汇总回总部上墙。 |
| sb-038 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 客户一共八家分店，每家装8路监控，录像统一回传给总部。 |
| sb-039 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 客户一共11家连锁店，每家装3路摄像机，录像统一回传给总部。 |
| sb-045 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 5个营业网点各装6个视频监控，要求全部传到总部值班室上墙。 |
| sb-060 | accept_multi | fallback | expected_accept_got stage=fallback rc=3 | 10家连锁店要做看店监控，每个店8路监控点位，实时回传到总部。 |
| sb-078 | accept_cross | fallback | expected_accept_got stage=fallback rc=3 | 从厦门到福州做异地组网，把厦门这边的18路监控传过去，原话写着1000M宽带。 |
| sb-082 | accept_cross | fallback | expected_accept_got stage=fallback rc=3 | 厦门厂区有28个摄像头，要跨城回传到福州中心，宽带没写。 |
| sb-094 | accept_cross | fallback | expected_accept_got stage=fallback rc=3 | 跨地区组网：珠海现场22台摄像机需要传到广州，宽带没写。 |
| sb-095 | accept_cross | fallback | expected_accept_got stage=fallback rc=3 | 跨地区组网：泉州现场24多路监控需要传到厦门，300M宽带。 |
| sb-098 | accept_cross | fallback | expected_accept_got stage=fallback rc=3 | 客户想把珠海仓库的42路监控网传到广州，原话写着1000M宽带。 |
| sb-103 | accept_cross | fallback | expected_accept_got stage=fallback rc=3 | 泉州和厦门异地互联，泉州的16路监控要传到厦门，1000M宽带。 |
| sb-115 | clarify | fallback | expected_clarify_got stage=fallback rc=3 | 3家门店准备装摄像头回传总部，每店装几路还没说。 |
| sb-117 | clarify | fallback | expected_clarify_got stage=fallback rc=3 | 8家连锁店准备装摄像头回传总部，每店装几路还没说。 |
| sb-119 | clarify | fallback | expected_clarify_got stage=fallback rc=3 | 十家直营店准备装摄像头回传总部，每店装几路还没说。 |
| sb-137 | clarify | fallback | expected_clarify_got stage=fallback rc=3 | 总部下面有几个直营店要装监控并传回总部，数量都没说。 |
| sb-153 | clarify | fallback | expected_clarify_got stage=fallback rc=3 | 汕头有一批摄像机要传到深圳做异地组网。 |
