#!/usr/bin/env python3
"""组合依赖图的可执行断言（契约 contracts/composition-graph.yaml）。

判两个码，方向对称：
  MISSING_REQUIRED_CHILD —— 整机在方案里、必配子件组却没凑够（正方向）
  ORPHAN_COMPONENT       —— 子件在方案里、它的候选整机一个都不在（反方向）

一个关键区别：**能不能拦由证据等级定，不是由码定**（与 D-229 同一原则）。
  - 边证据全为 E1 → severity=block
  - 有任一条 E2/E1s/E3 → severity=flag
否则就是拿报价单简述（E2，D-010 只算线索）去阻断出单，撞 R-11。

为什么单独写一个而不塞进 check_gate_override.py：
  这是契约断言，不是门禁编排。要能独立跑、独立 self-test、被 .local 真实数据驱动。

本脚本不是生产实现（D-101）：生产的自洽校验器在 core/consistency 一次。

用法：
  python3 scripts/check_consistency.py --self-test
  python3 scripts/check_consistency.py --edges <csv> --solution <csv>
  python3 scripts/check_consistency.py --edges <csv> --audit-ledger <ledger.csv>

退出码：0 = 无 block 级违反 / 自测通过；1 = 有 block 级违反（或 --fail-on-flag 时有 flag）；2 = 契约或数据不可用。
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

# 方向：whole = 该关系里 parent 是整机；part = parent 是子件
DEFAULT_DIRECTION = {
    "requires": "parent_is_whole",
    "engine_for": "parent_is_whole",
    "power_for": "parent_is_whole",
    "optional": "parent_is_whole",
    "fits_chassis": "parent_is_part",
    "optical_module_for": "parent_is_part",
    "license_for": "parent_is_part",
}

EDGE_FIELDS = ("parent_sku", "child_sku", "relation", "req_group",
               "qty_min", "qty_max", "required", "evidence_ref", "evidence_grade")

E1_ONLY = {"E1"}


def load_yaml(path: Path) -> dict:
    """本机无 PyYAML，走 ruby 转换（与 check_gate_override.py 同一手法）。"""
    out = subprocess.run(
        ["ruby", "-ryaml", "-rjson", "-e",
         f'puts JSON.generate(YAML.load_file({json.dumps(str(path))}))'],
        capture_output=True, text=True, check=False)
    if out.returncode != 0:
        raise RuntimeError(f"YAML 解析失败 {path}: {out.stderr.strip()}")
    return json.loads(out.stdout)


def direction_map(contract: dict | None) -> dict[str, str]:
    """关系 → 方向。契约优先，缺的用内置表兜底（内置表与契约必须一致，self-test 校验）。"""
    d = dict(DEFAULT_DIRECTION)
    for r in (contract or {}).get("relations", []):
        if r.get("name") and r.get("direction"):
            d[r["name"]] = r["direction"]
    return d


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
            sol[sku] = sol.get(sku, 0) + int(r.get("qty") or 1)
    return sol


def severity_of(grades) -> str:
    """全 E1 → block；否则 flag。等级决定能不能拦。"""
    return "block" if set(grades) <= E1_ONLY else "flag"


# ---------------------------------------------------------------- 正方向

def check_missing_required_child(edges: list[dict], solution: dict[str, int]) -> list[dict]:
    """按契约 assertion.algorithm 判。返回全部 violation，不只第一条。"""
    groups: dict[tuple, dict] = {}
    for e in edges:
        if e["relation"] not in APPLIES_TO or not e["required"]:
            continue
        key = (e["parent_sku"], e["relation"], e["req_group"] or e["child_sku"])
        g = groups.setdefault(key, {"parent": e["parent_sku"], "relation": e["relation"],
                                    "group": e["req_group"] or e["child_sku"],
                                    "need": 0, "members": [], "grades": []})
        g["need"] = max(g["need"], e["qty_min"])
        g["members"].append(e["child_sku"])
        g["grades"].append(e["evidence_grade"])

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
                "severity": severity_of(g["grades"]),
                "parent": g["parent"],
                "relation": g["relation"],
                "group": g["group"],
                "need": g["need"],
                "have": have,
                "candidates": g["members"],
            })
    return violations


# ---------------------------------------------------------------- 反方向

def check_orphan_component(edges: list[dict], solution: dict[str, int],
                           directions: dict[str, str] | None = None) -> list[dict]:
    """子件在方案里、但它的候选整机一个都不在。

    不看 required（required 只对 whole→part 有意义，与方向无关）。
    同一 part 只报一条，列出全部候选 whole。
    """
    dirs = directions or DEFAULT_DIRECTION
    parts: dict[str, dict] = {}
    for e in edges:
        d = dirs.get(e["relation"])
        if d is None:
            continue
        if d == "parent_is_whole":
            part, whole = e["child_sku"], e["parent_sku"]
        else:
            part, whole = e["parent_sku"], e["child_sku"]
        g = parts.setdefault(part, {"candidates": [], "grades": [], "relations": []})
        if whole not in g["candidates"]:
            g["candidates"].append(whole)
        g["grades"].append(e["evidence_grade"])
        if e["relation"] not in g["relations"]:
            g["relations"].append(e["relation"])

    violations = []
    for part in sorted(parts):
        g = parts[part]
        if solution.get(part, 0) < 1:
            continue
        if any(solution.get(w, 0) >= 1 for w in g["candidates"]):
            continue
        violations.append({
            "code": "ORPHAN_COMPONENT",
            "severity": severity_of(g["grades"]),
            "part": part,
            "candidate_wholes": g["candidates"],
            "relations": g["relations"],
        })
    return violations


# ---------------------------------------------------------------- 真实数据审计

def audit_ledger(edges: list[dict], ledger_path: Path) -> list[dict]:
    """每个「可阻断的机箱电源」都必须在边表里有 requires 边。"""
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

def _mk(parent, child, relation="requires", req_group="", qty_min=1, required=True, grade="E1"):
    return {"parent_sku": parent, "child_sku": child, "relation": relation,
            "req_group": req_group, "qty_min": qty_min, "qty_max": None,
            "required": required, "evidence_ref": "selftest", "evidence_grade": grade}


def self_test() -> int:
    cases = []   # (名称, 判定函数, 边, 方案, 期望条数, 期望 severity 或 None)

    e = [_mk("CH-A", "PSU-150")]
    cases.append(("T1 整机缺必配子件", "missing", e, {"CH-A": 1}, 1, "block"))
    cases.append(("T2 子件已配", "missing", e, {"CH-A": 1, "PSU-150": 1}, 0, None))
    cases.append(("T3 整机不在方案", "missing", e, {"CH-B": 1}, 0, None))

    e4 = [_mk("CH-A", "PSU-150", required=False)]
    cases.append(("T4 非必配边", "missing", e4, {"CH-A": 1}, 0, None))

    e5 = [_mk("CH-A", "PSU-150", relation="power_for")]
    cases.append(("T5 power_for 不当必配", "missing", e5, {"CH-A": 1}, 0, None))

    e6 = [_mk("CH-A", "PSU-300", req_group="g1"), _mk("CH-A", "PSU-460", req_group="g1")]
    cases.append(("T6 any-of 只给一只", "missing", e6, {"CH-A": 1, "PSU-300": 1}, 0, None))
    cases.append(("T7 any-of 全缺", "missing", e6, {"CH-A": 1}, 1, "block"))

    e8 = [_mk("CH-A", "ENG", relation="engine_for", qty_min=2)]
    cases.append(("T8 数量不足", "missing", e8, {"CH-A": 1, "ENG": 1}, 1, "block"))

    e9 = [_mk("CH-A", "PSU-150"), _mk("CH-B", "PSU-180")]
    cases.append(("T9 多父件全报", "missing", e9, {"CH-A": 1, "CH-B": 1}, 2, "block"))

    e10 = [_mk("BOARD-01", "CH-A", relation="fits_chassis")]
    cases.append(("T10 反向关系不进正方向", "missing", e10, {"CH-A": 1}, 0, None))
    cases.append(("T11 空方案", "missing", e, {}, 0, None))

    # ---- ORPHAN_COMPONENT 反方向
    o1 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", grade="E2")]
    cases.append(("T13 板卡在、机箱不在（E2→flag）", "orphan", o1, {"BOARD-01": 1}, 1, "flag"))
    cases.append(("T14 板卡与机箱都在", "orphan", o1, {"BOARD-01": 1, "CH-A": 1}, 0, None))

    o2 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", grade="E2"),
          _mk("BOARD-01", "CH-B", relation="fits_chassis", grade="E2")]
    cases.append(("T15 两个候选整机其一在", "orphan", o2, {"BOARD-01": 1, "CH-B": 1}, 0, None))
    cases.append(("T16 同一 part 多候选只报一条", "orphan", o2, {"BOARD-01": 1}, 1, "flag"))

    o3 = [_mk("CH-A", "PSU-150", grade="E1")]
    cases.append(("T17 电源单独出现（E1→block）", "orphan", o3, {"PSU-150": 1}, 1, "block"))
    cases.append(("T18 part 不在方案", "orphan", o3, {"CH-A": 1}, 0, None))

    o4 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", grade="E1")]
    cases.append(("T19 全 E1 边→block", "orphan", o4, {"BOARD-01": 1}, 1, "block"))

    # required=false 不得让 orphan 失效（T20）
    o5 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", required=False, grade="E2")]
    cases.append(("T20 required=false 仍判孤儿", "orphan", o5, {"BOARD-01": 1}, 1, "flag"))

    failed = 0
    for name, kind, edges, sol, expect_n, expect_sev in cases:
        got = (check_missing_required_child(edges, sol) if kind == "missing"
               else check_orphan_component(edges, sol))
        ok = len(got) == expect_n and (not got or got[0]["severity"] == expect_sev)
        sev = got[0]["severity"] if got else "-"
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 {expect_n} 条/{expect_sev}，实得 {len(got)} 条/{sev}")
        if not ok:
            failed += 1
            for v in got:
                print(f"         → {v}")

    # 常量守护 1：不参与关系不得混入 APPLIES_TO
    guard1 = not any(r in APPLIES_TO for r in MUST_NOT_APPLY)
    print(f"  {'PASS' if guard1 else 'FAIL'}  T12 不参与关系未混入 APPLIES_TO")
    if not guard1:
        failed += 1

    # 常量守护 2：内置方向表必须与契约一致（防止脚本与契约各写一份、悄悄漂移）
    try:
        contract = load_yaml(REPO / "contracts" / "composition-graph.yaml")
        drift = []
        for r in contract.get("relations", []):
            n, d = r.get("name"), r.get("direction")
            if DEFAULT_DIRECTION.get(n) != d:
                drift.append(f"{n}: 脚本={DEFAULT_DIRECTION.get(n)} 契约={d}")
        guard2 = not drift
    except Exception as exc:  # noqa: BLE001
        drift, guard2 = [str(exc)], False
    print(f"  {'PASS' if guard2 else 'FAIL'}  T21 脚本方向表与契约一致")
    if not guard2:
        failed += 1
        print(f"         → {drift}")

    total = len(cases) + 2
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
    ap.add_argument("--fail-on-flag", action="store_true",
                    help="把 flag 级违反也算失败（默认只有 block 级算失败）")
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

    declared = {r["name"] for r in contract.get("relations", [])}
    used = {e["relation"] for e in edges}
    undeclared = sorted(used - declared)
    if undeclared:
        print(f"边里出现契约未声明的关系：{undeclared}", file=sys.stderr)
        return 2

    dirs = direction_map(contract)
    report: dict = {"edges": len(edges), "violations": [], "edge_gaps": []}

    if a.solution:
        sol = read_solution(Path(a.solution))
        report["violations"] = (check_missing_required_child(edges, sol)
                                + check_orphan_component(edges, sol, dirs))

    if a.audit_ledger:
        report["edge_gaps"] = audit_ledger(edges, Path(a.audit_ledger))

    blocks = [v for v in report["violations"] if v["severity"] == "block"]
    flags = [v for v in report["violations"] if v["severity"] == "flag"]
    rc = 1 if (blocks or report["edge_gaps"] or (a.fail_on_flag and flags)) else 0

    if a.json:
        print(json.dumps(report, ensure_ascii=False, indent=1))
    else:
        print(f"边 {report['edges']} 条")
        for v in report["violations"]:
            if v["code"] == "MISSING_REQUIRED_CHILD":
                print(f"  [{v['severity']}] {v['code']} {v['parent']} 组={v['group']} 需 {v['need']} 实得 {v['have']}")
            else:
                print(f"  [{v['severity']}] {v['code']} {v['part']} 候选整机={v['candidate_wholes']}")
        for g in report["edge_gaps"]:
            print(f"  {g['code']} {g['host']} 缺 {g['psu']} 的 requires 边")
        print(f"  汇总：block {len(blocks)} / flag {len(flags)}")
    return rc


if __name__ == "__main__":
    sys.exit(main())
