#!/usr/bin/env python3
"""把三档方案 CSV 合成一个可交付的 Excel（原型「导出 Excel」）。

为什么是脚本而不是塞进 Rust：Excel 是纯排版产物，不该给引擎加一个 xlsx 依赖
（也会破坏 --offline 构建）。引擎出 CSV，这里只做「合并 + 排版 + 汇总」。

D-768 / D-770：内部核价与对外报价分开。
- 内部 CSV 表头含「成本价」= 内部核价；
- 对外 CSV 表头 = D-770 / D-828 客户栏目白名单（层/型号/数量/单价/金额/满足情况/偏离说明/缺口处置），
  不得出现成本、来源链接、置信度、客户标识、OCR 原文、内部说明；对外汇总页不再有「档位」列；
- 对外工作簿合计为单行「合计」，并记录本机 append-only 导出审计（D-770）。

用法：
  python3 scripts/export_xlsx.py --in out-经济.csv out-均衡.csv out-性能.csv --out 方案.xlsx
  python3 scripts/export_xlsx.py --in out-经济.external.csv --out 对外方案.xlsx --view external
  python3 scripts/export_xlsx.py --in out.csv --out 方案.xlsx          # 单档也行
  python3 scripts/export_xlsx.py --self-test
退出码：读不到文件 / CSV 列数不对 / 对外混入禁用字段 → 1。
"""
import argparse
import csv
import os
import sys
import tempfile
from pathlib import Path

try:
    from openpyxl import Workbook, load_workbook
    from openpyxl.styles import Alignment, Font, PatternFill
    from openpyxl.utils import get_column_letter
except ImportError:
    print("缺少 openpyxl：pip install openpyxl（仅导出用到，不影响引擎）", file=sys.stderr)
    raise SystemExit(2)

from check_export_whitelist import (
    ALLOWED_EXTERNAL_COLUMNS,
    ALLOWED_WORKBOOK_COLUMNS,
    FORBIDDEN_CELL_WORDS,
    WORKBOOK_FORBIDDEN_CELL_WORDS,
    check_external_rows,
    check_workbook_rows,
)
from delivery_audit import DEFAULT_AUDIT_LOG, append_export_audit, fingerprint_files

INTERNAL_HEADER = ["层", "型号", "数量", "单价", "成本价", "小计单价", "小计成本", "来源", "置信度"]
EXTERNAL_HEADER = list(ALLOWED_EXTERNAL_COLUMNS)
# D-830：本机「导出 Excel」带成本价列（九列），与对外八列 CSV / 客户原表分开
WORKBOOK_HEADER = list(ALLOWED_WORKBOOK_COLUMNS)
COST_MARK = "成本价"
# 引擎写出的 CSV 用英文档位名（economy / balanced / performance），
# 中文名只做表里的显示；两种都认，免得改了输出前缀就认不出。
TIER_OF = {
    "economy": "经济档", "balanced": "均衡档", "performance": "性能档",
    "经济": "经济档", "均衡": "均衡档", "性能": "性能档",
}


def read_csv(p: Path) -> tuple[list[list[str]], str]:
    """读 CSV 并判定视图：表头等于内部 9 列 = internal；等于 D-770 对外白名单 = external。"""
    with p.open(encoding="utf-8-sig", newline="") as f:
        rows = [r for r in csv.reader(f) if r]
    if not rows:
        raise ValueError(f"{p} 是空的")
    header = rows[0]
    if header == INTERNAL_HEADER:
        return rows, "internal"
    if header == EXTERNAL_HEADER:
        errs = check_external_rows(header, rows[1:])
        if errs:
            raise ValueError(f"{p} 对外表不符合白名单：{errs[0]}")
        return rows, "external"
    if header == WORKBOOK_HEADER:
        errs = check_workbook_rows(header, rows[1:])
        if errs:
            raise ValueError(f"{p} 导出 Excel 表不符合白名单：{errs[0]}")
        return rows, "workbook"
    if any(COST_MARK in c or "成本" in c for c in header) or header == ["层", "型号", "数量", "单价", "小计单价", "来源", "置信度"]:
        raise ValueError(f"{p} 内部表头不对：{header}（要 {INTERNAL_HEADER}）")
    raise ValueError(f"{p} 表头不符合内部核价或 D-770 对外白名单：{header}")


