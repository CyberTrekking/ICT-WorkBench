#!/usr/bin/env python3
"""D-770：在客户原 Excel 右侧空列补「对外报价」列（xlsx，不含成本）。

用户 2026-12-17 拍板口径：
- 只处理 Excel（.xlsx）；
- 原表格式、公式、行序、序号、已有单元格一字不动，只在右侧空列补列；
- **按表头名字认列**，认不出 / 两行表头 / 合并表头 / 列名重复，一律不猜列，停下提示；
- 只收 D-770 对外报价 CSV（11 列客户白名单，不含成本/来源/置信度/客户标识/OCR/内部说明）；
- 追加列：型号 / 数量 / 单价 / 金额 / 满足情况 / 偏离说明 / 不属本报价范围 / 价格性质 / 缺口处置 / 找谁要；
- 失败不留旧同名输出，不留临时文件；每次导出追加本机审计（append-only，不联网）。
- 原表含图表 / 图片 / 绘图对象 / 嵌入对象：导出前明确阻断（不静默丢）；含条件格式 /
  数据有效性 / 命名区域：保存前后核数量和语义快照，未原样保留就停下。

用法：
  python3 scripts/export_customer_xlsx.py --in out-economy.external.csv --base 客户原表.xlsx --out 对外报价.xlsx
  python3 scripts/export_customer_xlsx.py --self-test
退出码：认不出列/两行表头/对不上行/混入成本 → 1。
"""
import argparse
import copy
import os
import re
import sys
import tempfile
import zipfile
from pathlib import Path

try:
    from openpyxl import load_workbook
    from openpyxl.utils import get_column_letter
except ImportError:
    print("缺少 openpyxl：pip install openpyxl（仅导出用到，不影响引擎）", file=sys.stderr)
    raise SystemExit(2)

from check_export_whitelist import FORBIDDEN_CELL_WORDS, check_external_rows
from delivery_audit import DEFAULT_AUDIT_LOG, append_export_audit, fingerprint_files
from export_xlsx import EXTERNAL_HEADER, read_csv

NAME_ALIASES = ["名称", "设备名称", "货物名称", "产品名称", "品名", "物料名称", "软件名称", "设备/材料名称", "工程名称"]
QTY_ALIASES = ["数量", "台数", "数量（台）", "数量(台)", "数量（套）", "数量(套)", "数量（个）", "数量(个)", "数 量"]
MODEL_ALIASES = ["型号", "规格型号", "产品型号", "品牌型号", "设备型号", "型号规格"]

APPEND_COLUMNS = ["型号", "数量", "单价", "金额", "满足情况", "偏离说明", "不属本报价范围", "价格性质", "缺口处置", "找谁要"]
VALID_STATUS = {"满足", "偏离", "待确认"}
VALID_PRICE = {"准价", "概算"}
VALID_GAP = {"阻断", "库外自购", "有替代方案", "降档已配", "待确认", "说明"}


def _norm(v) -> str:
    if v is None:
        return ""
    return str(v).strip().replace(" ", "").replace("\u3000", "").replace("\n", "").replace("\r", "").rstrip("*：:")


PRESERVED_FEATURE_LABELS = {
    "conditional_formatting": "条件格式",
    "data_validations": "数据有效性",
    "defined_names": "命名区域",
}


def _xlsx_package_features(path: Path) -> dict:
    """直接看 xlsx 包里的部件/XML，检查 openpyxl 建模未必完整覆盖的原表内容。

    图表 / 图片 / 绘图对象 / 嵌入对象 / 数据透视表 / 批注 / ActiveX 控件属性：
    openpyxl 读入再保存可能丢或改，导出前直接阻断（D-773 补透视表/批注/ctrlProps）；
    条件格式 / 数据有效性 / 命名区域：openpyxl 通常能保留，但保存后必须再查一次，
    数量不一致就停下（不能静默丢客户原表内容）。
    """
    try:
        with zipfile.ZipFile(path) as z:
            names = z.namelist()
            charts = sorted(n for n in names if n.startswith(("xl/charts/", "xl/chartsheets/")))
            drawings = sorted(n for n in names if n.startswith("xl/drawings/"))
            media = sorted(n for n in names if n.startswith("xl/media/"))
            embeddings = sorted(n for n in names if n.startswith(("xl/embeddings/", "xl/activeX/")))
            pivot_tables = sorted(
                n for n in names
                if n.startswith(("xl/pivotTables/", "xl/pivotCache/", "xl/pivotCaches/"))
            )
            comments = sorted(
                n for n in names
                if n.startswith(("xl/comments", "xl/threadedComments/"))
            )
            ctrl_props = sorted(n for n in names if n.startswith("xl/ctrlProps/"))
            cf = dv = 0
            for n in names:
                if n.startswith("xl/worksheets/") and n.endswith(".xml"):
                    xml = z.read(n).decode("utf-8", "ignore")
                    cf += len(re.findall(r"<conditionalFormatting\b", xml))
                    dv += len(re.findall(r"<dataValidation\b", xml))
            defined = 0
            if "xl/workbook.xml" in names:
                wb_xml = z.read("xl/workbook.xml").decode("utf-8", "ignore")
                defined = len(re.findall(r"<definedName\b", wb_xml))
    except (zipfile.BadZipFile, OSError) as e:
        raise ValueError(f"客户原表不是可读的 .xlsx（包打不开：{e}）") from e
    return {
        "charts": charts,
        "drawings": drawings,
        "media": media,
        "embeddings": embeddings,
        "pivot_tables": pivot_tables,
        "comments": comments,
        "ctrl_props": ctrl_props,
        "conditional_formatting": cf,
        "data_validations": dv,
        "defined_names": defined,
    }


