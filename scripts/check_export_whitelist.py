#!/usr/bin/env python3
"""D-770 对外报价字段白名单与列值口径机检（双侧实证，自测接 ci_local）。

对外只给客户要看的栏目：
  层 / 型号 / 数量 / 单价 / 金额 / 满足情况 / 偏离说明 / 不属本报价范围 / 价格性质 / 缺口处置 / 找谁要
禁用：来源链接、置信度、成本、客户标识、OCR 原文、内部说明等。
满足情况只许「满足 / 偏离 / 待确认」；价格性质只许「准价 / 概算」；
缺口处置只许「阻断 / 库外自购 / 有替代方案 / 降档已配 / 待确认 / 说明」，且有缺口必须写明找谁要。

用法：
  python3 scripts/check_export_whitelist.py --file out-economy.external.csv
  python3 scripts/check_export_whitelist.py --self-test
退出码：有问题 1，通过 0。
"""
import argparse
import csv
import sys
from pathlib import Path

ALLOWED_EXTERNAL_COLUMNS = [
    "层", "型号", "数量", "单价", "金额", "满足情况",
    "偏离说明", "不属本报价范围", "价格性质", "缺口处置", "找谁要",
]
VALID_STATUS = {"满足", "偏离", "待确认"}
VALID_PRICE_NATURE = {"准价", "概算"}
VALID_GAP = {"阻断", "库外自购", "有替代方案", "降档已配", "待确认", "说明"}

# 表头里出现这些词即视为把内部列带出去了
FORBIDDEN_HEADER_WORDS = ["成本", "来源", "置信度", "客户", "ocr", "内部", "file_id", "原始", "可降", "可省"]
# 单元格里不得出现的禁用内容（大小写无关）
FORBIDDEN_CELL_WORDS = [
    "成本", "未知（报价单无成本价）", "来源", "http://", "https://", "置信度",
    "客户标识", "客户名称", "客户编号", "ocr", "file_id", "内部说明",
    "可降", "可省",
]


def check_external_rows(header: list[str], rows: list[list[str]]) -> list[str]:
    """返回错误列表；空列表 = 通过。rows 不含表头。"""
    errors: list[str] = []
    if header != ALLOWED_EXTERNAL_COLUMNS:
        errors.append(f"表头不符合 D-770 对外白名单：{header}（要 {ALLOWED_EXTERNAL_COLUMNS}）")
        return errors
    for h in header:
        low = str(h).lower()
        for bad in FORBIDDEN_HEADER_WORDS:
            if bad in low:
                errors.append(f"表头出现禁用列词「{bad}」：{h}")
    for i, row in enumerate(rows, start=2):
        if len(row) != len(ALLOWED_EXTERNAL_COLUMNS):
            errors.append(f"第 {i} 行列数不对：{len(row)}（要 {len(ALLOWED_EXTERNAL_COLUMNS)}）")
            continue
        for cell in row:
            s = "" if cell is None else str(cell)
            low = s.lower()
            for bad in FORBIDDEN_CELL_WORDS:
                if bad in low:
                    errors.append(f"第 {i} 行出现禁用内容「{bad}」：{s!r}")
        model = str(row[1]).strip()
        oos = str(row[7]).strip()
        status = str(row[5]).strip()
        nature = str(row[8]).strip()
        gap = str(row[9]).strip()
        who = str(row[10]).strip()
        is_oos_row = model == "" and oos != ""
        if is_oos_row:
            if gap != "库外自购":
                errors.append(f"第 {i} 行库外行缺口处置应为「库外自购」，实得 {gap!r}")
            if not who:
                errors.append(f"第 {i} 行库外行必须写明找谁要")
            continue
        if status not in VALID_STATUS:
            errors.append(f"第 {i} 行满足情况只能 满足/偏离/待确认，实得 {status!r}")
        if nature not in VALID_PRICE_NATURE:
            errors.append(f"第 {i} 行价格性质只能 准价/概算，实得 {nature!r}")
        if gap and gap not in VALID_GAP:
            errors.append(f"第 {i} 行缺口处置不在六类口径内：{gap!r}")
        if gap and not who:
            errors.append(f"第 {i} 行有缺口处置「{gap}」却没写明找谁要")
    return errors


def check_csv_file(path: str) -> list[str]:
    p = Path(path)
    if not p.exists():
        return [f"读不到 {p}"]
    with p.open(encoding="utf-8-sig", newline="") as f:
        all_rows = [r for r in csv.reader(f) if r]
    if not all_rows:
        return [f"{p} 是空的"]
    return check_external_rows(all_rows[0], all_rows[1:])


def self_test() -> int:
    good_header = list(ALLOWED_EXTERNAL_COLUMNS)
    good_rows = [
        ["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "", "", "准价", "", ""],
        ["接入", "SKU-B", "1", "300.00", "300.00", "偏离", "上联速率：低于需求，需求 10G 实配 1G；依据：库内无满足成品；影响：带宽受限", "", "概算", "待确认", "客户确认"],
        ["", "", "", "", "", "", "", "监控摄像机 × 8", "", "库外自购", "客户自行采购（不属本报价范围）"],
    ]
    errs = check_external_rows(good_header, good_rows)
    if errs:
        print("SELFTEST_FAIL 好样例被误判：", errs)
        return 1

    bad_cases: list[tuple[str, list[str], list[list[str]]]] = [
        ("成本列", [*good_header[:4], "成本价", *good_header[5:]], good_rows),
        ("来源列", [*good_header[:7], "来源", *good_header[8:]], good_rows),
        ("置信度列", [*good_header, "置信度"], good_rows),
        ("URL 外泄", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "见 https://x.invalid", "", "准价", "", ""]]),
        ("成本字样", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "成本 8 元", "", "准价", "", ""]]),
        ("裸来源字眼", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "来源：内部报价单", "", "准价", "", ""]]),
        ("客户标识", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "客户标识 C-1", "", "准价", "", ""]]),
        ("OCR 原文", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "OCR 原文：24口", "", "准价", "", ""]]),
        ("内部说明", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "内部说明：别发", "", "准价", "", ""]]),
        ("可降参考字样", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "可降参考：去掉两率可省 3000", "", "准价", "", ""]]),
        ("可省字样", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "可省 3000 元", "", "准价", "", ""]]),
        ("可降合计列", [*good_header, "可降合计"], good_rows),
        ("状态词超纲", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "不满足", "", "", "准价", "", ""]]),
        ("价格性质超纲", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "满足", "", "", "参考价", "", ""]]),
        ("缺口处置超纲", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "偏离", "差口", "", "准价", "随便写", "客户确认"]]),
        ("有缺口没写找谁要", good_header, [["接入", "SKU-A", "1", "10.00", "10.00", "偏离", "差口", "", "准价", "待确认", ""]]),
        ("库外行没写找谁要", good_header, [["", "", "", "", "", "", "", "监控摄像机 × 8", "", "库外自购", ""]]),
    ]
    for name, header, rows in bad_cases:
        if not check_external_rows(header, rows):
            print(f"SELFTEST_FAIL 负向样例未拦住：{name}")
            return 1
    print(f"EXPORT_WHITELIST_SELFTEST_OK（好样例过 / {len(bad_cases)} 个负向样例全部拦住，含裸「来源」与可降/可省）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--file")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not a.file:
        ap.error("--file 必填（或使用 --self-test）")
    errs = check_csv_file(a.file)
    if errs:
        for e in errs:
            print(f"FAIL {e}")
        return 1
    print(f"EXPORT_WHITELIST_OK：{a.file}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
