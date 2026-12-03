#!/usr/bin/env python3
"""官网端口分项字段与「总光口数」的口径冲突筛查。

为什么要有这个脚本
------------------
一度想把 `SC 类光口 + SFP 类光口 == 总光口数` 当成自洽校验的端口等式。
实测 149 台有「总光口数」的机型里有 29 台不成立，**不是数据错，是字段口径不同**。
不把口径钉死，校验器就会拿分项当物理口数，把 `MODEL-0120` 判成「只有 2 个光口」——
客户要 24 口时报「不够」，是**假淘汰**。

三类冲突（本脚本逐个归类，改判据前先跑它）
------------------------------------------
① RATE_OVERLAY：速率分层字段互相重叠，同一批物理口被按不同速率各记一遍。
   铁证：MODEL-0171 的 千兆SFP光口 / 万兆SFP+光口 / 2.5G SFP光口 都是 2，总光口数也是 2。
   MODEL-0155 的 千兆SFP=16 与 2.5G SFP=16 指的是同一批口（总=16+2=18）。
② FIELD_ABSENT：分项字段对整类机型缺失，常见于 MS 多模口的机型与 combo 口机型。
   铁证：MODEL-0120 总=26 但 千兆SFP光口=不支持（24 个口一个都没进字段）。
   MODEL-0193 总=4，SC/SFP 全「不支持」。
③ TOTAL_ONLY：只有总光口数，其余端口字段一条都没有（多在模块与 AP 上）。
   MODEL-0123 只有 总光口数=4 / 总电口数=0 两行。

结论（配单判据该用哪一层）
--------------------------
- **物理口数量**：只信 `总光口数` / `总电口数`。
- **速率**：只用二值判断（该机型有没有 ≥ 某速率的光口），**数量不作判据**——
  速率分层字段不可相加，也不可相加后再与总数比。
- **总光口数缺失**：报 `PORT_UNKNOWN`，不猜、不当 0。

用法：
  python3 scripts/scan_port_conflict.py            # 汇总
  python3 scripts/scan_port_conflict.py --detail   # 逐台列出
"""

from __future__ import annotations

import argparse
import glob
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DUMP = ROOT / ".local" / "spec-dump"

SC_FIELDS = ["千兆SC光口", "百兆SC光口", "2.5G SC光口", "千兆SC上联分光口", "2.5G SC上联分光口"]
RATE_FIELDS = ["千兆SFP光口", "2.5G SFP光口", "万兆SFP+光口", "25G SFP光口", "40G SFP光口", "100G SFP光口"]
DEAD = {"", "-", "不支持", "无", "0"}


def _num(v: str) -> int:
    m = re.search(r"\d+", str(v or ""))
    return int(m.group()) if m else 0


def load() -> list[dict]:
    out = []
    for f in sorted(glob.glob(str(DUMP / "*.json"))):
        items = (json.load(open(f)).get("data") or {}).get("specItems") or []
        if not items:
            continue
        kv: dict[str, str] = {}
        for x in items:
            t = (x.get("title") or "").strip()
            v = (x.get("val") or "").strip()
            if t and v not in DEAD:
                kv.setdefault(t, v)
        if "总光口数" not in kv:
            continue
        out.append({"model": items[0].get("productModel") or Path(f).stem, "kv": kv})
    return out


def classify(rec: dict) -> str | None:
    kv = rec["kv"]
    total = _num(kv.get("总光口数", ""))
    sc = sum(_num(kv.get(k, "")) for k in SC_FIELDS)
    rates = {k: _num(kv.get(k, "")) for k in RATE_FIELDS}
    sfp = sum(rates.values())

    if sc + sfp == total:
        return None
    if sc == 0 and sfp == 0:
        return "TOTAL_ONLY" if len(kv) <= 3 else "FIELD_ABSENT"
    if sfp > 0 and sc + sfp > total:
        # 速率字段之和已超过总数 → 只可能是同一批口被重复计
        return "RATE_OVERLAY"
    if sc + sfp < total:
        return "FIELD_ABSENT"
    return "OTHER"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--detail", action="store_true")
    a = ap.parse_args()

    recs = load()
    buckets: dict[str, list[dict]] = {}
    for r in recs:
        c = classify(r)
        if c:
            buckets.setdefault(c, []).append(r)

    bad = sum(len(v) for v in buckets.values())
    print(f"有『总光口数』的机型 {len(recs)} 台；SC+SFP ≠ 总数 {bad} 台\n")
    for k in ("RATE_OVERLAY", "FIELD_ABSENT", "TOTAL_ONLY", "OTHER"):
        v = buckets.get(k) or []
        if not v:
            continue
        print(f"{k}（{len(v)} 台）")
        for r in v:
            kv = r["kv"]
            sc = sum(_num(kv.get(x, "")) for x in SC_FIELDS)
            rates = {x: _num(kv.get(x, "")) for x in RATE_FIELDS if _num(kv.get(x, ""))}
            print(f"  {r['model']:<34} 总={_num(kv.get('总光口数','')):<3} SC={sc:<3} {rates}")
            if a.detail and k in ("RATE_OVERLAY", "FIELD_ABSENT"):
                extra = {x: kv[x] for x in list(kv) if ("光口" in x or "SFP" in x) and x not in RATE_FIELDS}
                if extra:
                    print(f"      其它: {extra}")
        print()
    print("结论：物理口数量只信『总光口数』；速率只用二值；总光口数缺失报 PORT_UNKNOWN，不猜。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
