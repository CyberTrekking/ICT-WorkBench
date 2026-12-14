#!/usr/bin/env python3
"""按品类导出「库里最大能接几个口」，给解析层做端口归属的能力预筛（D-666 / round 529）。

为什么需要这份表：客户写「2 台交换机，1 台网关，24 个电口」时，解析层只知道本单有几台
「能接端口的设备」，不知道**其中哪台物理上接不了**。网关全系最大 10 个电口（本库实测），
把它算成一个候选，客户就得多答一轮「这 24 口给谁」；答不出来这 24 口就白丢。
按品类给出上限后，解析层就能先把接不了的剔掉，只剩一台时直接挂给它。

口径（事实层）：
- 只统计 `norm_value` 非空、且型号在 `.local/device-class.tsv` 里能判出品类的行；
- 取该品类该槽位的**最大值**（不是平均、不是中位）——判「接不接得了」只看上限；
- 判不出品类的型号不进表（表里没有 = 未知 = 解析层按「可能接得了」处理，不剔人）。

输出（TSV，三列，无表头以外的修饰）：
    class	slot	max

用法：
    python3 scripts/export_port_capacity.py                 # 写到 .local/port-capacity.tsv
    python3 scripts/export_port_capacity.py --out 某路径
"""
from __future__ import annotations

import argparse
import collections
import csv
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLASS_FILE = ROOT / ".local" / "device-class.tsv"
DB = ROOT / ".local" / "ictwb.db"
SLOTS = ("copper_ports", "fiber_ports")


def build(db_path: Path, class_path: Path) -> list[tuple[str, str, str]]:
    if not db_path.exists():
        raise SystemExit(f"库文件不存在：{db_path}")
    if not class_path.exists():
        raise SystemExit(f"品类表不存在：{class_path}")
    cls: dict[str, str] = {}
    with class_path.open(encoding="utf-8") as f:
        for row in csv.DictReader(f, delimiter="\t"):
            cls[row["model"]] = row["class"]
    con = sqlite3.connect(db_path)
    rows = con.execute(
        "select sku_model, slot_id, norm_value from sku_param"
        " where slot_id in (?, ?) and norm_value is not null and norm_value <> ''",
        SLOTS,
    ).fetchall()
    con.close()
    mx: dict[tuple[str, str], float] = collections.defaultdict(float)
    for model, slot, raw in rows:
        c = cls.get(model)
        if not c:
            continue
        try:
            v = float(raw)
        except (TypeError, ValueError):
            continue
        if v > mx[(c, slot)]:
            mx[(c, slot)] = v
    out: list[tuple[str, str, str]] = []
    for (c, slot), v in sorted(mx.items()):
        out.append((c, slot, str(int(v)) if v == int(v) else f"{v:g}"))
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / ".local" / "port-capacity.tsv"))
    ap.add_argument("--db", default=str(DB))
    ap.add_argument("--class-file", default=str(CLASS_FILE))
    a = ap.parse_args()
    rows = build(Path(a.db), Path(a.class_file))
    if not rows:
        print("一行都没算出来——品类表或参数表对不上，别写空表（写空表等于关掉预筛）", file=sys.stderr)
        return 1
    p = Path(a.out)
    p.parent.mkdir(parents=True, exist_ok=True)
    with p.open("w", encoding="utf-8") as f:
        f.write("class\tslot\tmax\n")
        for r in rows:
            f.write("\t".join(r) + "\n")
    print(f"已写入 {p}（{len(rows)} 行）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())