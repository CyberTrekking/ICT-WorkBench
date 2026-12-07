#!/usr/bin/env python3
"""报价单 xlsx → CSV（只换格式，不做任何列语义映射）。

为什要把「格式转换」和「列映射」拆开：列语义（哪个表头是单价、哪个是成本价）是业务规则，
只允许在 `core/ingest` 里判一次（R-01 精神：规则只有一个家）；本脚本只把单元格摊平成 CSV，
表头原样保留，由 Rust 侧按别名表认列。脚本里出现列名 = 把规则抄了第二遍，必漂移。

用法：
  python3 scripts/xlsx_to_csv.py --in 报价单.xlsx --out .local/quote.csv
  python3 scripts/xlsx_to_csv.py --in a.xlsx --in b.xlsx --out-dir .local/csv
  python3 scripts/xlsx_to_csv.py --self-test
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import tempfile
from pathlib import Path


def convert_one(src: Path, dst: Path, sheet: str | None = None) -> dict:
    from openpyxl import load_workbook

    wb = load_workbook(src, read_only=True, data_only=True)
    ws = wb[sheet] if sheet else wb[wb.sheetnames[0]]
    rows = []
    for row in ws.iter_rows(values_only=True):
        if row is None:
            continue
        cells = ["" if v is None else str(v).strip() for v in row]
        if not any(cells):
            continue
        rows.append(cells)
    wb.close()
    if not rows:
        raise SystemExit(f"{src}: 工作表为空")

    header = rows[0]
    width = len(header)
    dst.parent.mkdir(parents=True, exist_ok=True)
    with dst.open("w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(header)
        ragged = 0
        for r in rows[1:]:
            if len(r) != width:
                ragged += 1
                r = (r + [""] * width)[:width]  # 行不齐补齐/截断，由 Rust 侧判「短行」时仍能报行号
            w.writerow(r)
    sha = hashlib.sha256(src.read_bytes()).hexdigest()
    return {
        "src": str(src),
        "dst": str(dst),
        "sheet": ws.title,
        "rows": len(rows) - 1,
        "columns": width,
        "ragged_rows": ragged,
        "sha256": sha,
    }


def self_test() -> int:
    from openpyxl import Workbook

    ok = 0
    total = 0

    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        xlsx = tmp / "t.xlsx"
        wb = Workbook()
        ws = wb.active
        ws.append(["产品型号", "产品系列", "用户参考价", "工程商参考价", "产品描述", "类别", "最小提货量"])
        ws.append(["T-1", "甲", 100, 80, "描述", "交换机", 1])
        ws.append([None, None, None, None, None, None, None])
        ws.append(["T-2", "乙", "1,200", None, "x", "交换机", 2])
        wb.save(xlsx)

        out = tmp / "t.csv"
        info = convert_one(xlsx, out)
        total += 1
        ok += 1 if info["rows"] == 2 and info["columns"] == 7 else 0
        print(f"  [{'PASS' if info['rows']==2 and info['columns']==7 else 'FAIL'}] 跳过空行、保留列数 -> {info}")

        text = out.read_text(encoding="utf-8")
        total += 1
        ok += 1 if "T-2" in text and "1,200" in text else 0
        print(f"  [{'PASS' if 'T-2' in text else 'FAIL'}] 单元格原样保留（不猜语义）")

        total += 1
        no_bom = not text.startswith("\ufeff")
        ok += 1 if no_bom and "产品型号" in text.splitlines()[0] else 0
        print(f"  [{'PASS' if no_bom else 'FAIL'}] 表头原样且不带 BOM（BOM 会让 Rust 侧别名 0 命中）")

    print(f"SELF_TEST_{'PASS' if ok==total else 'FAIL'}: {ok}/{total}")
    return 0 if ok == total else 1


def main(argv=None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="inputs", action="append", default=[])
    ap.add_argument("--out")
    ap.add_argument("--out-dir")
    ap.add_argument("--sheet")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args(argv)

    if args.self_test:
        return self_test()
    if not args.inputs:
        ap.error("需要 --in")
    if len(args.inputs) > 1 and not args.out_dir:
        ap.error("多份输入需要 --out-dir")
    if len(args.inputs) == 1 and not args.out and not args.out_dir:
        ap.error("需要 --out 或 --out-dir")

    for raw in args.inputs:
        src = Path(raw).expanduser()
        dst = Path(args.out).expanduser() if args.out else Path(args.out_dir).expanduser() / (src.stem + ".csv")
        info = convert_one(src, dst, args.sheet)
        print(
            f"{src.name}: sheet={info['sheet']} rows={info['rows']} cols={info['columns']} "
            f"ragged={info['ragged_rows']} -> {dst}  sha256={info['sha256'][:12]}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
