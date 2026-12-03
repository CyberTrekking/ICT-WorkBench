#!/usr/bin/env python3
"""生成 200 条 golden 的「等价解填空表」（只造表，不代填任何判据或型号）。

表落在 `.local/golden-adjudication-form.csv`（已被 gitignore，含真实型号，R-18 不入库）。
用户只需填 `equivalent_allowed`（英文逗号分隔）与可选 `note`；留空 = 只认原值。

用法：
  python3 scripts/make_adjudication_form.py
  python3 scripts/make_adjudication_form.py --force   # 需 stdin 输入 OVERWRITE
"""

from __future__ import annotations

import argparse
import csv
import sys
from pathlib import Path

from golden_common import ROOT, load_golden

FORM_PATH = ROOT / ".local" / "golden-adjudication-form.csv"
HEADERS = (
    "row_id",
    "model",
    "series",
    "existing_conclusion",
    "equivalent_allowed",
    "note",
)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="生成 golden 裁定填空表")
    parser.add_argument("--force", action="store_true", help="覆盖已存在的表（需输入 OVERWRITE）")
    args = parser.parse_args(argv)

    if FORM_PATH.exists() and not args.force:
        print(f"已存在，跳过（加 --force 覆盖）: {FORM_PATH}")
        return 0

    if FORM_PATH.exists() and args.force:
        answer = input("将覆盖现有表，输入 OVERWRITE 确认: ").strip()
        if answer != "OVERWRITE":
            print("未确认，取消。")
            return 2

    rows, source, _ = load_golden()
    if len(rows) != 200:
        print(f"STOP: 源数据 {len(rows)} 行，期望 200 行；不生成表。", file=sys.stderr)
        return 1

    FORM_PATH.parent.mkdir(parents=True, exist_ok=True)
    empty = 0
    seen: set[str] = set()
    with FORM_PATH.open("w", encoding="utf-8-sig", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(HEADERS)
        for index, record in enumerate(rows, start=1):
            row_id = str(record.get("编号", "")).strip() or f"{index:03d}"
            if row_id in seen:
                print(f"STOP: row_id 重复 {row_id}；不生成表。", file=sys.stderr)
                return 1
            seen.add(row_id)
            model = str(record.get("expected_top1", "")).strip()
            if not model:
                print(f"STOP: row_id {row_id} 型号为空；不生成表。", file=sys.stderr)
                return 1
            writer.writerow(
                [
                    row_id,
                    model,
                    str(record.get("series_auto", "")).strip(),
                    str(record.get("conclusion", "")).strip(),
                    "",
                    "",
                ]
            )
            empty += 1

    print(f"已生成: {FORM_PATH}")
    print(f"数据源: {source}")
    print(f"总行数: {len(seen)}（另含表头 1 行）")
    print(f"equivalent_allowed 为空的行数: {empty}（初始应为 200 = 全部只认原值）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
