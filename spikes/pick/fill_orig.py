#!/usr/bin/env python3
"""在原报价单上加列填写（D-320）。

用户 2026-12-06 要求：**拿客户那份原始 Excel 当底稿，原样保留，只在右边加列填。**
不是重新生成一张新表——客户要的是他自己的清单原封不动，我们只往里补型号和价格。

做法：
  - 打开 `案例N、真实需求.xlsx`（只读，另存到 out/），保留原有全部列、格式、公式
  - **原表已有「单价 / 金额 / 备注」空列的，直接填进去，不重复加列**
  - 只在缺的列上新增：「型号/规格」所有表都没有，一律新增
  - 两行合并表头（主材价 / 合价 / 综合单价 / 暂估）语义不唯一，不猜，一律新增列
  - 按原文件行号逐行填：能配的填型号单价金额；不能配的单价金额留空、说明写原因
  - 表尾有「合计」行就填进去，没有就追加一行
  - 方案补充的子件（授权、光模块、电源、分光器）放表尾「补充设备」区块

用法：python3 spikes/pick/fill_orig.py <案例号>
"""
import os
import re
import sys

ROOT = "/Users/CyberTrek/Coding/WorkBench"
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes/pick"))

import openpyxl
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter

import pick_any as P
import frame_fill as FF
import export_quote as Q

# 成本价查表（D-370，用户 2026-12-07 拍板：对外报价单同时给「单价」与「成本价」两列，
# 由业务员按客户类型选一列给人看）。成本价一律取自报价单「工程商参考价 / 普通渠道参考价」，
# 用 RAW 而不是型号池，因为补充件里的电源、板卡不在池内。
COST = {k: v.get("cost") for k, v in P.RAW.items()}

BASE = "/Users/CyberTrek/Desktop/真实需求案例及人工配单成品"

HEAD_FILL = PatternFill("solid", fgColor="D9E9F7")
NONE_FILL = PatternFill("solid", fgColor="F2F2F2")
THIN = Side(style="thin", color="B0B0B0")
BOX = Border(left=THIN, right=THIN, top=THIN, bottom=THIN)

TWO_ROW_HINT = ("主材价", "合价", "综合单价", "暂估")


def norm(v):
    return re.sub(r"\s|\n", "", str(v or ""))


def find_hdr(ws):
    """找表头行：同一行既有「名称」类列，又有「数量 / 工程量」类列。没有则返回 None。"""
    for r in range(1, 8):
        vals = [norm(ws.cell(r, c).value) for c in range(1, ws.max_column + 1)]
        has_name = any(v in ("子目名称", "项目名称", "设备名称", "名称") for v in vals)
        has_qty = any(("数量" in v or "工程量" in v) for v in vals)
        if has_name and has_qty:
            return r
    return None


def last_used_col(ws):
    last = 1
    for c in range(1, ws.max_column + 1):
        for r in range(1, ws.max_row + 1):
            if str(ws.cell(r, c).value or "").strip():
                last = c
                break
    return last


def detect_cols(ws, hdr):
    """返回 (单价列, 金额列, 备注列)。两行合并表头语义不唯一，一律不认。"""
    if not hdr:
        return None, None, None
    nxt = [norm(ws.cell(hdr + 1, c).value) for c in range(1, ws.max_column + 1)]
    if any(h in nxt for h in TWO_ROW_HINT):
        return None, None, None

    price_c = amt_c = note_c = None
    for c in range(1, ws.max_column + 1):
        v = norm(ws.cell(hdr, c).value)
        if v == "单价" and price_c is None:
            price_c = c
        elif v in ("金额", "合计", "合价") and amt_c is None:
            amt_c = c
        elif "备注" in v and note_c is None:
            note_c = c
    return price_c, amt_c, note_c


