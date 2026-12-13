#!/usr/bin/env python3
"""把 `fiber_ports` 统一成「千兆光口数」口径（round 433，P1-口径-1）。

背景：同一份 dump、同一个字段，历史上出现过两套写法——
  · 「千兆」：只数千兆 SFP/SC/复用口（端口账与模块计价都按这个用）；
  · 「总数」：把万兆、40G 也算进来（D-528 之前的旧规则）。
结果是「4 个千兆 + 4 个万兆」的单子，一台只有 4 个万兆口的机器能同时顶掉 8 个口，
且全程不出声。

本脚本只做一件事：按「千兆」重算这 36 行，写回 `fiber_ports`：
  目标值 = max(千兆字段之和, 官网总光口数 − 万兆 − 25/40/100G)
  · 35 行全万兆机型 → 0（千兆确实 0）；
  · 一台机框 26 → 24（官网总数 26 − 万兆 2）；
  · 17 行本来就按千兆写的 → 不变；
  · 8 台纯 PON ONU 跳过：它的「总光口数」是 PON 分光口，不是以太网口，
    写成 2 会让 ONU 看起来有 2 个 SFP 上联。

用法：
  python3 scripts/fix_fiber_to_gig.py [--db PATH] [--dump PATH] [--dry-run]
"""

from __future__ import annotations

import json
import re
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from audit_stale_fiber import leaves, num  # noqa: E402

GIG_FIELDS = ("千兆SFP光口", "千兆SC光口", "千兆光电复用口")
TEN_FIELDS = ("万兆SFP+光口", "万兆光电复用口")
HIGH_FIELDS = ("25G SFP光口", "40G SFP光口", "100G SFP光口")


SCHEMA_V = 12


def parse_args() -> tuple[Path, Path, bool]:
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
    return db, dump, dry


def onu_models(class_file: Path) -> set[str]:
    out: set[str] = set()
    if not class_file.exists():
        return out
    for line in class_file.read_text(encoding="utf-8").splitlines():
        parts = line.split("\t")
        if len(parts) >= 2 and parts[1].strip() == "onu":
            out.add(parts[0].strip())
    return out


def main() -> int:
    db, dump, dry = parse_args()
    onu = onu_models(Path(".local/device-class.tsv"))
    conn = sqlite3.connect(db)
    stored = {
        m: v
        for m, v in conn.execute(
            "select sku_model, norm_value from sku_param where slot_id='fiber_ports'"
        )
    }
    plan: list[tuple[str, str, int, str]] = []
    skipped_onu: list[str] = []
    # 斜杠在 dump 文件名里是下划线，反查回库里的键
    by_stem = {m.replace("/", "_"): m for m in stored}
    for f in sorted(dump.glob("*.json")):
        m = by_stem.get(f.stem, f.stem)
        if m not in stored:
            continue
        try:
            lv = leaves(json.loads(f.read_text(encoding="utf-8")))
        except Exception:
            continue
        total = num(lv.get("总光口数", ""))
        if total is None:
            continue
        ten = sum(num(lv.get(k, "")) or 0 for k in TEN_FIELDS)
        high = sum(num(lv.get(k, "")) or 0 for k in HIGH_FIELDS)
        gig_fields = sum(num(lv.get(k, "")) or 0 for k in GIG_FIELDS)
        # round 433：PON ONU 的「总光口数」是分光口，**只在它一个速率字段都没有时**才整台跳过；
        # 像「自带 2 个万兆 SFP+」的 ONU，万兆字段是实数，千兆就该是 0，不能跟着跳过。
        if m in onu and ten + high + gig_fields == 0:
            skipped_onu.append(m)
            continue
        # round 434（P3-433-1）：分项和总数**取小**，不是取大。
        # 官网会把同一批口在两个字段里各登记一次（「千兆SFP=2」+「万兆SFP+=2」，总数却只有 2），
        # 取 max 等于宣布这台机器有 4 个口——物理上不可能，也正是 433 修掉的「同一批口卖两次」。
        residual = max(total - ten - high, 0)
        target = min(gig_fields, residual) if gig_fields > 0 else residual
        old = num(str(stored[m]))
        if old is not None and int(old) == int(target):
            continue
        if gig_fields > residual:
            why = (
                f"官网口径冲突：千兆字段 {gig_fields} 与总数 {total} 容不下"
                f"（万兆 {ten}、40G+ {high}），按余量 {target} 计"
            )
        elif int(target) != int(gig_fields):
            why = f"万兆 {ten}/40G+ {high}，千兆字段 {gig_fields}，官网总数 {total}"
        else:
            why = f"千兆字段 {gig_fields}"
        plan.append((m, stored[m], int(target), why))

    print(f"待改 {len(plan)} 行（跳过无速率字段的 ONU {len(skipped_onu)} 台）")
    for m, old, new, why in plan:
        print(f"  [{'计划' if dry else '执行'}] {m}: {old} → {new}（{why}）")
    if dry:
        return 0
    from datetime import datetime, timezone

    now = datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")
    with conn:
        for m, _old, new, why in plan:
            conn.execute(
                "update sku_param set norm_value=?, fetched_at=?, verified=1 "
                "where sku_model=? and slot_id='fiber_ports'",
                (str(new), now, m),
            )
            # round 436（P3-433-2 补）：`params_basis` 前缀用 `derived:` 而不是 `official_field:`——
            # 按前缀筛「直读」的对账脚本会把推算值一起捞走，口径要能一眼分开。
            # round 434（P3-433-3）：写回必须留机器可查的痕迹。audit_log 是 append-only，
            # 这里一行一个型号，note 里写清算式（详情页看不到 norm 是怎么来的，这条能兜住）。
            conn.execute(
                "insert into audit_log (schema_v, recorded_at, sku, state, params_basis, "
                "params_written, attempts, fetch_calls, note) values (?,?,?,?,?,?,?,?,?)",
                (
                    SCHEMA_V,
                    now,
                    m,
                    "param_derived",
                    "derived:总光口数-万兆-25/40/100G",
                    1,
                    1,
                    1,
                    f"fiber_ports 由 {_old} 改为 {new}：{why}；原值 param_value_raw 保留官网原文",
                ),
            )
    print(f"已写回 {len(plan)} 行")
    return 0


if __name__ == "__main__":
    sys.exit(main())
