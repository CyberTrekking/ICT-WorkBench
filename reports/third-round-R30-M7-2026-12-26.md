# R-30 独立复核报告：M7 公开导出与治理（第三轮）

- 日期：2026-12-26
- 复核对象：
  - 私有仓：`/Users/CyberTrek/Coding/WorkBench`，HEAD `5bfb50f`
  - 导出副本：`/Users/CyberTrek/Coding/WorkBench/临时/m7-export/pub`，HEAD `c7715bc`，1124 提交，工作树 clean
- 范围：只读复核；未修改代码/历史/其他文件，未执行 push/gh/删库；除本报告外未写其它文件。
- 四态结论：**REVISE**（存在开放 P1；不能进入公开推送/删库重建发布步骤）。

## 一、六项重点判定

1. **① 非 RG 型号族全 0：不成立（P1 未闭合）。** 当前树仍有真实型号/短型号（`MODEL-0662`、`MODEL-0664`、`MODEL-0666`、`MODEL-0647`、`MODEL-0148`、`MODEL-0154`、`MODEL-0258`、`MODEL-0251`、`MODEL-0265`、`MODEL-0270`、`MODEL-0244`、`MODEL-0243` 等），历史 blob 与 6 个提交信息也有残留；路径扫描为 0。
2. **② 二进制/小写 `MODEL-`/域名/`m3-xberg-boundary`：主体闭合，但仍有 `MODEL-0273` 假绿（P2）。** 非 UTF-8 字节级扫描已接入，合成二进制品牌/型号夹具可检出；小写 `MODEL-` 为 0；`BRAND+ry 后缀字样` 为 0；域名统一 `BRAND.com`、查询参数完整；`m3-xberg-boundary` 保留；但 `core/ingest/tests/nlq.rs` 的 `\nMODEL_0273` 因 lookbehind 逃过 `verify`，当前树与 176 个历史 blob 仍有 `MODEL-0273`。
3. **③ 四个治理检查与自测：闭合。** `check_gate_override.py --self-test` = 108/108；缺留痕返回 SKIP 不伪装 PASS；`_check_verdict_vocabulary` 已实现并有自测；`measure_r` rc=124 返回 FAIL。
4. **④ 导出副本引用：闭合。** `git show-ref` 仅 `refs/heads/main`（`c7715bc`），`origin` 为 `https://github.com/CyberTrekking/ICT-WorkBench.git`，无 backup refs/tags。
5. **⑤ 门禁数字：闭合。** `m0_gate.sh` 实测 `PASS=33 FAIL=0 SKIP=0 REFERENCE=0 EXEMPT=1`，process 11 PASS/1 EXEMPT，product 22 PASS；导出检测器自测 33/33；门禁自测 108/108。
6. **⑥ 发布方式：原则同意“删除旧私有仓、重建同名公开仓后只推 main”。** 比直接 force push 干净；但必须先把 P1 清零并重新导出，当前 `c7715bc` 不能发布。未执行任何 GitHub 操作。

## 二、P1（阻断）

### P1-1 非 RG 型号族在导出当前树、历史和提交信息中仍有残留

**根因**：`scripts/check_brand_neutral.py:54` 的 `MODEL_RE` 口径过窄：
- `MODEL-0648[0-9]` 只覆盖 `MODEL-0649`–`MODEL-0658`，漏 `MODEL-0662`、`MODEL-0664`、`MODEL-0666`、`MODEL-0647`；
- `MF(6000|7000|7006)M` 强制末尾 `M`，漏 `MODEL-0148`、`MODEL-0154`；
- `PA(150I|300I|460I|600I)` 漏 `MODEL-0270`、`MODEL-0258`、`MODEL-0251`、`MODEL-0265`、`MODEL-0261`；
- `MODEL-0235` 漏 `MODEL-0244`、`MODEL-0243`；
- `(1600|6000)-[A-Z]` 只认大写，漏小写占位符；
- `verify` 复用同一 `MODEL_RE`，因此对这些残留同样报 0。

**当前树命中 blob（`git ls-tree -r HEAD` 逐 blob 扫描）**：

