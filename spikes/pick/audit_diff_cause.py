"""九案例差异行自动初判（只做机器初判，不作归因结论）。

对账只告诉你「谁配了什么、哪里不一样」，不告诉你「为什么不一样」。本脚本按可机检
的规则给每条差异贴一个初判标签，供人工复核：

  补充件     引擎/专家一方只配了光模块、授权、电源、线缆这类跟随件
  档次差     同一系列、型号数字不同（如 MODEL-0202 vs MODEL-0208）
  型号替代   不同系列（如 MODEL-0208 vs MODEL-0183）
  数量差     同型号但数量不同（需数量数据，暂以台数合计近似）
  单方补配   仅一方有该设备，且不是补充件

注意：初判不是结论。按 1.8，任何进入交付或条款的归因都要独立第三方审查。
"""
import os
import re
import sys

import openpyxl

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import check_vs_expert as C  # noqa: E402

OUT = C.OUT

FOLLOWER = ("SFP", "光模块", "授权", "LIS", "电源", "线缆", "跳线", "模块")

SERIES = re.compile(r"^(MODEL-[A-Z]+)")


def cause(eng, exp, name=""):
    if eng and not exp:
        return "补充件" if any(k in eng.upper() for k in FOLLOWER) else "单方补配"
    if exp and not eng:
        return "补充件" if any(k in exp.upper() for k in FOLLOWER) else "单方补配"
    if not eng or not exp:
        return "无法判定"
    a, b = C.norm(eng), C.norm(exp)
    sa = SERIES.match(a)
    sb = SERIES.match(b)
    if sa and sb and sa.group(1) == sb.group(1):
        return "档次差"
    return "型号替代"


def main():
    rows = []
    for case in ("1", "2", "3", "4", "5", "6", "7", "8", "9"):
        eng, nm = C.load_engine(case)
        exp, kind = C.load_expert(case)
        if kind == "row":
            for r in sorted(set(eng) | set(exp)):
                a, b = eng.get(r), exp.get(r)
                if a and b and C.norm(a) == C.norm(b):
                    continue
                rows.append([case, str(nm.get(r) or "")[:26], a or "", b or "", cause(a, b)])
        elif kind == "list":
            eset = {C.norm(v): v for v in eng.values()}
            xset = {C.norm(v): v for v in exp.values()}
            for k in sorted(set(eset) - set(xset)):
                rows.append([case, "", eset[k], "", cause(eset[k], "")])
            for k in sorted(set(xset) - set(eset)):
                rows.append([case, "", "", xset[k], cause("", xset[k])])

    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "差异初判"
    ws.append(["案例", "清单名称", "引擎型号", "专家型号", "初判"])
    for r in rows:
        ws.append(r)
    ws.freeze_panes = "A2"
    for c, w in (("A", 6), ("B", 26), ("C", 40), ("D", 40), ("E", 12)):
        ws.column_dimensions[c].width = w

    ws2 = wb.create_sheet("按案汇总")
    ws2.append(["案例", "差异条数", "补充件", "档次差", "型号替代", "单方补配"])
    for case in ("1", "2", "3", "4", "5", "6", "7", "8", "9"):
        sub = [r for r in rows if r[0] == case]
        ws2.append([case, len(sub)] + [sum(1 for r in sub if r[4] == k)
                                       for k in ("补充件", "档次差", "型号替代", "单方补配")])

    p = os.path.join(OUT, "九案例差异初判.xlsx")
    wb.save(p)
    print("写出", p, "共", len(rows), "条差异")
    for case in ("1", "2", "3", "4", "5", "6", "7", "8", "9"):
        sub = [r for r in rows if r[0] == case]
        print(" 案例%s 差异 %d：%s" % (case, len(sub), " / ".join(
            f"{k}{sum(1 for r in sub if r[4]==k)}" for k in ("补充件", "档次差", "型号替代", "单方补配"))))


if __name__ == "__main__":
    main()
