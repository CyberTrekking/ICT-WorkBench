# golden 裁定登记核验报告（用户终拍口径，2026-12-03）

> 事实层记录。用户本轮终拍为「先登记两项」：只补确认人与时间戳。
> 本报告只登记实际落盘内容与失败码，**不产生任何通过 / 放行结论**。
> R-03：全文无厂商品牌、域名或具体型号字面。

## 1. 实际落盘内容

`contracts/golden-baseline.yaml`：

| 字段 | 落盘值 |
|---|---|
| `adjudication.adjudicator` | `user-self@2026-12-03`（中性标识，无真实姓名） |
| `adjudication.timestamp` | `"2026-12-03"`（加引号仅为防止 YAML 解析成日期类型，字面值不变） |
| `adjudication.criterion` | `<未登记>` |
| `adjudication.rerun` | `<未登记>` |
| `adjudication.nine_cases_relation` | `<未登记>` |
| `adjudication.confirmed_value` | `<未登记>` |
| `adjudication.equivalent_set` | `<未登记>` |
| `signature_source` | 用户本轮只登记确认人与时间戳；中性标识，不含真实姓名或厂商字样 |
| `nine_cases_relation_note` | 交叉关系仍未登记；只接受显式来源/哈希/映射依据，未声明输出 NO_CASE_MAPPING |
| `expected_top1_baseline` | `200/200`（磁盘实测的观察值，不是裁定值） |
| `status` / `gate_status` | `SUSPENDED` / `SUSPENDED` |
| `note` | 用户拍板算数但补签字，仅补确认人/时间戳两要素；D-106 其余三项（确认后值/是否重跑/判据与等价解集合）仍 <未登记>，9 案例交叉亦未登记；卡点未解除，M2 不放行；status/gate_status 保持 SUSPENDED |

`rows_total=200`、`rows_with_conclusion=200`、`conclusion_value_observed="确认"` 是对 xlsx 的**观测事实**，不是裁定要素。脚本读取 `confirmed_value` 作为确认后值，`post_value` 仅保留旧契约兼容回退。

## 2. 脚本行为与实跑结果

- `scripts/check_golden_adjudication.py --require adjudicator_id --require criterion_ref --cross-check 9`
  - 逐行输出 `行号 | adjudicator_id | criterion_ref | post_value | rerun | 裁定状态`（200 行）。
  - 当前每行：`user-self | <未登记> | <未登记> | <未登记> | UNREGISTERED`。
  - 观测：结论列非空 200 行；完成裁定样本 0；状态计数 `UNREGISTERED=200`。
  - 失败码：`UNDER_SAMPLED, NO_CRITERION, MISSING_FIELDS, NO_CASE_MAPPING`；`verdict: BLOCKED`；退出码 1。
  - 自测：`python3 scripts/check_golden_adjudication.py --self-test` → **10/10 passed**，退出码 0。
- `scripts/eval_top1.py`
  - 裁定状态计数 `UNREGISTERED=200`；完成裁定样本 0；观测命中 0（无通过率输出）。
  - 失败码：`UNDER_SAMPLED, NO_CRITERION`；`verdict: BLOCKED`；退出码 1。
  - 自测：`python3 scripts/eval_top1.py --self-test` → **6/6 passed**，退出码 0。
- 交叉来源显式化验证（临时清单，不入库）：
  - 未提供 `--case-manifest` → `NO_CASE_MAPPING`。
  - 清单缺来源 / 缺映射依据 → `NO_CASE_MAPPING`。
  - 声明哈希与实算不符 → `HASH_MISMATCH`。
  - 清单来源、哈希、映射依据齐全但判据未登记 → 仍 `NO_CRITERION`，状态 `UNREGISTERED`，verdict `BLOCKED`；脚本逐条输出来源路径、哈希、映射依据与逐条比对布尔值，不输出任何通过计数。

### 失败码语义

