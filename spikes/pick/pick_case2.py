"""案例2 照单核价：小型监控+无线项目。

与案例1 的差别：清单列布局不同（按表头名称映射，不按列号硬编码，R-05），
且不是顶级配置（无大核心），用于检验「非顶级配置不强行配网管机」的边界。
"""
import json
import os
import re
import sys

import openpyxl

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_engine as E

SRC = "/Users/CyberTrek/Desktop/真实需求案例及人工配单成品/案例2、真实需求.xlsx"
EXPERT = "/Users/CyberTrek/Desktop/真实需求案例及人工配单成品/案例2、配单成品.xlsx"


def read_by_header(path):
    ws = openpyxl.load_workbook(path, data_only=True).active
    # 表头行定位 + 按名称映射列
    col = {}
    hdr_row = None
    for r in range(1, min(ws.max_row, 6) + 1):
        for c in range(1, ws.max_column + 1):
            v = str(ws.cell(r, c).value or "").replace("\n", "").strip()
            if v == "序号":
                hdr_row = r
            if v in ("项目名称", "项目特征描述", "工程量", "计量单位"):
                col[v] = c
    assert hdr_row and col.get("项目名称"), "表头未识别"
    out = []
    for r in range(hdr_row + 1, ws.max_row + 1):
        name = ws.cell(r, col["项目名称"]).value
        if not name:
            continue
        qty = ws.cell(r, col.get("工程量", 7)).value
        out.append({
            "name": str(name).strip(),
            "feat": str(ws.cell(r, col.get("项目特征描述", 4)).value or ""),
            "unit": str(ws.cell(r, col.get("计量单位", 6)).value or ""),
            "qty": int(qty) if isinstance(qty, (int, float)) else 0,
        })
    return out


def read_expert(path):
    ws = openpyxl.load_workbook(path, data_only=True)["方案"]
    out = {}
    for r in range(1, ws.max_row + 1):
        m = ws.cell(r, 4).value
        if m and str(m).startswith("MODEL-"):
            out[str(m).strip()] = {
                "qty": ws.cell(r, 7).value, "price": ws.cell(r, 9).value,
                "cost": ws.cell(r, 11).value,
            }
    return out


def main():
    skus = E.load()
    lines = read_by_header(SRC)
    print(f"清单 {len(lines)} 行\n")
    got, gaps = [], []

    for ln in lines:
        n = ln["name"]
        q = ln["qty"]
        if q == 0 or re.search(r"^(监控|综合布线|网络|安防|智能化).{0,4}系统$", n):
            continue   # 分部标题行，不是设备
        if re.search(r"半球|枪机|摄像机", n):
            gaps.append(f"[说明] {n}：监控摄像机，产品库无此品类（库外物料，D-024 不算不自洽）"); continue
        if re.search(r"硬盘录像机|硬盘|存储", n):
            gaps.append(f"[说明] {n}：存储设备，产品库无此品类（库外物料，D-024 不算不自洽）"); continue
        if re.search(r"机柜|弱电箱|配线|网线|双绞|配管", n):
            gaps.append(f"[说明] {n}：综合布线/机柜，库外物料（D-024 不算不自洽）"); continue

        if "AP" in n.upper():
            panel = "面板" in n or "墙面" in n
            cand = [s for s in skus if s.fam == "AP" and s.panel == panel and s.gbps]
            cand = [s for s in cand if s.line != "易光"]   # 易光是光口/ONU 系列，不做常规无线覆盖
            # 清单写明 Wi-Fi 6（802.11ax），AC1200 等上一代机型不满足
            w6 = [s for s in cand if re.search(r"802\.11ax|Wi-?Fi\s*6|WIFI6", s.desc, re.I)]
            if w6:
                cand = w6
            best = min(cand, key=lambda s: s.price) if cand else None
            if best:
                got.append((n, best.model, q, best.price, best.cost,
                            f"按{'面板' if panel else '吸顶'}AP 取库内最便宜千兆款"))
            else:
                gaps.append(f"{n}：库内无对应 AP")
            continue

        if re.search(r"网关|路由器", n):
            need = 200 if "200" in ln["feat"] else 100
            cand = [s for s in skus if s.model.startswith("MODEL-0304") and s.poe]
            ok = [s for s in cand if s.capacity and s.capacity >= need and (s.ports or 0) >= 10]
            best = min(ok, key=lambda s: s.price) if ok else None
            if best:
                got.append((n, best.model, q, best.price, best.cost,
                            f"清单要 10 口 PoE、带机 {need} 台"))
            else:
                gaps.append(f"{n}：库内无 10 口 PoE 且带机 ≥{need} 的网关")
            continue

        if re.search(r"POE|PoE|poe", n) and "交换机" in n:
            mp = re.search(r"(\d+)\s*口", n)
            need = int(mp.group(1)) if mp else 8
            cand = [s for s in skus if s.poe and s.gbps and s.ports and s.ports >= need
                    and not E.is_low_power(s.model, s.desc, s.ports, s.poe_w)]
            # 接入交换机须有光口上联到核心（D-245 附带约束）
            with_sfp = [s for s in cand if "SFP" in s.desc]
            if with_sfp:
                cand = with_sfp
            best = min(cand, key=lambda s: s.price) if cand else None
            if best:
                got.append((n, best.model, q, best.price, best.cost,
                            f"需 ≥{need} 口千兆 PoE，取最便宜（非顶级配置，不强制可网管）"))
            else:
                gaps.append(f"{n}：库内无 ≥{need} 口千兆 PoE")
            continue

        gaps.append(f"{n}：未归类，需人工判断")

    print(f"{'清单项':<22}{'型号':<28}{'量':>3}{'单价':>9}{'成本':>8}  说明")
    tot_p = tot_c = 0
    for n, m, q, p, c, note in got:
        tot_p += p * q; tot_c += c * q
        print(f"{n:<22}{m:<28}{q:>3}{p:>9,.0f}{c:>8,.0f}  {note[:34]}")
    print(f"{'合计':<50}{tot_p:>11,.0f}{tot_c:>8,.0f}")

    print("\n与专家对比：")
    exp = read_expert(EXPERT)
    mine = {m for _, m, *_ in got}
    ep = sum(v["price"] * v["qty"] for v in exp.values())
    ec = sum(v["cost"] * v["qty"] for v in exp.values())
    for m, v in exp.items():
        flag = "✓ 一致" if m in mine else "≠ 不同"
        print(f"  {flag}  专家 {m:<26} ×{v['qty']:<3.0f} 售{v['price']:>7,.0f} 成本{v['cost']:>6,.0f}")
    for m in mine - set(exp):
        print(f"  + 本引擎另选 {m}")
    print(f"\n专家合计 售价 {ep:,.0f} / 成本 {ec:,.0f}")
    print(f"本引擎   售价 {tot_p:,.0f} / 成本 {tot_c:,.0f}   差额 {tot_p - ep:+,.0f}")

    if gaps:
        print("\n库外/未归类：")
        for g in gaps:
            print("  ·", g)


if __name__ == "__main__":
    main()
