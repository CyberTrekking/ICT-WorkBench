"""导出任意案例的照单核价表（通用版）。

用法：python3 spikes/pick/export_any.py 6
输出：spikes/pick/out/案例<N>-照单核价.xlsx
"""
import os
import sys

import openpyxl
from openpyxl.styles import Alignment, Font

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_any as A
import pick_engine as R


def ports_sheet(rows, specs=None):
    """「端口占用」表的纯计算部分（D-280 / C-129-1）。

    返回 (明细行列表, 合计万兆, 合计千兆)。抽成纯函数是为了让门禁能在不写
    xlsx 的前提下断言导出的口数与规格值一致——只修不打桩，下一处还会漏
    （第 129 轮 T12 的意见）。
    """
    _sp = specs if specs is not None else R.load_specs()
    detail = []
    _tot_10g = _tot_1g = 0
    for r in rows:
        if "光模块" in r[0] or not str(r[2]).startswith("MODEL-"):
            continue
        sp = _sp.get(r[2]) or {}
        x10, x1, ge = A.spec_int(sp.get("xs")), A.spec_int(sp.get("sfp")), A.spec_int(sp.get("ge_total"))
        if not (x10 or x1 or ge):
            continue
        used = min(1, max(x10, x1)) * r[1] if max(x10, x1) else 0
        _tot_10g += x10 * r[1]
        _tot_1g += x1 * r[1]
        detail.append((r[0][:26], r[2], r[1], x10 * r[1], used if x10 else 0,
                       x1 * r[1], used if x1 else 0, ge * r[1],
                       "上行占用按每台 1 个光口估算；本方案暂无逐条链路拓扑，接线须现场按图纸确认"))
    return detail, _tot_10g, _tot_1g


def main(case):
    r = A.compute(case)
    rows, gaps, exp = r["rows"], r["gaps"], r["exp"]
    tp, tc, ep, ec = r["tp"], r["tc"], r["ep"], r["ec"]

    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "照单核价"
    # 统一口径：金额一律按成本价（工程商参考价/普通渠道参考价）计算，售价只作参考列
    # 「价格性质」独立成列（D-317）：概算行 = 清单没给参数、按库内最低档推定的，
    # 它的金额不是按清单算出来的，混在合计里会被当成准价用。
    ws.append(["清单项", "数量", "型号", "成本单价", "售价(参考)", "小计(成本)",
               "小计(售价参考)", "价格性质", "说明"])
    for row in rows:
        rn, q, model, price, cost, spr, scost, note = row
        note = note or ""
        is_est = note.startswith("[概算]")
        ws.append([rn, q, model, cost, price, scost, spr,
                   "概算（清单未给参数）" if is_est else "准价",
                   note.replace("[概算] ", "", 1)])
    tp = sum((r[6] or 0) for r in rows)      # 合计一口价 = 成本口径
    tr = sum((r[5] or 0) for r in rows)      # 售价只作参考
    est_c = sum((r[6] or 0) for r in rows if str(r[7] or "").startswith("[概算]"))
    firm_c = tp - est_c
    ws.append(["合计（成本口径）", "", "", "", "", tp, tr, "",
               f"售价参考 {tr:,.0f}，毛利率 {(1 - tp / tr) * 100:.1f}%" if tr else ""])
    if est_c:
        ws.append(["其中：准价（按清单参数核）", "", "", "", "", firm_c, "", "",
                   "已按清单写明的规格逐项核过"])
        ws.append(["其中：概算（按库内最低档推定）", "", "", "", "", est_c, "", "",
                   "清单未给参数，仅供概算，定标前须按图复核"])
    ws2 = wb.create_sheet("与专家对比")
    ws2.append(["专家型号", "数量", "专家单价", "本引擎", "结论"])
    mine = {x[2] for x in rows}
    for m, v in exp.items():
        ws2.append([m, v["qty"], v["price"], "已选" if m in mine else "未选",
                    "一致" if m in mine else "不同"])
    for m in mine - set(exp):
        ws2.append([m, "", "", "已选", "本引擎另选"])
    ws2.append([])
    # 专家表里既有售价也有成本；对照必须成本对成本（D-257），否则差额没有意义。
    # 案例4 曾出现「专家合计 35,157（售价） vs 本引擎 12,421（成本）」这种错位对照。
    ec = sum((v.get("cost") or 0) * (v["qty"] or 0) for v in exp.values())
    ws2.append(["专家合计（售价，仅供参考）", "", ep, "", ""])
    ws2.append(["专家合计（成本，对照基准）", "", ec, "", ""])
    ws2.append(["本引擎合计（成本）", "", tp, "", f"差额 {tp - ec:+,.0f}"])

    ws3 = wb.create_sheet("缺口与待确认")
    # 处置类型单独成列（D-315）：客户筛「库外自购」就是自己买的东西，
    # 筛「待确认」就是要找我们或厂家定的事，不必在一大段文字里逐句找。
    import re as _re2
    def _split(g):
        m = _re2.match(r"\[(.+?)\]\s*(.*)", g[2] or "")
        if m:
            return [g[0], g[1], m.group(1), m.group(2)]
        return [g[0], g[1], "待确认", g[2]]

    _rows = [_split(g) for g in gaps]
    from collections import Counter as _C
    _cnt = _C(r[2] for r in _rows)
    ws3.append([f"共 {len(_rows)} 条：" + "、".join(f"{k} {v} 条" for k, v in _cnt.most_common())])
    ws3.append(["清单项", "数量", "处置类型", "原因与建议"])
    for r in sorted(_rows, key=lambda x: (x[2], str(x[0]))):
        ws3.append(r)

    # 端口占用表（D-280）：方案目前没有「哪台接哪台」的拓扑，至少让客户看清
    # 每类设备的光口/电口被占用多少、还剩多少，判断物理上接不接得上。
    ws4 = wb.create_sheet("端口占用")
    ws4.append(["清单项", "型号", "数量", "万兆光口(总)", "万兆已占", "千兆光口(总)",
                "千兆已占", "电口(总)", "说明"])
    _detail, _tot_10g, _tot_1g = ports_sheet(rows)
    for d in _detail:
        ws4.append(list(d))
    ws4.append([])
    ws4.append(["合计万兆光口", _tot_10g, "合计千兆光口", _tot_1g])

    for w in (ws, ws2, ws3, ws4):
        w.column_dimensions["A"].width = 30
        w.column_dimensions["C"].width = 32
        w.column_dimensions["H"].width = 45
        for row in w.iter_rows():
            for cell in row:
                cell.alignment = Alignment(vertical="center", wrap_text=True)

    os.makedirs("spikes/pick/out", exist_ok=True)
    out = f"spikes/pick/out/案例{case}-照单核价.xlsx"
    wb.save(out)
    print(f"已生成: {out}")
    print(f"  核价 {len(rows)} 行，成本 {tp:,.0f}，售价参考 {tr:,.0f}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "6")