def main(case):
    src = os.path.join(BASE, f"案例{case}、真实需求.xlsx")
    if not os.path.exists(src):
        print(f"案例{case}：原始清单不是 xlsx（需求为图片），跳过")
        return False

    r = P.compute(case)
    recs = Q.build_skeleton(r)
    # 框式机箱自动补齐（D-366，用户 2026-12-07 拍板）：清单只写了机箱时，
    # 补管理板/业务板/电源，否则客户拿到的是一排空铁盒
    recs, frame_notes = FF.attach(recs)
    for n in frame_notes:
        print(f"  补件：{n}")
    lines = r["lines"]

    wb = openpyxl.load_workbook(src)      # 保留公式与格式
    ws = wb.active

    hdr = find_hdr(ws)
    used = last_used_col(ws)

    # 一律在右侧新增 4 列，原表任何一个单元格都不碰：
    # 案例5 原表单价列里本来就有人填过 758 / 335，写进去就覆盖客户既有数据了。
    model_c = used + 1
    desc_c = model_c + 1
    price_c = model_c + 2
    amt_c = model_c + 3
    ok_c = model_c + 4
    note_c = model_c + 5
    scope_c = model_c + 6
    cost_c = model_c + 7

    # 写前校验：新增列必须是空的，否则说明列定位算错了，直接停
    for c in (model_c, desc_c, price_c, amt_c, ok_c, note_c, scope_c, cost_c):
        for rr in range(1, ws.max_row + 1):
            if ws.cell(rr, c).value not in (None, ""):
                raise SystemExit(f"案例{case}：第 {c} 列原表已有数据，停止写入，需人工确认列位")

    new_cols = [(model_c, "型号/规格"), (desc_c, "产品描述"), (price_c, "单价(元)"),
                (amt_c, "金额(元)"), (ok_c, "满足情况"), (note_c, "偏离说明"),
                (scope_c, "不属本报价范围"), (cost_c, "成本价(元)·内部价勿外发")]
    head_row = hdr if hdr else 1
    if hdr:
        for c, t in new_cols:
            cell = ws.cell(hdr, c, t)
            cell.font = Font(bold=True)
            cell.fill = HEAD_FILL
            cell.alignment = Alignment(horizontal="center", vertical="center", wrap_text=True)
            cell.border = BOX

    by_no = {x[0]: x for x in recs if x[0]}
    total = 0
    c_total = 0
    n_q = 0

    for no, ln in enumerate(lines, 1):
        row = ln.get("row")
        rec = by_no.get(no)
        if not row or not rec:
            continue
        _, name, qty, unit, model, price, amt, note, is_sub = rec
        if is_sub:
            continue

        if model:
            n_q += 1
            total += amt or 0
            ws.cell(row, model_c, model)
            # 原表单价列若带金额公式，只填单价，金额交给公式算
            ws.cell(row, desc_c, Q.prod_desc(model))
            ws.cell(row, price_c, price)
            ws.cell(row, amt_c, amt)
            _cv = COST.get(model)
            if _cv:
                ws.cell(row, cost_c, _cv * (qty or 1))
                c_total += _cv * (qty or 1)
            ws.cell(row, ok_c, Q.status_word(note))
            d = Q.status_detail(note)
            # 特征库授权默认按 1 年（D-368，用户 2026-12-07 拍板）。必须让客户看见
            # 「这是 1 年」和「能换 3 年」，否则一年后特征库停更会变成扯皮。
            if re.search(r"LIS-1Y|LIC-1Y", str(model), re.I):
                d = (d + "；" if d else "") + "授权 1 年，可选 3 年（约省 20%）"
            if d:
                ws.cell(row, note_c, Q.sanitize(d))
        else:
            # 不属本报价范围的行：归属说明单独一列，不混进「偏离说明」
            ws.cell(row, scope_c, Q.clientize(note))
            for c in (model_c, desc_c, price_c, amt_c, ok_c, note_c):
                ws.cell(row, c).fill = NONE_FILL

        for c in (model_c, desc_c, price_c, amt_c, ok_c, note_c, scope_c, cost_c):
            cell = ws.cell(row, c)
            cell.border = BOX
            cell.alignment = Alignment(vertical="center", wrap_text=(c in (model_c, desc_c, ok_c, note_c, scope_c)))
        ws.cell(row, price_c).number_format = "#,##0.00"
        ws.cell(row, amt_c).number_format = "#,##0.00"
        ws.cell(row, cost_c).number_format = "#,##0.00"

    subs = [x for x in recs if x[8]]
    s_total = sum((x[6] or 0) for x in subs)

    # 表尾合计（主行 + 补充件，之前漏算了补充件）
    foot = None
    for rr in range(ws.max_row, max((hdr or 1), 1), -1):
        a = norm(ws.cell(rr, 1).value)
        b = norm(ws.cell(rr, 2).value)
        if "合计" in (a + b) and len(a + b) <= 8:
            foot = rr
            break
    if foot is None:
        foot = ws.max_row + 1
        ws.cell(foot, 2, "合计（本报价范围）").font = Font(bold=True)
    ws.cell(foot, amt_c, total + s_total).font = Font(bold=True)
    ws.cell(foot, amt_c).number_format = "#,##0.00"
    ws.cell(foot, note_c, f"原始清单 {len(lines)} 行，本报价覆盖 {n_q} 行").font = Font(bold=True)
    ws.cell(foot, cost_c, c_total).font = Font(bold=True)
    ws.cell(foot, cost_c).number_format = "#,##0.00"

    # 补充设备
    if subs:
        r0 = foot + 2
        ws.cell(r0, 2, "方案补充设备（原清单未列，价格已含在上方合计内）").font = Font(bold=True, color="1F4E79")
        hd = r0 + 1
        for c, t in ((2, "名称"), (model_c, "型号/规格"), (desc_c, "产品描述"), (price_c, "单价(元)"),
                     (amt_c, "金额(元)"), (ok_c, "满足情况"), (note_c, "说明")):
            ws.cell(hd, c, t).font = Font(bold=True)
            ws.cell(hd, c).fill = HEAD_FILL
            ws.cell(hd, c).border = BOX
        rr = hd + 1
        s_total = 0
        for _, name, qty, unit, model, price, amt, note, is_sub in subs:
            ws.cell(rr, 2, f"{name.replace('　└ ', '')} × {qty}")
            ws.cell(rr, model_c, model)
            ws.cell(rr, desc_c, Q.prod_desc(model))
            ws.cell(rr, price_c, price).number_format = "#,##0.00"
            ws.cell(rr, amt_c, amt).number_format = "#,##0.00"
            _cv = COST.get(model)
            if _cv:
                ws.cell(rr, cost_c, _cv * (qty or 1)).number_format = "#,##0.00"
            ws.cell(rr, note_c, note)
            # 补充件里的特征库授权同样要标明年限（D-368），否则客户以为买断了
            if re.search(r"LIS-1Y|LIC-1Y", str(model), re.I):
                cur = ws.cell(rr, note_c).value or ""
                if "1 年" not in str(cur):
                    ws.cell(rr, note_c, (str(cur) + "；" if cur else "") + "授权 1 年，可选 3 年（约省 20%）")
            for c in (2, model_c, desc_c, price_c, amt_c, ok_c, note_c):
                ws.cell(rr, c).border = BOX
            s_total += amt or 0
            rr += 1
        ws.cell(rr, 2, "补充设备小计（已含在上方合计内，不另加）").font = Font(bold=True)
        ws.cell(rr, amt_c, s_total).font = Font(bold=True)
        ws.cell(rr, amt_c).number_format = "#,##0.00"
        pass

    for w, c in ((24, model_c), (48, desc_c), (11, price_c), (13, amt_c), (10, ok_c),
                 (40, note_c), (40, scope_c), (13, cost_c)):
        ws.column_dimensions[get_column_letter(c)].width = w

    os.makedirs("spikes/pick/out", exist_ok=True)
    dst = f"spikes/pick/out/案例{case}-报价（原单加列）.xlsx"
    wb.save(dst)
    print(f"已生成: {dst}")
    print(f"  表头行 {hdr} | 新增 {model_c}=型号 {desc_c}=描述 {price_c}=单价 {amt_c}=金额 "
          f"{ok_c}=满足 {note_c}=偏离 {scope_c}=归属")
    print(f"  原表 {len(lines)} 行数据 → 填价 {n_q} 行 | 补充件 {len(subs)} 行 | 合计 {total + s_total:,.0f}")
    return True


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "1")


