#!/usr/bin/env python3
"""round 433（P1-口径-1）：光口三槽的口径守卫。

`fiber_ports` 从现在起只表示**千兆光口**，`fiber_10g_ports` 是万兆、`fiber_40g_ports` 是 25/40/100G。
本脚本断言：库里三槽之和 == 官网「总光口数」（排除 PON ONU——它的总数是分光口，不是以太网口）。

没有 `.local/ictwb.db` / `.local/spec-dump` 时直接判 OK（干净 clone 上不拦人）。
"""
from __future__ import annotations

import json
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DB = ROOT / ".local" / "ictwb.db"
DUMP = ROOT / ".local" / "spec-dump"
CLASS = ROOT / ".local" / "device-class.tsv"
SLOTS = ("fiber_ports", "fiber_10g_ports", "fiber_40g_ports")


def leaves(obj) -> dict[str, str]:
    """压成「字段名(title) -> 值(val)」，与 audit_stale_fiber.py 保持同一解析口径。"""
    out: dict[str, str] = {}
    if isinstance(obj, dict):
        title, val = obj.get("title"), obj.get("val")
        if isinstance(title, str) and isinstance(val, str) and title not in out:
            out[title] = val.strip()
        for x in obj.values():
            for k, v in leaves(x).items():
                out.setdefault(k, v)
    elif isinstance(obj, list):
        for x in obj:
            for k, v in leaves(x).items():
                out.setdefault(k, v)
    return out


def num(text: str) -> int | None:
    text = text.strip()
    return int(text) if text.isdigit() else None


def main() -> int:
    if not DB.exists() or not DUMP.exists():
        print("FIBER_CALIBER_OK：没有 .local 数据，跳过（干净 clone）")
        return 0

    onu: set[str] = set()
    if CLASS.exists():
        for line in CLASS.read_text(encoding="utf-8").splitlines():
            parts = line.split("\t")
            if len(parts) >= 2 and parts[1].strip() == "onu":
                onu.add(parts[0].strip())

    conn = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
    rows: dict[str, dict[str, float]] = {}
    for model, slot, val in conn.execute(
        "select sku_model, slot_id, cast(norm_value as real) from sku_param "
        "where slot_id in (?,?,?)",
        SLOTS,
    ):
        rows.setdefault(model, {})[slot] = val
    conn.close()

    # 斜杠在 dump 文件名里被换成下划线，反查回库里的键
    by_stem = {m.replace("/", "_"): m for m in rows}
    checked = 0
    bad: list[str] = []
    for f in sorted(DUMP.glob("*.json")):
        model = by_stem.get(f.stem, f.stem)
        if model not in rows or model in onu:
            continue
        try:
            lv = leaves(json.loads(f.read_text(encoding="utf-8")))
        except (OSError, json.JSONDecodeError):
            continue
        total = num(lv.get("总光口数", ""))
        if total is None:
            continue
        checked += 1
        have = sum(rows[model].get(slot, 0.0) for slot in SLOTS)
        if abs(have - total) > 1e-6:
            bad.append(f"  {model}: 三槽合计 {have:.0f} ≠ 官网总光口数 {total:.0f}")

    if bad:
        print(f"FIBER_CALIBER_FAIL：{len(bad)} 行口径不一致（检查 {checked} 行）")
        print("\n".join(bad[:20]))
        if len(bad) > 20:
            print(f"  … 另 {len(bad) - 20} 行")
        return 1
    print(f"FIBER_CALIBER_OK：{checked} 行三槽合计 == 官网总光口数（已排 PON ONU）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
