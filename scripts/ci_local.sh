#!/usr/bin/env bash
# 只读 CI 校验（本地与 GitHub Actions 共用同一份逻辑）。
# 用法：bash scripts/ci_local.sh
# 退出码：全部 PASS / 允许的 SKIP → 0；任一 FAIL → 1。
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT" || exit 2
. scripts/env.sh

FAIL=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1"; FAIL=1; }
skip() { printf 'SKIP  %s\n' "$1"; }
note() { printf 'NOTE  %s\n' "$1"; }

# 0a. 单实例锁（review 302 建议⑤）。
# 变异自检 `challenge_gate.py --mutation-check` 是**就地改写** core/fetch/src/lib.rs 再还原的；
# 此时任何并发的 cargo 编译 / 第二个 CI 撞上来，会得到「变异体没编过」「10 条红」这类**假红**。
# 纪律（AGENTS ㊷ round 279 只写了「ci 期间不得另跑 cargo 测试」）挡不住人，改成硬锁：
# `mkdir` 原子创建；拿不到锁就报「另一个 CI 在跑」并退出 2，绝不并发跑。
LOCK_DIR="$ROOT/.local/ci.lock"
mkdir -p "$ROOT/.local" 2>/dev/null
if ! mkdir "$LOCK_DIR" 2>/dev/null; then
  HOLDER=""
  [ -f "$LOCK_DIR/pid" ] && HOLDER=$(cat "$LOCK_DIR/pid" 2>/dev/null)
  # pid 可能被复用（老锁的 pid 恰好被别的进程拿到）：除了 kill -0，再看一眼命令名像不像 ci_local。
  # 不像就当残锁处理——否则一把几百年前的锁能把 CI 永远挡在门外。
  HOLDER_CMD=$(ps -o command= -p "${HOLDER:-0}" 2>/dev/null || true)
  # review 305 P3③：只认「bash 开头 + 命令行里有 scripts/ci_local.sh」——`grep -q ci_local`
  # 会把 `vim scripts/ci_local.sh` 这种活进程也当成持锁者（要 pid 复用 + 命令名同时命中，未复现）。
  if [ -n "$HOLDER" ] && kill -0 "$HOLDER" 2>/dev/null \
     && printf '%s' "$HOLDER_CMD" | grep -Eq '(^|[ /])bash .*scripts/ci_local\.sh'; then
    printf 'FAIL  另一个 CI 正在跑（pid %s，锁 %s）——并发跑会让变异自检出假红，等它结束再跑\n' "$HOLDER" "$LOCK_DIR"
    exit 2
  fi
  # 持锁进程已不在：清残锁重取一次（不递归，不无限重试）。
  # review 305 P3③：`rm -rf` + `mkdir` 是两个动作，两把同时撞上同一把残锁时 B 的 rm 可能
  # 删掉 A 刚建的锁目录，于是两把都进去（20 轮没复现，理论项）。改用 `mv`：rename 原子，
  # 同一时刻只有一个进程能把旧目录搬走，搬不走的那个直接退出。
  STALE="$LOCK_DIR.stale.$$"
  if ! mv "$LOCK_DIR" "$STALE" 2>/dev/null; then
    printf 'FAIL  残锁被别人抢先清掉 / 抢建（锁 %s），重跑一次\n' "$LOCK_DIR"
    exit 2
  fi
  rm -rf "$STALE"
  if ! mkdir "$LOCK_DIR" 2>/dev/null; then
    printf 'FAIL  锁目录清不掉（%s），手工处理后再跑\n' "$LOCK_DIR"
    exit 2
  fi
  note "清掉一把残锁（原持有者 pid ${HOLDER:-未知} 已不在）"
fi
echo $$ >"$LOCK_DIR/pid"
# 放锁时机（review 303 P2）。
# 原来的洞：`trap 'rm -rf "$LOCK_DIR"' EXIT INT TERM` —— 收到 INT/TERM 只删锁、不退出。
# **勘误（review 305 实测 T2 / T4 / i_old）**：那时锁其实一直在、跑完才删，客户 Ctrl-C 之后
# 想起第二把会被挡住——真实的坑只有「停不下来」（白烧几分钟），不是互斥让开。原文按 1.4 留在此处。
#
# 复验时又挖出一层：**trap 连「停下来」都做不到**。bash 只在**前台子进程结束后**才执行挂起的
# trap——实测 `trap "…exit 130" TERM; sleep 20` 被 `timeout 3` 杀仍跑满 20s；对整个进程组发
# SIGINT 也一样（sleep 没死、bash 也没走 trap）。所以「中断立刻停」在脚本层做不到，
# 除非把每条命令都改成 `&` + `wait`（那是重写，不是修一行）。
#
# 那就改保证的东西：**只有真跑到末尾才放锁**。放锁=允许第二个 CI 进来，这是唯一危险的动作；
# 「停得慢」只是多跑几秒，不危险。于是：
#   · 走到最后一行 `exit "$FAIL"` 前设 `CI_REACHED_END=1` → EXIT trap 删锁；
#   · 中途被信号 / kill -9 带走 → 锁原地不动，pid 是死掉的那个，下次起手按残锁清掉
#     （上面那段带 `ps -o command=` 校验，不会被 pid 复用误挡）；
#   · 然后我们才允许 Ctrl-C 慢半拍：它慢，但它挡得住第二个 CI。
# 实测判据：`timeout 6 bash scripts/ci_local.sh` 之后**紧跟**一次 `bash scripts/ci_local.sh`，
# 必须 rc=2、只出一行「另一个 CI 正在跑」，而不是两把同时跑。
CI_REACHED_END=0
trap 'if [ "$CI_REACHED_END" = 1 ]; then rm -rf "$LOCK_DIR"; else printf "[ci] 没跑到末尾就退出（pid %s）：锁故意留着，下次起手当残锁清掉\n" "$$" >&2; fi' EXIT

