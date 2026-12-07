"""九案例金额级差异归因（案例 1/2/3/7/9）。

audit_diff_cause.py 只给四类标签（补充件/档次差/型号替代/单方补配），回答不了
「差这几万块，具体差在哪些行」。本脚本按型号配对算金额，输出三件事：

  1. 双方总额差多少
  2. 我方多配了什么（引擎有、专家没有）／少配了什么（专家有、引擎没有），各占多少钱
  3. 同型号但数量不同的，差几台差多少钱

注意：金额归因仍是事实层计算，不是「谁对谁错」的结论。定性要人工确认。
"""
import os
import re
import sys

import openpyxl
from openpyxl.styles import Alignment, Font, PatternFill

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import check_vs_expert as C  # noqa: E402


BASE = C.BASE
OUT = C.OUT

# 每张表的列位（1 基）显式核对过：原单结构新增列在各案位置不同，按名字找会撞到
# 「主材价 / 综合单价 / 材料设备暂估合价」等旧列，金额算错。这些是外部固定表，位置稳定。
COLS = {
    "1e": dict(sh="弱电", head=4, model=9, qty=5, price=11, amt=12),
    "1x": dict(sh="弱电", head=4, model=9, qty=5, price=11, amt=7),
    "2e": dict(sh=None, head=2, model=11, qty=7, price=13, amt=14),
    "2x": dict(sh="方案", head=4, model=4, qty=7, price=11, amt=12),
    "3e": dict(sh="报价单", head=1, model=6, qty=5, price=8, amt=9),
    "3x": dict(sh="方案", head=4, model=4, qty=7, price=11, amt=12),
    "7e": dict(sh=None, head=2, model=10, qty=6, price=12, amt=13),
    "7x": dict(sh="方案", head=4, model=4, qty=7, price=11, amt=12),
    "9e": dict(sh="弱电设备", head=3, model=9, qty=6, price=11, amt=12),
    "9x": dict(sh="方案", head=4, model=4, qty=7, price=11, amt=12),
}

ENGINE = {
    "1": "案例1-报价（原单加列）.xlsx",
    "2": "案例2-报价（原单加列）.xlsx",
    "3": "案例3-报价（图片清单）.xlsx",
    "7": "案例7-报价（原单加列）.xlsx",
    "9": "案例9-报价（原单加列）.xlsx",
}

HEAD_BOLD = Font(bold=True, color="FFFFFF")
HEAD_FILL = PatternFill("solid", fgColor="44546A")
WARN_FILL = PatternFill("solid", fgColor="FFF2CC")


def _num(v):
    if v is None:
        return 0.0
    if isinstance(v, (int, float)):
        return float(v)
    t = str(v).replace(",", "").replace("¥", "").replace("￥", "").strip()
    try:
        return float(t)
    except ValueError:
        return 0.0


def _find_cols(sh):
    """按表头名找列，不按列序号硬编码。"""
    cols = {"model": None, "qty": None, "price": None, "amt": None, "name": None}
    head_rows = []
    for r in range(1, 8):
        hit = 0
        for c in range(1, min(sh.max_column, 30) + 1):
            v = sh.cell(r, c).value
            if isinstance(v, str) and v.strip():
                hit += 1
        if hit >= 4:
            head_rows.append(r)
    for r in head_rows:
        cur = {}
        for c in range(1, min(sh.max_column, 30) + 1):
            v = sh.cell(r, c).value
            if not isinstance(v, str):
                continue
            t = v.strip()
            if "型号" in t and cur.get("model") is None:
                cur["model"] = c
            elif ("数量" in t or "工程量" in t) and cur.get("qty") is None:
                cur["qty"] = c
            elif "金额" in t or "合价" in t:
                if "成本" not in t and cur.get("amt") is None:
                    cur["amt"] = c
            elif "单价" in t or "主材价" in t:
                if "成本" not in t and cur.get("price") is None:
                    cur["price"] = c
            elif ("名称" in t) and cur.get("name") is None:
                cur["name"] = c
        if cur.get("model"):
            cur.setdefault("head_row", r)
            return cur
    return None


