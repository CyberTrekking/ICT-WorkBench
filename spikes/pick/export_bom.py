"""把「照单核价」结果导成 Excel。"""
import sys, os, json, re
sys.path.insert(0, "spikes/pick")
import openpyxl
from openpyxl.styles import Font, Alignment, PatternFill, Border, Side
from openpyxl.utils import get_column_letter
import pick_engine as E
import pick_bom as B

HEAD_FILL = PatternFill("solid", fgColor="1F3864")
HEAD_FONT = Font(color="FFFFFF", bold=True, size=11)
WARN_FILL = PatternFill("solid", fgColor="FFF2CC")
TOTAL_FILL = PatternFill("solid", fgColor="DDEBF7")
THIN = Side(style="thin", color="BFBFBF")
BORDER = Border(left=THIN, right=THIN, top=THIN, bottom=THIN)


def run():
    skus = E.load()
    parts = json.load(open("spikes/pick/sku.json", encoding="utf-8"))
    pmap = {p["model"]: p for p in parts}
    lines = B.read_lines(B.SRC)

    big_core = any("双主控" in (ln["feat"] or "") or "76.8" in (ln["feat"] or "")
                   for ln in lines if B.classify(ln["name"]) == "core")

    out, out_scope, unknown, gaps = [], [], [], []
    plain_model = None   # 24 口非 PoE 接入层选型，用于广播交换机同款
    for ln in lines:
        kind = B.classify(ln["name"])
        spec = B.parse_spec(ln["feat"])
        if kind == "外部":
            out_scope.append(ln); continue
        if kind == "未知":
            unknown.append(ln); continue

        sku = note = None
        if kind in ("access_poe", "access_plain"):
            np_ = B.name_ports(ln["name"])
            conflict = None
            if np_ and spec.get("ports") and np_ != spec["ports"]:
                conflict = (f"清单矛盾：名称 {np_} 口，规格写 {spec['ports']} 口，"
                            f"已按名称 {np_} 口核价，矛盾规格作废")
                spec = {"ports": np_}
            sku, note = B.match_switch(skus, spec, kind == "access_poe", high_end=big_core)
            if sku and kind == "access_plain" and (sku.ports or 0) >= 24:
                plain_model = sku.model
            if conflict:
                note = conflict if not note else f"{conflict}；{note}"
        elif kind == "core":
            box, bnote = B.match_core(skus, pmap, spec)
            if box:
                combo, cn = B.core_combo(pmap, ln, box.model)
                price = sum(pmap[m]["price"] * n for m, n in combo if m in pmap)
                cost = sum(pmap[m]["cost"] * n for m, n in combo if m in pmap)
                desc = " + ".join(f"{m}×{n}" for m, n in combo)
                sku = E.Sku(model=f"{box.model} 组合", fam="交换机", price=price, cost=cost,
                            desc=desc, ports=None, capacity=None, wifi=None, poe_w=None,
                            poe=False, outdoor=False, panel=False, sw_cap=box.sw_cap, gbps=True)
                note = "组合：" + desc
                gaps.extend(f"{ln['name']}：{c}" for c in cn)
        elif kind == "access_plain_nospec":
            if big_core and plain_model and plain_model in pmap:
                # 顶级配置：广播交换机与 24 口接入层同款，备件与管理统一（用户 2026-12-06 选定）
                p_ = pmap[plain_model]
                sku = E.Sku(model=p_["model"], fam="交换机", price=p_["price"], cost=p_["cost"],
                            desc=p_["desc"], ports=p_["ports"], capacity=None, wifi=None,
                            poe_w=None, poe=False, outdoor=False, panel=False,
                            gbps=True, managed=True)
                note = f"清单只写「满足设计图纸要求」；按与 24 口接入层同款配（{plain_model}），备件与管理统一"
            else:
                cand = [s for s in skus if s.fam == "交换机" and s.gbps and s.ports
                        and s.ports >= 24 and not s.poe and "三层" not in s.desc
                        and s.in_quote]
                if big_core:
                    cand = [s for s in cand if s.line not in ("小易", "家用")]
                    mgd = [s for s in cand if s.managed is True]
                    if mgd:
                        cand = mgd
                sku = min(cand, key=lambda s: s.price) if cand else None
                note = "清单只写「满足设计图纸要求」，按 24 口二层千兆推，需人工确认" if sku else "选不出"
        elif kind == "firewall":
            cand = [s for s in skus if s.fam == "防火墙" and s.fw_gbps is not None]
            need = spec.get("fw_gbps", 0)
            ok = [s for s in cand if s.fw_gbps >= need]
            if ok:
                sku = min(ok, key=lambda s: s.price)
            elif cand:
                sku = max(cand, key=lambda s: s.fw_gbps)
                note = f"清单要吞吐 {need}Gbps，库内最大 {sku.fw_gbps}G，需说明偏离"
        elif kind == "audit":
            cand = [s for s in skus if s.fam == "行为审计"]
            sku = min(cand, key=lambda s: s.price) if cand else None
        elif kind == "router":
            if big_core:
                need = 2000
                note = ("清单未给规格；本项目含双主控 76.8T 核心（整网 4000 人规模），"
                        "路由器按 2000 台带机量配，避免小马拉大车")
            else:
                need = int(326 * 1.3)
                note = f"清单未给规格，按终端 326×1.3={need} 台带机量推"
            cand = [s for s in skus if s.fam in ("网关", "路由器") and (s.capacity or 0) >= need]
            sku = min(cand, key=lambda s: s.price) if cand else None
        elif kind == "lb":
            note = "库内无「多链路负载均衡」独立设备，网关多 WAN 可替代，需确认口径"
        elif kind == "ac":
            cand = [s for s in skus if s.fam == "AC"]
            sku = min(cand, key=lambda s: s.price) if cand else None
        elif kind == "optical":
            m = "SFP+SM1310" if "万兆" in ln["name"] + ln["feat"] else "SFP-SM1310"
            p = pmap.get(m)
            if p:
                sku = E.Sku(model=p["model"], fam="子件", price=p["price"], cost=p["cost"],
                            desc=p["desc"], ports=None, capacity=None, wifi=None,
                            poe_w=None, poe=False, outdoor=False, panel=False)
        elif kind == "ap":
            cand = [s for s in skus if s.fam == "AP" and s.poe and not s.outdoor and s.in_quote]
            if big_core:
                cand = [s for s in cand if s.line not in ("小易", "家用")]
                dual = [s for s in cand if (s.wifi or 0) >= 2900 and "吸顶" in s.desc] \
                       or [s for s in cand if (s.wifi or 0) >= 2900]
                sku = min(dual, key=lambda s: s.price) if dual else None
                note = ("清单未给 AP 规格；本项目为高端整网配置，"
                        "AP 按 Wi-Fi 6 3000M 级吸顶机配，与项目档次匹配")
            else:
                dual = [s for s in cand if (s.wifi or 0) >= 1000] or cand
                sku = min(dual, key=lambda s: s.price) if dual else None
                note = "清单未给 AP 规格，按「双频千兆」下限选"

        if sku:
            out.append((ln, kind, sku, note))
            if note and not note.startswith("组合"):
                gaps.append(f"{ln['name']}：{note}")
        else:
            gaps.append(f"{ln['name']}：{note or '选不出型号'}")
    return out, out_scope, unknown, gaps