# 0b. 暂存区变异体断言（review 302 建议⑥，实测到过污染）。
# 机制：变异自检期间有人 `git add -A`，把「清空标记表」的变异态暂存进索引，门禁随后只把
# **工作树**写回原样 → 索引里留下 `const MARKERS: [&str; 0] = [];`。这么提交一次，
# HEAD 的标记表就是空的：挑战页 / 限流页全部当抓取成功，且没有单测能发现（只测分类对不对）。
if git rev-parse --git-dir >/dev/null 2>&1; then
  if git show :core/fetch/src/lib.rs 2>/dev/null | grep -q 'MARKERS: \[&str; 0\] = \[\]'; then
    fail "暂存区里躺着变异体（core/fetch/src/lib.rs 的 MARKERS 被清空）——git checkout -- 或 git reset 后重跑"
  else
    pass "暂存区没有变异残留（MARKERS 非空）"
  fi
fi

# 0. 变异残留恢复（第 146 轮 N-146-1 / 第 148 轮 E-1）。
# `--mutation-check` 会原地改 core/fetch/src/lib.rs 再还原；被 kill -9 会留下 *.orig，
# 若不先处理，第 83 行 `cargo test` 会拿变异态源码跑，红的 5 个用例全是栽赃。
# **不许在这里 `cp` 覆盖源码**——交给 restore_stale_orig.py，它保证：
#   源文件缺失不创建 / 内容相同只清残留 / 内容不同先备份 + 打印双 sha256 再还原。
if python3 scripts/restore_stale_orig.py --self-test >/tmp/restore_orig_selftest.log 2>&1; then
  tail -1 /tmp/restore_orig_selftest.log
  pass "变异残留恢复自检（4 分支：不创建且留内容 / 只清残留 / 先备份再还原 / 同秒不覆盖）"
else
  cat /tmp/restore_orig_selftest.log
  fail "变异残留恢复自检"
fi
if python3 scripts/restore_stale_orig.py >/tmp/restore_orig.log 2>&1; then
  cat /tmp/restore_orig.log
  # 机读出口（第 150 轮 N-150-2）：数由脚本给，别 grep 中文句子（那永远 ≤1）
  RESTORED=$(sed -n 's/^RESTORED=//p' /tmp/restore_orig.log | tail -1); RESTORED=${RESTORED:-0}
  ORPHAN=$(sed -n 's/^ORPHAN_TOTAL=//p' /tmp/restore_orig.log | tail -1); ORPHAN=${ORPHAN:-0}
  DEBRIS=$(sed -n 's/^DEBRIS=//p' /tmp/restore_orig.log | tail -1); DEBRIS=${DEBRIS:-0}
  NOTE="不覆盖未备份的源码"
  if [ "$RESTORED" -gt 0 ]; then
    NOTE="${NOTE}，换回 ${RESTORED} 批（绿灯不代表你的未提交改动还在）"
  fi
  if [ "$ORPHAN" -gt 0 ]; then
    # 报**积压**总数（第 151 轮 §三），不是本轮新生
    NOTE="${NOTE}，孤儿残留待归位 ${ORPHAN} 个"
  fi
  if [ "$DEBRIS" -gt 0 ]; then
    NOTE="${NOTE}，崩溃残留 ${DEBRIS} 个"
  fi
  pass "变异残留恢复（${NOTE}）"
else
  cat /tmp/restore_orig.log
  fail "变异残留恢复"
fi

# 1. 契约可解析（真解析器）。缺 pyyaml 记 SKIP，绝不记 PASS。
python3 - <<'PY'
import glob
import sys

try:
    import yaml
except ImportError:
    sys.exit(3)

for path in sorted(glob.glob("contracts/*.yaml")):
    with open(path, encoding="utf-8") as handle:
        data = yaml.safe_load(handle)
    assert isinstance(data, dict) and data.get("contract_id"), f"{path} 缺 contract_id"
print(f"parsed {len(glob.glob('contracts/*.yaml'))} contracts")
PY
case $? in
  0) pass "contracts parse" ;;
  3) skip "contracts parse (pyyaml 未安装，本地跳过；CI 必装)" ;;
  *) fail "contracts parse" ;;
esac

# 2. 技术基线禁用项（N-130-4）。
# 扫的时候把每行的 `note:` 之后切掉再判：note 是在**引用**违禁词做解释
# （例：「TS 7.1 beta 仍见 forbidden 行」），不是在**采用**该版本；
# 为了变绿去改 note 措辞，才是改事实。
BASE_HITS="$(python3 - <<'PYB'
import re

bad = []
for i, line in enumerate(open("contracts/tech-baseline.yaml", encoding="utf-8"), 1):
    if line.lstrip().startswith("forbidden:"):
        continue
    head = line.split("note:", 1)[0]
    if re.search(r"alpha|beta|preview", head, re.I):
        bad.append(f"{i}:{line.strip()}")
print("\n".join(bad))
PYB
)"
if [ -z "$BASE_HITS" ]; then
  pass "tech-baseline forbidden scan"
else
  fail "tech-baseline forbidden scan → $BASE_HITS"
fi

# 3. 原型完整性（R-19）
if command -v shasum >/dev/null 2>&1; then
  HASH_CMD="shasum -a 256"
else
  HASH_CMD="sha256sum"
fi
EXPECTED=$(grep -E '^  sha256:' contracts/prototype-integrity.yaml | awk '{print $2}')
ACTUAL=$($HASH_CMD prototype/index.html | awk '{print $1}')
if [ -n "$EXPECTED" ] && [ "$EXPECTED" = "$ACTUAL" ]; then
  pass "prototype sha256"
else
  fail "prototype sha256 expected=$EXPECTED actual=$ACTUAL"
fi

# 4. 业务数据未入库（R-18）
if [ -z "$(git ls-files | grep -E '^(\.local/|\.env)')" ]; then
  pass "no business data tracked"
else
  fail "no business data tracked"
fi

# 5. Rust 测试（本地离线；CI 有网时由 workflow 决定是否联网）
if cargo test --workspace --offline >/tmp/ci-cargo.log 2>&1; then
  pass "cargo test --workspace"
else
  fail "cargo test --workspace"
  tail -30 /tmp/ci-cargo.log