| 文件路径 | blob sha | 残留 token / 示例行 |
|---|---|---|
| `contracts/device-admission.yaml` | `dcd8f9d2dc0417c94f5286367376f9ac9f617747` | `MODEL-0662`（:1283） |
| `contracts/composition-graph.yaml` | `afd6da97179a0d3e2435bee60a7a0a180e0e68f3` | `MODEL-0244`、`MODEL-0243`（:480） |
| `contracts/power-gate.yaml` | `c3c62f4d259ffdd36eea778dc9600d0cf4ee19c4` | `MODEL-0270`、`MODEL-0265`（:232,242,248） |
| `reports/m0-apple-framework-probe.md` | `8e74afcb1ac32b3ee0d32a0a729160eb92bc1716` | `MODEL-0259`（:25,99,104） |
| `scripts/check_consistency.py` | `33fc511436f3e726f350a85331400d0ccddf22db` | `MODEL-0270`（:653） |
| `scripts/scan_port_conflict.py` | `276d8493562dfed4293a3e05372c2aee1400819a` | `MODEL-0666`（:14） |
| `spikes/pick/pick_any.py` | `334f6ea5879bb2cd10d1abaf7467635254d7ff0b` | `MODEL-0647`、`MODEL-0664`、`MODEL-0666`、`MODEL-0148`、`MODEL-0154`、`MODEL-0251` |
| `scripts/check_port_ledger.py` | `22556daf6b860d30a97238c234f608557b3c655d` | 占位符 `MODEL-0240`、`MODEL-0114`（:97） |
| `core/ingest/tests/nlq.rs` | `96e7b5e92a7a8e64ae274096d642867e02838c5e` | `MODEL-0273`（:1747，见 P2-1） |

`ui-tauri/package-lock.json` 中的 `MF3dfUuN` 为哈希误报，不计入型号泄漏；上表 9 个文件中有 7 个含真实型号/短型号（前 7 行）。

**历史 blob 计数（全部 5422 blob 原文扫描，宽口径，含重叠/误报）**：
- `YS` 族 605 个 blob（`MODEL-0662` 531、`MODEL-0666` 597、`MODEL-0664` 72 等）
- `MF` 族 580 个 blob（`MODEL-0148` 579、`MODEL-0154` 579）
- `PA` 族 646 个 blob（`MODEL-0270` 566、`MODEL-0265` 551、`MODEL-0251` 604、`MODEL-0258` 546）
- `NIS` 族 2 个 blob（`MODEL-0240`，`scripts/check_port_ledger.py`）；`MODEL-0244` 607 个 blob
- `GE` 族 2 个 blob（`MODEL-0114`）；`1600/6000` 1 个历史 blob（`MODEL-0090`，`scripts/backfill_edge_evidence.py`，历史 `cde52d9f0c62...`）
- `NBF`、`NBS`、`M(6000|6200|7000|7006|8000)`、`OM` 宽扫描未命中。

**提交信息残留 6 个提交**：
- `739ec2e47f`：`MODEL-0661`
- `8172330787`：`MODEL-0244`
- `cd95d0775f`、`61cd6c7b01`：`MODEL-0265`
- `7c8ef0923b`、`fb02484a19`：`MODEL-0270`

**复现命令**：
```bash
cd /Users/CyberTrek/Coding/WorkBench/临时/m7-export/pub
git rev-parse HEAD                 # c7715bc...
git rev-list --all --count         # 1124
git grep -n -E 'MODEL-0662|MODEL-0664|MODEL-0666|MODEL-0647|MODEL-0148|MODEL-0154|MODEL-0258|MODEL-0251|MODEL-0265|MODEL-0270|MODEL-0261|MODEL-0244|MODEL-0243' | head -30
git log --all --format='%h %s' --grep='MODEL-0661\|MODEL-0244\|MODEL-0265\|MODEL-0270'
```
全 blob 原文扫描命令（Python 标准库 + `git cat-file --batch-all-objects --batch-check='%(objectname) %(objecttype)'` 与 `git cat-file --batch`，对每个 blob 做上述宽口径正则）结果即上表与历史计数；对象路径 `git rev-list --objects --all | grep -E 'MODEL-0660|MODEL-0257|MODEL-0148|MODEL-0244'` 无命中。

**可证伪整改判据**：扩展 `MODEL_RE`/scrubber 覆盖实际型号族（至少上述 7 个真实型号文件里的短型号，并明确 `MODEL-0148/7000`、`MODEL-0270/MODEL-0258/MODEL-0251/MODEL-0265`、`MODEL-0244/MODEL-0243`、`MODEL-0660/MODEL-0663/MODEL-0665/MODEL-0647` 的归属）；重新导出后：
- 当前树宽口径 `git grep` 命中 0（占位符 `MODEL-0240`/`MODEL-0114`/`MODEL-0090` 若属测试占位符，需改为中性占位或明确白名单并说明）；
- 全部 blob 原文扫描对应族 0；提交信息 0；路径 0；
- `verify` 对新增族负向夹具必须返回非 0；否则不能删库重建/推送公开。

