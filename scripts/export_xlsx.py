#!/usr/bin/env python3
"""把三档方案 CSV 合成一个可交付的 Excel（原型「导出 Excel」）。

为什么是脚本而不是塞进 Rust：Excel 是纯排版产物，不该给引擎加一个 xlsx 依赖
（也会破坏 --offline 构建）。引擎出 CSV，这里只做「合并 + 排版 + 汇总」。

用法：
  python3 scripts/export_xlsx.py --in out-经济.csv out-均衡.csv out-性能.csv --out 方案.xlsx
  python3 scripts/export_xlsx.py --in out.csv --out 方案.xlsx          # 单档也行
退出码：读不到文件 / CSV 列数不对 → 1。
"""
import argparse
import csv
import sys
from pathlib import Path

try:
    from openpyxl import Workbook
    from openpyxl.styles import Alignment, Font, PatternFill
    from openpyxl.utils import get_column_letter
except ImportError:
    print("缺少 openpyxl：pip install openpyxl（仅导出用到，不影响引擎）", file=sys.stderr)
    raise SystemExit(2)

HEADER = ["层", "型号", "数量", "单价", "成本价", "小计单价", "小计成本", "来源", "置信度"]
# 引擎写出的 CSV 用英文档位名（economy / balanced / performance），
# 中文名只做表里的显示；两种都认，免得改了输出前缀就认不出。
TIER_OF = {
    "economy": "经济档", "balanced": "均衡档", "performance": "性能档",
    "经济": "经济档", "均衡": "均衡档", "性能": "性能档",
}


def read_csv(p: Path) -> list[list[str]]:
    with p.open(encoding="utf-8-sig", newline="") as f:
        rows = [r for r in csv.reader(f) if r]
    if not rows:
        raise ValueError(f"{p} 是空的")
    if rows[0][:3] != HEADER[:3]:
        raise ValueError(f"{p} 表头不对：{rows[0][:3]}（要「层,型号,数量」开头）")
    return rows


def tier_name(p: Path) -> str:
    stem = p.stem
    for key, name in TIER_OF.items():
        if key in stem or key in stem.replace("-", ""):
            return name
    return stem


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="inputs", nargs="+", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()

    wb = Workbook()
    summary = wb.active
    summary.title = "汇总"
    summary.append(["档位", "层", "型号", "数量", "单价", "小计单价", "小计成本"])
    head = PatternFill("solid", fgColor="EEF3FA")
    for c in summary[1]:
        c.font = Font(bold=True)
        c.fill = head
        c.alignment = Alignment(horizontal="center")

    total_rows = 0
    for raw in a.inputs:
        p = Path(raw)
        if not p.exists():
            print(f"读不到 {p}", file=sys.stderr)
            return 1
        rows = read_csv(p)
        body = rows[1:]
        name = tier_name(p)
        ws = wb.create_sheet(name[:31])
        ws.append(rows[0])
        for c in ws[1]:
            c.font = Font(bold=True)
            c.fill = head
        price_sum = cost_sum = 0.0
        for r in body:
            ws.append(r)
            try:
                price_sum += float(r[5]) if len(r) > 5 else 0.0
                cost_sum += float(r[6]) if len(r) > 6 else 0.0
            except ValueError:
                pass
            summary.append([
                name, r[0], r[1], r[2],
                float(r[3]) if len(r) > 3 else "", 
                float(r[5]) if len(r) > 5 else "",
                float(r[6]) if len(r) > 6 else "",
            ])
        ws.append([])
        ws.append(["合计", "", "", "", "", round(price_sum, 2), round(cost_sum, 2)])
        ws.cell(row=ws.max_row, column=1).font = Font(bold=True)
        # 列宽按内容粗估，别让型号被截断
        for i, col in enumerate(range(1, len(HEADER) + 1), start=1):
            width = max((len(str(ws.cell(row=r, column=col).value or "")) for r in range(1, ws.max_row + 1)), default=8)
            ws.column_dimensions[get_column_letter(col)].width = min(max(8, width * 1.6), 40)
        total_rows += len(body)

    for i, col in enumerate(range(1, 8), start=1):
        width = max((len(str(summary.cell(row=r, column=col).value or "")) for r in range(1, summary.max_row + 1)), default=8)
        summary.column_dimensions[get_column_letter(col)].width = min(max(8, width * 1.6), 32)

    out = Path(a.out)
    wb.save(out)
    print(f"已写出 {out}：{len(a.inputs)} 档 / {total_rows} 行明细 + 1 张汇总")
    return 0


if __name__ == "__main__":
    sys.exit(main())
