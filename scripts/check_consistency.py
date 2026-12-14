#!/usr/bin/env python3
"""组合依赖图的可执行断言（契约 contracts/composition-graph.yaml）。

判三个码族，方向对称：
  MISSING_REQUIRED_CHILD —— 整机在方案里、必配子件组却没凑够（正方向）
  ORPHAN_PSU / ORPHAN_BOARD / ORPHAN_ENGINE / ORPHAN_COMPONENT
                         —— 子件在方案里、它的候选整机一个都不在（反方向，按 part_kind 分型）
  PSU_MIXED_MODEL / ENGINE_MIXED_MODEL —— 同组内混不同型号

一个关键区别：**能不能拦由证据等级定，不是由码定**（与 D-229 同一原则）。
  - 边证据全为 E1 → severity=block
  - 有任一条 E2/E1-s/E3 → severity=flag（历史数据里的 E1s 读取时归一）
否则就是拿报价单简述（E2，D-010 只算线索）去阻断出单，撞 R-11。

为什么单独写一个而不塞进 check_gate_override.py：
  这是契约断言，不是门禁编排。要能独立跑、独立 self-test、被 .local 真实数据驱动。

本脚本不是生产实现（D-101）：生产的自洽校验器在 core/consistency 一次。

用法：
  python3 scripts/check_consistency.py --self-test
  python3 scripts/check_consistency.py --edges <csv> --solution <csv>
  python3 scripts/check_consistency.py --edges <csv> --audit-ledger <ledger.csv>
  python3 scripts/check_consistency.py --edges <csv> --enumerate-chassis [--chassis-summary <csv>]

退出码：0 = 无 block 级违反 / 自测通过；1 = 有 block 级违反（或 --fail-on-flag 时有 flag）；
        2 = 契约或数据不可用（含边表结构非法 EDGE_TABLE_INVALID）。
"""
from __future__ import annotations

import sys as _sys
_sys.path.insert(0, str(__import__('pathlib').Path(__file__).resolve().parent))
from model_tokens import adapts_to  # noqa: E402

import argparse
import csv
import re
import json
import subprocess
import sys
import tempfile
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

EDGE_FIELDS = ("parent_sku", "child_sku", "relation", "part_kind", "req_group",
               "qty_min", "qty_max", "required", "evidence_ref", "evidence_grade")

E1_ONLY = {"E1"}

GRADES = ("E1", "E1-s", "E2", "E3")

# 历史数据别名：`.local/composition-edges.csv` 与早期生成器写的是 `E1s`（无连字符）。
# 对外唯一写法是 `E1-s`（D-404），读取时归一，写出一律带连字符。
GRADE_ALIASES = {"E1s": "E1-s"}


def canon_grade(raw: str) -> str:
    g = (raw or "").strip()
    return GRADE_ALIASES.get(g, g)