def tier_name(p: Path) -> str:
    stem = p.stem
    for key, name in TIER_OF.items():
        if key in stem or key in stem.replace("-", ""):
            return name
    return stem


def _audit(audit_log: str | None, inputs: list[str], view: str, success: bool, reason: str) -> None:
    if not audit_log:
        return
    tier = ",".join(tier_name(Path(x)) for x in inputs) or "-"
    view_cn = {"external": "对外报价", "internal": "内部核价", "workbook": "导出 Excel"}.get(view, view)
    try:
        append_export_audit(audit_log, tier, view_cn, fingerprint_files(inputs), success, reason)
    except Exception as e:  # 审计写不进去要出声
        raise ValueError(f"本机导出审计写入失败：{e}（{audit_log}）") from e


def _check_workbook_file(xlsx_path: Path, header: list[str], forbidden: list[str], label: str) -> None:
    wb = load_workbook(xlsx_path, read_only=True, data_only=True)
    try:
        for ws in wb.worksheets:
            rows = list(ws.iter_rows(values_only=True))
            if not rows:
                continue
            head = [str(c) if c is not None else "" for c in rows[0]]
            if ws.title == "汇总":
                if head != header:
                    raise ValueError(f"{label}汇总表头不对：{head}")
            else:
                if head != header:
                    raise ValueError(f"{label}工作簿 {ws.title} 表头不对：{head}")
            for row in rows:
                for v in row:
                    if v is None:
                        continue
                    s = str(v).lower()
                    for bad in forbidden:
                        if bad in s:
                            raise ValueError(f"{label}工作簿出现禁用内容「{bad}」：{v!r}")
    finally:
        wb.close()


def _check_external_workbook(xlsx_path: Path) -> None:
    """对外工作簿落盘前机械复核：表头是客户白名单、全簿无禁用词。"""
    _check_workbook_file(xlsx_path, EXTERNAL_HEADER, FORBIDDEN_CELL_WORDS, "对外")


def _check_export_workbook(xlsx_path: Path) -> None:
    """本机「导出 Excel」工作簿复核：九列表头（含成本价）、仍无来源/置信度/可降可省等。"""
    _check_workbook_file(xlsx_path, WORKBOOK_HEADER, WORKBOOK_FORBIDDEN_CELL_WORDS, "导出 Excel")


