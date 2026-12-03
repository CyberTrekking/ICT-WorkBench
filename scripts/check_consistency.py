#!/usr/bin/env python3
"""组合依赖图的可执行断言（契约 contracts/composition-graph.yaml）。

只做一件事：判定 MISSING_REQUIRED_CHILD —— 整机在方案里、必配子件组却没凑够。

为什么单独写一个而不塞进 check_gate_override.py：
  这是契约断言，不是门禁编排。它需要能独立跑、独立 self-test、独立被 .local 的
  真实数据驱动，否则每次改边数据都得跑整套 m0。

本脚本不是生产实现（D-101）：生产的自洽校验器在 core/consistency 一次，
本脚本只回答「按契约看，这批边和这个方案是否自洽」。

用法：
  python3 scripts/check_consistency.py --self-test
  python3 scripts/check_consistency.py --edges <csv> --solution <csv>
  python3 scripts/check_consistency.py --edges <csv> --audit-ledger <ledger.csv>

退出码：0 = 无 violation / 全部自测通过；1 = 有 violation 或自测失败；2 = 契约或数据不可用。
"""
from __future__ import annotations

import argparse
import csv
import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

# 参与 MISSING_REQUIRED_CHILD 的关系（与契约 assertion.applies_to_relations 一致）
APPLIES_TO = ("requires", "engine_for")
# 显式声明「不参与」，防止有人把 power_for 悄悄加进去
MUST_NOT_APPLY = ("power_for", "fits_chassis", "optical_module_for", "license_for", "optional")

EDGE_FIELDS = ("parent_sku", "child_sku", "relation", "req_group",
               "qty_min", "qty_max", "required", "evidence_ref", "evidence_grade")


def load_yaml(path: Path) -> dict:
    """本机无 PyYAML，走 ruby 转换（与 check_gate_override.py 同一手法）。"""
    out = subprocess.run(
        ["ruby", "-ryaml", "-rjson", "-e",
         f'puts JSON.generate(YAML.load_file({json.dumps(str(path))}))'],
        capture_output=True, text=True, check=False)
    if out.returncode != 0:
        raise RuntimeError(f"YAML 解析失败 {path}: {out.stderr.strip()}")
    return json.loads(out.stdout)


def read_edges(path: Path) -> list[dict]:
    rows = []
    with open(path, encoding="utf-8-sig", newline="") as f:
        for i, r in enumerate(csv.DictReader(f), start=2):
            miss = [k for k in EDGE_FIELDS if k not in r]
            if miss:
                raise ValueError(f"{path}:{i} 缺列 {miss}")
            rows.append({
                "parent_sku": r["parent_sku"].strip(),
                "child_sku": r["child_sku"].strip(),
                "relation": r["relation"].strip(),
                "req_group": (r["req_group"] or "").strip(),
                "qty_min": int(r["qty_min"] or 1),
                "qty_max": int(r["qty_max"]) if (r["qty_max"] or "").strip() else None,
                "required": str(r["required"]).strip().lower() in ("1", "true", "yes"),
                "evidence_ref": r["evidence_ref"].strip(),
                "evidence_grade": r["evidence_grade"].strip(),
            })
    return rows


def read_solution(path: Path) -> dict[str, int]:
    sol: dict[str, int] = {}
    with open(path, encoding="utf-8-sig", newline="") as f:
        for r in csv.DictReader(f):
            sku = (r.get("sku") or r.get("model") or "").strip()
            if not sku:
                continue
            qty = int(r.get("qty") or 1)
            sol[sku] = sol.get(sku, 0) + qty
    return sol


def check_missing_required_child(edges: list[dict], solution: dict[str, int]) -> list[dict]:
    """按契约 assertion.algorithm 判。返回全部 violation，不只第一条。"""
    groups: dict[tuple, dict] = {}
    for e in edges:
        if e["relation"] not in APPLIES_TO or not e["required"]:
            continue
        key = (e["parent_sku"], e["relation"], e["req_group"] or e["child_sku"])
        g = groups.setdefault(key, {"parent": e["parent_sku"], "relation": e["relation"],
                                    "group": e["req_group"] or e["child_sku"],
                                    "need": 0, "members": []})
        g["need"] = max(g["need"], e["qty_min"])
        g["members"].append(e["child_sku"])

    violations = []
    for key in sorted(groups):
        g = groups[key]
        # 第 4 步：parent 不在方案中 → 不判，不得凭空报缺
        if solution.get(g["parent"], 0) < 1:
            continue
        have = sum(solution.get(c, 0) for c in g["members"])
        if have < g["need"]:
            violations.append({
                "code": "MISSING_REQUIRED_CHILD",
                "severity": "block",
                "parent": g["parent"],
                "relation": g["relation"],
                "group": g["group"],
                "need": g["need"],
                "have": have,
                "candidates": g["members"],
            })
    return violations


# ---------------------------------------------------------------- 真实数据审计

def audit_ledger(edges: list[dict], ledger_path: Path) -> list[dict]:
    """每个「可阻断的机箱电源」都必须在边表里有 requires 边。

    这是「边的完整性」断言，需要真实数据，所以只在本机跑，不进 CI。
    """
    have = {(e["parent_sku"], e["child_sku"]) for e in edges if e["relation"] == "requires"}
    missing = []
    with open(ledger_path, encoding="utf-8-sig", newline="") as f:
        for r in csv.DictReader(f):
            if str(r.get("blocking_allowed", "")).strip().lower() not in ("1", "true", "yes"):
                continue
            child = (r.get("model") or "").strip()
            hosts = [h.strip() for h in (r.get("host_model") or "").split(";") if h.strip()]
            for h in hosts:
                if (h, child) not in have:
                    missing.append({"host": h, "psu": child,
                                    "code": "MISSING_COMPOSITION_EDGE"})
    return missing


