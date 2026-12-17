#!/usr/bin/env python3
"""D-772（D-509 方案甲）机检：可降合计只留内部/控制台，对外交付路径一律不得带出。

正/反两侧都查：
1. 内部/控制台：`plan_network` 对带「交换容量/包转发率」的需求仍输出 `[可降]` 段与合计行；
   内部核价 CSV 仍按原 9 列写出；
2. 对外 CSV：三档 `.external.csv` 全部无「可降/可省」字样，且过 D-770 对外 11 列白名单；
3. 对外 Excel：由对外 CSV 生成后，整簿（工作表名 + 全部单元格）无「可降/可省」；
4. 客户原表加列：以对外 CSV 往客户原表右侧加列后，整簿（含补充报价）无「可降/可省」；
5. 负向注入（自测）：对外 CSV / 对外工作簿 / 客户原表加列只要夹带「可降/可省」就必须拒收，
   拒收后旧输出清掉、不留 `.tmp`。

用法：python3 scripts/check_d509_reduction_isolation.py [--self-test] [--bin target/debug/plan_network]
退出码：有问题 1，通过 0。
"""
import argparse
import csv
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
from check_export_whitelist import ALLOWED_EXTERNAL_COLUMNS, check_csv_file as check_external_csv_file, check_external_rows  # noqa: E402
import export_xlsx  # noqa: E402
import export_customer_xlsx  # noqa: E402

BIN = ROOT / "target/debug/plan_network"
INTERNAL_HEADER = ["层", "型号", "数量", "单价", "成本价", "小计单价", "小计成本", "来源", "置信度"]
BANNED = ("可降", "可省")


def _write_csv(path: Path, header: list[str], rows: list[list[str]]) -> None:
    with path.open("w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(header)
        w.writerows(rows)


def _scan_excel_for_banned(path: Path) -> list[str]:
    from openpyxl import load_workbook

    hits = []
    wb = load_workbook(path, data_only=False)
    try:
        for name in wb.sheetnames:
            for w in BANNED:
                if w in str(name):
                    hits.append(f"工作表名含「{w}」：{name}")
        for ws in wb.worksheets:
            for row in ws.iter_rows():
                for c in row:
                    if c.value is not None:
                        s = str(c.value)
                        for w in BANNED:
                            if w in s:
                                hits.append(f"{ws.title}!{c.coordinate} 含「{w}」：{s[:80]!r}")
    finally:
        wb.close()
    return hits


def _run_plan(demand: dict, prefix: Path, audit: Path, td: Path) -> tuple[int, str]:
    dpath = td / "demand.json"
    dpath.write_text(json.dumps(demand, ensure_ascii=False), encoding="utf-8")
    cmd = [
        str(BIN), "--db", ".local/ictwb.db", "--demand", str(dpath),
        "--out", str(prefix), "--audit-log", str(audit),
    ]
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=300)
    return p.returncode, p.stdout + p.stderr


def _run_script(script: str, args: list[str]) -> tuple[int, str]:
    p = subprocess.run([sys.executable, str(ROOT / "scripts" / script)] + args,
                       cwd=ROOT, capture_output=True, text=True, timeout=300)
    return p.returncode, p.stdout + p.stderr


def check_positive(td: Path) -> list[str]:
    errs: list[str] = []
    from openpyxl import Workbook

    demand = {
        "title": "内部隔离检查",
        "lines": [{
            "label": "接入", "class": "switch", "qty": 2,
            "hard": [
                {"slot": "copper_ports", "at_least": 8},
                {"slot": "switch_capacity_gbps", "at_least": 336},
            ],
        }],
    }
    prefix = td / "out"
    audit = td / "audit.jsonl"
    code, out = _run_plan(demand, prefix, audit, td)
    if code != 0:
        return [f"plan_network 退出码 {code}：{out[-300:]}"]
    # 1) 内部/控制台仍输出可降段（含合计/省多少钱），不是只留一句提示
    if "[可降]" not in out or "这几层" not in out:
        errs.append("控制台/内部结果页缺少 [可降] 段（D-509 方案甲要求内部保留）")
    elif not re.search(r"这\s+\d+\s+层合计", out):
        errs.append("控制台 [可降] 段缺「这 N 层合计」联动合计行")
    files = sorted(prefix.parent.glob(prefix.name + "-*.csv"))
    internals = [f for f in files if not f.name.endswith(".external.csv")]
    externals = [f for f in files if f.name.endswith(".external.csv")]
    if len(internals) != 3 or len(externals) != 3:
        errs.append(f"应写出 3 份内部 CSV + 3 份对外 CSV，实得 {[f.name for f in files]}")
        return errs
    # 2) 内部核价 CSV 保持原 9 列
    for f in internals:
        with f.open(encoding="utf-8-sig", newline="") as fh:
            rows = list(csv.reader(fh))
        if not rows or rows[0] != INTERNAL_HEADER:
            errs.append(f"内部核价 CSV 表头不对：{f.name} -> {rows[0] if rows else None}")
    # 3) 对外 CSV 无「可降/可省」且过 D-770 白名单
    for f in externals:
        text = f.read_text(encoding="utf-8-sig")
        for w in BANNED:
            if w in text:
                errs.append(f"对外 CSV 出现「{w}」：{f.name}")
        werr = check_external_csv_file(str(f))
        if werr:
            errs.append(f"对外 CSV 白名单未过：{f.name} -> {werr[0]}")
        with f.open(encoding="utf-8-sig", newline="") as fh:
            rows = list(csv.reader(fh))
        if not rows or rows[0] != ALLOWED_EXTERNAL_COLUMNS:
            errs.append(f"对外 CSV 表头不是 11 列：{f.name}")
    # 4) 对外 Excel 整簿无「可降/可省」
    xlsx_out = td / "对外报价.xlsx"
    code, out = _run_script("export_xlsx.py", [
        "--in", *[str(f) for f in externals], "--out", str(xlsx_out),
        "--view", "external", "--audit-log", str(td / "audit_xlsx.jsonl"),
    ])
    if code != 0 or not xlsx_out.exists():
        errs.append(f"对外 Excel 导出失败（code={code}）：{out[-200:]}")
    else:
        hits = _scan_excel_for_banned(xlsx_out)
        if hits:
            errs.append(f"对外 Excel 出现可降/可省：{hits[0]}")
    # 5) 客户原表加列整簿无「可降/可省」；用经济档对外 CSV 匹配原表「接入」行
    base = td / "客户原表.xlsx"
    wb = Workbook()
    ws = wb.active
    ws.title = "客户清单"
    ws.append(["序号", "名称", "数量"])
    ws.append([1, "接入", 2])
    wb.save(base)
    wb.close()
    ext_one = sorted(externals)[0]
    cust_out = td / "客户对外报价.xlsx"
    code, out = _run_script("export_customer_xlsx.py", [
        "--in", str(ext_one), "--base", str(base), "--out", str(cust_out),
        "--audit-log", str(td / "audit_customer.jsonl"),
    ])
    if code != 0 or not cust_out.exists():
        errs.append(f"客户原表加列导出失败（code={code}）：{out[-200:]}")
    else:
        hits = _scan_excel_for_banned(cust_out)
        if hits:
            errs.append(f"客户原表加列出现可降/可省：{hits[0]}")
    return errs