## 三、P2（需整改，其中 verify 假绿为核心验收缺口）

### P2-1 `verify` 对 `MODEL-0273` 假绿（lookbehind 被源码 `\n` 转义吃掉）

- 当前树 `core/ingest/tests/nlq.rs` blob `96e7b5e92a7a8e64ae274096d642867e02838c5e` 第 1747 行含 `"# 客户点名要的\nMODEL_0273\n ... \nMODEL_0273\n"`。
- `scripts/_export_scrub.py` 的 `VENDOR_TOKEN_RE` 加了 `(?<![A-Za-z0-9])`；源码字符串里的 `\n` 是两个字符 `\` 和 `n`，`MODEL-0273` 前一个字符是 `n`（字母），导致 `MODEL-0273` 被 lookbehind 排除；`verify` 使用同一规则，报 0。
- 全部历史中 `MODEL-0273` 出现在 176 个 blob（均路径 `core/ingest/tests/nlq.rs`），当前树 1 个 blob。
- 合成最小复现（在导出副本目录执行）：
```bash
T=$(mktemp -d)
git -C "$T" init -q
git -C "$T" config user.email t@t
git -C "$T" config user.name t
printf 'let s = "x\\nMODEL_0273\\n";\n' > "$T/f.rs"
git -C "$T" add f.rs
git -C "$T" commit -q -m ok
cd /Users/CyberTrek/Coding/WorkBench/临时/m7-export/pub
python3 scripts/_export_scrub.py verify "$T"; echo rc=$?
# 实际：EXPORT_DEEP_SCAN_OK ... ; rc=0
```
- 全导出直接运行：`python3 scripts/_export_scrub.py verify .` 实际输出 `EXPORT_DEEP_SCAN_OK：blob 5422 个（含非UTF-8 29 个字节级扫描）... 型号与前缀命中 0...`，`rc=0`（耗时约 2m17.9s）；但当前树明明有 `MODEL-0273`、`MODEL-0662` 等残留，属假绿。
- 可证伪整改判据：对字符串转义场景（`\nMODEL-`、`\tMODEL-` 等）和家族短型号做负向自测，要求 `verify` 非 0；重新导出后当前树与 176 个历史 blob 的 `MODEL-` 扫描为 0。

### P2-2 小写占位符/短族名残留与口径

- 当前树 `scripts/check_port_ledger.py:97` 有 `MODEL-0240`、`MODEL-0114`；历史 blob `cde52d9f0c62...` 的文件 `scripts/backfill_edge_evidence.py` 有 `MODEL-0090`。
- 这些是小写占位符，不属于真实型号，但按“NIS/GE/1600 族全 0”字面扫描不为 0；`MODEL_RE` 因要求大写也不会报。需明确：若是测试占位符，改成 `MODEL-*` 或加入明确豁免并在报告中披露；若按字面归零，重新导出后应为 0。

## 四、P3（一致性/观察项）

- `AGENTS.md:489` M7 行仍写 `1122→1122`、检测器自测 `30/30`、待 R-30 复审；实际导出 `1124` 提交、HEAD `c7715bc`、检测器 `33/33`。`decision-log.md` D-923 修订仍写 `1122→1122` / `30/30`，`docs/agent/decisions.md` 仍写“待 R-30 复核”。需在最终重导出后同步。
- `AGENTS.md` 顶部当前状态仍写 `m0_gate 28 PASS / 0 FAIL / 1 EXEMPT`，与实测 `33 PASS / 0 FAIL / 1 EXEMPT` 不一致（旧状态残留）。
- 导出副本 `verify` 耗时约 138s（虽然 `export_public.sh` 本身未被本轮重跑，现有副本状态 clean）；若接入带 60s 超时的门禁需确认不会被误判超时。

## 五、已闭合/通过项

- **非 UTF-8 二进制字节级扫描**：`verify` 报告 5422 blob 含 29 个非 UTF-8；合成二进制夹具 `\xff\xfeBRAND-mode...MODEL-0294` 实测 `EXPORT_DEEP_SCAN_FAIL`、`rc=1`（上一轮二进制假绿闭合）。
- **小写 `MODEL-`**：当前树、全部 5422 blob、提交信息按 `(?i)(?<![A-Za-z0-9])MODEL-` 均为 0；`m3-xberg-boundary` 保留（`AGENTS.md:474`、报告第 8698 行、1 条 commit message）；`m3-xberg-boundary` 为 0。
- **域名/BRAND+ry 后缀字样**：全部 blob 与提交信息 `BRAND+ry 后缀字样` 为 0；`contracts/device-admission.yaml:193,210,269,281,344,353` 均为 `https://BRAND.com/...`，查询参数（`productModel=MODEL-0596&software=%E4%B8%8D%E6%B6%89%E5%8F%8A` 等）完整。
- **导出引用/origin**：`git show-ref` 仅 `refs/heads/main`（`c7715bc`）；`git remote -v` 为 `https://github.com/CyberTrekking/ICT-WorkBench.git`；无 backup refs/tags；工作树 clean。
- **治理**：`check_gate_override.py --self-test` 108/108；`check_brand_neutral.py --self-test` 私有与导出均 33/33；`m0_gate.sh` 实测 `PASS=33 FAIL=0 SKIP=0 REFERENCE=0 EXEMPT=1`，process 11 PASS/1 EXEMPT，product 22 PASS；`_check_review_escalation` 缺 `.local/009-review.md` 返回 SKIP；`_check_verdict_vocabulary` 缺文件 SKIP、四态外 FAIL；`_check_r` 对 `rc=124` 返回 FAIL。
- 导出副本 1124 提交、5422 blob、工作树 clean；`check_brand_history.py` rc=0（仅品牌/路径口径，不覆盖上述短型号）。

