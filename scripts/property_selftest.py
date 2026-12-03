#!/usr/bin/env python3
"""D-223 四项性质检查的运行器。

**定位（别读错）**：本文件是 M0 的**验证夹具**，不是生产实现。
生产判定必须落在 `core/consistency`（R-01 / R-02），当前该 crate 仍是占位。
夹具的职责是证明三件事：① 判据能用现有真实数据跑起来；② 判据有鉴别力（改坏必红）；
③ 没实现的那项如实报「未实现」而不是混成通过。

用法：
  python3 scripts/property_selftest.py --list
  python3 scripts/property_selftest.py --check <id>

退出码（约定，不得自创）：
  0 = 该项断言通过（含真实数据）
  1 = 断言失败（实现了，但结论错）
  2 = 未实现（缺前置）——**2 永远不等于通过**
  3 = 参数错误

四项现状：
  ① property_hard_filter   → 0（hard 槽位端口过滤 + 4 例已知答案 + 收紧敏感断言）
  ② property_self_consistent → 0（槽位/引擎/电源五条 + 13 项正反断言 + 2697 行真实目录）
  ③ property_role_zero     → 0（537 条角色语料双向断言）
  ④ property_no_expansion  → 0（规则意图判定 + 越界差分断言）
"""

from __future__ import annotations

import argparse
import csv
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

CHECKS: dict[str, str] = {
    "property_hard_filter": "任一档输出满足全部硬约束；改严约束后原方案必须失败",
    "property_self_consistent": "自洽校验零失败码，且四类故意不自洽用例必须被拦",
    "property_role_zero": "子件/授权/套包/配件零整机行；组合子件展开可见",
    "property_no_expansion": "exact_match 零整网展开；与 full_network 的差分可观测",
}

UNIMPLEMENTED: dict[str, str] = {}


# ④ 的已知答案集：文本 → 期望意图；以及 exact 下的越界/不越界方案
NO_EXPANSION_CASES = [
    ("要一台 48 口的千兆交换机", "exact_match"),
    ("要 MODEL-0537 一台", "exact_match"),
    ("整栋办公楼 200 个终端，无线要无缝漫游", "full_network"),
    ("帮我配一个园区网络，要有核心和汇聚", "full_network"),
]


def run_no_expansion() -> int:
    import csv as _csv

    import check_property as cp

    roles_csv = ROOT / ".local" / "roles-266.csv"
    models = set()
    if roles_csv.is_file():
        models = {r["产品型号"] for r in _csv.DictReader(open(roles_csv, encoding="utf-8-sig"))}
    problems = []
    for text, expect in NO_EXPANSION_CASES:
        got, hits = cp.detect_intent(text, models)
        print(f"  {text[:18]:20s} → {got} {'✓' if got == expect else '✗ 期望 ' + expect} {hits}")
        if got != expect:
            problems.append(f"意图判错：{text} 期望 {expect} 实得 {got}")
    # 越界差分：同一份方案在 exact 下必须被拦、在 network 下必须放行
    plan = [{"sku": "SW", "role": "switch"}, {"sku": "AC", "role": "ac"}]
    blocked = cp.check_no_expansion("exact_match", plan)
    allowed = cp.check_no_expansion("full_network", plan)
    if len(blocked) != 1 or allowed:
        problems.append(f"越界差分不成立：exact 拦 {len(blocked)} 条 / network 拦 {len(allowed)} 条")
    clean = cp.check_no_expansion("exact_match", [{"sku": "SW", "role": "switch"}])
    if clean:
        problems.append("exact 下纯交换机被误拦（过严）")
    print(f"已知答案 {len(NO_EXPANSION_CASES)} 例 + 越界差分，问题 {len(problems)} 条")
    for p in problems:
        print(f"  FAIL {p}")
    return 0 if not problems else 1