def read_sheet(sh):
    """返回 {norm型号: {"model","name","qty","price","amt","row"}}，同型号多行合并。"""
    cols = _find_cols(sh)
    if not cols:
        return {}, None
    hr = cols.get("head_row", 1)
    out = {}
    blank = 0
    for r in range(hr + 1, min(sh.max_row, 600) + 1):
        mv = sh.cell(r, cols["model"]).value
        if not mv or not str(mv).strip():
            blank += 1
            if blank > 40:
                break
            continue
        blank = 0
        model = str(mv).strip()
        if model in ("型号", "型号/规格", "产品型号", "名称"):
            continue
        qty = _num(sh.cell(r, cols["qty"]).value) if cols.get("qty") else 0
        price = _num(sh.cell(r, cols["price"]).value) if cols.get("price") else 0
        amt = _num(sh.cell(r, cols["amt"]).value) if cols.get("amt") else 0
        if not amt and qty and price:
            amt = qty * price
        if not qty and amt and price:
            qty = round(amt / price, 2)
        name = str(sh.cell(r, cols["name"]).value or "") if cols.get("name") else ""
        k = k_for(model)
        if not k:
            continue
        d = out.setdefault(k, {"model": model, "name": name, "qty": 0.0,
                               "price": price, "amt": 0.0, "rows": []})
        d["qty"] += qty
        d["amt"] += amt
        if not d["price"] and price:
            d["price"] = price
        if name and not d["name"]:
            d["name"] = name
        d["rows"].append(r)
    return out, cols


def read_fixed(sh, m):
    out = {}
    blank = 0
    for r in range(m["head"] + 1, min(sh.max_row, 800) + 1):
        mv = sh.cell(r, m["model"]).value
        if not mv or not str(mv).strip():
            blank += 1
            if blank > 60:
                break
            continue
        blank = 0
        model = str(mv).strip()
        if model in ("型号", "型号/规格", "产品型号", "名称"):
            continue
        qty = _num(sh.cell(r, m["qty"]).value)
        price = _num(sh.cell(r, m["price"]).value)
        amt = _num(sh.cell(r, m["amt"]).value)
        if not amt and qty and price:
            amt = qty * price
        if not qty and amt and price:
            qty = round(amt / price, 2)
        k = C.norm(model)
        if not k:
            continue
        d = out.setdefault(k, {"model": model, "name": "", "qty": 0.0,
                               "price": price, "amt": 0.0, "rows": []})
        d["qty"] += qty
        d["amt"] += amt
        if not d["price"] and price:
            d["price"] = price
        d["rows"].append(r)
    return out


def load_side(path, m):
    if not os.path.exists(path):
        return {}, None
    w = openpyxl.load_workbook(path, data_only=True)
    for sh in w.worksheets:
        if m["sh"] and sh.title != m["sh"]:
            continue
        d = read_fixed(sh, m)
        if d:
            return d, sh.title
    return {}, None


_COST = None


PRICE_BOOK = [
    "/Users/CyberTrek/Documents/BRAND/2、价格、销量及库存/2026/261123BRAND价格表.xlsx",
    "/Users/CyberTrek/Documents/BRAND/2、价格、销量及库存/2026/261123BRAND价格表.xlsx",
    "/Users/CyberTrek/Documents/BRAND/2、价格、销量及库存/2026/261123BRAND普渠价格表.xlsx",
]


def cost_map():
    """型号 → (成本价, 售价)，来自报价单三份主数据全量（537 型号）。
    两边必须同口径：对外报价单记售价、专家成品记成本价，直接比会出现
    「差 100 万」的假差异（1000 的售价 vs 264 的成本）。一律折成本价（R-32）。"""
    global _COST
    if _COST is not None:
        return _COST
    _COST = {}
    alias = {"成本价": ("工程商参考价", "普通渠道参考价", "核心分销渠道参考价"),
             "售价": ("用户参考价",)}
    for f in PRICE_BOOK:
        if not os.path.exists(f):
            continue
        w = openpyxl.load_workbook(f, data_only=True)
        sh = w.worksheets[0]
        hr, cols = None, {}
        for r in range(1, 6):
            hit = {}
            for c in range(1, min(sh.max_column, 30) + 1):
                v = sh.cell(r, c).value
                if isinstance(v, str):
                    hit[v.strip()] = c
            if "产品型号" in hit:
                hr, cols = r, hit
                break
        if not hr:
            continue
        mc = cols["产品型号"]
        cc = next((cols[a] for a in alias["成本价"] if a in cols), None)
        pc = next((cols[a] for a in alias["售价"] if a in cols), None)
        for r in range(hr + 1, min(sh.max_row, 900) + 1):
            mv = sh.cell(r, mc).value
            if not mv:
                continue
            k = C.norm(str(mv))
            cost = _num(sh.cell(r, cc).value) if cc else 0
            price = _num(sh.cell(r, pc).value) if pc else 0
            if k and (cost or price):
                _COST[k] = (cost, price)
    return _COST


def k_for(model):
    return C.norm(str(model).replace("\xa0", " ").replace("\u3000", " "))


BOARD = re.compile(r"^(MF?\d{4}|M\d{4}.*-CM|MODEL-0562\d|MODEL-0582\d)|-CM$|板卡|引擎|电源模块", re.I)


def is_board(model):
    """机箱内的板卡 / 引擎 / 电源模块：专家常用「机箱+板卡」的模块化架构，
    引擎用「一台盒式整机」。这类不是漏配，是两种架构，要单独标出来。"""
    return bool(BOARD.search(str(model or "")))


