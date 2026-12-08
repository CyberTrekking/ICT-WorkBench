#!/usr/bin/env bash
# M0 六项 DoD 一键体检。只读：不修改契约、总档、源码或业务数据。
#
# 用法：
#   bash scripts/m0_gate.sh            # 本机全量：SKIP 视为未通过
#   bash scripts/m0_gate.sh --ci       # CI：本地缺失数据记 SKIP，不参与退出码
#   bash scripts/m0_gate.sh --no-strict
#
# 退出码：全 PASS → 0；含 FAIL → 1；含 SKIP 且未关闭 strict → 1。
# D-396 三态：PASS（可清参考项全清）/ READY_FOR_REVIEW（还有待复核项）/ BLOCKED。
# EXEMPT = 条款明文不参与放行的诊断项（D-222），不阻塞 PASS。
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT" || exit 2
. scripts/env.sh

OUT="$(mktemp -t m0_gate).json"
trap 'rm -f "$OUT"' EXIT

python3 scripts/check_gate_override.py --gate m0 --json "$@" >"$OUT"
rc=$?

python3 - "$OUT" <<'PY'
import json
import pathlib
import sys

try:
    data = json.load(open(sys.argv[1], encoding="utf-8"))
except Exception:
    print("m0_gate: 无法解析检查结果（脚本可能未产出 JSON）", file=sys.stderr)
    sys.exit(3)

checks = data["checks"]
total = sum(1 for _ in checks)
counted = sum(
    s.get(key, 0) for key in ("pass", "fail", "skip", "reference", "exempt") for s in [data["summary"]]
)
print(f"{'GATE':<24}{'STATUS':<11}DETAIL")
for check in checks:
    print(f"{check['name']:<24}{check['status']:<11}{check['detail']}")
s = data["summary"]
print(
    f"汇总：PASS={s['pass']} FAIL={s['fail']} SKIP={s['skip']} "
    f"REFERENCE={s.get('reference', 0)} EXEMPT={s.get('exempt', 0)}，"
    f"verdict={data['verdict']}"
)
if counted != total:
    print(f"m0_gate: 汇总计数 {counted} 与检查项 {total} 不一致", file=sys.stderr)
    sys.exit(3)
print("提示：R 达标、UI 冻结、技术基线锁定均不构成 M0 放行；放行仍须 1.8 审查 + 1.3 落档 + 标取代。")
# 第 143 轮 N-143-2：显式披露「本机专属语料」。这些检查 pass/FAIL 取决于 gitignored 文件，
# 干净检出会变成 FAIL —— 不许让 PASS=28 读起来像「任何机器都能复现」。
_local_deps = [
    ("spikes/pick/*.json", ["gap_severity", "money_ledger", "family_coverage", "optics_contract", "export_ports"]),
    ("plans/（本机计划目录）", ["supersessions"]),
]
_present = [name for name, _ in _local_deps if any(pathlib.Path(".").glob(name)) or pathlib.Path("plans").exists()]
_missing = [name for name, _ in _local_deps if name not in _present]
if _present:
    print("披露：以下检查依赖 gitignored 的本机文件，他机 clone 后可能 FAIL（可移植性待办见 plans/036）")
    for name, checks_ in _local_deps:
        if name in _present:
            print(f"  - {name} → 影响 {', '.join(checks_)}（本机判定，非可移植证据）")
if _missing:
    print(f"  - 缺失：{', '.join(_missing)}")
PY

exit "$rc"
