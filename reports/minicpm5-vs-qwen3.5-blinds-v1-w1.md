# 本地语义盲测（semantic-blind-v1）

- 模型：MiniCPM5-1B-Q4_K_M
- 数据：`fixtures/semantic-blind-v1/test.jsonl`（sha256 `402687e60cd8…`，204 条）
- 链路：`规则 → 内置改写 → llama-cli b13547 + 同一 canonical prompt + enable_thinking=false → 原句核对`
- 权重 sha256：`81b64d05a23b17b34c475f42b3e72fbde62d4b92cc34541f7a8031d0752deafa`
- 用时：1285.8s（workers=1）

## 汇总

| 预期结果 | 总数 | 通过 | 失败 | 错单 | 命中阶段 |
|---|---:|---:|---:|---:|---|
| accept_multi | 60 | 18 | 42 | 0 | clarify=42, rule=4, semantic_accepted=14 |
| accept_cross | 48 | 1 | 47 | 1 | clarify=46, semantic_accepted=2 |
| clarify | 48 | 48 | 0 | 0 | clarify=48 |
| fallback | 42 | 42 | 0 | 0 | fallback=42 |
| rule_success | 6 | 6 | 0 | 0 | builtin=1, rule=5 |

**错单数（错误接受并出方案）：1** → sb-075

## 阶段分布

| stage | 条数 |
|---|---:|
| builtin | 1 |
| clarify | 136 |
| fallback | 42 |
| rule | 9 |
| semantic_accepted | 16 |

## 失败明细

