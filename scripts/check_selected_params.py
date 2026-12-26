#!/usr/bin/env python3
"""D-900 同步闸：config ↔ selected_constraints.rs ↔ 槽位注册表 ↔ 用户选择快照 ↔ .local/ictwb.db。

R-30 复核 P1-1 / C7：此前只有 config↔Rust 一次性人工比对，没有机检闸，且用户选择快照被清理。
本脚本只读检查，不修改数据库；由 ci_local.sh 调用。
"""
from __future__ import annotations

import csv
import importlib.util
import json
import re
import sqlite3
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CFG = ROOT / "config/selected-param-constraints.json"
RUST = ROOT / "core/ingest/src/selected_constraints.rs"
SNAP = ROOT / "reports/selected-param-constraints-snapshot-2026-12-23.csv"
ONLINE_SNAP = ROOT / "reports/online-param-selection-snapshot-2026-12-23.csv"
REG = [ROOT / "core/registry/slot-registry.yaml", ROOT / "contracts/slot-registry.yaml"]
OFFICIAL = ROOT / ".local/official-params.db"
DB = ROOT / ".local/ictwb.db"


def load_importer():
    spec = importlib.util.spec_from_file_location("imp", ROOT / "scripts/import_selected_constraints.py")
    mod = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(mod)
    return mod


