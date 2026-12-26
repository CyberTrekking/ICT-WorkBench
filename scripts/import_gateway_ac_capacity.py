#!/usr/bin/env python3
"""把官网能力表里的网关内置 AC 可管理 AP 数补进 sku_param（D-859）。

来源：`.local/sku-capability-rows.yaml`（由 `gen_capability.py` 从官网 dump 生成）。
- EG 网关：`ac.max_aps.routed` → `ac_route_aps`
- NBR 网关：`ac.max_aps.wall_only` → `ac_wall_aps`；`ac.max_aps.normal_only` → `ac_normal_aps`
只写有值的官方字段（source_type=official_field, verified=1, manual_entry=0, E1）；
重复跑幂等（先删这三个槽位再写）；不改其它槽位。
"""
import json
import os
import sqlite3
import sys

import yaml

DB = os.environ.get("ICTWB_DB", ".local/ictwb.db")
ROWS = os.environ.get("ICTWB_CAPABILITY_ROWS", ".local/sku-capability-rows.yaml")
SLOTS = ("ac_route_aps", "ac_wall_aps", "ac_normal_aps")


def main() -> int:
    db = sqlite3.connect(DB)
    models = {r[0] for r in db.execute("select sku_id from sku")}
    with open(ROWS, encoding="utf-8") as f:
        data = yaml.safe_load(f)
    rows_in = data.get("rows") if isinstance(data, dict) else data
    out = []
    for r in rows_in or []:
        if not isinstance(r, dict) or r.get("form") != "gateway":
            continue
        model = (r.get("model") or "").strip()
        if model not in models:
            continue
        ac = r.get("ac") or {}
        if ac.get("capable") is not True:
            continue
        ma = ac.get("max_aps") or {}
        for key, slot in (("routed", "ac_route_aps"), ("wall_only", "ac_wall_aps"),
                          ("normal_only", "ac_normal_aps")):
            val = ma.get(key)
            if isinstance(val, (int, float)) and val > 0:
                out.append((model, slot, str(int(val)), f"{key}={int(val)}",
                            "official_field", 1, 0, "E1"))
    for slot in SLOTS:
        db.execute("delete from sku_param where slot_id = ?", (slot,))
    db.executemany(
        "insert into sku_param (sku_model, slot_id, norm_value, param_value_raw, source_type,"
        " verified, manual_entry, evidence_grade, normalization_target_version) values (?,?,?,?,?,?,?,?,1)",
        out,
    )
    db.commit()
    for slot in SLOTS:
        n = db.execute("select count(*) from sku_param where slot_id=?", (slot,)).fetchone()[0]
        print(f"写入 {n} 行 {slot}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