def _verify_preserved_features(before: dict, after: dict) -> None:
    """保存前后的条件格式 / 数据有效性 / 命名区域数量必须一致；少一处就停下，不静默丢。"""
    for key, label in PRESERVED_FEATURE_LABELS.items():
        b, a = before.get(key, 0), after.get(key, 0)
        if b != a:
            raise ValueError(
                f"客户原表含{label}（原 {b} 处 / 导出后 {a} 处），保存后未能原样保留，已停下不导出"
            )


def _find_header(ws) -> tuple[int, int, int, int]:
    """按表头名字认列：返回 (表头行号, 名称列, 数量列, 型号列或0)。认不出/两行表头就停。"""
    name_set = {_norm(a) for a in NAME_ALIASES}
    qty_set = {_norm(a) for a in QTY_ALIASES}
    model_set = {_norm(a) for a in MODEL_ALIASES}
    max_scan = min(ws.max_row or 0, 30)
    candidates: list[int] = []
    for r in range(1, max_scan + 1):
        vals = {_norm(ws.cell(row=r, column=c).value) for c in range(1, (ws.max_column or 0) + 1)}
        if vals & name_set and vals & qty_set:
            candidates.append(r)
    if not candidates:
        for mr in ws.merged_cells.ranges:
            row_vals = {_norm(ws.cell(row=mr.min_row, column=c).value) for c in range(1, (ws.max_column or 0) + 1)}
            if row_vals & (name_set | qty_set | model_set):
                raise ValueError(f"表头有合并单元格（疑似两行表头），不猜列，停下提示")
        raise ValueError("认不出表头：按表头名字找不到「名称」和「数量」列（不按列序号猜，停下提示）")
    if len(candidates) > 1:
        raise ValueError(f"疑似两行表头/重复表头：第 {candidates} 行都像表头，不猜列，停下提示")
    hr = candidates[0]
    # 表头行有合并单元格 → 不猜列（常见两行表头第一行横向合并）
    for mr in ws.merged_cells.ranges:
        if mr.min_row <= hr <= mr.max_row:
            raise ValueError(f"表头第 {hr} 行有合并单元格（疑似两行表头），不猜列，停下提示")
    # 下一行若在表头空列处有值，或再次出现表头别名 → 两行表头
    if hr + 1 <= ws.max_row:
        for c in range(1, (ws.max_column or 0) + 1):
            hval = _norm(ws.cell(row=hr, column=c).value)
            nval = _norm(ws.cell(row=hr + 1, column=c).value)
            if nval and (not hval or nval in (name_set | qty_set | model_set)):
                raise ValueError(f"第 {hr + 1} 行疑似第二行表头（不猜列），停下提示")
    name_col = qty_col = model_col = 0
    for c in range(1, (ws.max_column or 0) + 1):
        h = _norm(ws.cell(row=hr, column=c).value)
        if h in name_set:
            if name_col:
                raise ValueError(f"表头「名称」列重复（第 {name_col} 列与第 {c} 列），不猜列")
            name_col = c
        if h in qty_set:
            if qty_col:
                raise ValueError(f"表头「数量」列重复（第 {qty_col} 列与第 {c} 列），不猜列")
            qty_col = c
        if h in model_set:
            if model_col:
                raise ValueError(f"表头「型号」列重复（第 {model_col} 列与第 {c} 列），不猜列")
            model_col = c
    if not name_col or not qty_col:
        raise ValueError("表头缺少「名称」或「数量」列，不猜列，停下提示")
    return hr, name_col, qty_col, model_col


def _snapshot(wb):
    """记录原工作簿全部单元格值/公式与关键样式，供落盘后核对「一字不动」。"""
    snap = {}
    for ws in wb.worksheets:
        cells = {}
        for row in ws.iter_rows():
            for c in row:
                if c.value is None and not c.has_style:
                    continue
                cells[c.coordinate] = (
                    c.value,
                    c.number_format,
                    c.font.bold,
                    c.font.name,
                    c.font.sz,
                    c.fill.fill_type,
                    str(c.fill.fgColor.rgb),
                    c.alignment.horizontal,
                )
        snap[ws.title] = {
            "cells": cells,
            "max_row": ws.max_row,
            "max_column": ws.max_column,
            "merges": sorted(str(r) for r in ws.merged_cells.ranges),
            "widths": {k: v.width for k, v in ws.column_dimensions.items()},
        }
    return snap


def _check_unchanged(before, wb) -> None:
    if list(before.keys()) != wb.sheetnames[:len(before)]:
        raise ValueError("原工作表名/顺序被改动")
    for name in before:
        ws = wb[name]
        b = before[name]
        if ws.max_row != b["max_row"]:
            raise ValueError(f"原表 {ws.title} 行数被改动：{b['max_row']} → {ws.max_row}")
        if ws.max_column < b["max_column"]:
            raise ValueError(f"原表 {ws.title} 列被删：{b['max_column']} → {ws.max_column}")
        if sorted(str(r) for r in ws.merged_cells.ranges) != b["merges"]:
            raise ValueError(f"原表 {ws.title} 合并单元格被改动")
        for coord, exp in b["cells"].items():
            c = ws[coord]
            got = (c.value, c.number_format, c.font.bold, c.font.name, c.font.sz, c.fill.fill_type, str(c.fill.fgColor.rgb), c.alignment.horizontal)
            if got != exp:
                raise ValueError(f"原表 {ws.title}!{coord} 被改动：{exp!r} → {got!r}")