def main() -> int:
    errs: list[str] = []
    cfg = json.loads(CFG.read_text(encoding="utf-8"))
    params = cfg["params"]
    if len(params) != 138:
        errs.append(f"配置应为 138 项，实际 {len(params)}")
    pol = Counter(p["policy"] for p in params)
    if pol != Counter({"硬约束": 51, "软约束": 87}):
        errs.append(f"policy 计数不符：{pol}")
    kinds = Counter(p["kind"] for p in params)
    expected_kinds = Counter({"bool": 100, "count": 32, "speed_mbps": 3, "speed_gbps": 1, "distance": 1, "power": 1})
    if kinds != expected_kinds:
        errs.append(f"kind 计数不符：{kinds}")
    slots = [p["slot"] for p in params]
    if len(set(slots)) != len(slots):
        errs.append("slot 重复")

    # 1) Rust 静态表逐项一致
    rust_text = RUST.read_text(encoding="utf-8")
    rust_entries = {}
    for m in re.finditer(r'Entry \{ slot: "([^"]+)", label: "(.*?)", policy: Policy::(\w+), kind: ValueKind::(\w+),', rust_text):
        slot, label, policy, kind = m.groups()
        rust_entries[slot] = (label, policy, kind)
    if len(rust_entries) != len(params):
        errs.append(f"Rust 条目数 {len(rust_entries)} != 配置 {len(params)}")
    kind_map = {"Bool": "bool", "Count": "count", "DistanceM": "distance", "PowerW": "power",
                "SpeedMbps": "speed_mbps", "SpeedGbps": "speed_gbps"}
    pol_map = {"Hard": "硬约束", "Soft": "软约束"}
    for p in params:
        got = rust_entries.get(p["slot"])
        if not got:
            errs.append(f"Rust 缺槽位 {p['slot']}")
            continue
        label, policy, kind = got
        if label != p["label"] or pol_map.get(policy) != p["policy"] or kind_map.get(kind) != p["kind"]:
            errs.append(f"Rust 不一致 {p['slot']}：{got} vs {p['label']}/{p['policy']}/{p['kind']}")

    # 2) 两份槽位注册表包含全部 cap_p 槽
    for reg in REG:
        text = reg.read_text(encoding="utf-8")
        missing = [s for s in slots if (f"- id: {s}" not in text and f"id: {s}" not in text)]
        if missing:
            errs.append(f"{reg.relative_to(ROOT)} 缺槽位 {missing[:5]}")
        ids = len(re.findall(r"^\s*-\s+(?:id:|\{id:)", text, re.M))
        if ids != 200:
            errs.append(f"{reg.relative_to(ROOT)} 槽位数 {ids} != 200")

    # 3) 用户选择快照与配置一致
    if not SNAP.exists():
        errs.append(f"缺少用户选择快照 {SNAP.relative_to(ROOT)}")
    else:
        with SNAP.open(encoding="utf-8") as f:
            snap = list(csv.DictReader(f))
        if len(snap) != len(params):
            errs.append(f"快照行数 {len(snap)} != 配置 {len(params)}")
        else:
            for p, s in zip(params, snap):
                if (p["param_id"], p["param"], p["slot"], p["policy"], p["kind"], str(p["model_count"])) != (
                        s["param_id"], s["param"], s["slot"], s["policy"], s["kind"], s["model_count"]):
                    errs.append(f"快照不一致 {p['slot']}")
                if "db_model_count" not in s:
                    errs.append(f"快照缺 db_model_count 列 {p['slot']}")

    # 3b) 在线表用户选择快照（实际 +csv-get 导出）与配置一致；P3740 按用户后续拍板改软
    if not ONLINE_SNAP.exists():
        errs.append(f"缺少在线表选择快照 {ONLINE_SNAP.relative_to(ROOT)}")
    else:
        with ONLINE_SNAP.open(encoding="utf-8") as f:
            online = list(csv.DictReader(f))
        if len(online) != len(params):
            errs.append(f"在线表选择快照行数 {len(online)} != 配置 {len(params)}")
        else:
            by_id = {p["param_id"]: p for p in params}
            for o in online:
                p = by_id.get(o["param_id"])
                if not p:
                    errs.append(f"在线表有配置未收录参数 {o['param_id']}")
                    continue
                if o["param"] != p["param"] or o["effective_policy"] != p["policy"] or o["online_model_count"] != str(p["model_count"]):
                    errs.append(f"在线表与配置不一致 {o['param_id']} {o['param']}")
                if o["param_id"] == "P3740" and not (o["online_policy"] == "硬约束" and o["effective_policy"] == "软约束"):
                    errs.append("P3740 在线表原始选择应为硬约束、生效策略为软约束（D-901 用户拍板）")

    # 4) 解析器自测（Rust/Python 共用向量）
    imp = load_importer()
    if imp.self_test() != 0:
        errs.append("解析器向量自测失败")

    # 5) DB 与导入脚本当前输出逐行一致（只读比对）
    if not OFFICIAL.exists() or not DB.exists():
        errs.append("缺 .local/official-params.db 或 .local/ictwb.db")
    else:
        off = sqlite3.connect(OFFICIAL)
        dst = sqlite3.connect(DB)
        skus = {r[0] for r in dst.execute("select sku_id from sku")}
        expected: dict[tuple[str, str], tuple[str, str]] = {}
        for p in params:
            rows = off.execute(
                "select sku_model, param_value from sku_official_param where param_name=? order by sku_model, seq",
                (p["param"],),
            ).fetchall()
            seen = set()
            for model, raw in rows:
                if model not in skus or model in seen:
                    continue
                seen.add(model)
                v = imp.parse_value(p["kind"], p["policy"], raw)
                if v is None:
                    continue
                expected[(model, p["slot"])] = (raw, f"{v:g}")
        actual = {}
        per_slot = {}
        for model, slot, raw, norm, verified, manual, grade in dst.execute(
                "select sku_model, slot_id, param_value_raw, norm_value, verified, manual_entry, evidence_grade "
                "from sku_param where slot_id like 'cap_p%'"):
            actual[(model, slot)] = (raw, norm)
            per_slot.setdefault(slot, set()).add(model)
            if verified != 1 or manual != 0 or grade != "E1":
                errs.append(f"DB 证据口径不符 {model}/{slot}")
                break
        if SNAP.exists():
            with SNAP.open(encoding="utf-8") as f:
                snap_rows = {r["slot"]: r for r in csv.DictReader(f)}
            for slot in slots:
                sc = snap_rows.get(slot, {}).get("db_model_count")
                dc = len(per_slot.get(slot, set()))
                if sc is None or int(sc) != dc:
                    errs.append(f"快照 db_model_count 与 DB 不一致 {slot}: snapshot={sc} db={dc}")
        if actual != expected:
            only_db = set(actual) - set(expected)
            only_exp = set(expected) - set(actual)
            diff = [k for k in set(actual) & set(expected) if actual[k] != expected[k]]
            errs.append(f"DB 与导入输出不一致：db_only={len(only_db)} exp_only={len(only_exp)} diff={len(diff)}")
        else:
            print(f"DB cap_p rows identical: {len(actual)}")

    if errs:
        for e in errs[:20]:
            print("FAIL", e)
        print(f"SELECTED_PARAMS_FAIL {len(errs)}")
        return 1
    print(f"SELECTED_PARAMS_OK config={len(params)} hard=51 soft=87 kinds={dict(kinds)} db_rows={len(actual) if 'actual' in locals() else 0}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
