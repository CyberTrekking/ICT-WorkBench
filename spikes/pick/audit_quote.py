#!/usr/bin/env python3
"""对外报价单泄露检查（D-318）。

对外文件绝不能出现：成本、毛利、专家配单、库内库存、内部比价口径。
每次 export_quote.py 之后必须跑本脚本，0 处才算通过。

用法：python3 spikes/pick/audit_quote.py
"""
import os
import re
import sys

ROOT = "/Users/CyberTrek/Coding/WorkBench"
os.chdir(ROOT)

import openpyxl

# 「完成本清单项目」里恰好夹着「成本」，必须排除，否则原表每一行都会误报
BAD = re.compile(r"(?<!完)成本(?!本)|毛利|专家|库内|进价|工程商参考|用户参考价|报价单内|本引擎|概算")

# D-370（用户 2026-12-07 拍板）：报价单可以带一列「成本价(元)·内部价勿外发」，
# 由业务员按客户类型挑列给人看。这一列的**表头**必然命中上面「成本」关键词，属有意为之，
# 不能算泄露；但每次仍单独计数并提示「外发前删列」，免得真把底价发出去。
SAFE_HEAD = "成本价(元)·内部价勿外发"


def main():
    total = 0
    internal_cols = 0
    files = []
    for c in range(1, 10):
        files.append((f"案例{c} 报价单", f"spikes/pick/out/案例{c}-对外报价.xlsx"))
        files.append((f"案例{c} 原单加列", f"spikes/pick/out/案例{c}-报价（原单加列）.xlsx"))
        files.append((f"案例{c} 图片清单", f"spikes/pick/out/案例{c}-报价（图片清单）.xlsx"))
    for label, path in files:
        if not os.path.exists(path):
            continue
        if not os.path.exists(path):
            print(f"案例{c}：文件缺失 {path}")
            total += 1
            continue
        wb = openpyxl.load_workbook(path, read_only=True)
        hits = []
        for ws in wb.worksheets:
            for row in ws.iter_rows(values_only=True):
                for v in row:
                    if isinstance(v, str) and v.strip().replace(" ", "") == SAFE_HEAD.replace(" ", ""):
                        internal_cols += 1
                        continue
                    if isinstance(v, str) and BAD.search(v):
                        hits.append((ws.title, v))
        if hits:
            print(f"{label}：{len(hits)} 处泄露")
            for t, v in hits[:5]:
                print(f"   [{t}] {v[:80]}")
            total += len(hits)
    if internal_cols:
        print(f"\n提示：{internal_cols} 份文件带「成本价·内部价勿外发」列（D-370 授权），"
              f"发给客户前务必删掉该列")
    print(f"\n已扫描对外文件，合计泄露 {total} 处")
    return 0 if total == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
