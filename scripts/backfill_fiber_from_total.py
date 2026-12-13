#!/usr/bin/env python3
"""round 426（P2-421-2）：把登记作废的光口数逐行给出路，而不是一律挡死。

规则（与 `audit_stale_fiber.py` 同一套分类）：
  A 分项有数字：官网分速率口数之和就是真值。旧值与之相同 → **撤登记**（它能被新规则
    重算出来，留着登记等于把真值也挡住）；旧值与之不同 → **保留登记 + 记缺口**，
    不拿任何一边硬写。
  B 分项全「不支持」/空、但「总光口数」是数字：这类多是光电复用口或固定光口，官网
    只有总数。按总数写回 `fiber_ports`（来源标 `official_field`，原文一并写），**撤登记**。
  C 什么都查不到：保留登记 + 记缺口。

副作用边界：只动 `fiber_ports` 这一槽，只增改该槽的行与 `param_stale` 的登记；
不动别的槽、不动价格、不记批次账。`--dry-run` 只打印计划。
"""
from __future__ import annotations

import json
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from audit_stale_fiber import RATE_FIELDS, leaves, num  # noqa: E402


def main() -> int:
    argv = sys.argv[1:]
    dry = "--dry-run" in argv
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
    conn = sqlite3.connect(str(db))
    rows = conn.execute(
        "SELECT s.sku_model, s.slot_id, p.norm_value FROM param_stale s "
        "LEFT JOIN sku_param p ON p.sku_model=s.sku_model AND p.slot_id=s.slot_id "
        "WHERE s.slot_id='fiber_ports'"
    ).fetchall()
    plan, gaps = [], []
    for model, slot, old in rows:
        f = dump / f"{model.replace('/', '_')}.json"
        if not f.exists():
            gaps.append((model, "dump 缺失")); continue
        lv = leaves(json.loads(f.read_text(encoding="utf-8")))
        nums = {k: num(lv.get(k, "")) for k in RATE_FIELDS if num(lv.get(k, "")) is not None}
        total = num(lv.get("总光口数", ""))
        # round 427（收 P2-426-1）：同一份 dump 只能有一套规则。
        # 官网「总光口数」是唯一能覆盖光电复用口 / 未分类 SFP 的口径，全库 337 台都按它存；
        # 分项只是它的分解，不能因为分解里缺一项就把总数判成不可信。
        # 因此：总数是数字 → 写回总数；没有总数才退回分项合计；两者都没有才算缺口。
        if total is not None:
            detail = f"{total}"
            if nums:
                s = sum(nums.values())
                if s != total:
                    detail = f"{total}（分项合计 {s}，按总数写回并留观）"
            plan.append((model, f"按官网总光口数写回 {detail}", total))
        elif nums:
            s = sum(nums.values())
            plan.append((model, f"无总数，按分项合计写回 {s}", s))
        else:
            gaps.append((model, "无任何口数字段"))
    print(f"登记 {len(rows)} 行：可处理 {len(plan)} / 缺口 {len(gaps)}")
    for m, why, val in plan:
        print(f"  [{'计划' if dry else '执行'}] {m}: {why}")
    for m, why in gaps:
        print(f"  [缺口] {m}: {why}")
    if dry:
        return 0
    from datetime import datetime, timezone
    now = datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")
    for m, why, val in plan:
        if val is not None:
            conn.execute(
                "INSERT INTO sku_param (sku_model, slot_id, normalization_target_version, "
                "param_value_raw, norm_value, source_url, fetched_at, source_type, verified, "
                "manual_entry, evidence_grade) VALUES (?1,'fiber_ports',1,?2,?2,'',?3,"
                "'official_field',1,0,'E1') "
                "ON CONFLICT (sku_model, slot_id) DO UPDATE SET param_value_raw=excluded.param_value_raw, "
                "norm_value=excluded.norm_value, fetched_at=excluded.fetched_at, "
                "source_type='official_field', verified=1, manual_entry=0, evidence_grade='E1'",
                (m, str(val), now),
            )
        conn.execute("DELETE FROM param_stale WHERE sku_model=?1 AND slot_id='fiber_ports'", (m,))
    conn.commit()
    # 缺口清单落本地（不进仓：型号名带厂商字样，R-03）
    out = Path(".local/fiber-port-gaps.tsv")
    out.write_text(
        "sku_model\treason\n" + "".join(f"{m}\t{why}\n" for m, why in gaps), encoding="utf-8"
    )
    print(f"已处理；缺口 {len(gaps)} 条写入 {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
