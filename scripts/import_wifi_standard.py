#!/usr/bin/env python3
"""把官网 dump 里的「Wi-Fi标准」补进 sku_param（slot=wifi_standard）。

D-676（round 539）。数据来源：`.local/spec-dump/*.json`（官网接口原样 dump，title=Wi-Fi标准）。
口径：
- 只取整机标题「Wi-Fi标准」，不取 2.4GHz / 5GHz 分频段那两行（分频段是「两边各支持什么」，
  拿它当整机制式会把「2.4G 只有 Wi-Fi 4」的机型判成 Wi-Fi 4，跟实际能力对不上）。
- 值里出现多个制式（「Wi-Fi 6 … 兼容 802.11a/b/g/n/ac」）时取**最高**：兼容列表是往下兼容，
  不是上限。`Wi-Fi 4/5/6/7` → 4/5/6/7。
- 「不支持」、解析不出的一律跳过，不写 0：0 会被当成「明确没有」，比没值更糟。
- 重复跑幂等（先删本槽位再写）；写 norm_value 为整数串，param_value_raw 保留官网原文。
"""
from __future__ import annotations

import glob
import json
import os
import re
import sqlite3
import sys

DB = os.environ.get("ICTWB_DB", ".local/ictwb.db")
DUMP = os.environ.get("ICTWB_DUMP", ".local/spec-dump")
SLOT = "wifi_standard"
TITLE = "Wi-Fi标准"

GEN = {4: 4, 5: 5, 6: 6, 7: 7}
IEEE = {"802.11be": 7, "802.11ax": 6, "802.11ac": 5, "802.11n": 4}


def highest(text: str) -> int | None:
    """从官网原值里取最高制式。认「Wi-Fi N」与 IEEE 代号两种写法。"""
    t = (text or "").strip()
    if not t or "不支持" in t:
        return None
    best: int | None = None
    for m in re.finditer(r"Wi-?Fi\s*(\d)", t, re.I):
        n = int(m.group(1))
        if n in GEN and (best is None or n > best):
            best = n
    low = t.lower()
    for code, n in IEEE.items():
        if code in low and (best is None or n > best):
            best = n
    return best


def main() -> int:
    db = sqlite3.connect(DB)
    models = {r[0] for r in db.execute("select sku_id from sku")}
    rows = []
    skipped = 0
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
        raw = None
        for it in items:
            if (it.get("title") or "").strip() == TITLE:
                raw = (it.get("val") or "").strip()
                break
        if not raw:
            continue
        n = highest(raw)
        if n is None:
            skipped += 1
            continue
        rows.append((model, SLOT, str(n), raw, "official_field", 1, 0, "E1"))
    if not rows:
        print("IMPORT_WIFI_STANDARD_EMPTY：一个都没解析出来，先查 dump 与标题是否对上")
        return 1
    db.execute("delete from sku_param where slot_id = ?", (SLOT,))
    db.executemany(
        "insert into sku_param (sku_model, slot_id, norm_value, param_value_raw, source_type,"
        " verified, manual_entry, evidence_grade, normalization_target_version) values (?,?,?,?,?,?,?,?,1)",
        rows,
    )
    db.commit()
    print(f"写入 {len(rows)} 行 {SLOT}；跳过（不支持/解析不出）{skipped} 台")
    for r in db.execute(
        f"select norm_value, count(*) from sku_param where slot_id='{SLOT}' group by 1 order by cast(norm_value as int)"
    ):
        print(f"  Wi-Fi {r[0]}：{r[1]} 台")
    return 0


if __name__ == "__main__":
    sys.exit(main())