fi

# 6. Python 自测
for s in measure_r check_golden_adjudication eval_top1 check_nl_selftest; do
  if python3 "scripts/${s}.py" --self-test >/tmp/ci-"$s".log 2>&1; then
    pass "$s self-test"
  else
    fail "$s self-test"
    tail -10 /tmp/ci-"$s".log
  fi
done

if [ -f scripts/check_gate_override.py ]; then
  if python3 scripts/check_gate_override.py --self-test >/tmp/ci-gate.log 2>&1; then
    pass "gate_override self-test"
  else
    fail "gate_override self-test"
    tail -10 /tmp/ci-gate.log
  fi
else
  skip "gate_override not built yet (plan 002)"
fi

# 7. 规格值解析收口（C-129-1）：禁止用「删掉所有非数字」的方式读 sfp/xs/ge 规格值。
#    「24（含8个光电复用口）」这种值会被拼成 248，24 口的机器算成 248 口，
#    导出表直接印错 10 倍。白名单必须写明保留理由。
python3 - <<'PYPY'
import glob
import re

WHITELIST = {
    "spikes/pick/audit_decisions.py:52": "解析决策编号 D-xxx 的数字，非设备规格值",
}
# 三种已知写法都要拦（N-130-3 / T12 第 130 轮 P2）。用子串判断而不是正则，
# 免得「正则里转义几层」再成为新的坑：
#   ① re.sub(r"\D", ...)  ② re.sub("\D", ...)  ③ re.sub(... "[^0-9]" ...)
# ③ 只认「re.sub 里带 [^0-9]」这一种形态：自然语言需求解析本来就要写
# 「PoE功率[^0-9]{0,10}(\d+)W」，一律拦会把正常解析逻辑一起判死。
def _bad(line):
    if 're.sub(r"\\D"' in line:
        return True
    if 're.sub("\\D"' in line:
        return True
    return "re.sub(" in line and "[^0-9]" in line


WHITELIST = {
    "spikes/pick/audit_decisions.py:52": "解析决策编号 D-xxx 的数字，非设备规格值",
}
bad = []
for path in sorted(glob.glob("spikes/**/*.py", recursive=True) + glob.glob("scripts/*.py")):
    for i, line in enumerate(open(path, encoding="utf-8"), 1):
        if _bad(line) and "spec_int" not in line:
            key = f"{path}:{i}"
            if key not in WHITELIST:
                bad.append(key)
if bad:
    print("规格值解析未收口：", ", ".join(bad))
    raise SystemExit(1)
print("spec-parse scan clean")
PYPY
case $? in
  0) pass "spec-parse scan" ;;
  *) fail "spec-parse scan" ;;
esac

# 第 142 轮：口径改 fail-closed（用户 2026-12-08 拍板，decision-log A-002）——
# 不再问「见过几种被挡页」，改问「非参数表应答有没有一份被当成成功」；没有 SKIP 态。
echo "== challenge 门禁（fail-closed） =="
if python3 scripts/challenge_gate.py --self-check >/tmp/challenge_selfcheck.log 2>&1; then
  tail -1 /tmp/challenge_selfcheck.log
  pass "challenge 门禁自检（11 用例：3 绿 8 红，含 2 个合法分流不许误红）"
else
  cat /tmp/challenge_selfcheck.log
  fail "challenge 门禁自检"
fi
# 第 144 轮 N-144-3：self-check 只喂合成行，证明门槛逻辑；这里真编变异体再跑整链，
# 证明「门禁在真实语料上有鉴别力」。需要 cargo（会重编 ictwb-fetch 3 次），CI 必须带 Rust 工具链。
if python3 scripts/challenge_gate.py --mutation-check >/tmp/challenge_mutation.log 2>&1; then
  tail -1 /tmp/challenge_mutation.log
  pass "challenge 门禁变异自检（3 变异全红）"
else
  cat /tmp/challenge_mutation.log
  fail "challenge 门禁变异自检"
fi
out=$(python3 scripts/challenge_gate.py 2>&1)
rc=$?
echo "$out"
case "$rc" in
  0) pass "challenge 门禁（fail-closed）" ;;
  *) fail "challenge 门禁（fail-closed）" ;;
esac

echo "== 光口三槽口径（千兆/万兆/40G）=="
if python3 scripts/check_fiber_caliber.py --self-test >/tmp/fiber-caliber-selftest.log 2>&1; then
  pass "口径门禁自测（超总数/欠总数/PON 改正数 3 条变异全红）"
else
  fail "口径门禁自测"
fi
if python3 scripts/check_fiber_caliber.py; then
  pass "光口三槽合计 == 官网总光口数"
else
  fail "光口三槽口径不一致"
fi

if python3 scripts/prompt_fingerprint.py --self-test >/tmp/prompt-fp-selftest.log 2>&1; then
  pass "提示指纹自测（段内去重 / 措辞微调不改 / 删一档会掉）"
else
  fail "提示指纹自测"
fi

echo "== 端口账：同口复用不变量 =="
if python3 scripts/check_port_ledger.py --self-test >/tmp/port-ledger-selftest.log 2>&1; then
  pass "端口账门禁自测（复用口超 min(电口,光口) 必须红）"
else
  fail "端口账门禁自测"
fi
if python3 scripts/check_port_ledger.py; then
  pass "复用口 ≤ min(电口, 千兆光口)"
else
  fail "端口账不变量违例"
fi
if python3 scripts/three_source_table.py >/tmp/three-source.log 2>&1; then
  pass "端口账三源对齐（dump / 库 / 结果页）"
else
  fail "端口账三源对不上（dump 有库里无 / 两边数不同）"
fi
# round 447（review 446 P3-446-2）：结果页关键句型的骨架基线。文案是客户唯一读到的东西，
# 446 改了一行措辞、九个计数一个没动，全绿过去——这条补的就是那个洞。
if python3 scripts/check_prompt_lines.py >/tmp/prompt-lines.log 2>&1; then
  pass "结果页关键句型基线（文案改动须人工确认）"
