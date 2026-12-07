"""引擎 vs 专家人工配单 对账。

两种口径：
  A 行对齐（案例1）：专家成品直接挂在原单行上，按行号比型号。
  B 机型集合（案例2~9）：专家成品是「方案表」，只能比机型集合——共同 / 仅引擎 / 仅专家。
"""
import os
import re

import openpyxl

BASE = "/Users/CyberTrek/Desktop/真实需求案例及人工配单成品"
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")

# 案例: 引擎报价单文件名（型号列自动识别，各案表头位置都不一样：
# 案例2 在 K 列第2行、案例8 在 F 列第1行、案例9 在数据子表 I 列第3行）
ENGINE = {
    "1": "案例1-报价（原单加列）.xlsx",
    "2": "案例2-报价（原单加列）.xlsx",
    "5": "案例5-报价（原单加列）.xlsx",
    "6": "案例6-报价（原单加列）.xlsx",
    "7": "案例7-报价（原单加列）.xlsx",
    "9": "案例9-报价（原单加列）.xlsx",
    "3": "案例3-报价（图片清单）.xlsx",
    "4": "案例4-报价（图片清单）.xlsx",
    "8": "案例8-报价（图片清单）.xlsx",
}


def norm(s):
    t = str(s or "").strip()
    t = re.sub(r"[（(].*$", "", t)
    t = t.replace(" ", "").replace("　", "").upper()
    # 同款不同后缀不算差异：专家表写 N7820-EA、报价单写 N7820-E，是同一台机器。
    # 只去掉结尾的 -E / -EA，不动 -P（PoE）、-S（安全版）等有实义的后缀。
    t = re.sub(r"-EA?$", "", t)
    return t


def load_expert(case):
    """返回 {行号或序号: 型号}，兼容两种表结构。"""
    f = os.path.join(BASE, "案例%s、配单成品.xlsx" % case)
    if not os.path.exists(f):
        return {}, "none"
    w = openpyxl.load_workbook(f, data_only=True)
    sh = w.worksheets[0]
    # 先把整张表的表头区扫一遍：有「产品型号」就是方案表（案例8 第2行有个「型号」标题，
    # 直接按「型号」判会误走原单口径，按行号对齐后全错）
    for r in range(1, 12):
        for c in range(1, min(sh.max_column, 20) + 1):
            v = sh.cell(r, c).value
            if isinstance(v, str) and v.strip() == "产品型号":
                m, k = {}, 0
                for rr in range(r + 1, min(sh.max_row, 400) + 1):
                    x = sh.cell(rr, c).value
                    if x:
                        k += 1
                        m[rr] = str(x).strip()
                return m, "list"
    for r in range(1, 12):
        for c in range(1, min(sh.max_column, 20) + 1):
            v = sh.cell(r, c).value
            if not isinstance(v, str):
                continue
            if v.strip() == "型号":            # 原单结构
                m = {}
                for rr in range(r + 1, min(sh.max_row, 400) + 1):
                    x = sh.cell(rr, c).value
                    if x:
                        m[rr] = str(x).strip()
                return m, "row"
            if v.strip() == "产品型号":        # 方案表结构
                m = {}
                k = 0
                for rr in range(r + 1, min(sh.max_row, 400) + 1):
                    x = sh.cell(rr, c).value
                    if x:
                        k += 1
                        m[rr] = str(x).strip()
                return m, "list"
    return {}, "none"


def load_engine(case):
    """自动找「型号」表头：各案例表头在不同 sheet / 不同列。"""
    f = os.path.join(OUT, ENGINE[case])
    if not os.path.exists(f):
        return {}, {}
    w = openpyxl.load_workbook(f)
    for sh in w.worksheets:
        for r in range(1, 8):
            for c in range(1, min(sh.max_column, 20) + 1):
                v = sh.cell(r, c).value
                if isinstance(v, str) and v.strip() in ("型号/规格", "型号"):
                    eng, nm = {}, {}
                    for rr in range(r + 1, min(sh.max_row, 400) + 1):
                        x = sh.cell(rr, c).value
                        # 补充设备区块自带一套子表头（行44「名称/型号规格/…」），要跳过，
                        # 否则「型号/规格」这四个字会被当成一个型号参与对比。
                        if x and str(x).strip() not in ("型号/规格", "型号", "名称"):
                            eng[rr] = str(x).strip()
                        nm[rr] = sh.cell(rr, 2).value
                    return eng, nm
    # 案例6 原单没有表头行：型号在第 7 列、名称在第 3 列（列位硬编码，仅此案）
    sh = w.worksheets[0]
    eng, nm = {}, {}
    for rr in range(1, min(sh.max_row, 400) + 1):
        x = sh.cell(rr, 7).value
        if isinstance(x, str) and x.strip().upper().startswith("MODEL-"):
            eng[rr] = x.strip()
        nm[rr] = sh.cell(rr, 3).value
    return eng, nm


def main():
    rows, summary = [], []
    for case in ("1", "2", "3", "4", "5", "6", "7", "8", "9"):
        eng, nm = load_engine(case)
        exp, kind = load_expert(case)
        if kind == "row":
            same = diff = oe = ox = 0
            for r in sorted(set(eng) | set(exp)):
                a, b = eng.get(r), exp.get(r)
                if a and b:
                    ok = norm(a) == norm(b)
                    same, diff = (same + 1, diff) if ok else (same, diff + 1)
                    rows.append([case, r, str(nm.get(r) or "")[:30], a, b,
                                 "一致" if ok else "不一致"])
                elif a:
                    oe += 1
                    rows.append([case, r, str(nm.get(r) or "")[:30], a, "", "仅引擎配"])
                else:
                    ox += 1
                    rows.append([case, r, str(nm.get(r) or "")[:30], "", b, "仅专家配"])
            summary.append([case, "行对齐", same, diff, oe, ox, same + diff])
        elif kind == "list":
            eset = {}
            for r, v in eng.items():
                eset.setdefault(norm(v), v)
            xset = {}
            for r, v in exp.items():
                xset.setdefault(norm(v), v)
            both = sorted(set(eset) & set(xset))
            onlye = sorted(set(eset) - set(xset))
            onlyx = sorted(set(xset) - set(eset))
            for k in both:
                rows.append([case, "", "", eset[k], xset[k], "一致"])
            for k in onlye:
                rows.append([case, "", "", eset[k], "", "仅引擎配"])
            for k in onlyx:
                rows.append([case, "", "", "", xset[k], "仅专家配"])
            summary.append([case, "机型集合", len(both), 0, len(onlye), len(onlyx),
                            len(both) + len(onlye) + len(onlyx)])
        else:
            summary.append([case, "无专家表", 0, 0, 0, 0, 0])
        print("案例%s %s：一致 %s 不一致 %s 仅引擎 %s 仅专家 %s" % (
            case, kind, summary[-1][2], summary[-1][3], summary[-1][4], summary[-1][5]))

    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "逐行对账"
    ws.append(["案例", "原单行", "清单名称", "引擎型号", "专家型号", "结论"])
    for r in rows:
        ws.append(r)
    ws.freeze_panes = "A2"
    for c, wd in (("A", 6), ("B", 8), ("C", 32), ("D", 42), ("E", 42), ("F", 12)):
        ws.column_dimensions[c].width = wd

    ws2 = wb.create_sheet("汇总")
    ws2.append(["案例", "口径", "一致", "不一致", "仅引擎配", "仅专家配", "合计"])
    for r in summary:
        ws2.append(r)

    p = os.path.join(OUT, "九案例引擎与专家对比.xlsx")
    wb.save(p)
    print("写出", p)


if __name__ == "__main__":
    main()
