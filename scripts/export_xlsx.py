#!/usr/bin/env python3
"""把三档方案 CSV 合成一个可交付的 Excel（原型「导出 Excel」）。

为什么是脚本而不是塞进 Rust：Excel 是纯排版产物，不该给引擎加一个 xlsx 依赖
（也会破坏 --offline 构建）。引擎出 CSV，这里只做「合并 + 排版 + 汇总」。

D-318 / R-32：内部核价与对外报价分开。CSV 表头带「成本价」= 内部核价；
不带成本列 = 对外报价（由 core/delivery 的 ExportView::External 生成）。
对外视图结构性拒绝含成本列/成本占位的输入，汇总与合计也不出现成本列。

用法：
  python3 scripts/export_xlsx.py --in out-经济.csv out-均衡.csv out-性能.csv --out 方案.xlsx
  python3 scripts/export_xlsx.py --in out-经济.external.csv --out 对外方案.xlsx --view external
  python3 scripts/export_xlsx.py --in out.csv --out 方案.xlsx          # 单档也行
  python3 scripts/export_xlsx.py --self-test
退出码：读不到文件 / CSV 列数不对 / 对外混入成本 → 1。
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

INTERNAL_HEADER = ["层", "型号", "数量", "单价", "成本价", "小计单价", "小计成本", "来源", "置信度"]
EXTERNAL_HEADER = ["层", "型号", "数量", "单价", "小计单价", "来源", "置信度"]
COST_MARK = "成本价"
# 引擎写出的 CSV 用英文档位名（economy / balanced / performance），
# 中文名只做表里的显示；两种都认，免得改了输出前缀就认不出。
TIER_OF = {
    "economy": "经济档", "balanced": "均衡档", "performance": "性能档",
    "经济": "经济档", "均衡": "均衡档", "性能": "性能档",
}


def read_csv(p: Path) -> tuple[list[list[str]], str]:
    """读 CSV 并判定视图：表头含「成本价」= internal，否则必须无成本列 = external。"""
    with p.open(encoding="utf-8-sig", newline="") as f:
        rows = [r for r in csv.reader(f) if r]
    if not rows:
        raise ValueError(f"{p} 是空的")
    if rows[0][:3] != INTERNAL_HEADER[:3]:
        raise ValueError(f"{p} 表头不对：{rows[0][:3]}（要「层,型号,数量」开头）")
    has_cost = any(COST_MARK in c for c in rows[0])
    view = "internal" if has_cost else "external"
    if view == "external":
        # 对外表：不得出现任何成本列，且必须正好是外部视图的七列
        if rows[0] != EXTERNAL_HEADER:
            raise ValueError(f"{p} 对外表头不对：{rows[0]}（要 {EXTERNAL_HEADER}）")
        for r in rows[1:]:
            if len(r) != len(EXTERNAL_HEADER):
                raise ValueError(f"{p} 对外行列数不对：{len(r)}（要 {len(EXTERNAL_HEADER)}）")
            if any("成本" in c or "未知（报价单无成本价）" in c for c in r):
                raise ValueError(f"{p} 对外表出现成本字样/占位：{r}")
    else:
        if rows[0] != INTERNAL_HEADER:
            raise ValueError(f"{p} 内部表头不对：{rows[0]}（要 {INTERNAL_HEADER}）")
    return rows, view


def tier_name(p: Path) -> str:
    stem = p.stem
    for key, name in TIER_OF.items():
        if key in stem or key in stem.replace("-", ""):
            return name
    return stem


def export_workbook(inputs: list[str], out_path: str, force_view: str = "auto") -> tuple[str, int, int]:
    """生成 Excel；返回 (实际视图, 档数, 明细行数)。纯函数式落盘，供 CLI 与自测共用。

    失败不留旧结果：调用一开始就删掉同名旧输出与 .tmp；先写 .tmp，校验通过后
    os.replace 原子替换。任何一步失败都不会留下上一次的旧文件可被误读。
    """
    out = Path(out_path)
    tmp = Path(str(out) + ".tmp.xlsx")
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

    try:
        wb = Workbook()
        summary = wb.active
        summary.title = "汇总"
        if view == "internal":
            sum_header = ["档位", "层", "型号", "数量", "单价", "小计单价", "小计成本"]
        else:
            sum_header = ["档位", "层", "型号", "数量", "单价", "小计单价"]
        summary.append(sum_header)
        head = PatternFill("solid", fgColor="EEF3FA")
        for c in summary[1]:
            c.font = Font(bold=True)
            c.fill = head
            c.alignment = Alignment(horizontal="center")

        total_rows = 0
        for p, rows, _ in parsed:
            body = rows[1:]
            name = tier_name(p)
            ws = wb.create_sheet(name[:31])
            ws.append(rows[0])
            for c in ws[1]:
                c.font = Font(bold=True)
                c.fill = head
            price_sum = 0.0
            cost_sum = 0.0
            for r in body:
                ws.append(r)
                try:
                    price_sum += float(r[5] if view == "internal" else r[4])
                except (ValueError, IndexError):
                    pass
                if view == "internal":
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
                    summary.append([
                        name, r[0], r[1], r[2],
                        float(r[3]) if len(r) > 3 else "",
                        float(r[4]) if len(r) > 4 else "",
                    ])
            ws.append([])
            if view == "internal":
                ws.append(["合计", "", "", "", "", round(price_sum, 2), round(cost_sum, 2)])
            else:
                ws.append(["合计", "", "", "", "", round(price_sum, 2)])
            ws.cell(row=ws.max_row, column=1).font = Font(bold=True)
            # 列宽按内容粗估，别让型号被截断
            for i, col in enumerate(range(1, len(rows[0]) + 1), start=1):
                width = max((len(str(ws.cell(row=r, column=col).value or "")) for r in range(1, ws.max_row + 1)), default=8)
                ws.column_dimensions[get_column_letter(col)].width = min(max(8, width * 1.6), 40)
            total_rows += len(body)

        for i, col in enumerate(range(1, len(sum_header) + 1), start=1):
            width = max((len(str(summary.cell(row=r, column=col).value or "")) for r in range(1, summary.max_row + 1)), default=8)
            summary.column_dimensions[get_column_letter(col)].width = min(max(8, width * 1.6), 32)

        wb.save(tmp)
        if view == "external":
            # 机械复核：对外工作簿任何单元格都不得出现成本字样/占位
            wb2 = load_workbook(tmp, read_only=True, data_only=True)
            try:
                for ws in wb2.worksheets:
                    for row in ws.iter_rows(values_only=True):
                        for v in row:
                            if isinstance(v, str) and ("成本" in v or "未知（报价单无成本价）" in v):
                                raise ValueError(f"对外工作簿出现成本字样：{v!r}")
            finally:
                wb2.close()
        os.replace(tmp, out)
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
        internal = d / "out-economy.csv"
        external = d / "out-economy.external.csv"
        _write_csv(internal, INTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "700.00", "2000.00", "1400.00", "报价单", "E1"],
        ])
        _write_csv(external, EXTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "报价单", "E1"],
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
        # 2) 对外视图不含成本列/成本值，合计仅单价
        out_e = d / "external.xlsx"
        v, _, _ = export_workbook([str(external)], str(out_e))
        assert v == "external"
        wb = load_workbook(out_e, data_only=True)
        try:
            cells = [c for ws in wb.worksheets for row in ws.iter_rows(values_only=True) for c in row if c is not None]
            flat = "\n".join(str(c) for c in cells)
            assert "成本" not in flat and "未知（报价单无成本价）" not in flat, "对外表不得出现成本"
            assert "700.00" not in flat and "1400.00" not in flat, "对外表不得出现成本数值"
            s = wb["汇总"]
            assert [c.value for c in s[1]] == ["档位", "层", "型号", "数量", "单价", "小计单价"], "对外汇总不得有成本列"
        finally:
            wb.close()
        # 3) 负向：对外模式喂内部表必红；内部模式喂对外表必红
        for inputs, forced in [
            ([str(internal)], "external"),
            ([str(external)], "internal"),
        ]:
            try:
                export_workbook(inputs, str(d / "bad.xlsx"), force_view=forced)
                raise AssertionError(f"应拒绝：强制 {forced} 视图但输入不符")
            except ValueError:
                pass
        # 4) 内部/对外表混进同一簿必红
        try:
            export_workbook([str(internal), str(external)], str(d / "mix.xlsx"))
            raise AssertionError("应拒绝内部/对外混簿")
        except ValueError:
            pass
        # 5) 负向：伪造对外 CSV 夹带成本字样必红
        fake = d / "fake.external.csv"
        _write_csv(fake, EXTERNAL_HEADER, [
            ["接入", "SKU-A", "2", "1000.00", "2000.00", "成本价 700", "E1"],
        ])
        try:
            export_workbook([str(fake)], str(d / "fake.xlsx"))
            raise AssertionError("对外表夹带成本字样应拒绝")
        except ValueError:
            pass
        # 6) 失败不留旧结果：同名旧输出存在时，本次失败必须把旧文件清掉且不留 .tmp
        stale_out = d / "stale.xlsx"
        stale_out.write_text("上一次的旧结果", encoding="utf-8")
        try:
            export_workbook([str(fake)], str(stale_out), force_view="external")
            raise AssertionError("夹带成本应拒绝")
        except ValueError:
            pass
        assert not stale_out.exists(), "失败后旧导出文件必须被清理，不能留着被误当本次结果"
        assert not Path(str(stale_out) + ".tmp.xlsx").exists(), "失败后不得留下临时文件"
        # 7) 成功覆盖旧结果且不留临时文件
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
    print("EXPORT_XLSX_SELFTEST_OK（内部保留成本 / 对外无成本 / 视图混用拒绝 / 夹带成本拒绝 / 失败清理旧结果与临时文件）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="inputs", nargs="+")
    ap.add_argument("--out")
    ap.add_argument("--view", choices=["auto", "internal", "external"], default="auto")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not a.inputs or not a.out:
        ap.error("--in 与 --out 必填（或使用 --self-test）")
    try:
        export_workbook(a.inputs, a.out, force_view=a.view)
    except ValueError as e:
        print(f"导出失败：{e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
