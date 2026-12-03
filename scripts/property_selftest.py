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
  ④ property_no_expansion  → 2（缺意图判定）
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

UNIMPLEMENTED = {
    "property_no_expansion": "缺前置：意图判定（D-025 / D-201），没有意图就没有「该不该展开」的判据",
}


def run_hard_filter() -> int:
    import check_property as cp

    problems, info = cp.check_hard_filter(
        ROOT / ".local" / "config-catalog.csv",
        ROOT / ".local" / "board-ports.csv",
        ROOT / ".local" / "roles-266.csv")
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

    if cp.self_test() != 0:
        return 1
    catalog = ROOT / ".local" / "config-catalog.csv"
    edges = ROOT / ".local" / "composition-edges.csv"
    roles = ROOT / ".local" / "roles-266.csv"
    if not (catalog.is_file() and edges.is_file() and roles.is_file()):
        print("真实枚举目录缺失，仅断言通过（.local 不入库，R-18）")
        return 2
    bad, stats = cp.audit_catalog(catalog, ROOT / "contracts" / "slot-model.yaml", edges, roles)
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
