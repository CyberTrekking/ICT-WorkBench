# M0 golden 裁定填空表

> 状态：机检就绪，**不是放行**。放行仍须 1.8 第三方审查留痕 + 1.3 落档 + 标取代关系（见 `AGENTS.md` 附录 I.6）。

## 一、这张表是什么

200 条 golden 案例必须由你本人逐行确认「哪几个型号算对的」，`AGENTS.md` 明写不得代填、不得代拟。
本表就是把这个动作落到一个文件上，只有四列内容需要你看：

| 列 | 谁填 | 含义 |
|---|---|---|
| `row_id` | 脚本 | 案例编号，与 golden 表一一对应 |
| `model` | 脚本 | 原表 Top1 型号，只读，防止填错行 |
| `existing_conclusion` | 脚本 | 原表结论列原值（通常为「确认」），只读，只作参照 |
| `note` | **用户填** | 备注，可留空 |
| `equivalent_allowed` | **用户填** | 逗号分隔的额外可接受型号；**留空 = 只认 `model` 那一个型号** |

为什么只有四列：判据、重跑口径、与 9 案例的关系、确认值、等价集这五项已改为「一次登记、逐行填空」，
前四项在 `contracts/golden-baseline.yaml` 登记一次，本表只承担逐行的等价解，避免 200 行 × 5 列的空格地狱。

## 二、怎么填

1. 生成表格：`python3 scripts/make_adjudication_form.py`，输出在 `.local/golden-adjudication-form.csv`（不入库）。
2. 逐行看 `model`：如果换一个同系列、参数不劣的型号你也接受，把那个型号写进 `equivalent_allowed`，多个用英文逗号分隔。
3. 如果原值就是唯一可接受答案，**留空即可**，不需要写任何字。
4. 不要改 `row_id` / `model` 两列，脚本会比对源数据，改了就报 `ROW_MISMATCH`。
5. 不要用中文逗号分隔型号，脚本会直接拒绝（抛 `ValueError`）。

## 三、填完怎么验、什么算过

```bash
python3 scripts/check_golden_adjudication.py \
  --form .local/golden-adjudication-form.csv \
  --criterion equivalent-set-v1 \
  --cross-check independent
```

- 看到 `verdict: READY_FOR_REVIEW` 且失败码为空 → **机检就绪**，只说明表填全了、格式对、行数与源数据一致。
- 看到 `BLOCKED` 且失败码含 `UNDER_SAMPLED` / `ROW_MISMATCH` / `NO_CRITERION` → 表没填全或填错，按失败码回查。
- 等价列全空时会额外打印一句提醒：那时等于「只认原值」，**在你没有逐行确认过的前提下，不要把这一行 READY 当成已裁定**。

`READY_FOR_REVIEW` 不等于放行：`contracts/golden-baseline.yaml` 的 `status` / `gate_status` 仍是 `SUSPENDED`，
`scripts/m0_gate.sh` 的第 7 行也只有在真裁定落地后才会转 PASS。