def _feature_snapshot(wb) -> dict:
    """用 openpyxl 对象取条件格式/数据有效性/命名区域的语义快照，落盘后逐项比对。"""
    sheets = {}
    for ws in wb.worksheets:
        cfs = []
        for cf in ws.conditional_formatting:
            rules = []
            for rule in cf.rules:
                rules.append((
                    type(rule).__name__,
                    getattr(rule, "type", None),
                    getattr(rule, "operator", None),
                    tuple(str(x) for x in (getattr(rule, "formula", None) or [])),
                    getattr(rule, "text", None),
                    getattr(rule, "stopIfTrue", None),
                    str(getattr(rule, "dxf", None)),
                ))
            cfs.append((str(cf.sqref), tuple(sorted(rules, key=repr))))
        dvs = []
        for dv in ws.data_validations.dataValidation:
            dvs.append((
                str(dv.sqref),
                getattr(dv, "type", None),
                getattr(dv, "operator", None),
                str(getattr(dv, "formula1", None)),
                str(getattr(dv, "formula2", None)),
                bool(getattr(dv, "allow_blank", False)),
                bool(getattr(dv, "showErrorMessage", False)),
                getattr(dv, "error", None),
                getattr(dv, "prompt", None),
            ))
        sheets[ws.title] = {
            "conditional_formatting": tuple(sorted(cfs, key=repr)),
            "data_validations": tuple(sorted(dvs, key=repr)),
        }
    names = tuple(sorted((str(k), str(getattr(v, "attr_text", ""))) for k, v in wb.defined_names.items()))
    return {"sheets": sheets, "defined_names": names}


def _check_features_unchanged(before: dict, wb) -> None:
    got = _feature_snapshot(wb)
    for key, label in PRESERVED_FEATURE_LABELS.items():
        if key == "defined_names":
            if got["defined_names"] != before["defined_names"]:
                raise ValueError(f"客户原表含{label}，保存后内容未能原样保留，已停下不导出")
            continue
        for name, b in before["sheets"].items():
            if name in got["sheets"] and got["sheets"][name][key] != b[key]:
                raise ValueError(f"客户原表 {name} 含{label}，保存后内容未能原样保留，已停下不导出")


def _value_for(col: str, raw: str):
    s = "" if raw is None else str(raw).strip()
    if s == "":
        return None
    if col == "数量":
        try:
            return int(s)
        except ValueError:
            return s
    if col in ("单价", "金额"):
        try:
            return float(s)
        except ValueError:
            return s
    return s


def _audit(audit_log: str | None, csv_path: str, success: bool, reason: str) -> None:
    if not audit_log:
        return
    try:
        append_export_audit(audit_log, "客户原表加列", "对外报价", fingerprint_files([csv_path]), success, reason)
    except Exception as e:
        raise ValueError(f"本机导出审计写入失败：{e}（{audit_log}）") from e