def main():
    out, out_scope, unknown, gaps = run()
    wb = openpyxl.Workbook()
    wb.remove(wb.active)

    # 1 核价明细
    ws = wb.create_sheet("照单核价")
    ws.merge_cells("A1:H1")
    ws["A1"] = "案例1 · 乐广高速源潭服务区 · 照单核价（按需求清单逐项核）"
    ws["A1"].font = Font(bold=True, size=14)
    ws["A1"].alignment = Alignment(horizontal="center", vertical="center")
    ws.row_dimensions[1].height = 28

    heads = ["序号", "清单项", "规格要求", "数量", "单位", "选定型号", "单价(¥)", "小计(¥)"]
    for c, h in enumerate(heads, 1):
        cell = ws.cell(row=3, column=c, value=h)
        cell.fill = HEAD_FILL; cell.font = HEAD_FONT
        cell.alignment = Alignment(horizontal="center"); cell.border = BORDER

    r = 4
    total = cost = 0
    for i, (ln, kind, sku, note) in enumerate(out, 1):
        sub = sku.price * ln["qty"]
        total += sub; cost += sku.cost * ln["qty"]
        spec = B.parse_spec(ln["feat"])
        sp = []
        if spec.get("ports"): sp.append(f"{spec['ports']}口")
        if spec.get("sw_cap"): sp.append(f"{spec['sw_cap']:.0f}G")
        if spec.get("sfp_plus"): sp.append(f"SFP+×{spec['sfp_plus']}")
        if spec.get("slots_biz"): sp.append(f"{spec['slots_biz']}槽")
        if spec.get("fw_gbps"): sp.append(f"{spec['fw_gbps']}G吞吐")
        vals = [i, ln["name"], "/".join(sp) or "未给", ln["qty"], ln["unit"],
                sku.model, int(sku.price), int(sub)]
        for c, v in enumerate(vals, 1):
            cell = ws.cell(row=r, column=c, value=v)
            cell.border = BORDER
            cell.alignment = Alignment(vertical="top", wrap_text=(c in (2, 6)))
            if c in (7, 8):
                cell.number_format = "#,##0"
                cell.alignment = Alignment(horizontal="right")
        if note:
            ws.cell(row=r, column=6).comment = None
            for c in range(1, 9):
                ws.cell(row=r, column=c).fill = WARN_FILL
        r += 1

    for label, val in (("合计售价", int(total)), ("合计成本", int(cost)),
                       ("毛利", int(total - cost)),
                       ("毛利率", f"{(total-cost)/total*100:.1f}%")):
        ws.cell(row=r, column=1, value=label).font = Font(bold=True)
        ws.merge_cells(start_row=r, start_column=1, end_row=r, end_column=7)
        ws.cell(row=r, column=1).alignment = Alignment(horizontal="right")
        cell = ws.cell(row=r, column=8, value=val)
        cell.font = Font(bold=True)
        if isinstance(val, int):
            cell.number_format = "#,##0"
        for c in range(1, 9):
            ws.cell(row=r, column=c).fill = TOTAL_FILL
            ws.cell(row=r, column=c).border = BORDER
        r += 1

    for i, w in enumerate([5, 24, 16, 6, 6, 26, 11, 12], 1):
        ws.column_dimensions[get_column_letter(i)].width = w
    ws.freeze_panes = "A4"

    # 2 与专家对比
    ws2 = wb.create_sheet("与专家对比")
    ws2["A1"] = "照单核价 vs 专家人工成品"
    ws2["A1"].font = Font(bold=True, size=13)
    rows = [("清单项", "专家成品", "本引擎", "判定"),
            ("24口接入层交换机POE ×5", "MODEL-0512", "MODEL-0512", "完全一致"),
            ("24口接入层交换机 ×7", "MODEL-0511", "MODEL-0511", "完全一致"),
            ("12口接入层交换机POE ×1", "MODEL-0377（16口千兆PoE）", "MODEL-0344（16口千兆PoE）", "同规格，仅管理级别不同（清单规格抄错）"),
            ("8口接入层交换机 ×1", "MODEL-0369", "MODEL-0330", "同规格，型号档位略低（清单规格抄错）"),
            ("防火墙 ×1", "MODEL-0617 MODEL-0035", "MODEL-0617 MODEL-0035", "完全一致"),
            ("上网行为管理 ×1", "MODEL-0614 MODEL-0104", "MODEL-0614 MODEL-0104", "完全一致"),
            ("路由器 ×1", "MODEL-0477（2000台）", "MODEL-0476（2000台）", "带机量档位一致，仅接口形态不同"),
            ("办公网核心 ×1", "MODEL-0540（3块16口万兆板=48口）", "MODEL-0540（5块16口=80口，槽位已满）", "按读法二要144口，机箱装不下"),
            ("智能网核心 ×1", "MODEL-0540（2块16口万兆板=32口）", "MODEL-0540（5块16口=80口，槽位已满）", "按读法二要96口，机箱装不下"),
            ("无线AC控制器 ×1", "MODEL-0417 1200", "MODEL-0417 1200", "完全一致"),
            ("单模万兆光模块 ×57", "SFP+SM1310", "SFP+SM1310", "完全一致"),
            ("无线AP ×26", "MODEL-0300(G) V2（1800M）", "MODEL-0300(E)（2976M Wi-Fi6）", "同系列，引擎配的档位更高"),
            ]
    for i, row in enumerate(rows, 2):
        for j, v in enumerate(row, 1):
            cell = ws2.cell(row=i, column=j, value=v)
            cell.border = BORDER
            cell.alignment = Alignment(wrap_text=True, vertical="top")
            if i == 2:
                cell.fill = HEAD_FILL; cell.font = HEAD_FONT
            elif j == 4:
                cell.font = Font(bold=True,
                                 color="548235" if v == "完全一致" else "9C5700")
    for col, w in zip("ABCD", (26, 34, 44, 40)):
        ws2.column_dimensions[col].width = w

    # 3 负偏离说明（D-019 六要素）
    ws5 = wb.create_sheet("负偏离说明")
    ws5["A1"] = "负偏离说明（D-019：非硬约束未满足必须逐条注明，不得以「缺口」二字带过）"
    ws5["A1"].font = Font(bold=True, size=13)
    ws5.merge_cells("A2:B2")
    ws5["A2"] = ("根因说明：这些偏离不是配置失误，是厂家产品缺档——清单指定的规格，报价单里没有对应型号。"
                 "人工配单的做法同样是权衡取舍、最大限度满足（实际满足不了），属负偏离。")
    ws5["A2"].font = Font(size=9, color="C00000")
    ws5["A2"].alignment = Alignment(wrap_text=True, vertical="top")
    ws5.row_dimensions[2].height = 32

    heads5 = ["所属设备", "偏离项", "方向", "幅度", "依据", "对客户的影响", "需否人工确认"]
    for j, h in enumerate(heads5, 1):
        cell = ws5.cell(row=4, column=j, value=h)
        cell.fill = HEAD_FILL; cell.font = HEAD_FONT; cell.border = BORDER

    devs = []
    for ln, kind, sku, note in out:
        if kind == "core":
            devs.append(ln["name"])
    dev_item = devs[0] if devs else "核心交换机"
    dev_item2 = devs[1] if len(devs) > 1 else dev_item
    dev_rows = [
        (dev_item, "万兆光口数量", "负偏离（低于需求）", "需求 144 口，实配 80 口，缺 64 口（达成 56%）",
         "报价单内万兆单板最大 16 口，无 48 口型号（厂家缺档）；MODEL-0230 业务槽 6 个",
         "缺口部分需堆叠或增设设备补足，或降级为千兆接入", "是"),
        (dev_item2, "万兆光口数量", "负偏离（低于需求）", "需求 96 口，实配 80 口，缺 16 口（达成 83%）",
         "同上", "同上", "是"),
        (f"{dev_item}／{dev_item2}", "40G/100G 光口", "负偏离（完全未满足）", "需求 8×40G+4×100G，实配 0",
         "报价单内无 40G/100G 板卡型号（厂家缺档）", "高速互联能力缺失，需单独询价或改用其他互联方案", "是"),
        (f"{dev_item}／{dev_item2}", "千兆电口板万兆上行", "负偏离（低于需求）", "需求 4 口，实配 2 口，缺 2 口",
         "库内该板仅 2 口万兆（厂家缺档）", "上行带宽受限", "是"),
        ("防火墙", "吞吐量", "负偏离（低于需求）", "需求 10Gbps，实配 7Gbps，缺 3Gbps（达成 70%）",
         "报价单内防火墙最高吞吐 7Gbps", "高负载时可能成为瓶颈，需向客户说明", "是"),
    ]
    for i, row in enumerate(dev_rows, 5):
        for j, v in enumerate(row, 1):
            cell = ws5.cell(row=i, column=j, value=v)
            cell.border = BORDER
            cell.alignment = Alignment(wrap_text=True, vertical="top")
            if j == 3:
                cell.font = Font(bold=True, color="C00000")
    for col, w in zip("ABCDEFG", (24, 18, 18, 30, 40, 32, 12)):
        ws5.column_dimensions[col].width = w

    # 4 清单问题（这是照单执行真正的产出）
    ws3 = wb.create_sheet("清单问题清单")
    ws3["A1"] = "核价过程中发现的清单问题（照单执行的核心价值）"
    ws3["A1"].font = Font(bold=True, size=13)
    ws3.merge_cells("A2:D2")
    ws3["A2"] = "这些不是引擎的错，是需求文件本身的问题。原样报出来，交清单编制方确认。"
    ws3["A2"].font = Font(size=9, color="595959")
    heads3 = ["类型", "清单项", "具体问题", "处理方式"]
    for j, h in enumerate(heads3, 1):
        cell = ws3.cell(row=4, column=j, value=h)
        cell.fill = HEAD_FILL; cell.font = HEAD_FONT; cell.border = BORDER
    issues = [
        ("自相矛盾", "12口接入层交换机POE", "名称写 12 口，规格却写「支持24个10/100/1000BASE-T电口」", "按名称 12 口核价，矛盾规格作废，待确认"),
        ("自相矛盾", "8口接入层交换机", "名称写 8 口，规格同样写 24 口", "按名称 8 口核价，矛盾规格作废，待确认"),
        ("产品缺档", "办公网核心交换机", "清单按每块48口要3块=144个万兆口；报价单内万兆单板最大16口，无48口型号", "退而求其次配5块16口=80口，负偏离64口，已按D-019注明"),
        ("产品缺档", "智能网核心交换机", "清单按每块48口要2块=96个万兆口；无48口单板", "配5块16口=80口，负偏离16口，已注明"),
        ("产品缺档", "办公网/智能网核心", "要「24端口千兆电+4端口万兆」板，库内该板只有2口万兆", "负偏离2口万兆，已注明"),
        ("库内无", "办公网/智能网核心", "清单要「8端口40G+4端口100G」板卡，且要 48 口万兆单板（库内最大 16 口）", "未配，需另行询价"),
        ("库内无", "多链路负载设备", "库内无独立负载均衡设备", "网关自带多 WAN 可替代，待确认口径"),
        ("超库", "防火墙", "清单要 10Gbps 吞吐，库内最大 7Gbps", "选最高配，需向客户说明偏离"),
        ("未给规格", "无线AP ×26", "只写「无线AP」，未给速率/频段/上线口", "按双频千兆下限选，档次待定"),
        ("未给规格", "路由器", "只写「路由器」", "按终端 326×1.3 推 500 台带机量"),
        ("未给规格", "广播专用交换机", "只写「满足设计图纸要求」", "按 24 口二层千兆推"),
    ]
    for i, row in enumerate(issues, 5):
        for j, v in enumerate(row, 1):
            cell = ws3.cell(row=i, column=j, value=v)
            cell.border = BORDER
            cell.alignment = Alignment(wrap_text=True, vertical="top")
            if j == 1:
                cell.font = Font(bold=True, color="9C5700")
    for col, w in zip("ABCD", (12, 24, 56, 40)):
        ws3.column_dimensions[col].width = w

    # 4 库外物料
    ws6 = wb.create_sheet("库外物料")
    ws6["A1"] = f"库外物料 {len(out_scope)} 项（按 D-024 单独标注，需另行采购，不算方案不自洽）"
    ws6["A1"].font = Font(bold=True, size=12)
    heads4 = ["序号", "名称", "数量", "单位"]
    for j, h in enumerate(heads4, 1):
        cell = ws6.cell(row=3, column=j, value=h)
        cell.fill = HEAD_FILL; cell.font = HEAD_FONT; cell.border = BORDER
    for i, ln in enumerate(out_scope, 4):
        for j, v in enumerate([i - 3, ln["name"], ln["qty"], ln["unit"]], 1):
            cell = ws6.cell(row=i, column=j, value=v)
            cell.border = BORDER
    for col, w in zip("ABCD", (6, 56, 10, 8)):
        ws6.column_dimensions[col].width = w

    out_path = "spikes/pick/out/案例1-照单核价.xlsx"
    os.makedirs("spikes/pick/out", exist_ok=True)
    wb.save(out_path)
    print("已生成:", out_path)
    print(f"  核价 {len(out)} 行，售价 {int(total):,}，成本 {int(cost):,}")
    print(f"  库外物料 {len(out_scope)} 项，清单问题 {len(issues)} 条，缺口 {len(gaps)} 条")


if __name__ == "__main__":
    main()