| 失败码 | 触发条件 |
|---|---|
| `NO_CRITERION` | `criterion` / `equivalent_set` 为 `<未登记>`，无判定函数与正确答案集合 |
| `MISSING_FIELDS` | `adjudicator_id` / `post_value` / `rerun` 任一缺失 |
| `UNDER_SAMPLED` | 完成裁定样本不足（当前 0）或数据行数与期望不符 |
| `NO_CASE_MAPPING` | 未显式传入案例来源路径、文件哈希或 golden 行号→案例映射依据 |
| `HASH_MISMATCH` | 案例清单声明哈希与文件实算哈希不一致 |

脚本不自行挑选案例、不自行建立行号映射；`SPEC_CASE_MANIFEST` 或 `--case-manifest` 是唯一入口。

**状态口径澄清**：`ADJUDICATED` 只有在 D-106 五要素（确认人 / 时间戳 / 判据 / 确认后值 / 是否重跑）全部登记、且该行结论等于确认后值时才会出现；当前 200 行均为 `UNREGISTERED`。此前旧实现报告中出现过的命中与状态通过性描述来自已被取代的口径，已全部删除，不代表当前脚本行为。

## 3. 案例素材的两批来源（均非已登记的交叉断言结果）

1. `Desktop/真实需求案例及人工配单成品/`：19 个「案例*」文件＝9 组真实需求 / 成品素材（附录 D D-E6 已登记）。
2. 培训 / 演练素材目录（用户消息中给出，按 R-03 不在本文写其路径字面）：以 `.url` 快捷方式、试题与参考答案为主，用途与上一批不同。

**两批都只是素材存在，均不构成已登记的 9 案例交叉断言结果**；golden 200 行→9 案例的映射规则亦未登记。因此脚本在当前状态下不得输出通过计数。本项未修改 AGENTS.md。

## 4. 未闭合项

- 判据 / 正确答案集合与判定函数、确认后值、是否重跑、9 案例交叉关系、等价解集合：全部待用户本人登记，脚本不代拟 / 不代填。
- 审查员提出的 CI 闭环命令 `check_gate_override.py --gate m2_accuracy --expect ACTIVE` 尚未实现（不在本次六项任务范围内），需主理人另行裁定。
- 冻结锚点：本轮 `git diff -- AGENTS.md prototype/index.html` 为空；`prototype/index.html` sha256 仍为 `9bbbaa3006b79cc217ebdbcaffc694d83af6256b3ae9f4abd3991a6276e3199a`。

## 5. P1 判据可证伪性返工（同日追加）

- `scripts/check_golden_adjudication.py:257` 改为 `verdict = "BLOCKED" if failure_codes else "READY_FOR_REVIEW"`；`READY_FOR_REVIEW` 只表示机检就绪，**不等于放行**：放行仍须 1.8 第三方审查留痕 + 1.3 落档 + 标取代关系。该说明已写入模块 docstring、帮助文本与 `gate_note`。
- `scripts/check_golden_adjudication.py:218-223` 把 `NO_CRITERION` 改为条件追加：仅当 `criterion_ref` 或 `equivalent_set` 为 `<未登记>` 时追加；判据已登记且来源齐全时不再追加，代码与注释一致。
- `--self-test` 扩为 **10/10 passed**；真实运行（当前契约）仍为 `verdict: BLOCKED`、失败码 `UNDER_SAMPLED, NO_CRITERION, MISSING_FIELDS, NO_CASE_MAPPING`、退出码 1，用户终拍边界未变。
- **内存反例验证**（不改契约，仅临时构造七要素全登记 + 零失败码场景）：
  - `EXPERIMENT verdict= READY_FOR_REVIEW`
  - `EXPERIMENT failure_codes= []`
  - `EXPERIMENT gate_note= SUSPENDED；READY_FOR_REVIEW 仅表机检就绪，不等于放行；放行仍须 1.8 第三方审查留痕 + 1.3 落档 + 标取代关系`
  - 结论：判据不再是恒假式；该状态是**将来可达的机检信号**，不是当前结论。
- 字面小修：`scripts/check_golden_adjudication.py:19` 的 R-03 注释已按硬口径替换为「厂商字样」；`scripts/__pycache__/check_golden_adjudication.cpython-313.pyc` 已删除，后续自测用 `PYTHONDONTWRITEBYTECODE=1` 运行，未再生成该缓存。
