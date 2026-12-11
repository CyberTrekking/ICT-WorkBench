#!/usr/bin/env python3
"""把官网 dump 里的「推荐整机带终端数」补进 sku_param（slot=client_capacity）。

D-575（2026-12-11 用户拍板「补参并进硬门槛」）。数据来源：`.local/spec-dump/*.json`
（官网接口原样 dump，title=推荐整机带终端数）。只写数值；IPv6 变体不要，机型名对不上库的跳过。
不改任何已有行；重复跑是幂等的（先删本槽位再写）。
"""
import glob
import json
import os
import re
import sqlite3
import sys

DB = os.environ.get("ICTWB_DB", ".local/ictwb.db")
DUMP = os.environ.get("ICTWB_DUMP", ".local/spec-dump")
SLOT = "client_capacity"


def num(text: str):
    """只认纯数字。带 `GHz` / `:` 的是无线终端分频段口径（2.4GHz: 8 / 5GHz: 16），
    不是整机带机量，一律不要——把 2.4 当成 2 台会比不写更糟。"""
    t = (text or "").strip()
    if "GHz" in t or ":" in t:
        return None
    m = re.fullmatch(r"(\d+(?:\.\d+)?)\s*(?:台|个)?", t)
    return float(m.group(1)) if m else None


def main() -> int:
    db = sqlite3.connect(DB)
    models = {r[0] for r in db.execute("select sku_id from sku")}
    rows = []
    for path in glob.glob(os.path.join(DUMP, "*.json")):
        try:
            data = json.load(open(path, encoding="utf-8"))
        except Exception:
            continue
        items = ((data.get("data") or {}).get("specItems")) or []
        if not items:
            continue
        model = (items[0].get("productModel") or "").strip()
        if model not in models:
            continue
        val = None
        for it in items:
            title = (it.get("title") or it.get("spec3") or "").strip()
            if title == "推荐整机带终端数":
                val = it.get("val") or ""
                break
        n = num(val)
        if n is None:
            continue
        rows.append((model, SLOT, str(n), str(val).strip(), "official_field", 1, 0, "E1"))
    db.execute("delete from sku_param where slot_id = ?", (SLOT,))
    db.executemany(
        "insert into sku_param (sku_model, slot_id, norm_value, param_value_raw, source_type,"
        " verified, manual_entry, evidence_grade, normalization_target_version) values (?,?,?,?,?,?,?,?,1)",
        rows,
    )
    db.commit()
    print(f"写入 {len(rows)} 行 {SLOT}")
    for r in db.execute(f"select sku_model, norm_value from sku_param where slot_id='{SLOT}' order by cast(norm_value as real) desc limit 10"):
        print(" ", r[0], r[1])
    return 0


if __name__ == "__main__":
    sys.exit(main())