def check_negative(td: Path) -> list[str]:
    """负向注入：对外 CSV / 对外 Excel 守卫 / 客户原表加列路径夹带可降/可省都必须拦住。"""
    errs: list[str] = []
    from openpyxl import Workbook

    good_row = ["接入", "SKU-A", "2", "1000.00", "2000.00", "满足", "可降参考：去掉两率可省 3000", "", "准价", "", ""]
    bad_csv = td / "bad.external.csv"
    _write_csv(bad_csv, ALLOWED_EXTERNAL_COLUMNS, [good_row])
    if not check_external_rows(list(ALLOWED_EXTERNAL_COLUMNS), [good_row]):
        errs.append("白名单机检未拦住含可降/可省的对外行")
    if not check_external_csv_file(str(bad_csv)):
        errs.append("check_csv_file 未拦住含可降/可省的对外 CSV")
    try:
        export_xlsx.export_workbook([str(bad_csv)], str(td / "bad.xlsx"), force_view="external")
        errs.append("export_xlsx 未拦住含可降/可省的对外 CSV")
    except ValueError:
        pass
    # 工作簿落盘守卫负向（绕过 CSV 校验直接构造带可降的对外簿）
    bad_xlsx = td / "bad-wb.xlsx"
    wb = Workbook()
    ws = wb.active
    ws.title = "汇总"
    ws.append(["档位"] + ALLOWED_EXTERNAL_COLUMNS)
    ws.append(["经济档"] + good_row)
    wb.save(bad_xlsx)
    wb.close()
    try:
        export_xlsx._check_external_workbook(bad_xlsx)
        errs.append("对外工作簿守卫未拦住可降/可省字样")
    except ValueError:
        pass
    # 客户原表加列负向：CSV 夹带可降 → 拒收且清旧输出、无 tmp
    base = td / "neg-base.xlsx"
    wb = Workbook(); ws = wb.active; ws.title = "客户清单"
    ws.append(["序号", "名称", "数量"]); ws.append([1, "接入", 2])
    wb.save(base); wb.close()
    out = td / "neg-customer.xlsx"
    out.write_text("旧结果", encoding="utf-8")
    try:
        export_customer_xlsx.append_to_customer_xlsx(str(base), str(out), str(bad_csv))
        errs.append("客户原表加列未拦住含可降/可省的对外 CSV")
    except ValueError:
        pass
    if out.exists() or Path(str(out) + ".tmp.xlsx").exists():
        errs.append("客户原表加列拒收后旧输出或临时文件未清")
    return errs


def main() -> int:
    global BIN
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(BIN))
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    BIN = Path(a.bin)
    if not BIN.exists():
        print(f"找不到 {BIN}：先在仓库根跑 `cargo build -p ictwb-ingest --bin plan_network --offline`")
        return 2
    with tempfile.TemporaryDirectory(prefix="d509-reduction-") as td:
        tdp = Path(td)
        errs = check_positive(tdp)
        if a.self_test:
            errs += check_negative(tdp)
    if errs:
        for e in errs:
            print(f"FAIL {e}")
        return 1
    if a.self_test:
        print("D509_REDUCTION_ISOLATION_SELFTEST_OK（控制台仍有 [可降] / 内部 9 列 / 对外 CSV+Excel+客户原表无 可降/可省 / 负向三路必拦+清旧）")
    else:
        print("D509_REDUCTION_ISOLATION_OK（控制台仍有 [可降] / 对外 CSV+Excel+客户原表无 可降/可省）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