def run_hard_filter() -> int:
    import check_property as cp

    problems, info = cp.check_hard_filter(
        ROOT / ".local" / "config-catalog.csv",
        ROOT / ".local" / "board-ports.csv",
        ROOT / ".local" / "roles-266.csv",
        ROOT / "contracts" / "slot-model.yaml")
    if not info:
        print("端口表或枚举目录缺失，无法跑 ①（不是通过）")
        return 2
    for k, v in info.items():
        print(f"  {k}: {v}")
    for p in problems:
        print(f"  FAIL {p}")
    print(f"已知答案 {len(cp.HARD_FILTER_CASES)} 例 + 收紧敏感断言，问题 {len(problems)} 条")
    return 0 if not problems else 1


def run_self_consistent() -> int:
    import check_property as cp

    catalog = ROOT / ".local" / "config-catalog.csv"
    edges = ROOT / ".local" / "composition-edges.csv"
    roles = ROOT / ".local" / "roles-266.csv"
    ledger = ROOT / ".local" / "psu-rating-ledger.csv"
    if not (catalog.is_file() and edges.is_file() and roles.is_file()):
        print("真实枚举目录缺失，仅断言通过（.local 不入库，R-18）")
        return 2
    # 先探必需输入，再跑断言：否则缺失报错会被自测输出淹掉，门禁只看到 P01 那一行。
    try:
        cp.load_slot_model(ROOT / "contracts" / "slot-model.yaml")
        cp.load_ledger(ledger)
        cp.load_psu_builtin(ROOT / ".local" / "psu-builtin.csv")
        # 准入契约同样必需：缺了四个专项件错误码全部消失（V11-2 同一判据，D-234）
        cp.load_admission(ROOT / "contracts" / "device-admission.yaml")
    except cp.MissingData as exc:
        print(f"必需数据缺失（不是通过）：{exc}")
        return 2
    if cp.self_test() != 0:
        return 1
    try:
        # ledger 必须传：不传等于把额定冲突判据整条关掉（V11-2 的静默宽化）。
        bad, stats = cp.audit_catalog(catalog, ROOT / "contracts" / "slot-model.yaml",
                                      edges, roles, ledger)
    except cp.MissingData as exc:
        print(f"必需数据缺失（不是通过）：{exc}")
        return 2
    print(f"{stats['rows']} 行枚举目录违反 {len(bad)} 条（槽位/引擎/电源五条）")
    for v in bad[:10]:
        print(f"  {v!r}")
    return 0 if not bad else 1


def run_role_zero() -> int:
    import check_property as cp

    roles_csv = ROOT / ".local" / "roles-266.csv"
    if not roles_csv.is_file():
        print("角色表缺失")
        return 2
    rows = list(csv.DictReader(open(roles_csv, encoding="utf-8-sig")))
    roles = {r["产品型号"]: (r.get("建议角色") or "").strip() for r in rows}
    wrong = []
    for sku, role in roles.items():
        got = cp.check_role_zero([(sku, role)], {})
        blocked = any(v.code in ("BARE_CHILD", "BUNDLE_LEAK") for v in got)
        if role == "finished" and blocked:
            wrong.append((sku, role, "finished 被误拦"))
        elif role and role != "finished" and not blocked:
            wrong.append((sku, role, "子件未被拦"))
    print(f"角色 {len(roles)} 条，双向断言违规 {len(wrong)} 条")
    for w in wrong[:10]:
        print(f"  {w}")
    return 0 if not wrong else 1


def run_one(check_id: str) -> int:
    if check_id not in CHECKS:
        print(f"ERROR: 未知检查项 {check_id}", file=sys.stderr)
        return 3
    if check_id in UNIMPLEMENTED:
        print(f"NOT_IMPLEMENTED: {check_id}")
        print(f"  {UNIMPLEMENTED[check_id]}")
        return 2
    if check_id == "property_hard_filter":
        return run_hard_filter()
    if check_id == "property_no_expansion":
        return run_no_expansion()
    if check_id == "property_self_consistent":
        return run_self_consistent()
    if check_id == "property_role_zero":
        return run_role_zero()
    print(f"NOT_IMPLEMENTED: {check_id}")
    return 2


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--check", default="")
    args = parser.parse_args(argv)
    if args.list:
        for cid, desc in CHECKS.items():
            print(f"{cid}\t{desc}")
        return 0
    if not args.check:
        parser.print_usage(sys.stderr)
        return 3
    return run_one(args.check)


if __name__ == "__main__":
    sys.exit(main())