def append_to_customer_xlsx(
    src_xlsx: str,
    out_xlsx: str,
    external_csv: str,
    sheet: str | None = None,
    audit_log: str | None = None,
) -> int:
    """在客户原表右侧空列补对外报价列；返回写入的报价行数。失败不留旧结果。"""
    src = Path(src_xlsx)
    out = Path(out_xlsx)
    csv_path = Path(external_csv)
    tmp = Path(str(out) + ".tmp.xlsx")
    try:
        if src.suffix.lower() != ".xlsx":
            raise ValueError(f"只处理 Excel（.xlsx），不收 {src.suffix or '无后缀'} 文件")
        if out.resolve() == src.resolve():
            raise ValueError("输出不能覆盖客户原表（原表必须一字不动，请换一个输出路径）")
        for stale in (tmp, Path(str(out) + ".tmp"), out):
            try:
                stale.unlink()
            except FileNotFoundError:
                pass
            except OSError as e:
                raise ValueError(f"清理旧导出 {stale} 失败：{e}") from e
        if not src.exists():
            raise ValueError(f"读不到客户原表 {src}")
        if not csv_path.exists():
            raise ValueError(f"读不到对外报价 CSV {csv_path}")

        # 先查原表包内 openpyxl 可能丢/改的内容；有图表/图片/绘图/嵌入对象直接阻断，不静默丢。
        src_features = _xlsx_package_features(src)
        unsupported = (
            src_features["charts"]
            + src_features["drawings"]
            + src_features["media"]
            + src_features["embeddings"]
            + src_features["pivot_tables"]
            + src_features["comments"]
            + src_features["ctrl_props"]
        )
        if unsupported:
            kinds = []
            if src_features["charts"]:
                kinds.append("图表")
            if src_features["media"]:
                kinds.append("图片")
            if src_features["drawings"]:
                kinds.append("绘图对象")
            if src_features["embeddings"]:
                kinds.append("嵌入对象")
            if src_features["pivot_tables"]:
                kinds.append("数据透视表")
            if src_features["comments"]:
                kinds.append("批注")
            if src_features["ctrl_props"]:
                kinds.append("ActiveX 控件属性")
            raise ValueError(
                "客户原表含" + "/".join(kinds or ["图表/图片/绘图对象"])
                + "，加列保存无法保证原样保留，已在导出前停下不写文件；"
                "请先在 Excel 里另存去掉这些内容的原表再试"
            )

        rows, view = read_csv(csv_path)
        if view != "external":
            raise ValueError("客户原表加列只收 D-770 对外报价 CSV（不含成本）；内部核价表不能直接往客户表上加列")
        header = rows[0]
        idx = {name: i for i, name in enumerate(header)}

        wb = load_workbook(src, data_only=False)
        if sheet:
            if sheet not in wb.sheetnames:
                raise ValueError(f"客户原表没有工作表「{sheet}」")
            ws = wb[sheet]
        else:
            ws = wb.active
        header_row, name_col, qty_col, model_col = _find_header(ws)
        orig_max_col = ws.max_column
        original_names = wb.sheetnames
        before = _snapshot(wb)
        before_features = _feature_snapshot(wb)

        # 原表数据行：表头之后、任一原列有值；页脚（合计/小计/税金/总计）不算报价行
        data_rows: list[int] = []
        for r in range(header_row + 1, ws.max_row + 1):
            vals = [ws.cell(row=r, column=c).value for c in range(1, orig_max_col + 1)]
            if all(v is None or str(v).strip() == "" for v in vals):
                continue
            first = next((str(v).strip() for v in vals if v is not None and str(v).strip() != ""), "")
            if first in ("合计", "小计", "税金", "总计"):
                continue
            data_rows.append(r)

        start_col = orig_max_col + 1
        for r in range(1, ws.max_row + 1):
            for c in range(start_col, start_col + len(APPEND_COLUMNS)):
                v = ws.cell(row=r, column=c).value
                if v is not None and str(v).strip() != "":
                    raise ValueError(f"右侧目标列 {get_column_letter(c)}{r} 不是空列（已有内容），不猜落点")

        def cell_text(r: int, c: int) -> str:
            return _norm(ws.cell(row=r, column=c).value)

        writes: dict[int, dict[str, object]] = {}
        supplement: list[list[str]] = []
        quote_rows = 0
        for lineno, row in enumerate(rows[1:], start=2):
            if len(row) != len(EXTERNAL_HEADER):
                raise ValueError(f"对外 CSV 第 {lineno} 行列数不对")
            layer = row[idx["层"]].strip()
            model = row[idx["型号"]].strip()
            oos = row[idx["不属本报价范围"]].strip()
            is_oos = model == "" and oos != ""
            if is_oos:
                base = oos
                for sep in ("×", "*", " x ", " X "):
                    if sep in base:
                        base = base.split(sep)[0].strip()
                        break
                matches = [r for r in data_rows if cell_text(r, name_col) and _norm(oos).startswith(cell_text(r, name_col))]
                if len(matches) != 1:
                    matches = [r for r in data_rows if cell_text(r, name_col) == _norm(base)]
                if len(matches) > 1:
                    raise ValueError(f"对外 CSV 第 {lineno} 行「不属本报价范围：{oos}」在客户原表命中多行，不猜，请先核对")
                if len(matches) == 0:
                    supplement.append(list(row))
                    continue
                tr = matches[0]
                if tr in writes:
                    raise ValueError(f"客户原表第 {tr} 行被多条报价重复对上，不猜")
                writes[tr] = {col: _value_for(col, row[idx[col]]) for col in APPEND_COLUMNS}
                continue
            if not layer:
                raise ValueError(f"对外 CSV 第 {lineno} 行没有「层」也没有「不属本报价范围」，不猜")
            matches = [r for r in data_rows if cell_text(r, name_col) == _norm(layer)]
            if not matches and model_col and model:
                matches = [r for r in data_rows if cell_text(r, model_col) == _norm(model)]
            if len(matches) > 1:
                raise ValueError(f"对外 CSV 第 {lineno} 行「{layer} / {model}」在客户原表命中多行（{len(matches)} 行），不猜，请先核对")
            if len(matches) == 0:
                # 引擎整网补充行（如按常规补的网关 / 光模块 / 授权）不在原单里：不往原表行上乱塞，
                # 单独放进「补充报价」工作表，原表行数/顺序一字不动。
                supplement.append(list(row))
                continue
            tr = matches[0]
            if tr in writes:
                raise ValueError(f"客户原表第 {tr} 行被多条报价重复对上，不猜")
            vals = {col: _value_for(col, row[idx[col]]) for col in APPEND_COLUMNS}
            status = str(vals.get("满足情况") or "")
            nature = str(vals.get("价格性质") or "")
            gap = str(vals.get("缺口处置") or "")
            if status not in VALID_STATUS:
                raise ValueError(f"对外 CSV 第 {lineno} 行满足情况超纲：{status!r}")
            if nature not in VALID_PRICE:
                raise ValueError(f"对外 CSV 第 {lineno} 行价格性质超纲：{nature!r}")
            if gap and gap not in VALID_GAP:
                raise ValueError(f"对外 CSV 第 {lineno} 行缺口处置超纲：{gap!r}")
            writes[tr] = vals
            quote_rows += 1

        # 表头样式借原表最后一个表头单元格；只写右侧新列，不碰原单元格
        ref_hdr = ws.cell(row=header_row, column=orig_max_col)
        for j, col_name in enumerate(APPEND_COLUMNS):
            c = ws.cell(row=header_row, column=start_col + j, value=col_name)
            if ref_hdr.has_style:
                c.font = copy.copy(ref_hdr.font)
                c.fill = copy.copy(ref_hdr.fill)
                c.alignment = copy.copy(ref_hdr.alignment)
                c.border = copy.copy(ref_hdr.border)
        for tr, vals in writes.items():
            for j, col_name in enumerate(APPEND_COLUMNS):
                ws.cell(row=tr, column=start_col + j, value=vals.get(col_name))

        supplement_title = ""
        if supplement:
            maybe = check_external_rows(header, supplement)
            if maybe:
                raise ValueError(f"补充报价行不符合对外白名单：{maybe[0]}")
            supplement_title = "补充报价" if "补充报价" not in wb.sheetnames else "补充报价（原单外）"
            if supplement_title in wb.sheetnames:
                raise ValueError("客户原表已有同名补充报价工作表，不覆盖，请先核对")
            sws = wb.create_sheet(supplement_title)
            sws.append(header)
            for c in sws[1]:
                c.font = copy.copy(ref_hdr.font)
                c.fill = copy.copy(ref_hdr.fill)
            for r in supplement:
                sws.append(r)

        wb.save(tmp)
        # 落盘后先查条件格式/数据有效性/命名区域有没有被静默丢掉，再逐项复核原表与新增列。
        _verify_preserved_features(src_features, _xlsx_package_features(tmp))
        wb2 = load_workbook(tmp, data_only=False)
        try:
            expected_names = original_names + ([supplement_title] if supplement_title else [])
            if wb2.sheetnames != expected_names:
                raise ValueError("原工作表清单/顺序被改动")
            _check_unchanged(before, wb2)
            _check_features_unchanged(before_features, wb2)
            if supplement_title:
                errs_s = check_external_rows(
                    list(header),
                    [[str(c) if c is not None else "" for c in r] for r in wb2[supplement_title].iter_rows(min_row=2, values_only=True)],
                )
                if errs_s:
                    raise ValueError(f"补充报价工作表不符合白名单：{errs_s[0]}")
            ws2 = wb2[ws.title]
            if ws2.max_row != before[ws.title]["max_row"]:
                raise ValueError("原表行数被改动")
            got_head = [ws2.cell(row=header_row, column=start_col + j).value for j in range(len(APPEND_COLUMNS))]
            if got_head != APPEND_COLUMNS:
                raise ValueError(f"新增表头不对：{got_head}")
            for tr, vals in writes.items():
                for j, col_name in enumerate(APPEND_COLUMNS):
                    v = ws2.cell(row=tr, column=start_col + j).value
                    if (v if v is not None else "") != (vals.get(col_name) if vals.get(col_name) is not None else ""):
                        raise ValueError(f"新增单元格 {get_column_letter(start_col + j)}{tr} 与预期不符")
            for r in range(1, ws2.max_row + 1):
                for c in range(start_col, start_col + len(APPEND_COLUMNS)):
                    v = ws2.cell(row=r, column=c).value
                    if v is None:
                        continue
                    s = str(v).lower()
                    for bad in FORBIDDEN_CELL_WORDS:
                        if bad in s:
                            raise ValueError(f"新增列出现禁用内容「{bad}」：{v!r}")
        finally:
            wb2.close()
        os.replace(tmp, out)
        _audit(audit_log, str(csv_path), True, f"客户原表右侧加列成功：{out.name}（写入 {quote_rows} 行报价）")
        return quote_rows
    except Exception as e:
        try:
            _audit(audit_log, str(csv_path), False, str(e))
        except Exception:
            pass
        if isinstance(e, ValueError):
            raise
        raise ValueError(str(e)) from e
    finally:
        try:
            tmp.unlink()
        except FileNotFoundError:
            pass
        except OSError:
            pass