def compare(case):
    eng, esh = load_side(os.path.join(OUT, ENGINE[case]), COLS[case + "e"])
    exp, xsh = load_side(os.path.join(BASE, "案例%s、配单成品.xlsx" % case), COLS[case + "x"])
    cm = cost_map()
    for v in eng.values():
        c, _p = cm.get(k_for(v["model"]), (None, None))
        if c:
            v["price"] = c
            v["amt"] = v["qty"] * c
    rows = []
    te = sum(v["amt"] for v in eng.values())
    tx = sum(v["amt"] for v in exp.values())
    for k in sorted(set(eng) | set(exp)):
        a, b = eng.get(k), exp.get(k)
        if a and b:
            dq = a["qty"] - b["qty"]
            da = a["amt"] - b["amt"]
            if abs(da) < 1 and abs(dq) < 0.01:
                continue
            kind = "数量差" if abs(da) >= 1 else "单价差"
            rows.append([kind, k, a["model"], b["model"], a["qty"], b["qty"],
                         a["price"], b["price"], da,
                         "同型号数量不同" if abs(dq) >= 0.01 else "同型号单价不同"])
        elif a and is_board(a["model"]):
            rows.append(["架构差-我方盒式", k, a["model"], "", a["qty"], 0,
                         a["price"], 0, a["amt"], "专家用机箱+板卡，我方用整机"])
        elif b and is_board(b["model"]):
            rows.append(["架构差-专家板卡", k, "", b["model"], 0, b["qty"],
                         0, b["price"], -b["amt"], "专家用机箱+板卡，我方用整机"])
        elif a:
            rows.append(["我方多配", k, a["model"], "", a["qty"], 0,
                         a["price"], 0, a["amt"], "专家方案里没有这一项"])
        else:
            rows.append(["我方少配", k, "", b["model"], 0, b["qty"],
                         0, b["price"], -b["amt"], "专家配了、引擎没配"])
    rows.sort(key=lambda x: -abs(x[8]))
    return rows, te, tx, esh, xsh


def main():
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "汇总"
    head = ["案例", "专家总额", "引擎总额", "差额(引擎-专家)",
            "我方多配", "我方少配", "架构差(我方盒式)", "架构差(专家板卡)",
            "数量差", "单价差", "明细合计", "核对"]
    ws.append(head)
    detail_sheets = []
    for case in ("1", "2", "3", "7", "9"):
        rows, te, tx, esh, xsh = compare(case)
        def cat(name, sign=1):
            return sum(sign * r[8] for r in rows if r[0] == name)

        gap = te - tx
        detail = sum(r[8] for r in rows)
        ws.append([f"案例{case}", round(tx), round(te), round(gap),
                   round(cat("我方多配")), round(cat("我方少配")),
                   round(cat("架构差-我方盒式")), round(cat("架构差-专家板卡")),
                   round(cat("数量差")), round(cat("单价差")),
                   round(detail), "相符" if abs(detail - gap) < 1 else "不符"])
        s = wb.create_sheet(f"案例{case}")
        s.append(["定性", "归一型号", "引擎型号", "专家型号", "引擎数量", "专家数量",
                  "引擎单价", "专家单价", "金额差(引擎-专家)", "说明"])
        for r in rows:
            s.append([r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], round(r[8]), r[9]])
        s.append([])
        s.append(["小计", "", "", "", "", "", "", "",
                  round(sum(r[8] for r in rows)), f"专家 {tx:,.0f} / 引擎 {te:,.0f}"])
        detail_sheets.append(s)
        print(f"案例{case}: 专家{tx:,.0f} 引擎{te:,.0f} 差{gap:,.0f} "
              f"明细合计{detail:,.0f}({'相符' if abs(detail - gap) < 1 else '不符'}) "
              f"{len(rows)}行 | 引擎表 {esh} / 专家表 {xsh}")
    for s in [ws] + detail_sheets:
        for c in s[1]:
            c.font = HEAD_BOLD
            c.fill = HEAD_FILL
            c.alignment = Alignment(horizontal="center", vertical="center")
        s.freeze_panes = "A2"
        widths = [12, 16, 16, 16, 12, 12, 16, 16, 12, 12, 14, 10, 40]
        for i, wd in enumerate(widths, 1):
            s.column_dimensions[openpyxl.utils.get_column_letter(i)].width = wd
    for row in ws.iter_rows(min_row=2):
        if len(row) > 11 and row[11].value == "不符":
            row[11].fill = WARN_FILL
    p = os.path.join(OUT, "九案例差异价差归因.xlsx")
    wb.save(p)
    print("saved", p)


if __name__ == "__main__":
    main()
