#!/usr/bin/env python3
"""D-900：把用户在「官网参数归类与引擎约束盘点」中选定的官网参数导入 sku_param。

配置文件：config/selected-param-constraints.json（每项含 slot / policy / kind / aliases）。
数据来源：.local/official-params.db 的官网参数（E1，verified=1，manual_entry=0）。
"""
from __future__ import annotations
import json, re, sqlite3, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CFG = ROOT / "config/selected-param-constraints.json"
OFFICIAL = ROOT / ".local/official-params.db"
TARGET = ROOT / ".local/ictwb.db"


def first_number(s: str):
    m = re.search(r"-?\d+(?:\.\d+)?", s)
    return float(m.group(0)) if m else None


def number_before_unit(s: str, unit: str):
    low = s.lower()
    pos = low.find(unit)
    if pos < 0:
        return None
    prefix = low[:pos].rstrip()
    m = re.search(r"(\d+(?:\.\d+)?)$", prefix)
    return float(m.group(1)) if m else None


def sum_x_counts(s: str):
    nums = re.findall(r"(\d+(?:\.\d+)?)\s*[xX×*]", s)
    return sum(float(n) for n in nums) if nums else None


def parse_bool(s: str, allow_existence: bool):
    t = s.strip()
    if not t or t.upper() in ("NA", "N/A"):
        return None
    if ("不支持" in t or "不兼容" in t or t == "否" or t == "无"
            or (t.startswith("无") and not t.startswith("无线")) or t.startswith("非")):
        return 0.0
    if "支持" in t or t == "是" or t == "有" or "兼容" in t:
        return 1.0
    return 1.0 if allow_existence else None


def parse_value(kind: str, policy: str, raw: str):
    t = raw.strip()
    if not t or t.upper() in ("NA", "N/A"):
        return None
    if kind == "bool":
        return parse_bool(t, policy == "软约束")
    if kind == "count":
        if "不支持" in t or t == "否" or t == "无":
            return 0.0
        if t == "支持":
            return 1.0
        sx = sum_x_counts(t)
        if sx is not None:
            return sx
        n = first_number(t)
        if n is None:
            return None
        low = t.lower()
        if "k" in low and "km" not in low:
            n *= 1000.0
        return n
    if kind == "distance":
        n = number_before_unit(t, "km")
        if n is None:
            n = number_before_unit(t, "公里")
        if n is not None:
            return n * 1000.0
        return first_number(t)
    if kind == "power":
        return first_number(t)
    if kind == "speed_mbps":
        n = number_before_unit(t, "mbps")
        if n is not None:
            return n
        n = number_before_unit(t, "gbps")
        if n is not None:
            return n * 1000.0
        return first_number(t)
    if kind == "speed_gbps":
        n = number_before_unit(t, "tbps")
        if n is not None:
            return n * 1000.0
        n = number_before_unit(t, "gbps")
        if n is not None:
            return n
        n = number_before_unit(t, "mbps")
        if n is not None:
            return n / 1000.0
        return first_number(t)
    return None


def self_test() -> int:
    vec_path = ROOT / "fixtures/selected-param-parser-vectors.json"
    vecs = json.loads(vec_path.read_text(encoding="utf-8"))
    cfg = {p["slot"]: p for p in json.loads(CFG.read_text(encoding="utf-8"))["params"]}
    bad = 0
    for v in vecs:
        p = cfg[v["slot"]]
        got = parse_value(p["kind"], p["policy"], v["raw"])
        exp = v["expected"]
        got_s = None if got is None else f"{got:g}"
        if got_s != exp:
            print(f"FAIL {v['slot']} {v['raw']!r}: got={got_s} expected={exp}")
            bad += 1
    if bad:
        print(f"SELF_TEST_FAIL {bad}")
        return 1
    print(f"SELF_TEST_OK {len(vecs)} vectors")
    return 0

def main() -> int:
    if "--self-test" in sys.argv:
        return self_test()
    cfg = json.loads(CFG.read_text(encoding="utf-8"))
    off = sqlite3.connect(OFFICIAL)
    dst = sqlite3.connect(TARGET)
    skus = {r[0] for r in dst.execute("select sku_id from sku")}
    # 幂等重导：先清掉旧 cap_p* 行，避免硬约束改为「自由文本不导入」后残留旧值。
    dst.execute("delete from sku_param where slot_id like 'cap_p%'")
    inserted = 0
    missing_params = []
    for p in cfg["params"]:
        rows = off.execute(
            "select sku_model, param_value from sku_official_param where param_name=? order by sku_model, seq",
            (p["param"],),
        ).fetchall()
        if not rows:
            missing_params.append(p["param"])
            continue
        seen = set()
        for model, raw in rows:
            if model not in skus or model in seen:
                continue
            seen.add(model)
            v = parse_value(p["kind"], p["policy"], raw)
            if v is None:
                continue
            dst.execute(
                """insert or replace into sku_param
                   (sku_model, slot_id, normalization_target_version, param_value_raw, norm_value,
                    source_url, source_type, fetched_at, verified, manual_entry, evidence_grade,
                    source_count, source_domains)
                   values (?, ?, 1, ?, ?, '', 'official_field', datetime('now'), 1, 0, 'E1', 1, '[]')""",
                (model, p["slot"], raw, f"{v:g}"),
            )
            inserted += 1
    dst.commit()
    print(f"inserted {inserted} rows for {len(cfg['params'])} selected parameters")
    if missing_params:
        print(f"missing official params ({len(missing_params)}): {missing_params[:10]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