def _write_csv(path: Path, header: list[str], rows: list[list[str]]) -> None:
    import csv
    with path.open("w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(header)
        w.writerows(rows)


def self_test() -> int:
    from openpyxl import Workbook
    from openpyxl.chart import BarChart, Reference
    from openpyxl.formatting.rule import CellIsRule
    from openpyxl.styles import Font, PatternFill
    from openpyxl.workbook.defined_name import DefinedName
    from openpyxl.worksheet.datavalidation import DataValidation

    with tempfile.TemporaryDirectory(prefix="customer-xlsx-selftest-") as td:
        d = Path(td)
        audit = d / "audit.jsonl"
        src = d / "客户原表.xlsx"
        csv_path = d / "out-economy.external.csv"
        out = d / "对外报价.xlsx"

        wb = Workbook()
        ws = wb.active
        ws.title = "客户清单"
        # 列顺序打乱（数量在名称前），证明按表头名字认列而不是按列号
        ws.append(["序号", "数量", "名称", "规格型号", "原表公式", "备注"])
        ws.append([1, 2, "接入", "旧型号A", "=B2*10", "客户原备注"])
        ws.append([2, 1, "无线覆盖", "旧型号B", "=B3*10", None])
        ws.append([3, 8, "监控摄像机", "旧型号C", "=B4*10", None])
        for c in ws[1]:
            c.font = Font(bold=True, name="Arial", sz=12)
            c.fill = PatternFill("solid", fgColor="DDDDDD")
        ws["D2"].number_format = "@"
        ws.column_dimensions["C"].width = 20
        # 原表特殊内容：条件格式 / 数据有效性 / 命名区域（应保留并复核，不能静默丢）
        ws.conditional_formatting.add("B2:B3", CellIsRule(operator="greaterThan", formula=["0"]))
        dv = DataValidation(type="whole", operator="greaterThan", formula1="0")
        ws.add_data_validation(dv)
        dv.add("B2:B3")
        wb.defined_names.add(DefinedName("客户报价区", attr_text="'客户清单'!$C$2:$C$3"))
        wb.save(src)

        _write_csv(csv_path, EXTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "", "", "准价", "", ""],
            ["无线覆盖", "SKU-B", "1", "300.00", "300.00", "待确认", "", "", "概算", "待确认", "客户确认"],
            ["出口网关（按整网常规补的，不需要可删）", "SKU-G", "1", "100.00", "100.00", "满足", "", "", "准价", "说明", "售前复核"],
            ["", "", "", "", "", "", "", "监控摄像机 × 8", "", "库外自购", "客户自行采购（不属本报价范围）"],
        ])
        n = append_to_customer_xlsx(str(src), str(out), str(csv_path), audit_log=str(audit))
        assert n == 2, "原表命中 2 行报价；整网补充行走单独工作表"

        wb0 = load_workbook(src, data_only=False)
        wb1 = load_workbook(out, data_only=False)
        try:
            assert wb1.sheetnames == ["客户清单", "补充报价"] and wb0.sheetnames == ["客户清单"]
            w0, w1 = wb0["客户清单"], wb1["客户清单"]
            assert w1.max_row == w0.max_row == 4, "原表行数不变"
            for r in range(1, 5):
                for c in range(1, 7):
                    a, b = w0.cell(row=r, column=c), w1.cell(row=r, column=c)
                    assert a.value == b.value, f"原单元格 {a.coordinate} 被改：{a.value!r} -> {b.value!r}"
                    assert a.number_format == b.number_format
                    assert a.font.bold == b.font.bold and a.font.name == b.font.name and a.font.sz == b.font.sz
                    assert a.fill.fill_type == b.fill.fill_type and str(a.fill.fgColor.rgb) == str(b.fill.fgColor.rgb)
            assert w1["E2"].value == "=B2*10", "原公式必须原样保留"
            assert [w1.cell(row=1, column=c).value for c in range(1, 7)] == ["序号", "数量", "名称", "规格型号", "原表公式", "备注"]
            assert w1.max_column == 6 + len(APPEND_COLUMNS), "只在右侧空列补列"
            ah = [w1.cell(row=1, column=7 + j).value for j in range(len(APPEND_COLUMNS))]
            assert ah == APPEND_COLUMNS
            amap = {name: 7 + j for j, name in enumerate(APPEND_COLUMNS)}
            assert w1.cell(row=2, column=amap["型号"]).value == "SKU-A"
            assert w1.cell(row=3, column=amap["价格性质"]).value == "概算"
            assert w1.cell(row=3, column=amap["满足情况"]).value == "待确认"
            assert w1.cell(row=3, column=amap["缺口处置"]).value == "待确认"
            assert w1.cell(row=3, column=amap["找谁要"]).value == "客户确认"
            assert w1.cell(row=4, column=amap["不属本报价范围"]).value == "监控摄像机 × 8"
            assert w1.cell(row=4, column=amap["缺口处置"]).value == "库外自购"
            assert "客户自行采购" in str(w1.cell(row=4, column=amap["找谁要"]).value)
            added_flat = "\n".join(
                str(w1.cell(row=r, column=c).value or "")
                for r in range(1, w1.max_row + 1)
                for c in range(7, w1.max_column + 1)
            )
            for bad in ("成本", "来源", "置信度", "客户标识", "OCR", "内部说明", "http"):
                assert bad not in added_flat, f"新增列不得出现 {bad}"
            sw = wb1["补充报价"]
            srows = list(sw.iter_rows(values_only=True))
            assert srows[0] == tuple(EXTERNAL_HEADER)
            assert len(srows) == 2 and srows[1][1] == "SKU-G" and srows[1][0].startswith("出口网关"), "整网补充行单独进补充报价工作表，原表行数不变"
        finally:
            wb0.close()
            wb1.close()
        # 条件格式 / 数据有效性 / 命名区域：原表有的，输出必须同样保留
        f_src = _xlsx_package_features(src)
        f_out = _xlsx_package_features(out)
        for key in PRESERVED_FEATURE_LABELS:
            assert f_src[key] == f_out[key] and f_src[key] > 0, f"原表{PRESERVED_FEATURE_LABELS[key]}未原样保留：{f_src[key]} -> {f_out[key]}"

        # 审计：成功一条，字段齐全
        lines = audit.read_text(encoding="utf-8").splitlines()
        assert len(lines) == 1
        import json as _json
        rec = _json.loads(lines[0])
        assert rec["success"] is True and rec["view"] == "对外报价" and len(rec["fingerprint"]) == 64 and rec["time"].endswith("Z")
        assert rec["fingerprint_kind"] == "input-files-sha256-v1", "Python 导出审计必须标明输入文件字节指纹口径"

        # 负向 1：认不出表头（名称/数量列被改名）→ 停
        bad_hdr = d / "坏表头.xlsx"
        wb = Workbook(); ws = wb.active; ws.append(["序号", "设备", "个数"]); ws.append([1, "接入", 2]); wb.save(bad_hdr)
        try:
            append_to_customer_xlsx(str(bad_hdr), str(d / "o1.xlsx"), str(csv_path))
            raise AssertionError("认不出表头应停下")
        except ValueError as e:
            assert "认不出表头" in str(e) or "不猜列" in str(e)

        # 负向 2：两行表头（第一行合并）→ 停
        two = d / "两行表头.xlsx"
        wb = Workbook(); ws = wb.active
        ws.append(["序号", "名称", "数量", ""])
        ws.merge_cells("B1:C1")
        ws.append(["", "", "台数", "型号"])
        ws.append([1, "接入", 2, "S"])
        wb.save(two)
        try:
            append_to_customer_xlsx(str(two), str(d / "o2.xlsx"), str(csv_path))
            raise AssertionError("两行表头应停下")
        except ValueError as e:
            assert "两行表头" in str(e) or "合并" in str(e)

        # 负向 3：原表有两行同名「接入」→ 报价行命中多行，停下不猜；失败清旧输出
        dup = d / "重复行.xlsx"
        wb = Workbook(); ws = wb.active; ws.append(["序号", "数量", "名称"]); ws.append([1, 2, "接入"]); ws.append([2, 1, "接入"]); wb.save(dup)
        csv_amb = d / "歧义.external.csv"
        _write_csv(csv_amb, EXTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "", "", "准价", "", ""],
        ])
        stale = d / "旧结果.xlsx"
        stale.write_text("旧文件", encoding="utf-8")
        try:
            append_to_customer_xlsx(str(dup), str(stale), str(csv_amb))
            raise AssertionError("命中多行应停下")
        except ValueError as e:
            assert "命中多行" in str(e)
        assert not stale.exists(), "失败后旧输出必须被清掉"
        assert not Path(str(stale) + ".tmp.xlsx").exists()

        # 负向 4：内部核价 CSV（含成本）→ 拒收
        internal = d / "out-economy.csv"
        _write_csv(internal, ["层", "型号", "数量", "单价", "成本价", "小计单价", "小计成本", "来源", "置信度"], [
            ["接入", "SKU-A", "2", "1000.00", "700.00", "2000.00", "1400.00", "报价单", "E1"],
        ])
        try:
            append_to_customer_xlsx(str(src), str(d / "o3.xlsx"), str(internal), audit_log=str(audit))
            raise AssertionError("内部核价表应拒收")
        except ValueError:
            pass
        # 失败审计也追加（append-only：老记录还在）
        lines2 = audit.read_text(encoding="utf-8").splitlines()
        assert len(lines2) >= 2 and lines2[0] == lines[0], "失败也留痕且旧记录不动"
        assert any(_json.loads(x)["success"] is False for x in lines2), "失败记录要带原因"

        # 负向 5：原表带图表 → 导出前阻断，不静默丢；旧输出清掉、无 tmp
        chart_src = d / "带图表.xlsx"
        wb = Workbook(); ws = wb.active; ws.title = "客户清单"
        ws.append(["序号", "名称", "数量"]); ws.append([1, "接入", 2]); ws.append([2, "无线覆盖", 1])
        ch = BarChart(); ch.title = "原表图表"
        ch.add_data(Reference(ws, min_col=3, min_row=1, max_row=3), titles_from_data=True)
        ws.add_chart(ch, "E2")
        wb.save(chart_src)
        chart_out = d / "图表输出.xlsx"
        chart_out.write_text("旧结果", encoding="utf-8")
        try:
            append_to_customer_xlsx(str(chart_src), str(chart_out), str(csv_path))
            raise AssertionError("带图表的原表应在导出前阻断")
        except ValueError as e:
            assert "图表" in str(e) or "绘图" in str(e), str(e)
        assert not chart_out.exists(), "阻断后旧输出必须清掉"
        assert not Path(str(chart_out) + ".tmp.xlsx").exists()

        # 负向 6：原表带图片/绘图部件（zip 里有 xl/media/ 或 xl/drawings/）→ 导出前阻断
        img_src = d / "带图片.xlsx"
        with zipfile.ZipFile(src) as zin, zipfile.ZipFile(img_src, "w", zipfile.ZIP_DEFLATED) as zout:
            for info in zin.infolist():
                zout.writestr(info, zin.read(info.filename))
            zout.writestr("xl/media/image1.png", b"\x89PNG\r\n\x1a\n")
            zout.writestr("xl/drawings/drawing1.xml", "<xdr:wsDr/>")
        img_out = d / "图片输出.xlsx"
        img_out.write_text("旧结果", encoding="utf-8")
        try:
            append_to_customer_xlsx(str(img_src), str(img_out), str(csv_path))
            raise AssertionError("带图片/绘图的原表应在导出前阻断")
        except ValueError as e:
            assert "图片" in str(e) or "绘图" in str(e), str(e)
        assert not img_out.exists() and not Path(str(img_out) + ".tmp.xlsx").exists()

        # 负向 7：条件格式/数据有效性/命名区域若保存后少一处 → 校验必须停下（不静默丢）
        base = {"conditional_formatting": 1, "data_validations": 1, "defined_names": 1}
        for key, label in PRESERVED_FEATURE_LABELS.items():
            after = dict(base)
            after[key] = 0
            try:
                _verify_preserved_features(base, after)
                raise AssertionError(f"{label} 少一处应阻断")
            except ValueError as e:
                assert "未能原样保留" in str(e) and label in str(e), str(e)

        # 负向 8：数量没变但内容被改（语义快照变化）→ 也要拦住
        wb_chk = load_workbook(src, data_only=False)
        try:
            feat = _feature_snapshot(wb_chk)
            bad_names = {"sheets": copy.deepcopy(feat["sheets"]), "defined_names": (("别处", "A1"),)}
            try:
                _check_features_unchanged(bad_names, wb_chk)
                raise AssertionError("命名区域内容被改应阻断")
            except ValueError as e:
                assert "命名区域" in str(e) and "未能原样保留" in str(e), str(e)
            bad_sheets = copy.deepcopy(feat)
            bad_sheets["sheets"]["客户清单"]["conditional_formatting"] = (("B2:B3", ()),)
            try:
                _check_features_unchanged(bad_sheets, wb_chk)
                raise AssertionError("条件格式内容被改应阻断")
            except ValueError as e:
                assert "条件格式" in str(e) and "未能原样保留" in str(e), str(e)
        finally:
            wb_chk.close()

        # 负向 9（D-772 / D-509 方案甲）：对外 CSV 夹带「可降/可省」→ 客户原表加列必须拒收，不写到客户表
        csv_reduce = d / "可降说明.external.csv"
        _write_csv(csv_reduce, EXTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "可降参考：可省 3000", "", "准价", "", ""],
            ["", "", "", "", "", "", "", "监控摄像机 × 8", "", "库外自购", "客户自行采购（不属本报价范围）"],
        ])
        reduce_out = d / "客户表夹带可降.xlsx"
        reduce_out.write_text("旧结果", encoding="utf-8")
        try:
            append_to_customer_xlsx(str(src), str(reduce_out), str(csv_reduce))
            raise AssertionError("对外 CSV 夹带可降字样应拒收")
        except ValueError as e:
            assert "可降" in str(e) or "可省" in str(e), str(e)
        assert not reduce_out.exists(), "拒收后旧输出必须清掉"
        assert not Path(str(reduce_out) + ".tmp.xlsx").exists()

        # 负向 10–12（D-773）：原表含数据透视表 / 批注 / ActiveX ctrlProps → 导出前明确阻断，
        # 不静默丢、清旧输出、无 tmp
        def _inject_part_case(name: str, parts: dict[str, str], keyword: str) -> None:
            dest = d / f"{name}.xlsx"
            with zipfile.ZipFile(src) as zin, zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as zout:
                for info in zin.infolist():
                    zout.writestr(info, zin.read(info.filename))
                for part, payload in parts.items():
                    zout.writestr(part, payload)
            stale_out = d / f"{name}-输出.xlsx"
            stale_out.write_text("旧结果", encoding="utf-8")
            try:
                append_to_customer_xlsx(str(dest), str(stale_out), str(csv_path))
                raise AssertionError(f"含{keyword}的原表应在导出前阻断")
            except ValueError as e:
                assert keyword in str(e), f"{name} 阻断提示缺关键词 {keyword!r}：{e}"
            assert not stale_out.exists(), f"{name} 阻断后旧输出必须清掉"
            assert not Path(str(stale_out) + ".tmp.xlsx").exists(), f"{name} 阻断后不得留 tmp"

        _inject_part_case(
            "带透视表",
            {
                "xl/pivotTables/pivotTable1.xml": "<pivotTableDefinition/>",
                "xl/pivotCache/pivotCacheDefinition1.xml": "<pivotCacheDefinition/>",
            },
            "数据透视表",
        )
        _inject_part_case(
            "带批注",
            {
                "xl/comments1.xml": "<comments/>",
                "xl/threadedComments/threadedComment1.xml": "<ThreadedComments/>",
            },
            "批注",
        )
        _inject_part_case(
            "带ActiveX控件属性",
            {"xl/ctrlProps/ctrlProp1.xml": "<ctrlProp/>"},
            "ActiveX",
        )
    print("EXPORT_CUSTOMER_XLSX_SELFTEST_OK（按表头认列/原表格式公式行序一字不动/条件格式数据有效性命名区域保留并复核/图表图片透视表批注ActiveX控件属性导出前阻断/对外可降可省字样拒收/右侧空列只加客户列/整网补充行单独工作表/不属范围单列/失败清旧+审计append-only/认不出与两行表头停下）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="csv")
    ap.add_argument("--base")
    ap.add_argument("--out")
    ap.add_argument("--sheet")
    ap.add_argument("--audit-log", default=DEFAULT_AUDIT_LOG)
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not a.csv or not a.base or not a.out:
        ap.error("--in（对外 CSV）/ --base（客户原表）/ --out 必填（或 --self-test）")
    try:
        n = append_to_customer_xlsx(a.base, a.out, a.csv, sheet=a.sheet, audit_log=a.audit_log)
    except ValueError as e:
        print(f"导出失败：{e}", file=sys.stderr)
        return 1
    print(f"已写出 {a.out}：客户原表右侧补列完成（写入 {n} 行报价，对外版不含成本）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