## 六、关于“5 个历史 blob 残留小写 `MODEL-`”的说明

- 该 5 个是 **第二轮复核旧导出副本**（当时 `/Users/CyberTrek/Coding/WorkBench/临时/m7-export/pub` HEAD `7d0054f`，1123 提交，未含第三轮提交）的发现，不是第三轮 `c7715bc` 的结论。
- 第二轮精确复现方式：对旧副本 `git cat-file --batch-all-objects --batch-check='%(objectname) %(objecttype)'` 的 5417 个 blob 逐个 `git cat-file --batch`，UTF-8 解码后用大小写不敏感 `(?i)(?<![A-Za-z0-9])MODEL-` 扫描，命中 5 个历史 blob：`08cd0fdc22f8...`、`447d077a18d2...`、`7e46614e3623...`、`8dd2a9fd67eb...`、`c27b31847e8b...`；当时当前树仅 `scripts/gen_device_class.py:225` 有 `startswith("MODEL-")`。
- 第三轮当前副本 `c7715bc` 同一扫描（全部 5422 blob）结果为 **0**；当前仅剩 63 处 `m3-xberg-boundary` 中的 `xberg-`（`MODEL-` 前字符为 `e`，被 lookbehind 排除）以及 P2-1 的 `MODEL-0273`（大写、被 `\n` 转义前置字符 `n` 排除）。旧副本已被第三轮导出覆盖，故旧 5 个 blob 的路径未在本轮重新绑定；上述 SHAs 来自第二轮报告记录。

## 七、P1/P2/P3 汇总与放行条件

- **开放 P1：1 项**（非 RG 型号族残留；当前 7 个真实型号文件 + 6 个提交信息 + 数百历史 blob）。
- **开放 P2：2 项**（`verify` 对 `MODEL-0273`/lookbehind 假绿；小写占位符/短族名口径未归零）。
- **开放 P3：2 项**（M7/D-923 状态数字过期；AGENTS 顶部 m0_gate 旧数）。
- **结论：REVISE。** 在 P1-1 清零并重新导出、`verify` 假绿修复前，不得执行删库重建/推送公开。

## 八、发布方式风险判断（仅意见，未执行）

**同意“删除旧私有仓、重建同名公开仓后推送 main”，前提是 P1 清零后重新导出。**

- 直接沿用 `CyberTrekking/ICT-WorkBench` force push 再转 public 的风险：旧远端 main `34cb370`（2026-12-19，含真实品牌/型号）在 force push 后仍可能在一段时间内按 SHA/API/缓存可访问；GitHub 不保证立即清理旧对象。0 fork/star/issue/PR 只降低扩散面，不能证明旧对象不可达。
- 删库重建优点：旧对象随旧仓删除不可达，新仓从空仓库接收干净的 `main`。删前确认无 forks、tags/releases、Actions artifacts、LFS、Pages 等；删除后新建同名空公开仓，仅推送清洗后的 `main:main`。
- 推送卫生：导出副本当前 `origin` 已是公开仓 URL，且仅有 `main`；不要推 backup refs，不要 `--all/--mirror/--tags`；推送前再确认 HEAD 为修复后的新导出 HEAD、`git status` clean、`git rev-list --all --count` 与源仓一致。
- 本次未执行任何 `gh`、删除、push 或改历史操作；上述为风险意见。