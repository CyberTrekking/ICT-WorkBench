#!/usr/bin/env python3
"""生成「重要参数字段清单」（D-410 / D-416）。

**产出不入库**：这份清单是从「用户参数总表 + 官网接口 dump」合并出来的**参数库字段**，
按 R-18 属业务数据；且官网原始参数名里带厂商字样（如 RERP/REUP/SNC/WIS 的官方全称、
以及两个「<厂商>APP 管理」类名字），入库即触发 R-03 品牌中性红线。
所以仓库只放本脚本，清单写到本地 `.local/`，开源版首次运行由使用者自己生成。

口径（D-410，用户当场定）：
  重要 = 「采集目标 + 引擎可见」，**不是「必须有值」**。
  来源两路：① 参数总表子表 `参数总表_官网逐字` 里「标记=重要」；② 官网 dump 自带层级 L1/L2。
  去重后整份写 important=1。缺值不算缺陷（验收按 D-411：需求用到的参数才有值要求）。

用法：
  python3 scripts/gen_param_fields.py                      # 用默认路径
  python3 scripts/gen_param_fields.py --table 表.xlsx --dump .local/spec-dump --out .local/x.tsv
"""
from __future__ import annotations

import argparse
import collections
import csv
import glob
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / ".local" / "param-field-important.tsv"
DEFAULT_DUMP = ROOT / ".local" / "spec-dump"

# 参数名里存在内嵌换行（实测 2 条）。TSV 一行一条，换行会把一行劈成两行，
# 所以统一把空白压成单个空格——这是展示与检索用的名字，压缩不改变语义。
WS = re.compile(r"\s+")
RANK = {"重要": 3, "一般": 2, "未标记": 1, None: 0}


def norm(name) -> str:
    return WS.sub(" ", str(name or "")).strip()


def read_table(path: Path) -> tuple[dict[str, str], int]:
    """返回 {参数名: 最高标记} 与数据行数。标记取「重要 > 一般 > 未标记」。"""
    import openpyxl

    wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
    # 子表名固定，不按序号——表结构变了要当场报错，而不是悄悄读错表。
    ws = wb["参数总表_官网逐字"]
    rows = list(ws.iter_rows(values_only=True))
    head = [str(c or "").strip() for c in rows[0]]
    try:
        ni = head.index("参数名")
        mi = head.index("标记")
    except ValueError as e:  # pragma: no cover - 表结构变化时的人工提示
        raise SystemExit(f"表头缺少必需列（参数名 / 标记）：{head}") from e
    marks: dict[str, str] = {}
    for r in rows[1:]:
        name = norm(r[ni])
        if not name:
            continue
        m = r[mi]
        if name not in marks or RANK.get(m, 0) > RANK.get(marks[name], 0):
            marks[name] = m
    return marks, len(rows) - 1


def read_dump(dump_dir: Path) -> dict[str, int]:
    """返回 {参数名: 官网最高层级(数字越小越重要)}。只认 title + level(int)。"""
    web: dict[str, int] = {}
    for f in glob.glob(str(dump_dir / "*.json")):
        try:
            d = json.load(open(f, encoding="utf-8"))
        except (json.JSONDecodeError, OSError):
            continue
        data = d.get("data")
        if not isinstance(data, dict):
            continue
        for it in data.get("specItems", []):
            title = norm(it.get("title"))
            lv = it.get("level")
            if not title or not isinstance(lv, int):
                continue
            if lv < web.get(title, 99):
                web[title] = lv
    return web


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--table", default=os.environ.get("SPEC_COVERAGE_XLSX", ""),
                    help="官网参数与受控字段总表.xlsx（默认读 SPEC_COVERAGE_XLSX）")
    ap.add_argument("--dump", default=str(DEFAULT_DUMP), help="官网接口 dump 目录")
    ap.add_argument("--out", default=str(DEFAULT_OUT), help="输出 TSV（默认 .local/）")
    a = ap.parse_args(argv)

    if not a.table:
        return err("没有指定参数总表：用 --table 或设置 SPEC_COVERAGE_XLSX")

    marks, nrows = read_table(Path(a.table))
    dump_dir = Path(a.dump)
    if not dump_dir.is_dir():
        return err(f"dump 目录不存在：{dump_dir}（没有它就只能拿到表侧那一半）")

    table_imp = {k for k, v in marks.items() if v == "重要"}
    web = read_dump(dump_dir)
    web_imp = {k for k, v in web.items() if v <= 2}
    if not table_imp or not web_imp:
        return err(f"有一侧是空的（表侧 {len(table_imp)} / 官网侧 {len(web_imp)}），不写文件")

    merged = sorted(table_imp | web_imp)
    out = Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    # 先写临时文件再改名：中途被打断不会留下半份清单（下游按「文件存在」判断可用性）。
    tmp = out.with_suffix(out.suffix + ".tmp")
    with open(tmp, "w", encoding="utf-8", newline="") as fh:
        w = csv.writer(fh, delimiter="\t", lineterminator="\n")
        w.writerow(["field_id", "label", "target_space_version", "nullable",
                    "important", "source", "web_level"])
        for name in merged:
            src = []
            if name in table_imp:
                src.append("table")
            if name in web_imp:
                src.append("web")
            w.writerow(["zh:" + name, name, 1, 1, 1,
                        "+".join(src), f"L{web[name]}" if name in web else ""])
    tmp.replace(out)

    both = len(table_imp & web_imp)
    print(f"表侧重要 {len(table_imp)} / 官网 L1∪L2 {len(web_imp)} / 交集 {both} / 合并 {len(merged)}")
    print(f"表数据行 {nrows}；写出 {out}（未入库）")
    return 0


def err(msg: str) -> int:
    print(f"错误：{msg}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