else
  fail "结果页关键句型变了，先确认是有意改的再 --update"
fi
# D-787 / R-30 复核：核心框式需求回归（否定框式、非接入核心、千兆电口、框式归因与容量选档）。
if python3 scripts/check_core_chassis.py >/tmp/core-chassis.log 2>&1; then
  pass "核心框式需求回归（B1/B2/B4/B5 反例）"
else
  fail "核心框式需求回归（B1/B2/B4/B5 反例）"
  sed -n '1,10p' /tmp/core-chassis.log | sed 's/^/      /'
fi

echo "== 族兼容契约 ↔ 引擎一致性 =="
if python3 scripts/check_family_compat.py; then
  pass "族兼容契约（关键词逐字一致 / 落点存在 / 无散落字面量）"
else
  fail "族兼容契约一致性"
fi

echo "== 上联口写法覆盖 =="
if python3 scripts/check_uplink_wording.py; then
  pass "上联口写法覆盖（新写法不许被 val_include 静默丢掉）"
else
  fail "上联口写法覆盖"
fi

echo "== 机框主控方案 =="
if python3 scripts/check_chassis_engine.py; then
  pass "机框主控方案（真机框不许既不入池也不剔）"
else
  fail "机框主控方案（有 ≥2 业务槽却没主控方案、也没登记缺口）"
fi

echo "== 补参提问覆盖 =="
if python3 scripts/check_ask_coverage.py; then
  pass "补参提问覆盖（每槽位要么能被问到、要么说清为何不必问）"
else
  fail "补参提问覆盖"
fi

echo "== 用户选定官网参数同步（D-900）=="
if python3 scripts/check_selected_params.py >/tmp/selected_params.log 2>&1; then
  pass "用户选定官网参数同步（config↔Rust↔注册表↔在线表选择快照↔DB 逐行一致 / 解析向量自测）"
else
  fail "用户选定官网参数同步"
  sed -n '1,10p' /tmp/selected_params.log | sed 's/^/      /'
fi
rm -f /tmp/selected_params.log

echo "== 配单冒烟（六类需求）=="
if cargo build -q -p ictwb-ingest --bin plan_network --offline >/tmp/smoke_build.log 2>&1 \
   && python3 scripts/smoke_plan.py; then
  pass "配单冒烟（单层/整网/缺瓦数/端口不够/定不出层）"
else
  cat /tmp/smoke_build.log | tail -5
  fail "配单冒烟"
fi

echo "== 审查留痕完整性 =="
if python3 scripts/check_review_ledger.py; then
  pass "审查留痕（格式/半行/同号冲突/跳号）"
else
  fail "审查留痕（门禁会读错轮次）"
fi

echo "== 最小提货量口径（D-571：只针对代理商，不针对客户）=="
if python3 scripts/check_no_moq_gate.py; then
  pass "最小提货量不进客户侧（选型 / 计价 / 提示）"
else
  fail "最小提货量口径（D-571）"
fi
if python3 scripts/test_no_moq_gate.py >/tmp/moq_gate_selftest.log 2>&1; then
  pass "最小提货量闸自测（35 例攻击面）"
else
  fail "最小提货量闸自测（D-571）"
  tail -5 /tmp/moq_gate_selftest.log
fi
# 文本扫描的天花板：concat! / \u 转义 / 常量拼接拆词，按行 grep 看不见，编译器会拼起来。
# 所以再加一道「按编译产物字节数」的兜底（round 234）。
if python3 scripts/check_moq_in_binary.py >/tmp/moq_bin.log 2>&1; then
  pass "最小提货量不进编译产物（全部可执行已登记，按字节数）"
else
  fail "最小提货量二进制断言（D-571）"
  tail -3 /tmp/moq_bin.log
fi
if python3 scripts/test_moq_in_binary.py >/tmp/moq_bin_selftest.log 2>&1; then
  pass "编译产物断言自测（28 例：未登记/bundle/带文案/dealer 错登记/三编码/同级产物/gzip/zlib/zip/解压上限）"
else
  fail "编译产物断言自测（D-571）"
  tail -5 /tmp/moq_bin_selftest.log
fi

echo "== 推送前置（不阻塞本地 CI，只提示）=="
if python3 scripts/check_brand_history.py >/tmp/brand_history.log 2>&1; then
  pass "品牌历史（推送前置，已通过）"
else
  note "品牌历史（推送前置，未通过；本地 CI 不因此失败）"
  sed -n '1,3p' /tmp/brand_history.log | sed 's/^/      /'
fi

# 调试桩短路闸（review 258/259 P3）：`if true {` / `if 1 == 1 {` 这类写法会让「失败当成功」
# 一路静默通过——core/fetch 那次就是这样（阻断/限流/验证码/结构变更全算抓到了），
# 而它唯一的信号是 10 条用例变红，用例却能被 `-- --skip` 跳过。
# 判据放宽到「条件恒真 + 紧跟 {」，不要求同一行出现 return（多行写法原来能绕）。
# 说清楚：**这是绊索，不是证明**——`let x = true; if x {`、`match 1 { 1 => … }` 仍能绕；
# 另外它走 `git grep`，**未跟踪且被 .gitignore 的 .rs 完全不在扫描范围**（review 260 实测）。
if hit=$(git grep -n -E 'if[[:space:]]+(true|1[[:space:]]*==[[:space:]]*1)[[:space:]]*\{' -- '*.rs'); then
  fail "调试桩短路（if true { / if 1 == 1 { 后接代码块）"
  printf '%s\n' "$hit" | head -5 | sed 's/^/      /'
else
  pass "调试桩短路（if true { / if 1 == 1 { 后接代码块）"
fi

# R-03 品牌中性棘轮（round 247 必修③）：**阻塞项**，不是提示项。
# 它比对 config/brand-neutral-baseline.yaml，只判「有没有新增」——存量债在基线里记账，
# 新写的品牌词 / 真实型号第一次出现就红。原来这把闸根本没进 CI，等于只剩一把看历史的闸。
if python3 scripts/check_brand_neutral.py >/tmp/brand_neutral.log 2>&1; then
  pass "品牌中性棘轮（R-03：新增命中即为失败）"