# 子件种类（V8-7②：孤儿码按它分型）。必须是显式边字段，不从 relation 反推：
# requires 是通用关系，电源 / 板卡 / 引擎都走它（当前真实 15 条 requires 全是电源，
# 那是数据现状，不是关系语义）；给其它关系补隐式默认，会在加进第一条异类边时静默错标。
PART_KINDS = ("psu", "board", "engine", "module", "license", "other")
PART_KIND_CODES = {
    "psu": "ORPHAN_PSU",
    "board": "ORPHAN_BOARD",
    "engine": "ORPHAN_ENGINE",
    "module": "ORPHAN_COMPONENT",
    "license": "ORPHAN_COMPONENT",
    "other": "ORPHAN_COMPONENT",
}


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
                raise ValueError(f"{path}:{i} 缺列 {miss}（part_kind 须显式声明，不做隐式兜底）")
            rows.append({
                "parent_sku": r["parent_sku"].strip(),
                "child_sku": r["child_sku"].strip(),
                "relation": r["relation"].strip(),
                "part_kind": (r["part_kind"] or "").strip().lower(),
                "req_group": (r["req_group"] or "").strip(),
                "qty_min": int(r["qty_min"] or 1),
                "qty_max": int(r["qty_max"]) if (r["qty_max"] or "").strip() else None,
                "required": str(r["required"]).strip().lower() in ("1", "true", "yes"),
                "evidence_ref": r["evidence_ref"].strip(),
                "evidence_grade": canon_grade(r["evidence_grade"]),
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


# ---------------------------------------------------------------- 边表结构校验

def validate_edges(edges: list[dict], declared: set[str],
                   directions: dict[str, str] | None = None) -> list[str]:
    """边表自身的结构校验（契约 edge_integrity.rules）。

    返回人类可读的缺陷清单；空列表才表示边表可用。
    为什么单列一层：判定逻辑对、喂进去的边是错的，结论一样不能用——而这层缺陷
    不会让任何一条方案判定变红（少一条边，方案照样"通过"），只能显式查。
    """
    dirs = directions or DEFAULT_DIRECTION
    bad: list[str] = []
    seen: dict[tuple, int] = {}
    group_need: dict[tuple, int] = {}

    for idx, e in enumerate(edges, start=2):
        where = f"第 {idx} 行 {e['parent_sku']}--{e['relation']}--{e['child_sku']}"
        if e["relation"] not in declared:
            bad.append(f"{where}: relation 未在契约声明")
        if e["part_kind"] not in PART_KINDS:
            bad.append(f"{where}: part_kind={e['part_kind']!r} 不在枚举 {list(PART_KINDS)}")
        if e["evidence_grade"] not in GRADES:
            bad.append(f"{where}: evidence_grade={e['evidence_grade']!r} 非法")
        if e["evidence_grade"] == "E1" and not e["evidence_ref"].strip():
            bad.append(f"{where}: E1 但 evidence_ref 为空（无出处的 E1 不成立，R-13）")

        key = (e["parent_sku"], e["child_sku"], e["relation"])
        if key in seen:
            bad.append(f"{where}: 与第 {seen[key]} 行重复（同 (parent, child, relation)）")
        else:
            seen[key] = idx

        if e["qty_min"] < 0:
            bad.append(f"{where}: qty_min={e['qty_min']} < 0")
        if e["qty_max"] is not None and e["qty_max"] < e["qty_min"]:
            bad.append(f"{where}: qty_max={e['qty_max']} < qty_min={e['qty_min']}")

        if e["req_group"]:
            gk = (e["parent_sku"], e["relation"], e["req_group"])
            if gk in group_need and group_need[gk] != e["qty_min"]:
                bad.append(f"{where}: 同组 qty_min 不一致（已见 {group_need[gk]}，本行 {e['qty_min']}）")
            group_need.setdefault(gk, e["qty_min"])

    # 同一 part 的 part_kind 必须一致——不一致说明边建错了，不是"种类不明"
    kinds_by_part: dict[str, dict[str, list[str]]] = {}
    for e in edges:
        d = dirs.get(e["relation"])
        if d is None:
            continue
        part = e["child_sku"] if d == "parent_is_whole" else e["parent_sku"]
        kinds_by_part.setdefault(part, {}).setdefault(e["part_kind"], []).append(e["relation"])
    for part in sorted(kinds_by_part):
        ks = kinds_by_part[part]
        if len(ks) > 1:
            detail = {k: sorted(set(v)) for k, v in ks.items()}
            bad.append(f"{part}: 支撑边 part_kind 互相矛盾 {detail}")
    return bad


def _part_kind_code(kinds: set[str]) -> str:
    """一个 part 的码：种类唯一则按它分型；矛盾时退兜底码（缺陷已由 validate_edges 报）。"""
    if len(kinds) == 1:
        return PART_KIND_CODES.get(next(iter(kinds)), "ORPHAN_COMPONENT")
    return "ORPHAN_COMPONENT"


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


# ---------------------------------------------------------------- 组内混型

def check_mixed_model(edges: list[dict], solution: dict[str, int],
                      mix_policy: dict[str, str], codes: dict[str, str]) -> list[dict]:
    """同一 (parent, relation, req_group) 组内出现 ≥2 个不同型号 → 混型。

    V7-10：any-of 只管「够不够」，不管「型号一致」。7003 配 300W+460W 时 qty 满足
    1，any-of 判过，真机上两只不同额定电源并联是不允许的。
    """
    groups: dict[tuple, dict] = {}
    for e in edges:
        if mix_policy.get(e["relation"]) != "forbid":
            continue
        if not e["req_group"]:          # 空组没有 any-of 语义，也就没有「组内」可言
            continue
        key = (e["parent_sku"], e["relation"], e["req_group"])
        g = groups.setdefault(key, {"parent": e["parent_sku"], "relation": e["relation"],
                                    "group": e["req_group"] or e["child_sku"],
                                    "members": [], "grades": []})
        if e["child_sku"] not in g["members"]:
            g["members"].append(e["child_sku"])
        g["grades"].append(e["evidence_grade"])

    violations = []
    for key in sorted(groups):
        g = groups[key]
        if solution.get(g["parent"], 0) < 1:
            continue
        present = [m for m in g["members"] if solution.get(m, 0) >= 1]
        if len(present) < 2:
            continue
        violations.append({
            "code": codes.get(g["relation"], "PSU_MIXED_MODEL"),
            "severity": severity_of(g["grades"]),
            "parent": g["parent"],
            "relation": g["relation"],
            "group": g["group"],
            "models": sorted(present),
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
        g = parts.setdefault(part, {"candidates": [], "grades": [], "relations": [],
                                    "kinds": set()})
        if whole not in g["candidates"]:
            g["candidates"].append(whole)
        g["grades"].append(e["evidence_grade"])
        g["kinds"].add(e["part_kind"])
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
            "code": _part_kind_code(g["kinds"]),
            "severity": severity_of(g["grades"]),
            "part": part,
            "part_kind": sorted(g["kinds"]),
            "candidate_wholes": g["candidates"],
            "relations": g["relations"],
        })
    return violations


# ---------------------------------------------------------------- 真实数据审计

# 边关系 → 该边依据的参数名（证据行是按参数存的，拿错参数比对就是错归因）
EDGE_BASIS_PARAM = {
    "fits_chassis": "适配产品",
    "engine_for": "适配产品",
    "requires": "电源额定功率",
    # V15：power_for 的依据是注入器页面的「最大PoE供电功率＝60W【适配于 …】」。
    # 漏映射的后果不是「少查一项」，是这 3 条边永远报不可解析——检查器自己制造的红。
    "power_for": "最大PoE供电功率",
}


def detect_grade_split(edges: list[dict], evidence_jsonl: Path) -> list[dict]:
    """同一 SKU **同一参数**在参数层与边表里等级不一致 → 报，不自行择一。

    必须按参数联接。踩过的坑：evidence.jsonl 的板卡行只有 param=电源，
    拿它去比「适配产品」的边，会得出「31 条板卡边等级裂口」的假结论——
    那是把 A 参数的证据安到 B 参数上，不是裂口。找不到同参数记录 ≠ 裂口。
    """
    if not evidence_jsonl or not evidence_jsonl.is_file():
        return []
    param_grade: dict[tuple[str, str], set[str]] = {}
    with open(evidence_jsonl, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                r = json.loads(line)
            except json.JSONDecodeError:
                continue
            m = _norm_model(r.get("probe_model") or r.get("model") or "")
            pr, g = (r.get("param") or "").strip(), (r.get("evidence_grade") or "").strip()
            if m and pr and g:
                param_grade.setdefault((m, pr), set()).add(g)

    out: list[dict] = []
    for e in edges:
        param = EDGE_BASIS_PARAM.get(e["relation"])
        if not param:
            continue
        # 边的两端谁是「子件」随方向而变（fits_chassis 板卡在 parent 侧），
        # 所以取**在证据层有记录的那一端**，不按固定列取。
        cand = [_norm_model(e.get("child_sku")), _norm_model(e.get("parent_sku"))]
        sku = next((c for c in cand if (c, param) in param_grade), "")
        grades = param_grade.get((sku, param))
        if not grades or e["evidence_grade"] in grades:
            continue
        out.append({
            "code": "EVIDENCE_GRADE_SPLIT",
            "sku": sku, "param": param,
            "edge_grade": e["evidence_grade"], "param_grades": sorted(grades),
            "relation": e["relation"], "severity": "flag",
            "why": "同一参数在两层判了不同等级；等级决定阻断权，须先统一口径（D-117 决策，脚本不代择）",
        })
    return out


def detect_unresolved_evidence(edges: list[dict],
                               evidence_jsonl: Path | None = None) -> list[dict]:
    """E1 边的出处必须可定位。散文 ≠ 出处（R-13）。

    现状：64/64 条边的 evidence_ref 是中文散文（如「官网参数「模块功耗」行
    适配产品=MODEL-0533」），没有可解析指针。这意味着：
      - 机器无法复现该 E1，只能靠人重跑抓取；
      - 板卡边的依据参数「适配产品」在 evidence.jsonl 里**一条记录都没有**，
        所以「适配产品 判 E1」这个说法在证据层拿不出任何支撑。
    本检查只报 flag：修法是给边补可直接取值的引用（参数名 + 来源 URL 或台账行），
    不是把 E1 改小——等级改小只是把「查不出来」换成「不查了」。
    """
    have_param: set[tuple[str, str]] = set()
    if evidence_jsonl and evidence_jsonl.is_file():
        with open(evidence_jsonl, encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    r = json.loads(line)
                except json.JSONDecodeError:
                    continue
                m = _norm_model(r.get("probe_model") or r.get("model") or "")
                pr = (r.get("param") or "").strip()
                if m and pr:
                    have_param.add((m, pr))

    out: list[dict] = []
    for e in edges:
        if e["evidence_grade"] != "E1":
            continue
        ref = (e.get("evidence_ref") or "").strip()
        param = EDGE_BASIS_PARAM.get(e["relation"], "")
        cand = [_norm_model(e.get("child_sku")), _norm_model(e.get("parent_sku"))]
        sku = next((c for c in cand if (c, param) in have_param), cand[0])
        has_pointer = bool(re.search(r"https?://|\S+\.(?:csv|jsonl|json|xlsx)(?:[:#]\S+)?", ref))
        param_recorded = bool(param) and (sku, param) in have_param
        if has_pointer and param_recorded:
            continue
        out.append({
            "code": "EDGE_EVIDENCE_UNRESOLVED",
            "sku": sku, "relation": e["relation"], "param": param,
            "has_pointer": has_pointer, "param_recorded": param_recorded,
            "evidence_ref": ref[:80], "severity": "flag",
            "why": "E1 声称有出处，但引用不可机器解析 / 依据参数无证据记录 → 实质等于「已采集未验证」（R-13）",
        })
    return out


def _norm_model(m: str) -> str:
    t = (m or "").strip()
    return t[3:] if t.upper().startswith("MODEL-") else t


# V9-3：每种关系「哪一侧是子件」的可观察后果。
# 只靠 direction 字段自证是循环论证（表说自己对），所以用**外部权威**做锚：
#   - 整机侧必须出现在已登记机箱表（chassis-summary，来自官网规格，不是边表推导）；
#   - 子件侧的 part_kind 必须是该关系允许的种类。
# 方向建反时这两条必然至少断一条——这就是「行为孪生」，不是又一次文本比对。
RELATION_PART_KINDS = {
    "fits_chassis": {"board"},
    "engine_for": {"engine"},
    "requires": {"psu", "board", "engine", "module"},
    "power_for": {"psu"},
    "optical_module_for": {"module", "other"},
    "license_for": {"license"},
    "optional": {"psu", "board", "engine", "module", "license", "other"},
}


def build_role_map(roles_csv: Path | None,
                   chassis_summary: Path | None = None) -> dict[str, str]:
    """型号 → 角色。角色表是独立产物（不由边表推导），可作方向锚。

    chassis-summary 里的机箱在报价单里可能没有角色行，统一按 finished 补进。
    """
    roles: dict[str, str] = {}
    if roles_csv and roles_csv.is_file():
        with open(roles_csv, encoding="utf-8-sig", newline="") as f:
            for r in csv.DictReader(f):
                m = (r.get("产品型号") or "").strip()
                role = (r.get("建议角色") or "").strip()
                if m and role:
                    roles[_norm_model(m)] = role
    if chassis_summary and chassis_summary.is_file():
        with open(chassis_summary, encoding="utf-8-sig", newline="") as f:
            for r in csv.DictReader(f):
                name = (r.get("机箱") or "").strip()
                if name:
                    roles.setdefault(_norm_model(name), "finished")
    return roles


def check_direction_twin(edges: list[dict], dirs: dict[str, str],
                         roles: dict[str, str]) -> tuple[list[dict], list[dict]]:
    """返回 (违反, 无数据关系)。

    三态判定，别把不同原因报成同一个码（错归因最难查）：
      - 整机侧 role=finished                → 方向自洽
      - 整机侧 role=subassembly-*/accessory → 把子件当整机，方向建反（DIRECTION_TWIN_BROKEN）
      - 整机侧不在角色表里                  → 库外型号（EDGE_WHOLE_OUT_OF_QUOTE，D-102 单外产品非供货范围）
    子件侧再叠一条：part_kind 必须是该关系允许的种类。
    """
    if not roles:
        return [], []
    bad: list[dict] = []
    seen: set[str] = set()
    for e in edges:
        rel = e["relation"]
        d = dirs.get(rel)
        if not d:
            continue
        seen.add(rel)
        whole, part = ((e["parent_sku"], e["child_sku"]) if d == "parent_is_whole"
                       else (e["child_sku"], e["parent_sku"]))
        key = _norm_model(whole)
        role = roles.get(key)
        if role is None:
            bad.append({"code": "EDGE_WHOLE_OUT_OF_QUOTE", "relation": rel,
                        "whole": whole,
                        "detail": f"整机侧 {whole} 不在报价单角色表内（单外产品非供货范围，D-102）",
                        "edge": f"{e['parent_sku']} -> {e['child_sku']}"})
        elif role != "finished":
            bad.append({"code": "DIRECTION_TWIN_BROKEN", "relation": rel,
                        "whole": whole,
                        "detail": f"整机侧 {whole} 的角色是 {role}（子件），方向建反或关系用错",
                        "edge": f"{e['parent_sku']} -> {e['child_sku']}"})
        allowed = RELATION_PART_KINDS.get(rel)
        if allowed and e.get("part_kind") and e["part_kind"] not in allowed:
            bad.append({"code": "DIRECTION_TWIN_BROKEN", "relation": rel,
                        "whole": whole,
                        "detail": f"子件侧 {part} 的 part_kind={e['part_kind']} 不属于 {rel} 允许的 {sorted(allowed)}",
                        "edge": f"{e['parent_sku']} -> {e['child_sku']}"})
    no_data = [{"code": "NO_TWIN_DATA", "relation": r,
                "detail": "该关系无真实边，方向无行为孪生可验（不是通过，是没验）"}
               for r in RELATION_PART_KINDS if r not in seen]
    return bad, no_data


def compat_coverage(edges: list[dict]) -> dict[str, dict]:
    """把「结构验过」与「兼容已验」分成两层。

    V10-1（T12 第 10 轮）指出的措辞问题：E1s 边的含义只是「报价单描述把这两个东西写在
    一起」，它支撑**结构角色**（谁父谁子、part_kind 是否匹配），**不支撑兼容**
    （这块卡真能插进这台机箱）。把两者合并报成「方向孪生违反 0」，读的人会当成
    「配件适配 0 错误」——两张不同的成绩单。
    所以关系级状态分三档：
      source_asserted 有 ≥1 条 E1/E0 边（出处是官网「适配产品」这类**厂商自述**）
      no_compat_data  只有 E1s / 其它（结构可验，兼容无出处）
      no_data         没有边

    V11-3 收尾：原档名 `verified` 已改 `source_asserted`。T12 第 11 轮指出 `verified`
    对纯 E1 散文边会读成「第二来源也验过了」，建议改 `structure_verified`；但 E1 支撑的
    既不是「结构验过」（那是 direction_twin 的活），也不是「双源已验」（E0 才要求 ≥2 独立来源），
    而是「厂商在某一处写了这两个东西能配」——单源声称。所以取 `source_asserted`：
    它说的是**出处性质**，不暗示验证强度（D-105：单源一律不判 E0）。
    """
    out: dict[str, dict] = {}
    for e in edges:
        r = e["relation"]
        d = out.setdefault(r, {"total": 0, "E1": 0, "E1-s": 0, "other": 0})
        d["total"] += 1
        g = canon_grade(e.get("evidence_grade") or "")
        if g in ("E0", "E1"):
            d["E1"] += 1
        elif g == "E1-s":
            # round 492（review 490 P2-490-1）：这里原来写 `g == "E1s"`，而装载层（第 129 行）
            # 已把别名归一成 `E1-s` —— 于是每一条 E1-s 边都落进 other，同一份报告既打
            # 「E1s 边 48 条」又打「[requires] E1 14 / E1s 0」。判据必须认归一后的写法。
            d["E1-s"] += 1
        else:
            d["other"] += 1
    for d in out.values():
        if d["E1"] and (d["E1-s"] or d["other"]):
            d["compat_data"] = "partial_compat_data"   # 一半有出处、一半没有，不能只报 source_asserted
        elif d["E1"]:
            d["compat_data"] = "source_asserted"
        elif d["total"]:
            d["compat_data"] = "no_compat_data"
        else:
            d["compat_data"] = "no_data"
    return out


def audit_ledger(edges: list[dict], ledger_path: Path,
                 disposition_path: Path | None = None) -> list[dict]:
    """每个「可阻断的机箱电源」都必须在边表里有 requires 边。

    V7-9：台账（psu-rating-ledger.csv）只记额定值与等级，**没有 host_model 列**；
    旧实现读这一列得到空列表，missing 恒空 → 审计永远「无违反」。父子对实际记在
    psu-disposition.csv。找不到映射的行不许静默跳过，要报 LEDGER_HOST_UNMAPPED。
    """
    have = {(e["parent_sku"], e["child_sku"]) for e in edges if e["relation"] == "requires"}

    hosts_by_model: dict[str, list[str]] = {}
    known_models: set[str] = set()
    if disposition_path and disposition_path.is_file():
        with open(disposition_path, encoding="utf-8-sig", newline="") as f:
            for r in csv.DictReader(f):
                model = (r.get("model") or "").strip()
                host = (r.get("host_model") or "").strip()
                cls = (r.get("class") or "").strip()
                in_quote = str(r.get("host_in_quote", "")).strip().lower()
                if not model:
                    continue
                known_models.add(model)
                # 只对「机箱电源」且机箱在报价单内的型号要求 requires 边
                if host and cls.startswith("chassis_psu") and in_quote in ("yes", "1", "true"):
                    # 一个电源可适配多台机箱，去向表用 ; 分隔（MODEL-0264 适配 7003 / 8003）
                    for h in re.split(r"[;；,、]", host):
                        h = h.strip()
                        if not h:
                            continue
                        hosts_by_model.setdefault(model, [])
                        if h not in hosts_by_model[model]:
                            hosts_by_model[model].append(h)

    gaps = []
    with open(ledger_path, encoding="utf-8-sig", newline="") as f:
        reader = csv.DictReader(f)
        cols = set(reader.fieldnames or [])
        # V9-2：结构完整性（必须有没有 requires 边）与阻断权（能不能拦）是两回事。
        # 旧实现拿 blocking_allowed 兼当两者，于是「这条边该不该存在」被证据等级绑架——
        # 派生值一降权，9 条本该有的边就跟着从审计里消失了。必须拆成两列。
        if "edge_required" not in cols:
            raise ValueError(
                f"{ledger_path}: 缺 edge_required 列——不得用 blocking_allowed 代替"
                "「是否有 requires 边」（V9-2：结构与阻断权必须分开）")
        for r in reader:
            child = (r.get("model") or "").strip()
            kind = (r.get("value_kind") or "").strip().lower()
            allow = str(r.get("blocking_allowed", "")).strip().lower() in ("1", "true", "yes")
            need_edge = str(r.get("edge_required", "")).strip().lower() in ("1", "true", "yes")

            # 口径与阻断权必须一致：派生值不得单独硬阻断，直读值不得被无故降权
            if kind not in ("direct", "derived"):
                gaps.append({"host": "", "psu": child, "code": "LEDGER_AUTHORITY_MISMATCH",
                             "note": f"value_kind={kind!r} 非法（须 direct / derived）"})
            elif kind == "derived" and allow:
                gaps.append({"host": "", "psu": child, "code": "LEDGER_AUTHORITY_MISMATCH",
                             "note": "派生值标了 blocking_allowed=true（V9-2 禁止）"})
            elif kind == "direct" and not allow:
                gaps.append({"host": "", "psu": child, "code": "LEDGER_AUTHORITY_MISMATCH",
                             "note": "直读值被降权且未说明依据"})

            if not need_edge:
                continue
            # 兼容：台账若自行补了 host_model 列，优先用它
            hosts = [h.strip() for h in (r.get("host_model") or "").replace("；", ";").split(";") if h.strip()]
            if not hosts:
                hosts = hosts_by_model.get(child, [])
            if not hosts:
                # 台账里有、去向表里也有这个型号，但它的机箱都不在报价单内（如 MODEL-0270）→
                # 本来就不该有边，不算缺口；只有「去向表里根本没这个型号」才是缺口。
                if child in known_models:
                    continue
                gaps.append({"host": "", "psu": child, "code": "LEDGER_HOST_UNMAPPED",
                             "note": "台账要求 requires 边，但去向表里没这个型号，机箱映射不明"})
                continue
            for h in hosts:
                if (h, child) not in have:
                    gaps.append({"host": h, "psu": child,
                                 "code": "MISSING_COMPOSITION_EDGE"})
    return gaps


# ---------------------------------------------------------------- 真实边表完整性

def detect_unconfirmed_chassis(edges: list[dict], directions: dict[str, str],
                              modular: set[str] | None,
                              known_non_chassis: set[str] | None = None) -> list[dict]:
    """V10-4：把「没被确认为模块化机箱、却带着电源子件」的整机报出来。

    洞在哪：`enumerate_chassis` 的 modular 豁免让非机箱整机不被要求造电源边。
    但如果一台**真机箱**漏登记 summary、又没有 fits_chassis/engine_for 入边，
    它就会掉进豁免里——电源覆盖、槽位、可构造性三项全部不查，而输出上跟
    「查过了没事」长得一模一样。这是 V14-1 修完以后剩下的反向缺口。

    判据取「有 part_kind=psu 的 requires 边」：固定端口整机（MODEL-0244、MODEL-0223）
    也长这样，机检分不出来，所以只 **flag 不 block**、要求人工核销，
    而不是硬猜成机箱去要求板卡边（那正是 V14-1 犯过的错）。
    """
    if modular is None:
        return []
    wholes: dict[str, list[dict]] = {}
    for e in edges:
        d = directions.get(e["relation"])
        if not d:
            continue
        w = e["parent_sku"] if d == "parent_is_whole" else e["child_sku"]
        wholes.setdefault(w, []).append(e)
    out: list[dict] = []
    known = known_non_chassis or set()
    for w, rows in sorted(wholes.items()):
        if w in modular or w in known:      # 已登记机箱 或 已确认的非机箱整机
            continue
        if not any(e["part_kind"] == "psu" and e["relation"] == "requires" for e in rows):
            continue
        out.append({"code": "CHASSIS_UNCONFIRMED", "chassis": w,
                    "detail": "无板卡/引擎入边且未登记 summary：未确认为模块化机箱，"
                              "电源覆盖与槽位未查（flag，需人工核销）"})
    return out


def enumerate_chassis(edges: list[dict], directions: dict[str, str] | None = None,
                      chassis_summary: Path | None = None,
                      mix_policy: dict[str, str] | None = None,
                      mix_codes: dict[str, str] | None = None,
                      modular: set[str] | None = None) -> list[dict]:
    """对真实边表做三条完整性断言（契约 edge_integrity.chassis_coverage / composability）。

    1. 电源边覆盖：每个候选整机都必须有 ≥1 条 part_kind=psu 的 requires 边。
       **required 不限**——标配电源的机型（如 Z5100-S 手册「标配1个」）本来就是
       required=0：它出厂带一只，方案不必另配，但这条边仍必须存在，否则
       ①额定值无从查得（供电闸门只能报 POWER_UNKNOWN）②「出厂到底带不带电源」
       这件事在数据里没有任何落脚点。B 类缺陷（出厂不含电源的机型）的根因是
       机箱漏登记电源边——少了边的机箱判定链一样跑得通，只是判得错，只能显式查。
       已知残留洞（见契约 open_items）：把「漏登」写成 required=0 可以在本断言下混过去。
       机检分不出「标配」与「漏登」，两者在表里长得一样。
       **2026-12-03 修（V14-1）**：这条断言先前对「边表里出现的所有整机」一视同仁，
       于是 AP / 网关也被要求有电源 requires 边——它们根本没有电源模块。
       现在传入 `modular` 时只对**模块化机箱**查（有 fits_chassis/engine_for 入边，
       或在 chassis-summary 登记）；不传则保持旧行为（自测用）。
       「整机」不等于「组合型机箱」，这个等号写错会要求给 AP 造一条假电源边。
    2. 机箱登记覆盖：chassis-summary 里登记的机箱必须出现在边表里
       （全 0 条边的机箱在 1 里查不出来，它根本不在整机集合内）。
    3. 最小完整配置可构造：每台整机都要能拼出一套无 block 违反的配置。
       比"边表不报错"强：一条错的 qty_min、一个漏登记的必配组，会让某台机箱
       在真实数据下永远配不齐，而单看边表毫无异常。

    局限（诚实写法）：只展开一层，不递归构造"子件本身还是整机"的嵌套。
    当前真实边表没有这种嵌套；出现时本断言会给出不可构造，不会静默放过。
    """
    dirs = directions or DEFAULT_DIRECTION
    mix = mix_policy or {}
    mcodes = mix_codes or {}

    wholes: dict[str, list[dict]] = {}
    for e in edges:
        d = dirs.get(e["relation"])
        if d is None:
            continue
        whole = e["parent_sku"] if d == "parent_is_whole" else e["child_sku"]
        wholes.setdefault(whole, []).append(e)

    out: list[dict] = []

    for chassis in sorted(wholes):
        rows = wholes[chassis]
        has_psu = any(e["part_kind"] == "psu" and e["relation"] == "requires" for e in rows)
        need_psu = modular is None or chassis in modular
        if need_psu and not has_psu:
            out.append({"rule": "chassis_coverage", "chassis": chassis,
                        "code": "EDGE_TABLE_INVALID",
                        "detail": "没有任何 part_kind=psu 的 requires 边（额定值无从查得）"})

        groups: dict[tuple, dict] = {}
        for e in rows:
            if e["relation"] not in APPLIES_TO or not e["required"]:
                continue
            gk = (e["relation"], e["req_group"] or e["child_sku"])
            g = groups.setdefault(gk, {"need": 0, "members": []})
            g["need"] = max(g["need"], e["qty_min"])
            if e["child_sku"] not in g["members"]:
                g["members"].append(e["child_sku"])
        sol: dict[str, int] = {chassis: 1}
        for gk in sorted(groups):
            g = groups[gk]
            if not g["members"]:
                continue
            sol[g["members"][0]] = sol.get(g["members"][0], 0) + g["need"]

        blocks = [v for v in (check_missing_required_child(edges, sol)
                              + check_orphan_component(edges, sol, dirs)
                              + check_mixed_model(edges, sol, mix, mcodes))
                  if v["severity"] == "block"]
        if blocks:
            b = blocks[0]
            out.append({"rule": "composability", "chassis": chassis,
                        "code": "EDGE_TABLE_INVALID",
                        "detail": f"最小完整配置仍 block：{b['code']} {b.get('part') or b.get('parent')}"})

    if chassis_summary and chassis_summary.is_file():
        with open(chassis_summary, encoding="utf-8-sig", newline="") as f:
            for r in csv.DictReader(f):
                name = (r.get("机箱") or r.get("chassis") or "").strip()
                if name and name not in wholes:
                    out.append({"rule": "chassis_coverage", "chassis": name,
                                "code": "EDGE_TABLE_INVALID",
                                "detail": "已登记机箱在边表里一条边都没有"})
    return out


# ---------------------------------------------------------------- self-test

def _mk(parent, child, relation="requires", req_group="", qty_min=1, required=True, grade="E1",
        part_kind="psu"):
    return {"parent_sku": parent, "child_sku": child, "relation": relation,
            "part_kind": part_kind,
            "req_group": req_group, "qty_min": qty_min, "qty_max": None,
            "required": required, "evidence_ref": "selftest", "evidence_grade": grade}


def self_test(contract_path: Path | None = None) -> int:
    """contract_path 可指向一份**故意改坏**的契约副本，用来证明本自测真的会红。

    V7-13 第 3 条：门禁只看退出码时，一个恒 return 0 的自测也会 PASS。
    门禁现在反过来用：拿改坏的契约跑本自测，**期望它红**；红了才说明它有余量。
    """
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

    e8 = [_mk("CH-A", "ENG", relation="engine_for", qty_min=2, part_kind="engine")]
    cases.append(("T8 数量不足", "missing", e8, {"CH-A": 1, "ENG": 1}, 1, "block"))

    e9 = [_mk("CH-A", "PSU-150"), _mk("CH-B", "PSU-180")]
    cases.append(("T9 多父件全报", "missing", e9, {"CH-A": 1, "CH-B": 1}, 2, "block"))

    e10 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", part_kind="board")]
    cases.append(("T10 反向关系不进正方向", "missing", e10, {"CH-A": 1}, 0, None))
    cases.append(("T11 空方案", "missing", e, {}, 0, None))

    # ---- ORPHAN_COMPONENT 反方向
    o1 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", grade="E2", part_kind="board")]
    cases.append(("T13 板卡在、机箱不在（E2→flag）", "orphan", o1, {"BOARD-01": 1}, 1, "flag"))
    cases.append(("T14 板卡与机箱都在", "orphan", o1, {"BOARD-01": 1, "CH-A": 1}, 0, None))

    o2 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", grade="E2", part_kind="board"),
          _mk("BOARD-01", "CH-B", relation="fits_chassis", grade="E2", part_kind="board")]
    cases.append(("T15 两个候选整机其一在", "orphan", o2, {"BOARD-01": 1, "CH-B": 1}, 0, None))
    cases.append(("T16 同一 part 多候选只报一条", "orphan", o2, {"BOARD-01": 1}, 1, "flag"))

    o3 = [_mk("CH-A", "PSU-150", grade="E1")]
    cases.append(("T17 电源单独出现（E1→block）", "orphan", o3, {"PSU-150": 1}, 1, "block"))
    cases.append(("T18 part 不在方案", "orphan", o3, {"CH-A": 1}, 0, None))

    o4 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", grade="E1", part_kind="board")]
    cases.append(("T19 全 E1 边→block", "orphan", o4, {"BOARD-01": 1}, 1, "block"))

    # required=false 不得让 orphan 失效（T20）
    o5 = [_mk("BOARD-01", "CH-A", relation="fits_chassis", required=False, grade="E2", part_kind="board")]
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

    # ---- 组内混型（V7-10）
    MIX = {"requires": "forbid", "engine_for": "forbid", "fits_chassis": "allow"}
    CODES = {"requires": "PSU_MIXED_MODEL", "engine_for": "ENGINE_MIXED_MODEL"}
    m1 = [_mk("CH-A", "PSU-300", req_group="g1"), _mk("CH-A", "PSU-460", req_group="g1")]
    cases2 = [
        ("T22 组内两只不同型号 → 混型", m1, {"CH-A": 1, "PSU-300": 1, "PSU-460": 1}, 1, "PSU_MIXED_MODEL"),
        ("T23 组内同型号×2（同型冗余）→ 不报", m1, {"CH-A": 1, "PSU-300": 2}, 0, None),
        ("T24 fits_chassis 混不同板卡 → 不报", [_mk("B1", "CH-A", relation="fits_chassis", part_kind="board"),
                                                 _mk("B2", "CH-A", relation="fits_chassis", part_kind="board")],
         {"CH-A": 1, "B1": 1, "B2": 1}, 0, None),
        ("T25 混型但 parent 不在方案 → 不报", m1, {"PSU-300": 1, "PSU-460": 1}, 0, None),
        ("T26 engine_for 混型 → ENGINE_MIXED_MODEL",
         [_mk("CH-A", "ENG-1", relation="engine_for", req_group="engine", part_kind="engine"),
          _mk("CH-A", "ENG-2", relation="engine_for", req_group="engine", part_kind="engine")],
         {"CH-A": 1, "ENG-1": 1, "ENG-2": 1}, 1, "ENGINE_MIXED_MODEL"),
    ]
    for name, edges, sol, expect_n, expect_code in cases2:
        got = check_mixed_model(edges, sol, MIX, CODES)
        ok = len(got) == expect_n and (not got or got[0]["code"] == expect_code)
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 {expect_n} 条/{expect_code}，实得 {len(got)} 条/"
              f"{got[0]['code'] if got else '-'}")
        if not ok:
            failed += 1
            for v in got:
                print(f"         → {v}")
    cases += [("", True)] * len(cases2)   # 已自行计分，只为对齐总数

    # ---- 孤儿分型（V8-7②）：码必须随 part_kind 变，不得一律兜底
    kind_cases = [
        ("T30 psu 孤儿 → ORPHAN_PSU",
         [_mk("CH-A", "PSU-150", part_kind="psu")], {"PSU-150": 1}, "ORPHAN_PSU"),
        ("T31 board 孤儿 → ORPHAN_BOARD",
         [_mk("BOARD-01", "CH-A", relation="fits_chassis", part_kind="board")],
         {"BOARD-01": 1}, "ORPHAN_BOARD"),
        ("T32 engine 孤儿 → ORPHAN_ENGINE",
         [_mk("CH-A", "ENG-1", relation="engine_for", part_kind="engine")],
         {"ENG-1": 1}, "ORPHAN_ENGINE"),
        ("T33 module 孤儿 → 兜底 ORPHAN_COMPONENT",
         [_mk("SFP-1", "SW-A", relation="optical_module_for", part_kind="module")],
         {"SFP-1": 1}, "ORPHAN_COMPONENT"),
        ("T34 part_kind 自相矛盾 → 兜底码（缺陷另由结构校验报）",
         [_mk("CH-A", "X-1", part_kind="psu"), _mk("CH-B", "X-1", part_kind="board")],
         {"X-1": 1}, "ORPHAN_COMPONENT"),
    ]
    for name, edges, sol, code in kind_cases:
        got = check_orphan_component(edges, sol)
        ok = len(got) == 1 and got[0]["code"] == code
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 1 条/{code}，实得 {len(got)} 条/"
              f"{got[0]['code'] if got else '-'}")
        if not ok:
            failed += 1
    cases += [("", True)] * len(kind_cases)

    # ---- 边表结构校验（V8-7②）：这层缺陷不会让任何方案判定变红，只能显式查
    DECL = {"requires", "engine_for", "power_for", "fits_chassis",
            "optical_module_for", "license_for", "optional"}
    struct_cases = [
        ("T35 合法边表 → 无缺陷", [_mk("CH-A", "PSU-150")], 0),
        ("T36 relation 未声明", [dict(_mk("CH-A", "P-1"), relation="requires_x")], 1),
        ("T37 part_kind 非法", [dict(_mk("CH-A", "P-1"), part_kind="cpu")], 1),
        ("T38 evidence_grade 非法", [dict(_mk("CH-A", "P-1"), evidence_grade="E9")], 1),  # grade-literal-ok：断言非法值被拒
        ("T39 同 (parent,child,relation) 重复",
         [_mk("CH-A", "PSU-150"), _mk("CH-A", "PSU-150")], 1),
        ("T40 qty_max < qty_min",
         [dict(_mk("CH-A", "P-1", qty_min=2), qty_max=1)], 1),
        ("T41 同组 qty_min 互相矛盾",
         [_mk("CH-A", "P-1", req_group="g1", qty_min=1),
          _mk("CH-A", "P-2", req_group="g1", qty_min=2)], 1),
        ("T42 同一 part 的 part_kind 矛盾",
         [_mk("CH-A", "X-1", part_kind="psu"), _mk("CH-B", "X-1", part_kind="board")], 1),
        ("T43 E1 但 evidence_ref 为空",
         [dict(_mk("CH-A", "P-1"), evidence_ref="  ")], 1),
    ]
    for name, edges, want_n in struct_cases:
        got = validate_edges(edges, DECL)
        ok = len(got) == want_n
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 {want_n} 条缺陷，实得 {len(got)} 条")
        if not ok:
            failed += 1
            for g in got:
                print(f"         → {g}")
    cases += [("", True)] * len(struct_cases)

    # ---- 全机箱可构造性（V8-7②：真实边完整性入口）
    MIX2 = {"requires": "forbid", "engine_for": "forbid", "fits_chassis": "allow"}
    enum_ok = [_mk("CH-A", "PSU-300", req_group="g1"),
               _mk("CH-A", "PSU-460", req_group="g1"),
               _mk("CH-A", "ENG-1", relation="engine_for", part_kind="engine"),
               _mk("BOARD-1", "CH-A", relation="fits_chassis", required=False, part_kind="board")]
    enum_cases = [
        ("T44 两档电源 + 引擎的机箱 → 可构造", enum_ok, 0, None, None),
        ("T45 缺 part_kind=psu 的 requires 边 → 报",
         [e for e in enum_ok if e["part_kind"] != "psu"], 1, "chassis_coverage", "CH-A"),
        # 嵌套边会让 ENG-1 也变成一个「有必配子件的整机」，所以这条既报 CH-A 配不齐、
        # 又报 ENG-1 自己配不齐——正是「只展开一层」的已知局限在数据里现形。宁可报不可漏。
        ("T46 嵌套必配未展开 → 报不可构造（宁可报不可漏）",
         enum_ok + [_mk("ENG-1", "PSU-9")], None, "composability", "CH-A"),
    ]
    for name, edges, want_n, want_rule, want_chassis in enum_cases:
        got = enumerate_chassis(edges, mix_policy=MIX2, mix_codes={})
        if want_n is None:
            ok = bool(got) and any(g["rule"] == want_rule and g["chassis"] == want_chassis
                                   for g in got)
        else:
            ok = len(got) == want_n and (not got or got[0]["rule"] == want_rule)
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 {want_n if want_n is not None else '>=1'} 条/"
              f"{want_rule}，实得 {len(got)} 条/{got[0]['rule'] if got else '-'}")
        if not ok:
            failed += 1
            for g in got:
                print(f"         → {g}")
    cases += [("", True)] * len(enum_cases)

    # V14-1：电源覆盖只对模块化机箱查。AP 型整机（只有 optional 入边）不得被要求有电源边，
    # 但同一批数据一旦把它列进 modular，就必须照报——否则豁免会变成「永远不报」的挡箭牌。
    ap_like = [_mk("AP-1", "COVER-1", relation="optional", required=False, part_kind="other")]
    for name, mod, want in [("T48 AP 型整机不在 modular → 电源覆盖豁免", {"CH-A"}, 0),
                            ("T49 同一数据被列进 modular → 照报", {"CH-A", "AP-1"}, 1)]:
        got = enumerate_chassis(ap_like, mix_policy=MIX2, mix_codes={}, modular=mod)
        hit = [g for g in got if g["rule"] == "chassis_coverage" and g["chassis"] == "AP-1"]
        ok = len(hit) == want
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 {want} 条，实得 {len(hit)} 条")
        if not ok:
            failed += 1
    cases += [("", True), ("", True)]

    # chassis-summary 登记了、边表里一条边都没有的机箱必须报（0 条边查不出别的）
    with tempfile.TemporaryDirectory() as td:
        csp = Path(td) / "chassis.csv"
        csp.write_text("机箱,整机最大功耗W\nCH-A,40\nCH-GHOST,55\n", encoding="utf-8")
        got = enumerate_chassis(enum_ok, mix_policy=MIX2, mix_codes={}, chassis_summary=csp)
        ok = any(g["chassis"] == "CH-GHOST" and g["rule"] == "chassis_coverage" for g in got)
        print(f"  {'PASS' if ok else 'FAIL'}  T47 已登记机箱不在边表 → 报，实得 {got}")
        if not ok:
            failed += 1
        cases += [("", True)]

    # ---- 台账审计（V7-9）：父子对取自去向表，不得恒空
    with tempfile.TemporaryDirectory() as td:
        tdp = Path(td)
        led = tdp / "ledger.csv"
        led.write_text("model,rating_w,grade,value_kind,blocking_allowed,edge_required\n"
                       "PSU-ONLY-LEDGER,300,E1,direct,true,true\n", encoding="utf-8")
        disp = tdp / "disp.csv"
        disp.write_text("model,class,host_model,host_in_quote\n"
                        "PSU-ONLY-LEDGER,chassis_psu_board,CH-Z,yes\n"
                       "PSU-OUT-OF-QUOTE,chassis_psu_out_of_quote,CH-OUT,no\n"
                        "PSU-NO-HOST,chassis_psu_board,,no\n", encoding="utf-8")
        gaps = audit_ledger([], led, disp)
        ok = any(g["code"] == "MISSING_COMPOSITION_EDGE" and g["host"] == "CH-Z" for g in gaps)
        print(f"  {'PASS' if ok else 'FAIL'}  T27 可阻断电源缺边 → 必须报 MISSING_COMPOSITION_EDGE，实得 {gaps}")
        if not ok:
            failed += 1
        cases += [("", True)]

        led2 = tdp / "ledger2.csv"
        led2.write_text("model,rating_w,grade,value_kind,blocking_allowed,edge_required\n"
                        "PSU-ABSENT-FRMODEL_0248,300,E1,direct,true,true\n", encoding="utf-8")
        gaps2 = audit_ledger([], led2, disp)
        ok2 = any(g["code"] == "LEDGER_HOST_UNMAPPED" for g in gaps2)
        print(f"  {'PASS' if ok2 else 'FAIL'}  T28 台账标可阻断但找不到机箱 → LEDGER_HOST_UNMAPPED，实得 {gaps2}")
        if not ok2:
            failed += 1
        cases += [("", True)]

        # 边表齐备时必须为空（不得乱报）
        ok3 = audit_ledger([_mk("CH-Z", "PSU-ONLY-LEDGER")], led, disp) == []
        print(f"  {'PASS' if ok3 else 'FAIL'}  T29 边表齐备 → 审计空")
        if not ok3:
            failed += 1
        cases += [("", True)]

        # ---- V9-2：口径与阻断权必须一致，且结构完整性不得被阻断权绑架
        def _auth(rows: str) -> list:
            p2 = tdp / "auth.csv"
            p2.write_text("model,rating_w,grade,value_kind,blocking_allowed,edge_required\n" + rows,
                          encoding="utf-8")
            return audit_ledger([], p2, disp)

        g_derived_block = _auth("PSU-D,300,E1,derived,true,false\n")
        g_direct_flag = _auth("PSU-D,300,E1,direct,false,false\n")
        g_bad_kind = _auth("PSU-D,300,E1,guessed,true,false\n")
        g_ok = _auth("PSU-D,300,E1,derived,false,false\n")
        for name, got, ok in (
            ("T48 派生值仍标可阻断 → 必须报",
             g_derived_block, any(x["code"] == "LEDGER_AUTHORITY_MISMATCH" for x in g_derived_block)),
            ("T49 直读值被降权 → 必须报",
             g_direct_flag, any(x["code"] == "LEDGER_AUTHORITY_MISMATCH" for x in g_direct_flag)),
            ("T50 value_kind 非法 → 必须报",
             g_bad_kind, any(x["code"] == "LEDGER_AUTHORITY_MISMATCH" for x in g_bad_kind)),
            ("T51 派生值已降权 → 不报", g_ok, g_ok == []),
        ):
            print(f"  {'PASS' if ok else 'FAIL'}  {name}，实得 {got}")
            if not ok:
                failed += 1
            cases += [("", True)]

        # 派生值降权后仍必须有 requires 边：结构完整性不能被阻断权带走（V9-2 的核心回归）
        p3 = tdp / "auth2.csv"
        p3.write_text("model,rating_w,grade,value_kind,blocking_allowed,edge_required\n"
                      "PSU-ONLY-LEDGER,300,E1,derived,false,true\n", encoding="utf-8")
        g6 = audit_ledger([], p3, disp)
        ok6 = any(x["code"] == "MISSING_COMPOSITION_EDGE" and x["host"] == "CH-Z" for x in g6)
        print(f"  {'PASS' if ok6 else 'FAIL'}  T52 派生值不可阻断但 edge_required=true → 仍须有边，实得 {g6}")
        if not ok6:
            failed += 1
        cases += [("", True)]

        # 缺 edge_required 列必须直接报错，不得回退成 blocking_allowed（那就把洞埋回去了）
        p4 = tdp / "auth3.csv"
        p4.write_text("model,rating_w,grade,blocking_allowed\nPSU-X,300,E1,true\n", encoding="utf-8")
        try:
            audit_ledger([], p4, disp)
            ok7 = False
        except ValueError:
            ok7 = True
        print(f"  {'PASS' if ok7 else 'FAIL'}  T53 台账缺 edge_required → 必须报错")
        if not ok7:
            failed += 1
        cases += [("", True)]

    # ---- 型号匹配口径（V9-5 前半）：整串相等，禁止子串包含
    # 子串口径会把 MODEL-0616 认成 MODEL-0615、MODEL-0254 认成 MODEL-0252——
    # 多算一块板卡就多算一份功耗，方案跟着错，且错处查不出来。
    match_cases = [
        ("T54 适配产品子串前缀碰撞不得命中（W7003X ≠ W7003）",
         "MODEL-0616", "MODEL-0615", False),
        ("T55 反向前缀碰撞同样不得命中（W7003 ≠ W7003X）",
         "MODEL-0615", "MODEL-0616", False),
        ("T56 电源型号后缀不得吞（MODEL-0254 ≠ MODEL-0252）",
         "MODEL-0566", "MODEL-0564", False),
        ("T57 多型号分隔（、与换行）须逐个整串命中",
         "MODEL-0533、MODEL-0540\nMODEL_0542", "MODEL-0542", True),
        ("T58 报价单省 MODEL- 前缀须命中（用户实测坑）",
         "MODEL-0226", "MODEL-0537", True),
        ("T59 不支持 / 空值不得命中", "不支持", "MODEL-0542", False),
    ]
    for name, raw, model, want in match_cases:
        got = adapts_to(raw, model)
        ok = got is want
        print(f"  {'PASS' if ok else 'FAIL'}  {name}：期望 {want}，实得 {got}")
        if not ok:
            failed += 1
        cases.append(("", True))

    # ---- V9-5 后半：等级裂口必须按**同参数**联接（错参数比对就是错归因）
    with tempfile.TemporaryDirectory() as td:
        ev = Path(td) / "ev.jsonl"
        ev.write_text(
            json.dumps({"model": "BOARD-X", "param": "电源", "evidence_grade": "E1-s"},
                       ensure_ascii=False) + "\n"
            + json.dumps({"model": "BOARD-Y", "param": "适配产品", "evidence_grade": "E1-s"},
                         ensure_ascii=False) + "\n"
            + json.dumps({"model": "PSU-Z", "param": "电源额定功率", "evidence_grade": "E1"},
                         ensure_ascii=False) + "\n",
            encoding="utf-8")
        e_board_same = [_mk("BOARD-Y", "CH-A", relation="fits_chassis", part_kind="board")]
        e_board_other = [_mk("BOARD-X", "CH-A", relation="fits_chassis", part_kind="board")]
        e_psu_ok = [_mk("CH-A", "PSU-Z", part_kind="psu")]

        got = detect_grade_split(e_board_same, ev)
        ok = len(got) == 1 and got[0]["param"] == "适配产品"
        print(f"  {'PASS' if ok else 'FAIL'}  T60 同参数边 E1 / 参数层 E1-s → 报裂口，实得 {len(got)} 条")
        if not ok:
            failed += 1
        cases.append(("", True))

        got = detect_grade_split(e_board_other, ev)
        ok = got == []
        print(f"  {'PASS' if ok else 'FAIL'}  T61 板卡只有「电源」记录、边依据「适配产品」→ 不得报（错归因陷阱），实得 {len(got)} 条")
        if not ok:
            failed += 1
        cases.append(("", True))

        got = detect_grade_split(e_psu_ok, ev)
        ok = got == []
        print(f"  {'PASS' if ok else 'FAIL'}  T62 同参数同等级 → 不报，实得 {len(got)} 条")
        if not ok:
            failed += 1
        cases.append(("", True))

        # 出处：散文 ref 无指针 → 报；带 URL 且参数有记录 → 不报
        e_prose = [_mk("BOARD-Y", "CH-A", relation="fits_chassis", part_kind="board")]
        e_pointer = [dict(_mk("BOARD-Y", "CH-A", relation="fits_chassis", part_kind="board"),
                          evidence_ref="https://example.invalid/spec?m=BOARD-Y 适配产品")]
        got_p = detect_unresolved_evidence(e_prose, ev)
        got_u = detect_unresolved_evidence(e_pointer, ev)
        ok = len(got_p) == 1 and got_u == []
        print(f"  {'PASS' if ok else 'FAIL'}  T63 散文 ref → 报出处不可解析；URL ref → 不报"
              f"（散文 {len(got_p)} / URL {len(got_u)}）")
        if not ok:
            failed += 1
        cases.append(("", True))


    # ---- V9-3 方向行为孪生：整机侧须是角色表 finished，翻转方向必须红
    ROLES = {"CH-A": "finished", "BOARD-1": "subassembly-board", "PSU-1": "subassembly-psu"}
    DIRS = {"fits_chassis": "parent_is_part", "requires": "parent_is_whole",
            "engine_for": "parent_is_whole", "power_for": "parent_is_whole",
            "optical_module_for": "parent_is_part", "license_for": "parent_is_part",
            "optional": "parent_is_whole"}
    twin_ok = [_mk("BOARD-1", "CH-A", relation="fits_chassis", part_kind="board"),
               _mk("CH-A", "PSU-1", part_kind="psu")]
    got, nodata = check_direction_twin(twin_ok, DIRS, ROLES)
    ok = got == []
    print(f"  {'PASS' if ok else 'FAIL'}  T64 方向正确 → 孪生不报（实得 {len(got)} 条）")
    if not ok:
        failed += 1
    cases.append(("", True))

    # 把 fits_chassis 方向翻成 parent_is_whole：板卡变成「整机」，角色不是 finished → 必报
    flipped = dict(DIRS)
    flipped["fits_chassis"] = "parent_is_whole"
    got, _ = check_direction_twin(twin_ok, flipped, ROLES)
    ok = any(g["code"] == "DIRECTION_TWIN_BROKEN" for g in got)
    print(f"  {'PASS' if ok else 'FAIL'}  T65 fits_chassis 方向翻反 → 必须报（实得 {len(got)} 条）")
    if not ok:
        failed += 1
    cases.append(("", True))

    if not ok:
        failed += 1
    cases.append(("", True))

    # 把 requires 翻成 parent_is_part：电源变成整机 → 角色 subassembly-psu → 必报
    flipped2 = dict(DIRS)
    flipped2["requires"] = "parent_is_part"
    got, _ = check_direction_twin(twin_ok, flipped2, ROLES)
    ok = any(g["code"] == "DIRECTION_TWIN_BROKEN" for g in got)
    print(f"  {'PASS' if ok else 'FAIL'}  T66 requires 方向翻反 → 必须报（实得 {len(got)} 条）")
    if not ok:
        failed += 1
    cases.append(("", True))

    # 库外整机：不在角色表 → 报 OUT_OF_QUOTE，且**不得**报成方向建反（错归因）
    ooq = [_mk("BOARD-9", "CH-GHOST", relation="fits_chassis", part_kind="board")]
    got, _ = check_direction_twin(ooq, DIRS, ROLES)
    ok = (len(got) == 1 and got[0]["code"] == "EDGE_WHOLE_OUT_OF_QUOTE")
    print(f"  {'PASS' if ok else 'FAIL'}  T67 库外整机 → OUT_OF_QUOTE 而非 DIRECTION_TWIN_BROKEN"
          f"（实得 {[g['code'] for g in got]}）")
    if not ok:
        failed += 1
    cases.append(("", True))

    # part_kind 与关系不符（把电源写成 fits_chassis 边）→ 必报
    mis = [_mk("PSU-1", "CH-A", relation="fits_chassis", part_kind="psu")]
    got, _ = check_direction_twin(mis, DIRS, ROLES)
    ok = any(g["code"] == "DIRECTION_TWIN_BROKEN" and "part_kind" in g["detail"] for g in got)
    print(f"  {'PASS' if ok else 'FAIL'}  T68 part_kind 与关系不符 → 必须报（实得 {len(got)} 条）")
    if not ok:
        failed += 1
    cases.append(("", True))

    # 常量守护 1：不参与关系不得混入 APPLIES_TO
    guard1 = not any(r in APPLIES_TO for r in MUST_NOT_APPLY)
    print(f"  {'PASS' if guard1 else 'FAIL'}  T12 不参与关系未混入 APPLIES_TO")
    if not guard1:
        failed += 1

    # 常量守护 2：内置方向表必须与契约一致（防止脚本与契约各写一份、悄悄漂移）
    try:
        contract = load_yaml(contract_path
                             or (REPO / "contracts" / "composition-graph.yaml"))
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
    # ---- V10-1 结构层 vs 兼容层必须分开
    # 关键：E1s 边不许因为「等级低」被结构检查跳过。建反方向仍须报。
    e1s_reversed = [dict(_mk("CH-A", "BOARD-1", relation="fits_chassis", part_kind="board"),
                         evidence_grade="E1s")]  # grade-literal-ok：验证历史数据别名归一后照样报
    got_r, _ = check_direction_twin(e1s_reversed, DIRS, ROLES)
    ok = any(g["code"] == "DIRECTION_TWIN_BROKEN" for g in got_r)
    print(f"  {'PASS' if ok else 'FAIL'}  T69 E1s 边方向建反 → 照样报（等级不影响结构检查）")
    if not ok:
        failed += 1
    cases.append(("", True))

    cov = compat_coverage([
        dict(_mk("BOARD-1", "CH-A", relation="fits_chassis", part_kind="board"), evidence_grade="E1"),
        dict(_mk("LIC-1", "CH-A", relation="license_for", part_kind="license"), evidence_grade="E1s"),  # grade-literal-ok
        dict(_mk("CH-A", "PSU-1", part_kind="psu"), evidence_grade="E1s"),  # grade-literal-ok
    ])
    cov_mixed = compat_coverage([
        dict(_mk("BOARD-1", "CH-A", relation="fits_chassis", part_kind="board"), evidence_grade="E1"),
        dict(_mk("BOARD-2", "CH-A", relation="fits_chassis", part_kind="board"), evidence_grade="E1s"),  # grade-literal-ok
    ])
    # round 492（review 490 P2-490-1）：对偶用例——真实管线里装载层归一后是 `E1-s`。
    # 原来只喂 `E1s` 这个「管线里不会出现」的写法，所以判据认错字也一直是绿的。
    cov_hyphen = compat_coverage([
        dict(_mk("CH-A", "PSU-1", part_kind="psu"), evidence_grade="E1-s"),
    ])
    ok = (cov["fits_chassis"]["compat_data"] == "source_asserted"
          and cov["license_for"]["compat_data"] == "no_compat_data"
          and cov["requires"]["compat_data"] == "no_compat_data"
          and cov["requires"]["E1-s"] == 1 and cov["requires"]["E1"] == 0
          # 混等级不许只报 source_asserted —— 那会把「一半没出处」藏进绿里
          and cov_mixed["fits_chassis"]["compat_data"] == "partial_compat_data"
          and cov_mixed["fits_chassis"]["E1-s"] == 1
          # 归一后的规范写法必须同样计入（喂 `E1-s` 与喂 `E1s` 结果一致）
          and cov_hyphen["requires"]["E1-s"] == 1
          and cov_hyphen["requires"]["other"] == 0)
    print(f"  {'PASS' if ok else 'FAIL'}  T70 兼容层三级：source_asserted / partial / no_compat_data（含 E1-s/E1s 对偶）")
    if not ok:
        failed += 1
    cases.append(("", True))

    # ---- V10-4 未确认机箱不得被静默豁免
    fake_ch = [_mk("FAKE-CH", "PSU-1", part_kind="psu")]
    u1 = detect_unconfirmed_chassis(fake_ch, DIRS, {"OTHER-CH"})
    u2 = detect_unconfirmed_chassis(fake_ch, DIRS, {"OTHER-CH", "FAKE-CH"})
    with_board = [dict(_mk("BOARD-1", "CH-B", relation="fits_chassis", part_kind="board"))]
    u3 = detect_unconfirmed_chassis(with_board, DIRS, {"CH-B"})
    ok = (len(u1) == 1 and u1[0]["code"] == "CHASSIS_UNCONFIRMED"
          and u2 == [] and u3 == [])
    print(f"  {'PASS' if ok else 'FAIL'}  T71 只带 psu 边且未登记 → 报；登记后 / 有板卡入边 → 不报")
    if not ok:
        failed += 1
    cases.append(("", True))

    # 末尾新增的断言也在 cases 里，必须在打印前重算，否则总数不跟着长（本次就踩了）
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
    ap.add_argument("--disposition", help="电源去向表（V7-9：机箱映射从这里取，台账里没有）")
    ap.add_argument("--evidence-jsonl",
                    help="参数层证据清单（V9-5：按同参数联接核对等级 / 出处是否可解析）")
    ap.add_argument("--enumerate-chassis", action="store_true",
                    help="真实边表完整性：电源边覆盖 + 机箱登记覆盖 + 最小完整配置可构造")
    ap.add_argument("--chassis-summary", help="机箱基线表（--enumerate-chassis 用）")
    ap.add_argument("--roles", help="角色表（V9-3：方向行为孪生的整机锚，不由边表推导）")
    ap.add_argument("--contract", default=str(REPO / "contracts" / "composition-graph.yaml"))
    ap.add_argument("--fail-on-flag", action="store_true",
                    help="把 flag 级违反也算失败（默认只有 block 级算失败）")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args()

    if a.self_test:
        return self_test(Path(a.contract) if a.contract else None)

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
    dirs = direction_map(contract)
    # 边表结构校验（契约 edge_integrity）：缺陷清单非空即不可用，退出码 2 而不是 1——
    # 这是「喂进去的数据本身错了」，不是「方案不自洽」，两者不能混成同一个结论。
    defect = validate_edges(edges, declared, dirs)
    if defect:
        print(f"EDGE_TABLE_INVALID：边表存在 {len(defect)} 处结构缺陷", file=sys.stderr)
        for d in defect:
            print(f"  - {d}", file=sys.stderr)
        return 2

    mix_policy = {r["name"]: r.get("mix_policy", "allow")
                  for r in contract.get("relations", []) if r.get("name")}
    mix_codes = (contract.get("mixed_model_assertion") or {}).get("codes") or {}

    if a.enumerate_chassis:
        # V14-1：只对模块化机箱查电源覆盖。判据 = chassis-summary 登记的 ∪ 被 fits_chassis /
        # engine_for 指向的整机。用「出现在边表里」当判据等于把 AP / 网关当机箱。
        modular: set[str] = set()
        if a.chassis_summary and Path(a.chassis_summary).is_file():
            with open(a.chassis_summary, encoding="utf-8-sig", newline="") as fh:
                for r in csv.DictReader(fh):
                    n = (r.get("机箱") or r.get("chassis") or "").strip()
                    if n:
                        modular.add(n)
        for e in edges:
            rel = e["relation"]
            d = dirs.get(rel)
            if rel in ("fits_chassis", "engine_for") and d:
                # 按 direction 取「整机侧」，不能硬编码 parent_sku：
                # fits_chassis 是 parent_is_part（机箱在 child），engine_for 是 parent_is_whole。
                # 写死 parent_sku 的后果是 fits_chassis 的机箱永远进不了 modular，
                # 于是它们的电源覆盖被当成「非机箱」豁免掉（Z5100-S 就是这样漏的）。
                modular.add(e["parent_sku"] if d == "parent_is_whole" else e["child_sku"])
        gaps = enumerate_chassis(edges, dirs,
                                 Path(a.chassis_summary) if a.chassis_summary else None,
                                 mix_policy, mix_codes, modular=modular)
        wholes = {e["parent_sku"] if dirs.get(e["relation"]) == "parent_is_whole"
                  else e["child_sku"] for e in edges if dirs.get(e["relation"])}
        print(f"边 {len(edges)} 条；候选整机 {len(wholes)} 台")
        known_non = set()
        try:
            _cc = (contract.get("edge_integrity") or {}).get("chassis_coverage") or {}
            known_non = set((_cc.get("non_chassis_confirmed") or {}).get("models") or [])
        except Exception:
            known_non = set()
        unconf = detect_unconfirmed_chassis(edges, dirs, modular, known_non)
        for u in unconf:
            print(f"  {u['code']} {u['chassis']}：{u['detail']}")
        if unconf:
            print(f"  未确认为模块化机箱：{len(unconf)} 台（flag 不阻断，但缺口必须可见）")
        for g in gaps:
            print(f"  {g['code']} [{g['rule']}] {g['chassis']}：{g['detail']}")
        print(f"  汇总：完整性缺陷 {len(gaps)} 处（0 才可用）")
        # V9-3：方向行为孪生（整机侧须是角色表里的 finished；子件侧 kind 须匹配关系）
        twin_bad, twin_nodata = [], []
        if a.roles:
            roles = build_role_map(Path(a.roles),
                                   Path(a.chassis_summary) if a.chassis_summary else None)
            twin_bad, twin_nodata = check_direction_twin(edges, dirs, roles)
            print(f"  方向孪生：违反 {len(twin_bad)} 条")
            for b in twin_bad:
                print(f"    {b['code']} [{b['relation']}] {b['detail']}")
            if twin_nodata:
                print(f"  无孪生数据的关系：{', '.join(n['relation'] for n in twin_nodata)}（没验，不是通过）")
            # V10-1：结构层与兼容层分报，禁止合并成一句「已验」
            cov = compat_coverage(edges)
            for r in sorted(cov):
                d = cov[r]
                print(f"  兼容层 [{r}] 边 {d['total']}（E1 {d['E1']} / E1s {d['E1-s']}）→ {d['compat_data']}")
            nd = [r for r in sorted(cov) if cov[r]["compat_data"] == "no_compat_data"]
            pd = [r for r in sorted(cov) if cov[r]["compat_data"] == "partial_compat_data"]
            if nd:
                print(f"  no_compat_data 关系：{', '.join(nd)}（结构验过，兼容未验——不得当作适配已验）")
            if pd:
                print("  partial_compat_data 关系：" + "，".join(
                    f"{r}（{cov[r]['E1-s']}/{cov[r]['total']} 条仅 E1s）" for r in pd))
            # E1s 要升 E1 得有第二个独立来源的**断言**；试过什么、拿到什么必须可查，
            # 否则「已验」这两个字没有任何依据（V10-1）。
            try:
                from audit_e1s_source import audit as _audit_src
                _r = _audit_src(Path(".local/e1s-second-source.csv"), Path(a.edges))
                print(f"  E1s 第二来源：台账 {_r['tried']} 组 / 断言成立 {_r['assertion_ok']} / "
                      f"部分支撑 {_r['partial']}；E1s 边 {_r['e1s_total']} 条，未试 {_r['untried']}")
                for _x in _r["bad"] + [str(k) for k in _r["orphan"] + _r["not_e1s"] + _r["stale"]]:
                    print(f"    台账问题：{_x}")
            except Exception as _e:                      # 台账缺失不阻断，但要说出来
                print(f"  E1s 第二来源：台账未读（{type(_e).__name__}）——V10-1 无依据可查")
        broken = [b for b in twin_bad if b["code"] == "DIRECTION_TWIN_BROKEN"]
        if broken:
            return 2
        if gaps:
            return 2
        return 0

    report: dict = {"edges": len(edges), "violations": [], "edge_gaps": []}

    if a.solution:
        sol = read_solution(Path(a.solution))
        report["violations"] = (check_missing_required_child(edges, sol)
                                + check_orphan_component(edges, sol, dirs)
                                + check_mixed_model(edges, sol, mix_policy, mix_codes))

    if a.audit_ledger:
        report["edge_gaps"] = audit_ledger(
            edges, Path(a.audit_ledger),
            Path(a.disposition) if a.disposition else None)

    if a.evidence_jsonl:
        ev = Path(a.evidence_jsonl)
        report["grade_split"] = detect_grade_split(edges, ev)
        report["unresolved"] = detect_unresolved_evidence(edges, ev)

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
            elif v["code"] in ("PSU_MIXED_MODEL", "ENGINE_MIXED_MODEL"):
                print(f"  [{v['severity']}] {v['code']} {v['parent']} 组={v['group']} 混入 {v['models']}")
            else:
                print(f"  [{v['severity']}] {v['code']} {v['part']} 候选整机={v['candidate_wholes']}")
        for g in report["edge_gaps"]:
            print(f"  {g['code']} {g['host']} 缺 {g['psu']} 的 requires 边")
        if "grade_split" in report:
            print(f"  等级裂口（同参数）：{len(report['grade_split'])} 条")
            for g in report["grade_split"][:5]:
                print(f"    {g['code']} {g['sku']} {g['param']} 边={g['edge_grade']} 参数层={g['param_grades']}")
            print(f"  出处不可解析（E1 边）：{len(report['unresolved'])} 条")
            for g in report["unresolved"][:5]:
                print(f"    {g['code']} {g['sku']} {g['relation']} 指针={g['has_pointer']} 参数有记录={g['param_recorded']}")
        print(f"  汇总：block {len(blocks)} / flag {len(flags)}")
    return rc


if __name__ == "__main__":
    sys.exit(main())