def export_workbook(
    inputs: list[str],
    out_path: str,
    force_view: str = "auto",
    audit_log: str | None = None,
) -> tuple[str, int, int]:
    """生成 Excel；返回 (实际视图, 档数, 明细行数)。纯函数式落盘，供 CLI 与自测共用。

    失败不留旧结果：调用一开始就删掉同名旧输出与 .tmp；先写 .tmp.xlsx，校验通过后
    os.replace 原子替换。任何一步失败都不会留下上一次的旧文件可被误读。
    传了 audit_log 时，成功/失败都追加一条本机审计（append-only，不联网）。
    """
    out = Path(out_path)
    tmp = Path(str(out) + ".tmp.xlsx")
    view_hint = force_view if force_view in ("internal", "external", "workbook") else "auto"
    try:
        for stale in (tmp, Path(str(out) + ".tmp"), out):
            try:
                stale.unlink()
            except FileNotFoundError:
                pass
            except OSError as e:
                raise ValueError(f"清理旧导出 {stale} 失败：{e}") from e

        parsed = []
        views = set()
        for raw in inputs:
            p = Path(raw)
            if not p.exists():
                raise ValueError(f"读不到 {p}")
            rows, view = read_csv(p)
            if force_view != "auto" and force_view != view:
                raise ValueError(f"{p} 是 {view} 视图，与要求的 --view {force_view} 不一致")
            views.add(view)
            parsed.append((p, rows, view))
        if len(views) > 1:
            raise ValueError("不能把内部核价表和对外报价表混在同一个工作簿里导出")
        view = views.pop() if views else "internal"

        wb = Workbook()
        summary = wb.active
        summary.title = "汇总"
        if view == "internal":
            sum_header = ["档位", "层", "型号", "数量", "单价", "小计单价", "小计成本"]
        elif view == "external":
            sum_header = list(EXTERNAL_HEADER)
        else:
            sum_header = list(WORKBOOK_HEADER)
        summary.append(sum_header)
        head_fill = PatternFill("solid", fgColor="EEF3FA")
        for c in summary[1]:
            c.font = Font(bold=True)
            c.fill = head_fill
            c.alignment = Alignment(horizontal="center")

        total_rows = 0
        grand_amount = 0.0
        for p, rows, _ in parsed:
            body = rows[1:]
            name = tier_name(p)
            ws = wb.create_sheet(name[:31])
            ws.append(rows[0])
            for c in ws[1]:
                c.font = Font(bold=True)
                c.fill = head_fill
            price_sum = 0.0
            cost_sum = 0.0
            for r in body:
                ws.append(r)
                if view == "internal":
                    try:
                        price_sum += float(r[5])
                    except (ValueError, IndexError):
                        pass
                    try:
                        cost_sum += float(r[6]) if len(r) > 6 else 0.0
                    except ValueError:
                        pass
                    summary.append([
                        name, r[0], r[1], r[2],
                        float(r[3]) if len(r) > 3 else "",
                        float(r[5]) if len(r) > 5 else "",
                        float(r[6]) if len(r) > 6 else "",
                    ])
                else:
                    amount_col = 4 if view == "external" else 5
                    try:
                        amount = float(r[amount_col])
                    except (ValueError, IndexError):
                        amount = 0.0
                    price_sum += amount
                    qty = int(r[2]) if len(r) > 2 and str(r[2]).isdigit() else r[2]
                    try:
                        unit_price = float(r[3]) if len(r) > 3 and str(r[3]).strip() else ""
                    except ValueError:
                        unit_price = r[3]
                    if view == "workbook":
                        try:
                            unit_cost = float(r[4]) if len(r) > 4 and str(r[4]).strip() else ""
                        except ValueError:
                            unit_cost = r[4]
                        summary.append([
                            r[0], r[1], qty, unit_price, unit_cost,
                            amount if str(r[amount_col]).strip() else "",
                            r[6], r[7], r[8],
                        ])
                    else:
                        summary.append([
                            r[0], r[1], qty, unit_price,
                            amount if str(r[4]).strip() else "",
                            r[5], r[6], r[7],
                        ])
            ws.append([])
            if view == "internal":
                ws.append(["合计", "", "", "", "", round(price_sum, 2), round(cost_sum, 2)])
                ws.cell(row=ws.max_row, column=1).font = Font(bold=True)
            else:
                grand_amount += price_sum
                # D-828：价格性质列已删，对外/导出 Excel 合计都给单行「合计」
                header_now = EXTERNAL_HEADER if view == "external" else WORKBOOK_HEADER
                amount_col = 4 if view == "external" else 5
                row = [""] * len(header_now)
                row[0] = "合计"
                row[amount_col] = round(price_sum, 2)
                ws.append(row)
                ws.cell(row=ws.max_row, column=1).font = Font(bold=True)
            # 型号列带框式子件时允许换行，避免子件型号被列宽截掉看不见
            for r in range(2, ws.max_row + 1):
                ws.cell(row=r, column=2).alignment = Alignment(wrap_text=True, vertical="top")
            for i, col in enumerate(range(1, len(rows[0]) + 1), start=1):
                width = max((len(str(ws.cell(row=r, column=col).value or "")) for r in range(1, ws.max_row + 1)), default=8)
                cap = 60 if col == 2 else 40
                ws.column_dimensions[get_column_letter(col)].width = min(max(8, width * 1.6), cap)
            total_rows += len(body)

        if view in ("external", "workbook"):
            summary.append([])
            header_now = EXTERNAL_HEADER if view == "external" else WORKBOOK_HEADER
            amount_col = 4 if view == "external" else 5
            row = [""] * len(header_now)
            row[0] = "合计"
            row[amount_col] = round(grand_amount, 2)
            summary.append(row)
            summary.cell(row=summary.max_row, column=1).font = Font(bold=True)

        for r in range(2, summary.max_row + 1):
            summary.cell(row=r, column=2).alignment = Alignment(wrap_text=True, vertical="top")
        for i, col in enumerate(range(1, len(sum_header) + 1), start=1):
            width = max((len(str(summary.cell(row=r, column=col).value or "")) for r in range(1, summary.max_row + 1)), default=8)
            cap = 60 if col == 2 else 32
            summary.column_dimensions[get_column_letter(col)].width = min(max(8, width * 1.6), cap)

        wb.save(tmp)
        if view == "external":
            _check_external_workbook(tmp)
        elif view == "workbook":
            _check_export_workbook(tmp)
        os.replace(tmp, out)
        _audit(audit_log, inputs, view, True, f"已写出 {out.name}（{view} 视图）")
    except Exception as e:
        try:
            _audit(audit_log, inputs, view_hint, False, str(e))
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
    print(f"已写出 {out}：{len(inputs)} 档 / {total_rows} 行明细 + 1 张汇总（{view} 视图）")
    return view, len(inputs), total_rows