else
  fail "品牌中性棘轮（R-03）"
  sed -n '1,6p' /tmp/brand_neutral.log | sed 's/^/      /'
fi

# 用例属性守卫（round 417，D-588）：`#[test]` 掉了函数照样编译、也不报错，只是不跑。
# round 402 的一条用例就这么静默躺了 15 轮，414 的又被顶掉一次——全量数字只少 1，看不出来。
if python3 scripts/check_test_attrs.py >/tmp/test_attrs.log 2>&1; then
  pass "用例属性守卫（含断言的 fn 必须有 #[test]）"
else
  fail "用例属性守卫（有用例不会跑）"
  sed -n '1,8p' /tmp/test_attrs.log | sed 's/^/      /'
fi

# 取参入口守卫（round 422，P2-413-1 第二半）：作废行只能从「读能力」这一面挡住，
# 挡一处不算——同一台机器装配路径看不见、选型路径看得见，比两边都错更难查。
if python3 scripts/check_param_reads.py >/tmp/param_reads.log 2>&1; then
  pass "取参入口守卫（读能力一律走 sku_param_live）"
else
  fail "取参入口守卫（有人绕过视图直接读 sku_param）"
  sed -n '1,10p' /tmp/param_reads.log | sed 's/^/      /'
fi

# 出处账（round 449，review 448 Q3）：22 台「总光口数=不支持」写 0 有留痕、有 E1、但没有 source_url。
# 只写文档等于「165 行空出处永远没人看见」，所以放进输出并卡新增：有值涨、有出处不涨即红。
if python3 scripts/check_param_provenance.py >/tmp/provenance.log 2>&1; then
  pass "端口槽出处账（有出处不倒退，新增值必须带 URL）"
else
  fail "端口槽出处账（新写进去的值没有 source_url）"
  sed -n '1,10p' /tmp/provenance.log | sed 's/^/      /'
fi

# 探针基线自证（round 452，review 450 P3-450-3 / 451 P3-451-1）：
# 451 那份基线头里写着 afec1cf，而当轮提交是 df9aa51——数据没错，错的是"这份账属于谁"。
# 这里机检三件：sha 真实存在、dirty/clean 声称不撒谎、已有行只许新增不许改。
if python3 scripts/check_probe_baseline.py >/tmp/probe_baseline.log 2>&1; then
  pass "探针基线自证（HEAD 真实、脏树不冒充干净、已有行不许改）"
else
  fail "探针基线自证（基线声称与仓库事实对不上，或老行被改）"
  sed -n '1,10p' /tmp/probe_baseline.log | sed 's/^/      /'
fi

# 探针基线自检（round 475，review 474 P3-474-1）：474 那版 KEPT 支用正则从人话抠轮次号，
# `round ?` 被跳过、抓到「本轮 round N」，刷头支打出「距本轮差 0 轮」而机读行是 GAP=?。
# 这条把「读不出就明说算不出、不许出现差 0 轮」钉成机检，别只靠人读。
if python3 scripts/check_probe_baseline.py --selftest >/tmp/probe_selftest.log 2>&1; then
  pass "探针基线自检（读不出不许报「差 0 轮」，且不许对 src 回抠）"
else
  fail "探针基线自检（gap/KEPT 文案退化，读不出时可能又报差 0 轮）"
  sed -n '1,8p' /tmp/probe_selftest.log | sed 's/^/      /'
fi

# 解析层无云端路径（round 492，review 490 P3-490-3 / D-626）：
# D-626 写了两条禁令（扫描件不许走 hosted OCR、解析层无网络无 key），当时仓里一条断言都没有——
# 禁令没有断言就只是一行注释。判据只看 core/ingest 与 core/model，`core/fetch` 是官网抓取的独立模块不在内。
if python3 scripts/check_no_hosted_ocr.py >/tmp/hosted_ocr.log 2>&1; then
  pass "解析层无云端/网络/凭据（hosted OCR、HTTP 客户端、api key 一律禁）"
else
  fail "解析层出现 hosted OCR / 网络客户端 / api key（R-15 / D-626）"
  sed -n '1,10p' /tmp/hosted_ocr.log | sed 's/^/      /'
fi
# AGENTS.md 压缩不许丢编号（round 595，T28 REVIEW-TRACE audit=agents-md-compress / D-752）：
# 压缩第一版把「无头参数表必须能解析」压成「无表头拒答」，独立审查又抓出 13 条金额级口径缺失。
# 判据：旧档（386e8dc）里状态=现行的 D 号，必须在新档正文/索引/白名单三者之一出现。
python3 scripts/check_agents_coverage.py >/tmp/agents_cov.log 2>&1
case $? in
  0) pass "AGENTS.md 压缩无编号丢失（旧档现行 D 号全可追溯）" ;;
  3) skip "AGENTS.md 压缩覆盖检查（取不到旧档 386e8dc:AGENTS.md）" ;;
  *) fail "AGENTS.md 压缩丢编号（现行 D 号凭空消失，撞 R-23）"
     sed -n '1,10p' /tmp/agents_cov.log | sed 's/^/      /' ;;
esac

if python3 scripts/check_no_hosted_ocr.py --self-test >/tmp/hosted_ocr_self.log 2>&1; then
  pass "解析层禁令判据自检（正例命中 / 反例不误伤）"
else
  fail "解析层禁令判据自检失败（判据本身不可信）"
  sed -n '1,8p' /tmp/hosted_ocr_self.log | sed 's/^/      /'
fi

# 真实案例全量扫（round 563，T28 P3-558-2）：探针语料是合成句、golden 只覆盖判过价的几个案例，
# **只有真实工程量清单目录能挡住解析层 panic**——557 那个全角冒号 panic 就是这道闸缺失的代价。
# 案例目录/数据库不在本机 → SKIP（不是通过）；金额与 fixtures/case-amounts.txt 不一致 → FAIL。
python3 scripts/check_all_cases.py >/tmp/all_cases.log 2>&1
case $? in
  0) pass "真实案例全量扫（需求文件退出码/panic/三档金额逐条对上）" ;;
  3) skip "真实案例全量扫（案例目录或本机数据不在，无法判）" ;;
  *) fail "真实案例全量扫（出现 panic / 退出码异常 / 金额与基线不一致）"
     sed -n '1,14p' /tmp/all_cases.log | sed 's/^/      /' ;;
