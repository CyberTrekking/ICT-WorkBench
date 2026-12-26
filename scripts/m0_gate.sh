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
# 第 143/144 轮 N-143-2 / N-144-4：把「本机专属语料」并进汇总行，只读汇总的人也看得见。
_local_deps = [
    ("spikes/pick/*.json", ["gap_severity", "money_ledger", "family_coverage", "optics_contract", "export_ports"]),
    ("plans/*.md", ["supersessions"]),
]
_affected = [c for name, checks_ in _local_deps
             if any(p.is_file() for p in pathlib.Path(".").glob(name))
             for c in checks_]
_note = f"（其中 {len(_affected)} 项依赖本机 gitignored 文件，非可移植证据：{', '.join(_affected)}）" if _affected else ""
print(
    f"汇总：PASS={s['pass']} FAIL={s['fail']} SKIP={s['skip']} "
    f"REFERENCE={s.get('reference', 0)} EXEMPT={s.get('exempt', 0)}，"
    f"verdict={data['verdict']}{_note}"
)
if counted != total:
    print(f"m0_gate: 汇总计数 {counted} 与检查项 {total} 不一致", file=sys.stderr)
    sys.exit(3)
for _g in ("process", "product"):
    _gs = data.get("groups", {}).get(_g)
    if _gs:
        print(
            f"{_g} 组：PASS={_gs['pass']} FAIL={_gs['fail']} SKIP={_gs['skip']} "
            f"REFERENCE={_gs['reference']} EXEMPT={_gs['exempt']}"
        )
print("提示：R 达标、UI 冻结、技术基线锁定均不构成 M0 放行；放行仍须 1.8 审查 + 1.3 落档 + 标取代。")
PY

exit "$rc"