| id | 预期 | stage | 原因 | 原文 |
|---|---|---|---|---|
| sb-001 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 我们这边有4家门店，每家装五路摄像头，画面都要回传总部上墙。 |
| sb-008 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有六处连锁店准备做远程看店，每个点装8个探头，汇总到总部电视墙。 |
| sb-009 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有9处营业网点准备做远程看店，每个点装3个视频监控，汇总到总部电视墙。 |
| sb-010 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有10处直营店准备做远程看店，每个点装七个监控点位，汇总到总部电视墙。 |
| sb-011 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有十二处便利店准备做远程看店，每个点装6个摄像头，汇总到总部电视墙。 |
| sb-012 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户有3处门店准备做远程看店，每个点装5个监控，汇总到总部电视墙。 |
| sb-014 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 连锁品牌在本地开了九家营业网点，要求每店7路监控点位统一传回总部大屏。 |
| sb-015 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 连锁品牌在本地开了10家直营店，要求每店6路摄像头统一传回总部大屏。 |
| sb-016 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 连锁品牌在本地开了12家便利店，要求每店五路监控统一传回总部大屏。 |
| sb-017 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 连锁品牌在本地开了三家门店，要求每店4路摄像机统一传回总部大屏。 |
| sb-018 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 连锁品牌在本地开了8家分店，要求每店8路探头统一传回总部大屏。 |
| sb-019 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 这个客户一共有9家营业网点，每个门店布六个摄像头，视频集中传到总部监控室。 |
| sb-022 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 这个客户一共有3家门店，每个门店布八个探头，视频集中传到总部监控室。 |
| sb-025 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 旗下10家直营店都想装监控，每店四路摄像机，老板在总部能看到所有画面。 |
| sb-026 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 旗下十二家便利店都想装监控，每店8路探头，老板在总部能看到所有画面。 |
| sb-027 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 旗下3家门店都想装监控，每店5路视频监控，老板在总部能看到所有画面。 |
| sb-028 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 旗下8家分店都想装监控，每店六路监控点位，老板在总部能看到所有画面。 |
| sb-029 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 旗下十一家连锁店都想装监控，每店4路摄像头，老板在总部能看到所有画面。 |
| sb-030 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 旗下5家营业网点都想装监控，每店8路监控，老板在总部能看到所有画面。 |
| sb-031 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 12家便利店需要视频联网，每处分店五个视频监控，全部汇总回总部上墙。 |
| sb-032 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 三家门店需要视频联网，每处分店6个监控点位，全部汇总回总部上墙。 |
| sb-034 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 11家连锁店需要视频联网，每处分店八个监控，全部汇总回总部上墙。 |
| sb-035 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 五家营业网点需要视频联网，每处分店3个摄像机，全部汇总回总部上墙。 |
| sb-036 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 4家直营店需要视频联网，每处分店7个探头，全部汇总回总部上墙。 |
| sb-037 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户一共3家门店，每家装四路摄像头，录像统一回传给总部。 |
| sb-038 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户一共八家分店，每家装8路监控，录像统一回传给总部。 |
| sb-039 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户一共11家连锁店，每家装3路摄像机，录像统一回传给总部。 |
| sb-040 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户一共5家营业网点，每家装七路探头，录像统一回传给总部。 |
| sb-041 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户一共四家直营店，每家装6路视频监控，录像统一回传给总部。 |
| sb-042 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 客户一共7家便利店，每家装5路监控点位，录像统一回传给总部。 |
| sb-045 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 5个营业网点各装6个视频监控，要求全部传到总部值班室上墙。 |
| sb-046 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 4个直营店各装五个监控点位，要求全部传到总部值班室上墙。 |
| sb-048 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 6个门店各装8个监控，要求全部传到总部值班室上墙。 |
| sb-049 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 门店改造：11家连锁店，每店六个视频监控，画面统一接入总部监控中心。 |
| sb-050 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 门店改造：五家营业网点，每店5个监控点位，画面统一接入总部监控中心。 |
| sb-051 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 门店改造：4家直营店，每店4个摄像头，画面统一接入总部监控中心。 |
| sb-054 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 门店改造：9家分店，每店6个探头，画面统一接入总部监控中心。 |
| sb-056 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 四家直营店要做看店监控，每个店8路监控，实时回传到总部。 |
| sb-057 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 7家便利店要做看店监控，每个店5路摄像机，实时回传到总部。 |
| sb-058 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 6家门店要做看店监控，每个店六路探头，实时回传到总部。 |
| sb-059 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 九家分店要做看店监控，每个店4路视频监控，实时回传到总部。 |
| sb-060 | accept_multi | clarify | expected_accept_got stage=clarify rc=3 | 10家连锁店要做看店监控，每个店8路监控点位，实时回传到总部。 |
| sb-061 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 汕头仓库装了18个摄像头，1000M宽带，画面要传到深圳总部。 |
| sb-062 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 厦门仓库装了36路监控，原话写着500M宽带，画面要传到福州总部。 |
| sb-063 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 东莞仓库装了48台摄像机，300Mbps宽带，画面要传到广州总部。 |
| sb-064 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 佛山仓库装了30路监控，宽带没写，画面要传到中山总部。 |
| sb-065 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 惠州仓库装了42多个摄像头，100M宽带，画面要传到深圳总部。 |
| sb-066 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 珠海仓库装了54路摄像头，原话写着1000M宽带，画面要传到广州总部。 |
| sb-067 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在东莞有个站点，24路监控，需要异地传到广州办公室，500M宽带。 |
| sb-068 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在佛山有个站点，十二台摄像机，需要异地传到中山办公室，原话写着300M宽带。 |
| sb-069 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在惠州有个站点，20路监控，需要异地传到深圳办公室，200Mbps宽带。 |
| sb-070 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在珠海有个站点，16个摄像头，需要异地传到广州办公室，宽带没写。 |
| sb-071 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在泉州有个站点，28多路摄像头，需要异地传到厦门办公室，1000M宽带。 |
| sb-072 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户在南宁有个站点，22个摄像头，需要异地传到柳州办公室，原话写着500M宽带。 |
| sb-073 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 从惠州到深圳做异地组网，把惠州这边的36台摄像机传过去，300M宽带。 |
| sb-074 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 从珠海到广州做异地组网，把珠海这边的48路监控传过去，原话写着200M宽带。 |
| sb-075 | accept_cross | semantic_accepted | accepted_but_fields_mismatch expected={'cameras': 30, 'cameras_total': 30, 'wan_mbps': 100} actual={'cameras': 30, 'cameras_total': 30, 'wan_mbps': None} | 从泉州到厦门做异地组网，把泉州这边的30个摄像头传过去，100Mbps宽带。 |
| sb-077 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 从汕头到深圳做异地组网，把汕头这边的54多个摄像头传过去，500M宽带。 |
| sb-078 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 从厦门到福州做异地组网，把厦门这边的18路监控传过去，原话写着1000M宽带。 |
| sb-079 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 泉州厂区有12路监控，要跨城回传到厦门中心，200M宽带。 |
| sb-080 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 南宁厂区有20个摄像头，要跨城回传到柳州中心，原话写着100M宽带。 |
| sb-081 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 汕头厂区有16路摄像头，要跨城回传到深圳中心，1000Mbps宽带。 |
| sb-082 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 厦门厂区有28个摄像头，要跨城回传到福州中心，宽带没写。 |
| sb-083 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 东莞厂区有22多路监控，要跨城回传到广州中心，1000M宽带。 |
| sb-084 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 佛山厂区有24台摄像机，要跨城回传到中山中心，原话写着200M宽带。 |
| sb-085 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 汕头的分部要把48个摄像头传到深圳总部，100M宽带，走异地组网。 |
| sb-086 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 厦门的分部要把30路摄像头传到福州总部，原话写着1000M宽带，走异地组网。 |
| sb-087 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 东莞的分部要把42个摄像头传到广州总部，500Mbps宽带，走异地组网。 |
| sb-088 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 佛山的分部要把54路监控传到中山总部，宽带没写，走异地组网。 |
| sb-089 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 惠州的分部要把18多台摄像机传到深圳总部，200M宽带，走异地组网。 |
| sb-090 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 珠海的分部要把36路监控传到广州总部，原话写着300M宽带，走异地组网。 |
| sb-091 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：东莞现场20路摄像头需要传到广州，1000M宽带。 |
| sb-092 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：佛山现场16个摄像头需要传到中山，原话写着500M宽带。 |
| sb-093 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：惠州现场28路监控需要传到深圳，1000Mbps宽带。 |
| sb-094 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：珠海现场22台摄像机需要传到广州，宽带没写。 |
| sb-095 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：泉州现场24多路监控需要传到厦门，300M宽带。 |
| sb-096 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 跨地区组网：南宁现场12个摄像头需要传到柳州，原话写着500M宽带。 |
| sb-097 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户想把惠州仓库的30个摄像头网传到深圳，500M宽带。 |
| sb-098 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户想把珠海仓库的42路监控网传到广州，原话写着1000M宽带。 |
| sb-099 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户想把泉州仓库的54台摄像机网传到厦门，200Mbps宽带。 |
| sb-100 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户想把南宁仓库的18路监控网传到柳州，宽带没写。 |
| sb-101 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户想把汕头仓库的36多个摄像头网传到深圳，500M宽带。 |
| sb-102 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 客户想把厦门仓库的48路摄像头网传到福州，原话写着1000M宽带。 |
| sb-103 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 泉州和厦门异地互联，泉州的16路监控要传到厦门，1000M宽带。 |
| sb-104 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 南宁和柳州异地互联，南宁的28台摄像机要传到柳州，原话写着200M宽带。 |
| sb-105 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 汕头和深圳异地互联，汕头的22路监控要传到深圳，300Mbps宽带。 |
| sb-106 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 厦门和福州异地互联，厦门的24个摄像头要传到福州，宽带没写。 |
| sb-107 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 东莞和广州异地互联，东莞的十二多路摄像头要传到广州，1000M宽带。 |
| sb-108 | accept_cross | clarify | expected_accept_got stage=clarify rc=3 | 佛山和中山异地互联，佛山的20个摄像头要传到中山，原话写着1000M宽带。 |