esac

# M3 多格式固定夹具回归（D-626 / M3 第 2 项）：docx/pptx/xlsx/csv/文本 PDF 走真实入口
# parse_doc_table（AnyDoc → doc.rs 切表 → 需求 JSON），5 种格式必须得到同一归槽与硬约束；
# 不许走 OCR / 云端兜底（R-15）。旧二进制 doc/xls 走同一表格；ppt 因 AnyDoc 无表格模型按能力边界 C 档拒答，见夹具 README。
python3 scripts/check_doc_formats.py >/tmp/doc_formats.log 2>&1
if [ $? -eq 0 ]; then
  pass "M3 多格式夹具回归（docx/pptx/xlsx/csv/文本PDF/doc/xls → 同一需求 JSON；ppt → C 档拒答）"
else
  fail "M3 多格式夹具回归失败（AnyDoc 切表/归槽/需求 JSON 退化）"
  sed -n '1,14p' /tmp/doc_formats.log | sed 's/^/      /'
fi
python3 scripts/check_doc_formats.py --self-test >/tmp/doc_formats_self.log 2>&1
if [ $? -eq 0 ]; then
  pass "M3 多格式夹具判据自检（好样例过 / 少口、错台数、空层、C 档码、ppt 拒答必红）"
else
  fail "M3 多格式夹具判据自检失败（判据本身不可信）"
  sed -n '1,10p' /tmp/doc_formats_self.log | sed 's/^/      /'
fi
# M3 第 4 项（D-765）：扫描 PDF 命中 AnyDoc NeedsOcr 后整份逐页栅格化（hayro）+ 本地 Tesseract；
# 只出原文、整份 C 档 E_NO_HEAD_TABLE；缺/失败 tesseract 明确报错；不许留临时页图。
python3 scripts/check_ocr_pdf.py >/tmp/ocr_pdf.log 2>&1
if [ $? -eq 0 ]; then
  pass "M3 扫描 PDF 栅格化 + 本地 OCR 回归（单页/2 页 hayro → Tesseract → 原文 + C 档拒答；缺/失败 tesseract 明确报错）"
else
  fail "M3 扫描 PDF 栅格化 + 本地 OCR 回归失败"
  sed -n '1,14p' /tmp/ocr_pdf.log | sed 's/^/      /'
fi
python3 scripts/check_ocr_pdf.py --self-test >/tmp/ocr_pdf_self.log 2>&1
if [ $? -eq 0 ]; then
  pass "M3 扫描 PDF 判据自检（1/2 页好拒答过 / 页数不匹配、偷偷出型号、缺 C 档码、缺栅格化说明、需求层非空必红）"
else
  fail "M3 扫描 PDF 判据自检失败（判据本身不可信）"
  sed -n '1,10p' /tmp/ocr_pdf_self.log | sed 's/^/      /'
fi
# M3 第 5 项（D-767）：规则前自然语言归一化层（内置最小改写模型）；
# 规则成功路径完全不走模型、输出逐字节 diff=0；模型清单/契约/权重一致；离线无网络无 Token；
# 固定 seed 数据/训练可复现 + Rust/Python 推理对拍；盲测指标留档（修复率≥30%、错单 0、误放行 0、保真 100%、T28 ALLOW）。
python3 scripts/check_model_normalizer.py >/tmp/model_normalizer.log 2>&1
if [ $? -eq 0 ]; then
  pass "M3 内置最小归一化模型门禁（规则成功零调用 diff=0 / 权重契约一致 / 离线无 Token / 数据训练可复现 / Rust=Python / 盲测指标 T28 ALLOW）"
else
  fail "M3 内置最小归一化模型门禁失败"
  sed -n '1,14p' /tmp/model_normalizer.log | sed 's/^/      /'
fi
python3 scripts/check_model_normalizer.py --self-test >/tmp/model_normalizer_self.log 2>&1
if [ $? -eq 0 ]; then
  pass "M3 内置最小模型判据自检（1 好 + 8 坏样例）"
else
  fail "M3 内置最小模型判据自检失败（判据本身不可信）"
  sed -n '1,10p' /tmp/model_normalizer_self.log | sed 's/^/      /'
fi
# M4 首项（D-768）：交付导出拆内部核价 / 对外报价两视图；对外件结构性不含成本列，
# Excel 合成脚本拒收含成本/占位的对外输入。
python3 scripts/export_xlsx.py --self-test >/tmp/export_xlsx_self.log 2>&1
if [ $? -eq 0 ]; then
  pass "M4 交付导出双视图自检（内部保留成本 / 对外 D-770 白名单无成本无来源无置信度 / 准价+概算两段 / 视图混用与夹带成本必红）"
else
  fail "M4 交付导出双视图自检失败"
  sed -n '1,14p' /tmp/export_xlsx_self.log | sed 's/^/      /'
fi
# M4 D-770：对外字段白名单机检（好样例过 + 13 类负向必红：成本/来源/置信度/URL/客户标识/OCR/内部说明/超纲枚举等）。
python3 scripts/check_export_whitelist.py --self-test >/tmp/export_whitelist_self.log 2>&1
if [ $? -eq 0 ]; then
  pass "M4 对外字段白名单机检自检（好样例过 / 13 类负向必红）"
else
  fail "M4 对外字段白名单机检自检失败"
  sed -n '1,10p' /tmp/export_whitelist_self.log | sed 's/^/      /'