# ---------------------------------------------------------------- self-test

def _mk(parent, child, relation="requires", req_group="", qty_min=1, required=True):
    return {"parent_sku": parent, "child_sku": child, "relation": relation,
            "req_group": req_group, "qty_min": qty_min, "qty_max": None,
            "required": required, "evidence_ref": "selftest", "evidence_grade": "E1"}


def self_test() -> int:
    cases = []

    # T1 整机在方案、必配子件缺失 → 必须报 1 条
    e = [_mk("CH-A", "PSU-150")]
    cases.append(("T1 整机缺必配子件", e, {"CH-A": 1}, 1))

    # T2 同上但子件已配 → 不得报
    cases.append(("T2 子件已配", e, {"CH-A": 1, "PSU-150": 1}, 0))

    # T3 方案不含该整机 → 不得凭空报缺
    cases.append(("T3 整机不在方案", e, {"CH-B": 1}, 0))

    # T4 required=false 的边 → 不得报
    e4 = [_mk("CH-A", "PSU-150", required=False)]
    cases.append(("T4 非必配边", e4, {"CH-A": 1}, 0))

    # T5 power_for 即使 required=true 也不参与（契约 must_not 第 1 条）
    e5 = [_mk("CH-A", "PSU-150", relation="power_for")]
    cases.append(("T5 power_for 不当必配", e5, {"CH-A": 1}, 0))

    # T6 any-of 组：组内任一只即可
    e6 = [_mk("CH-A", "PSU-300", req_group="g1"), _mk("CH-A", "PSU-460", req_group="g1")]
    cases.append(("T6 any-of 只给一只", e6, {"CH-A": 1, "PSU-300": 1}, 0))

    # T7 any-of 组：一只都没给 → 报 1 条（不是 2 条）
    cases.append(("T7 any-of 全缺", e6, {"CH-A": 1}, 1))

    # T8 qty_min=2，只给 1 → 数量不足也要报
    e8 = [_mk("CH-A", "ENG", relation="engine_for", qty_min=2)]
    cases.append(("T8 数量不足", e8, {"CH-A": 1, "ENG": 1}, 1))

    # T9 两个整机各缺 → 两条都报，不得只报第一条
    e9 = [_mk("CH-A", "PSU-150"), _mk("CH-B", "PSU-180")]
    cases.append(("T9 多父件全报", e9, {"CH-A": 1, "CH-B": 1}, 2))

    # T10 反向关系（fits_chassis）不得当成必配
    e10 = [_mk("BOARD-01", "CH-A", relation="fits_chassis")]
    cases.append(("T10 反向关系不参与", e10, {"CH-A": 1}, 0))

    # T11 空方案 → 0
    cases.append(("T11 空方案", e, {}, 0))

    # T12 契约级：power_for 若被误加进 APPLIES_TO，T5 会失败 → 反向保护
    cases.append(("T12 常量未被污染", [],
                  {}, 0)) if "power_for" in APPLIES_TO else None

    failed = 0
    for name, edges, sol, expect in cases:
        if name.startswith("T12"):
            continue
        got = check_missing_required_child(edges, sol)
        ok = len(got) == expect
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 {expect} 条，实得 {len(got)} 条")
        if not ok:
            failed += 1
            for v in got:
                print(f"         → {v}")

    # 常量守护：power_for 不得进 APPLIES_TO
    guard = not any(r in APPLIES_TO for r in MUST_NOT_APPLY)
    print(f"  {'PASS' if guard else 'FAIL'}  T12 不参与关系未混入 APPLIES_TO")
    if not guard:
        failed += 1

    total = len([c for c in cases if not c[0].startswith("T12")]) + 1
    print(f"self-test: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


# ---------------------------------------------------------------- main

def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--edges")
    ap.add_argument("--solution")
    ap.add_argument("--audit-ledger")
    ap.add_argument("--contract", default=str(REPO / "contracts" / "composition-graph.yaml"))
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args()

    if a.self_test:
        return self_test()

    if not a.edges:
        print("缺 --edges（或 --self-test）", file=sys.stderr)
        return 2

    try:
        contract = load_yaml(Path(a.contract))
        edges = read_edges(Path(a.edges))
    except Exception as exc:  # 契约或数据不可用 → 2，不得当成通过
        print(f"契约/数据不可用：{exc}", file=sys.stderr)
        return 2

    # 契约一致性：关系枚举必须覆盖边里出现的所有 relation
    declared = {r["name"] for r in contract.get("relations", [])}
    used = {e["relation"] for e in edges}
    undeclared = sorted(used - declared)
    if undeclared:
        print(f"边里出现契约未声明的关系：{undeclared}", file=sys.stderr)
        return 2

    rc = 0
    report: dict = {"edges": len(edges), "violations": [], "edge_gaps": []}

    if a.solution:
        report["violations"] = check_missing_required_child(edges, read_solution(Path(a.solution)))
        rc = 1 if report["violations"] else 0

    if a.audit_ledger:
        report["edge_gaps"] = audit_ledger(edges, Path(a.audit_ledger))
        if report["edge_gaps"]:
            rc = 1

    if a.json:
        print(json.dumps(report, ensure_ascii=False, indent=1))
    else:
        print(f"边 {report['edges']} 条")
        for v in report["violations"]:
            print(f"  {v['code']} {v['parent']} 组={v['group']} 需 {v['need']} 实得 {v['have']}")
        for g in report["edge_gaps"]:
            print(f"  {g['code']} {g['host']} 缺 {g['psu']} 的 requires 边")
        if not report["violations"] and not report["edge_gaps"]:
            print("  无违反")
    return rc


if __name__ == "__main__":
    sys.exit(main())
