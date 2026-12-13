#!/usr/bin/env python3
"""round 426（P2-421-2）：把登记作废的 `fiber_ports` 逐行拿官网逐字对一遍。

为什么要这个脚本：审查方要求「抽得到就写回、抽不到就进缺口台账」。这条判据要能机检，
否则「抽不到」永远是一句话。这里不看模型名、不看指示灯，只认官网**分速率口数**字段。

三类结果：
  A 分项齐全：分速率口数至少一项是数字 → 合计即现值；若与旧值不同，说明旧值确实是
    按已作废的『总光口数』口径来的，可以按分项写回并撤登记。
  B 官网自相矛盾：有『总光口数』数字，但所有分速率字段都是「不支持」→ 官网只给了总数、
    没给是哪种口。**不许**拿指示灯数量或型号里的数字当口数（那是 R-04 禁止的用法），
    记为缺口等人核。
  C 什么都查不到：登记行对应的 dump 不存在或字段缺失 → 缺口。
"""
from __future__ import annotations

import json
import re
import sqlite3
import sys
from pathlib import Path

RATE_FIELDS = [
    "百兆SFP光口", "百兆SC光口", "千兆SFP光口", "千兆SC光口",
    "万兆SFP+光口", "25G SFP光口", "40G SFP光口", "100G SFP光口",
]


def leaves(obj):
    out = {}
    if isinstance(obj, dict):
        t, v = obj.get("title"), obj.get("val")
        if isinstance(t, str) and isinstance(v, str) and t not in out:
            out[t] = v.strip()
        for x in obj.values():
            out.update({k: v for k, v in leaves(x).items() if k not in out})
    elif isinstance(obj, list):
        for x in obj:
            out.update({k: v for k, v in leaves(x).items() if k not in out})
    return out


def num(v: str) -> int | None:
    # round 434：官网总数常带附件说明，如「28（含8个光电复用口）」，只认开头整数
    m = re.match(r"\s*(\d+)", v)
    return int(m.group(1)) if m else None


def main() -> int:
    # round 432（P3-427-1）：`--db/--dump` 原来会被当成路径，报 `unable to open database file (14)`。
    argv = sys.argv[1:]
    pos: list[str] = []
    kv: dict[str, str] = {}
    i = 0
    while i < len(argv):
        a = argv[i]
        if a in ("--db", "--dump") and i + 1 < len(argv):
            kv[a[2:]] = argv[i + 1]
            i += 2
        elif a.startswith("--"):
            i += 1
        else:
            pos.append(a)
            i += 1
    db = Path(kv.get("db") or (pos[0] if pos else ".local/ictwb.db"))
    dump = Path(kv.get("dump") or (pos[1] if len(pos) > 1 else ".local/spec-dump"))
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    rows = conn.execute(
        "SELECT s.sku_model, s.slot_id, p.norm_value FROM param_stale s "
        "LEFT JOIN sku_param p ON p.sku_model=s.sku_model AND p.slot_id=s.slot_id"
    ).fetchall()
    a, b, c = [], [], []
    for model, slot, old in rows:
        f = dump / f"{model.replace('/', '_')}.json"
        if not f.exists():
            c.append((model, slot, old, "dump 缺失"))
            continue
        d = json.loads(f.read_text(encoding="utf-8"))
        lv = leaves(d)
        parts = {k: num(lv.get(k, "")) for k in RATE_FIELDS if k in lv}
        nums = {k: v for k, v in parts.items() if v is not None}
        total = num(lv.get("总光口数", ""))
        if nums:
            a.append((model, slot, old, sum(nums.values()), nums))
        elif total is not None:
            b.append((model, slot, old, total, lv.get("千兆SFP光口", "")))
        else:
            c.append((model, slot, old, "无任何口数字段"))
    print(f"登记行 {len(rows)}：A 分项齐全 {len(a)} / B 官网只给总数 {len(b)} / C 查不到 {len(c)}")
    print("\n== A 分项齐全（可按分项写回） ==")
    for m, s, old, now, detail in a:
        mark = "同值" if str(now) == str(old) else "**不同**"
        print(f"  {m} {s}: 旧 {old} → 分项合计 {now} {mark}  {detail}")
    print("\n== B 官网只给总数、分项全「不支持」（缺口，需人核） ==")
    for m, s, old, total, gig in b:
        print(f"  {m} {s}: 旧 {old}，官网总光口数 {total}，千兆SFP光口={gig!r}")
    print("\n== B 行里是否有光电复用口字段 ==")
    for m, s_, old, total, gig in b:
        f = dump / f"{m.replace('/', '_')}.json"
        lv = leaves(json.loads(f.read_text(encoding="utf-8"))) if f.exists() else {}
        combo = lv.get("光电复用口") or lv.get("复用口") or lv.get("电口/光口复用口")
        print(f"  {m}: 总光口数 {total}，复用口字段={combo!r}")
    print("\n== C 查不到 ==")
    for m, s, old, why in c:
        print(f"  {m} {s}: 旧 {old} — {why}")

    # round 433（P1-口径-1 落地后）：口径统一成「千兆」，这里改查**三槽合计 == 官网总光口数**。
    # 排除 PON ONU（它的「总光口数」是分光口，不是以太网口）与库里没有该型号的行。
    onu: set[str] = set()
    cf = Path(".local/device-class.tsv")
    if cf.exists():
        for line in cf.read_text(encoding="utf-8").splitlines():
            parts = line.split("\t")
            if len(parts) >= 2 and parts[1].strip() == "onu":
                onu.add(parts[0].strip())
    bad: list[tuple[str, float, float]] = []
    checked = 0
    if db.exists():
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        rows: dict[str, dict[str, float]] = {}
        for m, slot, v in conn.execute(
            "select sku_model, slot_id, cast(norm_value as real) from sku_param "
            "where slot_id in ('fiber_ports','fiber_10g_ports','fiber_40g_ports')"
        ):
            rows.setdefault(m, {})[slot] = v
        conn.close()
        by_stem = {m.replace("/", "_"): m for m in rows}
        for f in sorted(dump.glob("*.json")):
            m = by_stem.get(f.stem, f.stem)
            if m not in rows or m in onu:
                continue
            try:
                lv = leaves(json.loads(f.read_text(encoding="utf-8")))
            except Exception:
                continue
            tot = num(lv.get("总光口数", ""))
            if not tot:
                continue
            checked += 1
            have = sum(rows[m].get(k, 0.0) for k in ("fiber_ports", "fiber_10g_ports", "fiber_40g_ports"))
            if abs(have - tot) > 1e-6:
                bad.append((m, have, tot))
    print(f"\n== 口径核对（千兆+万兆+40G == 官网总光口数，排 ONU）：{checked} 行，不符合 {len(bad)} 行 ==")
    for m, have, tot in bad[:20]:
        print(f"  {m}: 三槽合计 {have:.0f} vs 官网总数 {tot:.0f}")
    if len(bad) > 20:
        print(f"  … 另 {len(bad) - 20} 行")
    return 0


if __name__ == "__main__":
    sys.exit(main())