fi
# M4 D-770：客户原 Excel 右侧加列（只 xlsx / 按表头名认列 / 两行表头停下 / 原表公式格式行序一字不动 / 失败清旧 + 审计）。
python3 scripts/export_customer_xlsx.py --self-test >/tmp/export_customer_self.log 2>&1
if [ $? -eq 0 ]; then
  pass "M4 客户原表右侧加列自检（按表头认列 / 原表一字不动 / 不属范围单列 / 两行表头与认不出停下 / 审计 append-only）"
else
  fail "M4 客户原表右侧加列自检失败"
  sed -n '1,14p' /tmp/export_customer_self.log | sed 's/^/      /'
fi

# M4 D-772（D-509 方案甲）：可降合计只留内部/控制台；对外 CSV / Excel / 客户原表加列不得出现可降/可省。
python3 scripts/check_d509_reduction_isolation.py --self-test >/tmp/d509_reduction.log 2>&1
if [ $? -eq 0 ]; then
  pass "M4 D-509 方案甲机检（控制台仍有 [可降] / 内部 9 列 / 对外 CSV+Excel+客户原表无 可降/可省 / 负向必拦）"
else
  fail "M4 D-509 方案甲机检失败"
  sed -n '1,14p' /tmp/d509_reduction.log | sed 's/^/      /'
fi

# M4 D-771：导出审计口径门禁（Rust 方案字段指纹 vs Python 文件字节指纹必须标明口径、字段齐、append-only）。
python3 scripts/check_delivery_audit.py --self-test >/tmp/delivery_audit_self.log 2>&1
if [ $? -eq 0 ]; then
  pass "M4 导出审计口径自检（两种指纹口径标明 / Rust 字段一致 / append-only / 缺口径必红）"
else
  fail "M4 导出审计口径自检失败"
  sed -n '1,10p' /tmp/delivery_audit_self.log | sed 's/^/      /'
fi

# 脱敏探针语料（D-760，用户 2026-12-15 拍板「脱敏后入库」）：
# 417 份语料原来只在 临时/，仓库里只有基线，别人拿到仓库复现不了。现在语料进 fixtures/probes，
# 但**不许把真实型号/品牌带进来**（R-03）。这条判「产出是否干净」，不判「有没有脱敏过」。
python3 scripts/desensitize_probes.py --check >/tmp/probes_clean.log 2>&1
if [ $? -eq 0 ]; then
  pass "脱敏探针语料在库且无真实型号 / 品牌（D-760）"
else
  fail "fixtures/probes 里有真实型号 / 品牌，或语料没入库（R-03 / D-760）"
  sed -n '1,8p' /tmp/probes_clean.log | sed 's/^/      /'
fi

# config/weights.json 的 formula 不许把售价项写回来（D-542 / D-758，T28 round4 点名的老鼠夹）：
# D-542 把售价整项退出打分，formula 描述串却残留 w_price·price_norm 一整年；谁照它复原，
# 售价就回到选型里，而没有任何机检会红。四条判据：formula 无 price / weights 无 price /
# 公式与系数双向一致 / **每项符号方向符合 D-103**（round 608 补：把 `− w_alt·alt_cost` 改成 `+`
# 一个加号就把「替代成本越低分越高」翻成「越高分越高」，以前照样判绿）。
python3 scripts/check_weights_formula.py >/tmp/weights_formula.log 2>&1
if [ $? -eq 0 ]; then
  pass "打分公式载体无售价项、公式与系数双向一致、符号方向符合 D-103（D-542 / D-758）"
else
  fail "config/weights.json 的 formula 与 D-542 / D-103 矛盾（售价项回来了、公式漏项或符号翻转）"
  sed -n '1,8p' /tmp/weights_formula.log | sed 's/^/      /'
fi
# 判据自身也要有红样例：现行版判绿 / 带售价项判红 / 漏项判红 / 符号翻转判红。
# 判据本身失效时，上面那条检查就是装饰（T28 的方法论）。
python3 scripts/check_weights_formula.py --self-test >/tmp/weights_selftest.log 2>&1
if [ $? -eq 0 ]; then
  pass "打分公式判据自检四例（绿 / 售价 / 漏项 / 符号翻转）"
else
  fail "打分公式判据自检失败（判据本身不可信）"
  sed -n '1,8p' /tmp/weights_selftest.log | sed 's/^/      /'
fi

# M5 第一项：B 版单壳静态门禁（骨架 / 共用 core / 零业务逻辑 / 原型未改；A 版已按 D-906 删除）。
# 完整构建（B 版 npm + cargo）走 scripts/check_m5_shells.py --full，不接 ci_local，
# 避免 CI 环境依赖 npm 安装；静态门禁与自检在这里常驻。
if python3 scripts/check_m5_shells.py --self-test >/tmp/m5_shells_self.log 2>&1 \
   && python3 scripts/check_m5_shells.py --static >/tmp/m5_shells_static.log 2>&1; then
  pass "M5 B 版单壳静态门禁（自检正反例通过 / 共用 core / 零业务逻辑 / 原型未改）"
else
  fail "M5 B 版单壳静态门禁失败"
  cat /tmp/m5_shells_self.log /tmp/m5_shells_static.log | sed -n '1,12p' | sed 's/^/      /'
fi

# M5 第三项：UI 契约 B 版落点校验（must/replaced 均有唯一 data-ui 锚点，removed 无旧标记且有只读替代说明）。
if python3 scripts/check_ui_parity.py --self-test >/tmp/m5_ui_parity_self.log 2>&1 \
   && python3 scripts/check_ui_parity.py --static >/tmp/m5_ui_parity_static.log 2>&1; then
  pass "M5 UI 契约 B 版落点校验（自检正反例通过 / must+replaced 有唯一落点 / removed 只读说明）"
else
  fail "M5 UI 契约 B 版落点校验失败"
  cat /tmp/m5_ui_parity_self.log /tmp/m5_ui_parity_static.log | sed -n '1,12p' | sed 's/^/      /'
fi

