#!/usr/bin/env python3
"""把证据清单里的真实来源网址回填到覆盖表（用户拍板：备份后改原文件）。

- 只读证据清单 .local/evidence.jsonl；只回填 verified=true 且有 source_url 的行。
- 覆盖表「型号覆盖核对」sheet 新增一列「来源网址」，按型号逐字匹配。
- 改原文件前先在同目录生成带时间戳的 .bak 备份；备份失败即中止、不写原文件。
- 本脚本不改 AGENTS.md / contracts / 任何仓库内业务数据。
"""

from __future__ import annotations

import argparse
import shutil
from datetime import datetime
from pathlib import Path

DEFAULT_COVERAGE = Path("/Users/CyberTrek/Desktop/交接/官网参数与受控字段总表.xlsx")
DEFAULT_EVIDENCE = Path(__file__).resolve().parent.parent / ".local" / "evidence.jsonl"
SHEET = "型号覆盖核对"
COLUMN = "来源网址"


def main() -> int:
    ap = argparse.ArgumentParser(description="来源网址回填（先备份后改原文件）")
    ap.add_argument("--coverage", type=Path, default=DEFAULT_COVERAGE)
    ap.add_argument("--evidence", type=Path, default=DEFAULT_EVIDENCE)
    ap.add_argument("--dry-run", action="store_true", help="只报告将改动什么，不写文件")
    args = ap.parse_args()

    if not args.coverage.exists():
        raise SystemExit(f"覆盖表不存在: {args.coverage}")
    if not args.evidence.exists():
        raise SystemExit(f"证据清单不存在: {args.evidence}")

    import json

    import openpyxl

    urls: dict[str, str] = {}
    for line in args.evidence.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        if row.get("verified") is True and row.get("source_url"):
            urls[str(row.get("model") or "").strip()] = str(row["source_url"]).strip()
    print(f"证据清单中 verified=true 且含网址: {len(urls)} 行")

    wb = openpyxl.load_workbook(args.coverage)
    if SHEET not in wb.sheetnames:
        raise SystemExit(f"覆盖表缺少 sheet {SHEET!r}: {wb.sheetnames}")
    ws = wb[SHEET]
    header = [c.value for c in ws[1]]
    if COLUMN in header:
        col_idx = header.index(COLUMN) + 1
        print(f"列 {COLUMN!r} 已存在（第 {col_idx} 列），将覆盖其内容")
    else:
        col_idx = len(header) + 1
        print(f"将新增列 {COLUMN!r} 到第 {col_idx} 列")

    matched = 0
    targets: list[tuple[int, str]] = []
    for r in range(2, ws.max_row + 1):
        model = str(ws.cell(row=r, column=2).value or "").strip()
        if model in urls:
            matched += 1
            targets.append((r, urls[model]))
    print(f"覆盖表可回填行: {matched} / {ws.max_row - 1}")
    if args.dry_run:
        print("dry-run：未写任何文件")
        return 0
    if not matched:
        print("无可回填行，未写文件")
        return 0

    stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
    backup = args.coverage.with_suffix(args.coverage.suffix + f".bak-{stamp}")
    shutil.copy2(args.coverage, backup)
    if not backup.exists() or backup.stat().st_size != args.coverage.stat().st_size:
        raise SystemExit(f"备份失败或大小不一致，中止写入: {backup}")
    print(f"备份完成: {backup}")

    ws.cell(row=1, column=col_idx, value=COLUMN)
    for r, url in targets:
        ws.cell(row=r, column=col_idx, value=url)
    wb.save(args.coverage)
    print(f"已回填 {matched} 行到 {args.coverage}")
    print(f"备份保留在: {backup}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
