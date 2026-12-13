#!/usr/bin/env python3
"""round 447：官网写「光口不支持」的机型，把 `fiber_ports = 0` 写实。

端口账一直有 37 行「官网没给总口数」，拆开是两类，性质完全不同：
  · 22 行写「不支持」——**这是明确的值**，不是缺值。它们是一批没有光口的 AP / 板卡。
    库里这 22 台一行 `fiber_ports` 都没有，而引擎对缺值的处理是「取宽不淘汰」，
    于是「要 4 个光口」的需求**拦不住一台一个光口都没有的机器**。今天跑不出来，
    只因为 AP 不会进交换机候选池；但只要需求写成「AP 带上联光口」，缺口就在。
  · 15 行写「根据实际业务卡类型和数量确定个数」——这是机框，**真的判不了**，
    保持待核，不许拿 0 糊过去（会变成「买了机箱却说没有光口」）。

所以本脚本只处理第一类，且只写 0：`param_value_raw` 存官网原话「不支持」，
`norm_value` 存 0，来源 `official_field`、E1、`manual_entry=0`——这是字段直读，不是推算。
`--write` 才落库，默认干跑；每台一行 `audit_log`。
"""
from __future__ import annotations

import json
import re
import sqlite3
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DB = ROOT / ".local" / "ictwb.db"
DUMP = ROOT / ".local" / "spec-dump"
SCHEMA_V = 12


def leaves(obj, out: dict[str, str]) -> dict[str, str]:
    if isinstance(obj, dict):
        t, v = obj.get("title"), obj.get("val")
        if isinstance(t, str) and isinstance(v, str):
            out.setdefault(t, v.strip())
        for x in obj.values():
            leaves(x, out)
    elif isinstance(obj, list):
        for x in obj:
            leaves(x, out)
    return out


def canon(x: str) -> str:
    return re.sub(r"[^0-9a-z]", "", (x or "").lower())


def main() -> int:
    write = "--write" in sys.argv
    db = DB
    for i, a in enumerate(sys.argv):
        if a == "--db" and i + 1 < len(sys.argv):
            db = Path(sys.argv[i + 1]).expanduser()
        elif a.startswith("--db="):
            db = Path(a.split("=", 1)[1]).expanduser()
    if not db.exists() or not DUMP.exists():
        print("UNSUPPORTED_FIBER_OK：没有库或 dump，跳过")
        return 0
    conn = sqlite3.connect(str(db))
    by_canon: dict[str, list[str]] = {}
    for (sid,) in conn.execute("select sku_id from sku"):
        by_canon.setdefault(canon(sid), []).append(sid)
    have = {r[0] for r in conn.execute("select sku_model from sku_param where slot_id='fiber_ports'")}

    plan: list[tuple[str, str]] = []
    by_card = 0
    for f in sorted(DUMP.glob("*.json")):
        try:
            lv = leaves(json.load(open(f, encoding="utf-8")), {})
        except (OSError, json.JSONDecodeError):
            continue
        total = lv.get("总光口数", "")
        if "不支持" not in total:
            if "根据实际业务卡" in total:
                by_card += 1
            continue
        name = lv.get("型号") or lv.get("产品型号") or f.stem
        hit = by_canon.get(canon(name), [])
        if len(hit) != 1:
            continue  # 认不出唯一型号：不猜
        if hit[0] in have:
            continue  # 已有值，不许覆盖
        plan.append((hit[0], total))

    print(f"光口「不支持」且库里无行：{len(plan)} 台（机框「按卡定」{by_card} 份保持待核，不写 0）")
    for m, raw in plan[:8]:
        print(f"  [{'执行' if write else '计划'}] {m}: fiber_ports=0（官网「{raw}」）")
    if len(plan) > 8:
        print(f"  … 另 {len(plan) - 8} 台")
    if not write or not plan:
        return 0

    now = datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")
    with conn:
        for m, raw in plan:
            conn.execute(
                "insert into sku_param (sku_model, slot_id, normalization_target_version, "
                "param_value_raw, norm_value, source_type, fetched_at, verified, manual_entry, "
                "evidence_grade, source_count, source_domains) "
                "values (?,?,?,?,?,?,?,?,?,?,?,?)",
                (m, "fiber_ports", 1, raw, "0", "official_field", now, 1, 0, "E1", 1, "[]"),
            )
            conn.execute(
                "insert into audit_log (schema_v, recorded_at, sku, state, params_basis, "
                "params_written, attempts, fetch_calls, note) values (?,?,?,?,?,?,?,?,?)",
                (
                    SCHEMA_V,
                    now,
                    m,
                    "param_written",
                    "official_field:总光口数=不支持",
                    1,
                    1,
                    1,
                    "官网「总光口数」原文写不支持，按 0 落库（字段直读，非推算）。"
                    "此前无行＝缺值取宽，会放过「要光口」的需求；机框「按卡定」不在此列，仍待核",
                ),
            )
    print(f"已写 {len(plan)} 行")
    return 0


if __name__ == "__main__":
    sys.exit(main())
