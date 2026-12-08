#!/usr/bin/env python3
"""把 golden 案例集里的「需求原文 + 人工裁定型号」抽成案例库行（D-446）。

只做搬运，不做判断：有裁定型号的进 verified（可做排序参考），
没裁定的进 audit（只留痕）。裁定人写进 source 以便追溯。
"""
import csv, sys, pathlib
import openpyxl

SRC = pathlib.Path.home() / "Desktop/交接/golden案例集.xlsx"
OUT = pathlib.Path(".local/case-rows.csv")
SOURCE = "golden案例集.xlsx / 人工逐行裁定 user-self@2026-12-03"


def main() -> int:
    if not SRC.exists():
        print(f"缺源文件：{SRC}", file=sys.stderr)
        return 2
    wb = openpyxl.load_workbook(SRC, read_only=True, data_only=True)
    ws = wb["空白案例集"]
    rows, verified, audit = [], 0, 0
    for r in ws.iter_rows(min_row=2, values_only=True):
        cid, scene, demand, top1 = (r[0], r[1], r[2], r[3])
        if not demand:
            continue
        cid = str(cid).strip() if cid else ""
        if not cid:
            continue
        has = top1 is not None and str(top1).strip() != ""
        if has:
            verified += 1
        else:
            audit += 1
        rows.append(
            {
                "case_id": cid,
                "scene": (str(scene).strip() if scene else ""),
                "demand_text": str(demand).strip(),
                "solution": (str(top1).strip() if has else ""),
                "channel": "verified" if has else "audit",
                "level": 1 if has else 0,
                "source": SOURCE,
            }
        )
    OUT.parent.mkdir(parents=True, exist_ok=True)
    with OUT.open("w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=list(rows[0].keys()))
        w.writeheader()
        w.writerows(rows)
    print(f"写出 {OUT}：{len(rows)} 行（verified {verified} / audit {audit}）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