def main_img(case):
    """图片案例（3/4/8）：需求是图片，没有电子清单，按标准格式出一张表。"""
    import json
    from collections import defaultdict

    r = P.compute(case)
    recs = Q.build_skeleton(r)
    d = json.load(open(os.path.join(ROOT, "spikes/pick/cases_img.json"), encoding="utf-8"))
    src = {x["name"]: x for x in d[str(case)]}

    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "报价单"
    head = ["序号", "设备名称", "规格要求", "单位", "数量", "型号/规格", "产品描述",
            "单价(元)", "金额(元)", "满足情况", "偏离说明", "不属本报价范围",
            "成本价(元)·内部价勿外发"]
    for i, t in enumerate(head, 1):
        c = ws.cell(1, i, t)
        c.font = Font(bold=True)
        c.fill = HEAD_FILL
        c.alignment = Alignment(horizontal="center", vertical="center", wrap_text=True)
        c.border = BOX

    total = 0
    n_q = 0
    rr = 2
    for no, name, qty, unit, model, price, amt, note, is_sub in recs:
        if is_sub:
            continue
        feat = ""
        for k, v in src.items():
            if Q.clean_name(k) == Q.clean_name(name):
                feat = str(v.get("feat") or "")[:120]
                break
        if model:
            n_q += 1
            total += amt or 0
        ws.cell(rr, 1, no)
        ws.cell(rr, 2, name)
        ws.cell(rr, 3, feat)
        ws.cell(rr, 4, unit)
        ws.cell(rr, 5, qty)
        ws.cell(rr, 6, model)
        ws.cell(rr, 7, Q.prod_desc(model) if model else "")
        ws.cell(rr, 8, price).number_format = "#,##0.00"
        ws.cell(rr, 9, amt).number_format = "#,##0.00"
        _cv = COST.get(model) if model else None
        if _cv:
            ws.cell(rr, 13, _cv * (qty or 1)).number_format = "#,##0.00"
        if model:
            ws.cell(rr, 10, Q.status_word(note))
            d = Q.status_detail(note)
            if d:
                ws.cell(rr, 11, Q.sanitize(d))
        else:
            ws.cell(rr, 12, Q.clientize(note))
        if not model:
            for c in range(1, 14):
                ws.cell(rr, c).fill = NONE_FILL
        for c in range(1, 14):
            ws.cell(rr, c).border = BOX
            ws.cell(rr, c).alignment = Alignment(vertical="center", wrap_text=(c in (2, 3, 7, 10, 11, 12)))
        rr += 1

    subs = [x for x in recs if x[8]]
    if subs:
        ws.cell(rr + 1, 2, "方案补充设备（清单未列，随主机配置）").font = Font(bold=True, color="1F4E79")
        rr += 2
        for _, name, qty, unit, model, price, amt, note, is_sub in subs:
            ws.cell(rr, 2, f"{name.replace('　└ ', '')} × {qty}")
            ws.cell(rr, 6, model)
            ws.cell(rr, 7, Q.prod_desc(model))
            ws.cell(rr, 8, price).number_format = "#,##0.00"
            ws.cell(rr, 9, amt).number_format = "#,##0.00"
            for c in range(1, 12):
                ws.cell(rr, c).border = BOX
            total += amt or 0
            rr += 1

    ws.cell(rr, 2, "合计（本报价范围）").font = Font(bold=True)
    ws.cell(rr, 9, total).font = Font(bold=True)
    ws.cell(rr, 9).number_format = "#,##0.00"
    ws.cell(rr, 11, f"清单 {len(recs) - len(subs)} 行，本报价覆盖 {n_q} 行").font = Font(bold=True)

    for w, c in ((6, 1), (24, 2), (40, 3), (7, 4), (7, 5), (24, 6), (46, 7),
                 (11, 8), (13, 9), (10, 10), (38, 11), (38, 12)):
        ws.column_dimensions[get_column_letter(c)].width = w
    ws.freeze_panes = "A2"

    dst = f"spikes/pick/out/案例{case}-报价（图片清单）.xlsx"
    wb.save(dst)
    print(f"已生成: {dst}")
    print(f"  清单 {len(recs) - len(subs)} 行 → 填价 {n_q} 行 | 补充件 {len(subs)} 行 | 合计 {total:,.0f}")
    return True
