"""导出案例2 照单核价表。"""
import os
import re
import sys

import openpyxl
from openpyxl.styles import Font, Alignment

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_case2 as C
import pick_engine as E

OUT = "spikes/pick/out/案例2-照单核价.xlsx"


def main():
    skus = E.load()
    lines = C.read_by_header(C.SRC)
    exp = C.read_expert(C.EXPERT)

    rows, gaps = [], []
    for ln in lines:
        n, q = ln["name"], ln["qty"]
        if q == 0 or re.search(r"^(监控|综合布线|网络|安防|智能化).{0,4}系统$", n):
            continue
        if re.search(r"半球|枪机|摄像机", n):
            gaps.append((n, q, "监控摄像机，产品库无此品类")); continue
        if re.search(r"硬盘录像机|硬盘|存储", n):
            gaps.append((n, q, "存储设备，产品库无此品类")); continue
        if re.search(r"机柜|弱电箱|配线|网线|双绞|配管", n):
            gaps.append((n, q, "综合布线/机柜，库外物料")); continue

        if "AP" in n.upper():
            panel = "面板" in n or "墙面" in n
            cand = [s for s in skus if s.fam == "AP" and s.panel == panel and s.gbps and s.line != "易光"]
            w6 = [s for s in cand if re.search(r"802\.11ax|Wi-?Fi\s*6|WIFI6", s.desc, re.I)]
            cand = w6 or cand
            best = min(cand, key=lambda s: s.price) if cand else None
            if best:
                rows.append([n, "吸顶AP" if not panel else "面板AP", q, best.model, best.price, best.cost,
                             best.price * q, best.cost * q, "清单要求 Wi-Fi 6（802.11ax）"])
            continue

        if re.search(r"网关|路由器", n):
            need = 200 if "200" in ln["feat"] else 100
            cand = [s for s in skus if s.model.startswith("MODEL-0304") and s.poe
                    and s.capacity and s.capacity >= need and (s.ports or 0) >= 10]
            best = min(cand, key=lambda s: s.price) if cand else None
            if best:
                rows.append([n, "网关", q, best.model, best.price, best.cost,
                             best.price * q, best.cost * q, f"10 口 PoE、带机 {need} 台"])
            continue

        if re.search(r"POE|PoE|poe", n) and "交换机" in n:
            mp = re.search(r"(\d+)\s*口", n)
            need = int(mp.group(1)) if mp else 8
            cand = [s for s in skus if s.poe and s.gbps and s.ports and s.ports >= need
                    and not E.is_low_power(s.model, s.desc, s.ports, s.poe_w)]
            sfp = [s for s in cand if "SFP" in s.desc]
            cand = sfp or cand
            best = min(cand, key=lambda s: s.price) if cand else None
            if best:
                rows.append([n, "接入交换机 PoE", q, best.model, best.price, best.cost,
                             best.price * q, best.cost * q, f"≥{need} 口千兆 PoE + 光口上联"])
            continue

    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "照单核价"
    hdr = ["清单项", "角色", "数量", "选定型号", "单价", "成本", "小计", "成本小计", "说明"]
    ws.append(hdr)
    for c in range(1, len(hdr) + 1):
        ws.cell(1, c).font = Font(bold=True)
    for r in rows:
        ws.append(r)
    tp = sum(r[6] for r in rows); tc = sum(r[7] for r in rows)
    ws.append(["合计", "", "", "", "", "", tp, tc, f"毛利率 {(1 - tc / tp) * 100:.1f}%"])
    for c in range(1, len(hdr) + 1):
        ws.cell(ws.max_row, c).font = Font(bold=True)

    ws2 = wb.create_sheet("与专家对比")
    ws2.append(["清单项", "专家型号", "专家数量", "专家单价", "本引擎型号", "判定"])
    for c in range(1, 7):
        ws2.cell(1, c).font = Font(bold=True)
    mine = {r[0]: r[3] for r in rows}
    for m, v in exp.items():
        hit = [k for k, mv in mine.items() if mv == m]
        label = hit[0] if hit else "—"
        ws2.append([label, m, v["qty"], v["price"],
                    mine.get(label, "—"), "一致" if hit else "不同"])
    ws2.append([])
    ws2.append(["专家合计", "", "", sum(v["price"] * v["qty"] for v in exp.values()), "", ""])
    ws2.append(["本引擎合计", "", "", tp, "", ""])

    ws3 = wb.create_sheet("库外物料")
    ws3.append(["清单项", "数量", "原因"])
    for g in gaps:
        ws3.append(list(g))

    for w in (ws, ws2, ws3):
        w.column_dimensions["A"].width = 24
        w.column_dimensions["D"].width = 30
        w.column_dimensions["I"].width = 40
        for row in w.iter_rows():
            for cell in row:
                cell.alignment = Alignment(vertical="center", wrap_text=True)

    os.makedirs("spikes/pick/out", exist_ok=True)
    wb.save(OUT)
    print(f"已生成: {OUT}")
    print(f"  核价 {len(rows)} 行，售价 {tp:,.0f}，成本 {tc:,.0f}")


if __name__ == "__main__":
    main()
