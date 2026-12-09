#!/usr/bin/env python3
"""把桌面案例的「真实需求.xlsx」转成引擎能吃的 demand json。

round 186/187 反复卡在同一件事：c1 / c8 / c11 的 demand json 从来没存过，
/tmp 一清就再也复现不出历史基线，审查只能说「不可复现」。这个脚本让重建有据可循。

注意：产出的文本与 json 是**业务数据**（R-18），只能落在 `.local/demands/`，不得提交仓库。
本脚本自身不含任何型号、价格或客户信息，可以入库。

用法：
  python3 scripts/build_case_demand.py --xlsx "…/案例11、真实需求.xlsx" --name 11
  python3 scripts/build_case_demand.py --xlsx "…/案例1、真实需求.xlsx" --name 1 --sheet 弱电 \
      --header-row 4 --name-col 2 --desc-col 3 --qty-col 5 --unit 个
"""
import argparse
import json
import subprocess
import sys
from pathlib import Path

# 「产品描述里出现这些词就不当成一层」——配件、模块、线缆、电源不单独配机型
SKIP_WORDS = ("电源模块", "主控处理单元", "光模块", "电缆", "风扇", "堆叠线", "安装", "辅材")


def col_index(letter: str) -> int:
    """A→0，B→1…支持 AA 这种两位列名。"""
    n = 0
    for ch in letter.strip().upper():
        n = n * 26 + (ord(ch) - 64)
    return n - 1


def build_text(xlsx: Path, sheet: str | None, header_row: int, name_col: int, desc_col: int,
               qty_col: int, unit: str) -> tuple[str, list[str]]:
    import openpyxl

    wb = openpyxl.load_workbook(xlsx, data_only=True)
    ws = wb[sheet] if sheet else wb[wb.sheetnames[0]]
    parts, skipped = [], []
    for row in ws.iter_rows(min_row=header_row + 1, values_only=True):
        def cell(i):
            if i >= len(row) or row[i] is None:
                return ""
            return str(row[i]).strip()

        name, desc, qty = cell(name_col), cell(desc_col), cell(qty_col)
        if not name or not qty:
            continue
        if any(k in desc for k in SKIP_WORDS) or any(k in name for k in ("光模块", "电源", "主控")):
            skipped.append(name)
            continue
        # 「名称 | 规格全文 | N台」：split_at 认第一个「|」，台数由 qty_of 从本行取
        parts.append(f"{name} | {desc} | {qty}{unit}")
    return "；".join(parts), skipped


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--xlsx", required=True)
    ap.add_argument("--name", required=True, help="案例编号，用于输出文件名")
    ap.add_argument("--sheet", default=None)
    ap.add_argument("--header-row", type=int, default=1)
    ap.add_argument("--name-col", default="C", help="列字母，如 C")
    ap.add_argument("--desc-col", default="E")
    ap.add_argument("--qty-col", default="F")
    ap.add_argument("--unit", default="台")
    ap.add_argument("--out-dir", default=".local/demands")
    ap.add_argument("--parser", default="./target/debug/parse_demand_text")
    args = ap.parse_args()

    text, skipped = build_text(
        Path(args.xlsx), args.sheet, args.header_row,
        col_index(args.name_col), col_index(args.desc_col), col_index(args.qty_col), args.unit,
    )
    if not text:
        print("没抽到任何一层，检查列映射", file=sys.stderr)
        return 1

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    txt_path = out_dir / f"c{args.name}.txt"
    json_path = out_dir / f"c{args.name}.json"
    txt_path.write_text(text, encoding="utf-8")

    rc = subprocess.run([args.parser, "--text", text, "--out", str(json_path)],
                        capture_output=True, text=True)
    if rc.returncode != 0 or not json_path.exists():
        print(f"解析失败：{rc.stderr.strip()[:400]}", file=sys.stderr)
        return 1

    d = json.loads(json_path.read_text(encoding="utf-8"))
    print(f"层 {len(d['lines'])}，跳过配件 {len(skipped)} 项 → {json_path}")
    for line in d["lines"]:
        hard = [(x.get("slot"), x.get("at_least")) for x in (line.get("hard") or [])]
        print(f"  {line['label'][:24]:24s} ×{line['qty']:>3}  {hard}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
