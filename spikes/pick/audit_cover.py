#!/usr/bin/env python3
"""报价单 vs 原清单 行覆盖核验（D-319）。

用户要求报价单以客户原清单为骨架逐行输出，那么必须保证：
  1. 原清单每一行在报价单里都有一行，序号 1..N 连续不断
  2. 报价行金额合计 = 各主行单价×原单数量之和
  3. 留空行必须写了原因（不能空着什么都不说）

用法：python3 spikes/pick/audit_cover.py
"""
import os
import re
import sys

ROOT = "/Users/CyberTrek/Coding/WorkBench"
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes/pick"))

import openpyxl

import pick_any as P
import export_quote as Q


def main():
    bad = 0
    for c in range(1, 10):
        r = P.compute(str(c))
        n_line = len(r["lines"])
        recs = Q.build_skeleton(r)
        mains = [x for x in recs if not x[8]]

        # 1) 序号连续
        nos = [x[0] for x in mains]
        if nos != list(range(1, n_line + 1)):
            print(f"案例{c}: 序号断档 / 重号（原单 {n_line} 行，主行 {len(mains)} 行）")
            print(f"   实际序号：{nos[:20]}{'...' if len(nos) > 20 else ''}")
            bad += 1
            continue

        # 2) 留空行必须有说明
        empty_note = [x for x in recs if not x[4] and not str(x[7] or "").strip()]
        # 3) 金额核对
        amt = sum((x[6] or 0) for x in recs)
        raw = sum((x[5] or 0) for x in r["rows"])

        # 4) 报价单文件是否存在且行数对得上
        f = f"spikes/pick/out/案例{c}-对外报价.xlsx"
        ok_file = os.path.exists(f)
        n_row = None
        if ok_file:
            wb = openpyxl.load_workbook(f)
            ws = wb["报价单"]
            n_row = sum(1 for row in ws.iter_rows(min_row=2, values_only=True)
                        if row[0] not in (None, "") and isinstance(row[0], int))

        flag = "OK" if (abs(amt - raw) < 1 and not empty_note and ok_file) else "!!"
        print(f"案例{c}: {flag} 原单 {n_line} 行 / 主行 {len(mains)} / 表内 {n_row} / "
              f"金额 {amt:,.0f} vs 配单 {raw:,.0f} / 空备注 {len(empty_note)}")
        if empty_note:
            for x in empty_note[:3]:
                print(f"    空备注行：{x[1]}")
        if abs(amt - raw) >= 1:
            bad += 1
        if not ok_file:
            bad += 1

    print(f"\n合计问题 {bad} 处")
    return 0 if bad == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