# M5 绑定一致性：B 版 Tauri 入口与 golden 基线逐字段一致（A 版已删；基线 fixtures/m5-cross-binding.json）。
if python3 scripts/check_m5_cross_binding.py --self-test >/tmp/m5_cross_self.log 2>&1 \
   && python3 scripts/check_m5_cross_binding.py --static >/tmp/m5_cross_static.log 2>&1; then
  pass "M5 绑定一致性门禁（自检正反例通过 / FFI+B 版 Tauri 入口齐 / 基线指纹一致）"
else
  fail "M5 绑定一致性门禁失败"
  cat /tmp/m5_cross_self.log /tmp/m5_cross_static.log | sed -n '1,12p' | sed 's/^/      /'
fi

# M5 图标资产门禁（七尺寸 / 不透明底 / 无文字 / 品牌中性 / 16pt 三节点连通域 / 对比度 / 三外观）。
if python3 scripts/check_icon.py --self-test >/tmp/m5_icon_self.log 2>&1 \
   && python3 scripts/check_icon.py --static >/tmp/m5_icon_static.log 2>&1; then
  pass "M5 应用图标门禁（七尺寸齐全 / 16pt 连通域=3 / 对比度>=3:1 / 三外观齐全 / 负向含文字必拦）"
else
  fail "M5 应用图标门禁失败"
  cat /tmp/m5_icon_self.log /tmp/m5_icon_static.log | sed -n '1,12p' | sed 's/^/      /'
fi

# M5 视觉对拍脚本自测（D-780：D1–D3 / P1 / golden 正反例；不依赖屏幕录制授权）。
if python3 scripts/visual_parity.py --self-test >/tmp/m5_visual_parity.log 2>&1; then
  pass "M5 视觉对拍脚本自测（D1–D3 / P1 / golden 正反例）"
else
  fail "M5 视觉对拍脚本自测失败"
  sed -n '1,12p' /tmp/m5_visual_parity.log | sed 's/^/      /'
fi
rm -f /tmp/m5_visual_parity.log

# R-26 过时写法机检（D-917 接入 ci_local：自检正反例 + 真扫 0 命中；第三方原样入库 liquid-glass 目录跳过）。
if python3 scripts/check_legacy_writing.py --self-test >/tmp/legacy_writing_self.log 2>&1 \
   && python3 scripts/check_legacy_writing.py >/tmp/legacy_writing.log 2>&1; then
  pass "R-26 过时写法机检（自检正反例通过 / 第三方原样目录跳过 / 源码 0 命中）"
else
  fail "R-26 过时写法机检失败"
  cat /tmp/legacy_writing_self.log /tmp/legacy_writing.log | sed -n '1,12p' | sed 's/^/      /'
fi
rm -f /tmp/legacy_writing_self.log /tmp/legacy_writing.log

# M5 Tesseract 随包工具自测（D-778：依赖闭包 + chi_sim/eng 语言包 + 脱 PATH 运行；本机无 tesseract 时自测跳过）。
if python3 scripts/vendor_tesseract.py --self-test >/tmp/m5_vendor_tesseract.log 2>&1; then
  pass "M5 Tesseract 随包工具（依赖闭包 / 语言包 / 脱 PATH 运行）"
else
  fail "M5 Tesseract 随包工具自测失败"
  sed -n '1,12p' /tmp/m5_vendor_tesseract.log | sed 's/^/      /'
fi

# M3 本地离线语义兜底随包工具自测（D-876：锁点与 semantic.rs 一致 + 缺输入/错权重负向必红）。
if python3 scripts/vendor_local_model.py --self-test >/tmp/m3_vendor_local_model.log 2>&1; then
  pass "M3 本地离线语义模型随包工具（锁点与 core 一致 / 缺输入与错权重负向拦截）"
else
  fail "M3 本地离线语义模型随包工具自测失败"
  sed -n '1,12p' /tmp/m3_vendor_local_model.log | sed 's/^/      /'
fi
rm -f /tmp/m3_vendor_local_model.log

# D-889：本地语义生产/训练/评测唯一模板与扁平契约、旧实验线冻结、盲测集完整性（零第三方依赖）。
if python3 scripts/check_semantic_contract.py >/tmp/m3_semantic_contract.log 2>&1; then
  pass "M3 本地语义统一契约与旧实验冻结（D-889：唯一模板/严格 7 键/旧线禁接入/盲测集哈希）"
else
  fail "M3 本地语义统一契约检查失败"
  sed -n '1,16p' /tmp/m3_semantic_contract.log | sed 's/^/      /'
fi
rm -f /tmp/m3_semantic_contract.log


# D-878：外部 CLI 可选语义解析（默认关闭/同意、脱敏边界、非数字防幻觉、统一校验、回退留痕、缓存、预检、无随包 CLI）。
if python3 scripts/check_external_cli.py --self-test >/tmp/d878_external_cli_self.log 2>&1 \
   && python3 scripts/check_external_cli.py >/tmp/d878_external_cli.log 2>&1; then
  pass "D-878 外部 CLI 语义解析门禁（自检正反例通过 / B1–B5 向量 / 契约与 B 版一致 / 包内无 CLI）"
else
  fail "D-878 外部 CLI 语义解析门禁失败"
  cat /tmp/d878_external_cli_self.log /tmp/d878_external_cli.log | sed -n '1,16p' | sed 's/^/      /'
fi
rm -f /tmp/d878_external_cli_self.log /tmp/d878_external_cli.log

# B 版前端纯逻辑测试（D-906 A 版删除后，B 版成为唯一 UI 壳）。
if [ -d ui-tauri/node_modules ] && command -v npm >/dev/null 2>&1; then
  if (cd ui-tauri && npm test --silent) >/tmp/ci_ui_tauri_test.log 2>&1; then
    pass "B 版前端测试（ui-tauri npm test）"
  else
    fail "B 版前端测试失败"
    sed -n '1,20p' /tmp/ci_ui_tauri_test.log | sed 's/^/      /'
  fi
  rm -f /tmp/ci_ui_tauri_test.log
else
  fail "B 版前端测试无法运行：ui-tauri/node_modules 或 npm 不存在"
fi

# 放锁的唯一正常口：走到这里说明所有检查都跑完了，锁可以放。
CI_REACHED_END=1
exit "$FAIL"