def _write_csv(path: Path, header: list[str], rows: list[list[str]]) -> None:
    with path.open("w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(header)
        w.writerows(rows)


def self_test() -> int:
    with tempfile.TemporaryDirectory(prefix="export-xlsx-selftest-") as td:
        d = Path(td)
        audit = d / "audit.jsonl"
        internal = d / "out-economy.csv"
        external = d / "out-economy.external.csv"
        _write_csv(internal, INTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "700.00", "2000.00", "1400.00", "报价单", "E1"],
        ])
        _write_csv(external, EXTERNAL_HEADER, [
            ["接入", "SKU-A（单台含子件：BOARD-A×2、PSU-A×1）", "2", "1000.00", "2000.00", "满足", "", ""],
            ["无线覆盖", "SKU-B", "1", "300.00", "300.00", "待确认", "", "待确认"],
            ["", "", "", "", "", "", "监控摄像机 × 8", "库外自购"],
        ])
        # 1) 内部视图保留成本列与成本值
        out_i = d / "internal.xlsx"
        v, _, _ = export_workbook([str(internal)], str(out_i))
        assert v == "internal"
        wb = load_workbook(out_i, data_only=True)
        try:
            flat = "\n".join(str(c) for ws in wb.worksheets for row in ws.iter_rows(values_only=True) for c in row if c is not None)
            assert "成本价" in flat and "1400.00" in flat and "700.00" in flat, "内部表应保留成本"
        finally:
            wb.close()
        # 2) 对外视图只用客户栏目（D-828：无档位/不属本报价范围/价格性质/找谁要）
        out_e = d / "external.xlsx"
        v, _, _ = export_workbook([str(external)], str(out_e))
        assert v == "external"
        wb = load_workbook(out_e, data_only=True)
        try:
            flat = "\n".join(str(c) for ws in wb.worksheets for row in ws.iter_rows(values_only=True) for c in row if c is not None)
            for bad in ("成本", "未知（报价单无成本价）", "来源", "置信度", "客户标识", "OCR", "内部说明", "可降", "可省"):
                assert bad not in flat, f"对外表不得出现 {bad}"
            for gone in ("档位", "不属本报价范围", "价格性质", "找谁要"):
                assert gone not in flat, f"对外表不得再出现 {gone}"
            assert "700.00" not in flat and "1400.00" not in flat, "对外表不得出现成本数值"
            s = wb["汇总"]
            assert [c.value for c in s[1]] == EXTERNAL_HEADER, "对外汇总表头 = D-770/D-828 白名单（无档位列）"
            assert [c.value for c in wb["经济档"][1]] == EXTERNAL_HEADER
            rows = list(wb["经济档"].iter_rows(values_only=True))
            foot = {str(r[0]): r[4] for r in rows if r and r[0] == "合计"}
            assert foot == {"合计": 2300.0}, f"对外档页应有单行合计：{foot}"
            srows = list(s.iter_rows(values_only=True))
            gfoot = {str(r[0]): r[4] for r in srows if r and r[0] == "合计"}
            assert gfoot == {"合计": 2300.0}, f"对外汇总页应有单行合计：{gfoot}"
            assert any("单台含子件：BOARD-A×2、PSU-A×1" in str(r[1]) for r in rows if r and r[1]), "框式子件型号应保留在型号列"
        finally:
            wb.close()
        # 2b) D-830：本机「导出 Excel」视图带成本价列，仍无来源/置信度/可降可省
        workbook_csv = d / "out-economy.excel.csv"
        _write_csv(workbook_csv, WORKBOOK_HEADER, [
            ["接入", "SKU-A（单台含子件：BOARD-A×2、PSU-A×1）", "2", "1000.00", "700.00", "2000.00", "满足", "", ""],
            ["接入", "SKU-B", "1", "300.00", "未知（报价单无成本价）", "300.00", "偏离", "上联速率不足", "待确认"],
        ])
        out_w = d / "excel.xlsx"
        v, _, _ = export_workbook([str(workbook_csv)], str(out_w), force_view="workbook")
        assert v == "workbook"
        wb = load_workbook(out_w, data_only=True)
        try:
            assert [c.value for c in wb["汇总"][1]] == WORKBOOK_HEADER, "导出 Excel 汇总表头应含成本价九列"
            assert [c.value for c in wb["经济档"][1]] == WORKBOOK_HEADER
            rows = list(wb["经济档"].iter_rows(values_only=True))
            assert str(rows[1][4]) == "700.00" and str(rows[1][5]) == "2000.00", f"成本价列应在第 5 列：{rows[1]}"
            assert rows[2][4] == "未知（报价单无成本价）", f"缺失成本应如实标记：{rows[2]}"
            srows_w = list(wb["汇总"].iter_rows(values_only=True))
            assert srows_w[1][4] == 700.0 and srows_w[1][5] == 2000.0, f"汇总页成本价应为数值：{srows_w[1]}"
            foot = [r[5] for r in rows if r and r[0] == "合计"]
            assert foot == [2300.0], f"导出 Excel 档页合计仍按金额列：{foot}"
            flat = "\n".join(str(c) for ws in wb.worksheets for row in ws.iter_rows(values_only=True) for c in row if c is not None)
            for bad in ("来源", "置信度", "客户标识", "OCR", "内部说明", "可降", "可省"):
                assert bad not in flat, f"导出 Excel 不得出现 {bad}"
            for gone in ("档位", "不属本报价范围", "价格性质", "找谁要"):
                assert gone not in flat, f"导出 Excel 不得再出现 {gone}"
            assert any("单台含子件：BOARD-A×2、PSU-A×1" in str(r[1]) for r in rows if r and r[1]), "框式子件型号应保留在型号列"
        finally:
            wb.close()
        # 3) 负向：视图强配不符 / 内部对外混簿 / 旧七列对外表 / 夹带成本
        for inputs, forced in [([str(internal)], "external"), ([str(external)], "internal"), ([str(workbook_csv)], "external"), ([str(external)], "workbook")]:
            try:
                export_workbook(inputs, str(d / "bad.xlsx"), force_view=forced)
                raise AssertionError(f"应拒绝：强制 {forced} 视图但输入不符")
            except ValueError:
                pass
        try:
            export_workbook([str(internal), str(external)], str(d / "mix.xlsx"))
            raise AssertionError("应拒绝内部/对外混簿")
        except ValueError:
            pass
        old_external = d / "old.external.csv"
        _write_csv(old_external, ["层", "型号", "数量", "单价", "小计单价", "来源", "置信度"], [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "报价单", "E1"],
        ])
        try:
            export_workbook([str(old_external)], str(d / "old.xlsx"))
            raise AssertionError("旧七列对外表（带来源/置信度）应拒绝")
        except ValueError:
            pass
        fake = d / "fake.external.csv"
        _write_csv(fake, EXTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "成本 700", ""],
        ])
        try:
            export_workbook([str(fake)], str(d / "fake.xlsx"))
            raise AssertionError("对外表夹带成本字样应拒绝")
        except ValueError:
            pass
        # D-772 / D-509 方案甲：对外路径不得出现「可降/可省」段落、列或字样
        fake_reduce = d / "reduce.external.csv"
        _write_csv(fake_reduce, EXTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "可降：放宽两率可省 3000", ""],
        ])
        try:
            export_workbook([str(fake_reduce)], str(d / "reduce.xlsx"))
            raise AssertionError("对外 CSV 夹带可降字样应拒绝")
        except ValueError as e:
            assert "可降" in str(e), str(e)
        # 工作簿落盘守卫也要拦住（防绕过 CSV 校验直接造出含可降的对外簿）
        bad_wb = Workbook()
        bws = bad_wb.active
        bws.title = "汇总"
        bws.append(EXTERNAL_HEADER)
        bws.append(["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "可降参考：可省 3000", ""])
        bad_wb_path = d / "bad-reduce.xlsx"
        bad_wb.save(bad_wb_path)
        bad_wb.close()
        try:
            _check_external_workbook(bad_wb_path)
            raise AssertionError("对外工作簿守卫应拦住可降字样")
        except ValueError as e:
            assert "可降" in str(e) or "可省" in str(e), str(e)
        # 4) 失败不留旧结果 + 不留临时文件
        stale_out = d / "stale.xlsx"
        stale_out.write_text("上一次的旧结果", encoding="utf-8")
        try:
            export_workbook([str(fake)], str(stale_out), force_view="external")
            raise AssertionError("夹带成本应拒绝")
        except ValueError:
            pass
        assert not stale_out.exists(), "失败后旧导出文件必须被清理，不能留着被误当本次结果"
        assert not Path(str(stale_out) + ".tmp.xlsx").exists(), "失败后不得留下临时文件"
        # 5) 成功覆盖旧结果且不留临时文件
        stale_out.write_text("上一次的旧结果", encoding="utf-8")
        export_workbook([str(external)], str(stale_out))
        assert stale_out.exists() and not Path(str(stale_out) + ".tmp.xlsx").exists()
        wb_ok = load_workbook(stale_out, data_only=True)
        try:
            assert "上一次的旧结果" not in "\n".join(
                str(c) for ws in wb_ok.worksheets for row in ws.iter_rows(values_only=True) for c in row if c is not None
            )
        finally:
            wb_ok.close()
        # 6) 本机导出审计：成功/失败各追加一条，append-only，字段齐全
        export_workbook([str(external)], str(d / "audited.xlsx"), audit_log=str(audit))
        try:
            export_workbook([str(fake)], str(d / "audited-bad.xlsx"), audit_log=str(audit))
            raise AssertionError("夹带成本应拒绝")
        except ValueError:
            pass
        lines = audit.read_text(encoding="utf-8").splitlines()
        assert len(lines) == 2, f"应追加两条审计：{lines}"
        first, second = lines
        import json as _json
        r1, r2 = _json.loads(first), _json.loads(second)
        assert r1["success"] is True and r1["view"] == "对外报价" and len(r1["fingerprint"]) == 64 and r1["time"].endswith("Z")
        assert r1["fingerprint_kind"] == "input-files-sha256-v1", "Python 导出审计必须标明输入文件字节指纹口径"
        assert r2["success"] is False and r2["reason"], "失败必须记录原因"
        assert r1["tier"] and all(k in r1 for k in ("time", "tier", "view", "fingerprint_kind", "fingerprint", "success", "reason"))
    print("EXPORT_XLSX_SELFTEST_OK（内部保留成本 / 导出 Excel 带成本价列且无来源无置信度无已删列 / 对外 CSV 与工作簿仍无成本 / 框式子件型号 / 单行合计 / 视图混用拒绝 / 夹带成本拒绝 / 失败清理旧结果与临时文件 / 本机审计 append-only）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="inputs", nargs="+")
    ap.add_argument("--out")
    ap.add_argument("--view", choices=["auto", "internal", "external", "workbook"], default="auto")
    ap.add_argument("--audit-log", default=DEFAULT_AUDIT_LOG)
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not a.inputs or not a.out:
        ap.error("--in 与 --out 必填（或使用 --self-test）")
    try:
        export_workbook(a.inputs, a.out, force_view=a.view, audit_log=a.audit_log)
    except ValueError as e:
        print(f"导出失败：{e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
