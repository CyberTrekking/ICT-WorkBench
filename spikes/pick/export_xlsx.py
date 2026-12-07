"""把配单引擎的输出导出成 Excel 方案单（三档 + 与专家对比 + 差距）。"""
import sys, os
sys.path.insert(0, "spikes/pick")
import openpyxl
from openpyxl.styles import Font, Alignment, PatternFill, Border, Side
from openpyxl.utils import get_column_letter
import pick_engine as E
from pick_case1 import load_parts, build, INV, ZONES

HEAD_FILL = PatternFill("solid", fgColor="1F3864")
HEAD_FONT = Font(color="FFFFFF", bold=True, size=11)
TOTAL_FILL = PatternFill("solid", fgColor="DDEBF7")
GAP_FILL = PatternFill("solid", fgColor="FFF2CC")
THIN = Side(style="thin", color="BFBFBF")
BORDER = Border(left=THIN, right=THIN, top=THIN, bottom=THIN)


def write_sheet(wb, tier, lines, gaps):
    ws = wb.create_sheet(f"{tier}档")
    ws.merge_cells("A1:G1")
    ws["A1"] = f"{INV['name']} · {tier}档配单方案"
    ws["A1"].font = Font(bold=True, size=14)
    ws["A1"].alignment = Alignment(horizontal="center", vertical="center")
    ws.row_dimensions[1].height = 28

    ws.merge_cells("A2:G2")
    ws["A2"] = (f"输入：AP {INV['ap']} 台 / 有线点位 {INV['wired']} 个 / "
                f"弱电间 {ZONES} 个（42U×{INV['cabinets_42u']} + 12U×{INV['cabinets_12u']}）· "
                f"终端 {INV['terminals']} 台 · 防火墙需 {INV['fw_gbps_req']}G · "
                f"核心需 {INV['core_cap_req']/1000:.0f}Tbps")
    ws["A2"].alignment = Alignment(horizontal="center")
    ws["A2"].font = Font(color="595959", size=9)

    heads = ["角色", "型号", "数量", "单位", "单价(¥)", "小计(¥)", "选型依据"]
    for c, h in enumerate(heads, 1):
        cell = ws.cell(row=4, column=c, value=h)
        cell.fill = HEAD_FILL
        cell.font = HEAD_FONT
        cell.alignment = Alignment(horizontal="center", vertical="center")
        cell.border = BORDER

    r = 5
    for role, s, u, why in lines:
        vals = [role, s.model, u, "个" if role == "上联光模块" else "台",
                int(s.price), int(s.price * u), why]
        for c, v in enumerate(vals, 1):
            cell = ws.cell(row=r, column=c, value=v)
            cell.border = BORDER
            if c in (5, 6):
                cell.number_format = "#,##0"
                cell.alignment = Alignment(horizontal="right")
            if c == 7:
                cell.font = Font(size=9, color="595959")
        r += 1

    total = sum(s.price * u for _, s, u, _ in lines)
    cost = sum(s.cost * u for _, s, u, _ in lines)
    for label, val in (("合计售价", int(total)), ("合计成本", int(cost)),
                       ("毛利", int(total - cost)),
                       ("毛利率", f"{(total-cost)/total*100:.1f}%")):
        ws.cell(row=r, column=1, value=label).font = Font(bold=True)
        c = ws.cell(row=r, column=6, value=val)
        if isinstance(val, int):
            c.number_format = "#,##0"
        c.font = Font(bold=True)
        for cc in range(1, 8):
            ws.cell(row=r, column=cc).fill = TOTAL_FILL
            ws.cell(row=r, column=cc).border = BORDER
        r += 1

    if gaps:
        r += 1
        ws.cell(row=r, column=1, value="缺口说明").font = Font(bold=True, color="9C5700")
        r += 1
        for g in gaps:
            ws.merge_cells(start_row=r, start_column=1, end_row=r, end_column=7)
            cell = ws.cell(row=r, column=1, value="! " + g)
            cell.fill = GAP_FILL
            cell.alignment = Alignment(wrap_text=True, vertical="top")
            cell.border = BORDER
            r += 1

    for i, w in enumerate([14, 30, 8, 6, 12, 13, 52], 1):
        ws.column_dimensions[get_column_letter(i)].width = w
    ws.freeze_panes = "A5"
    return total, cost


def main():
    skus = E.load()
    parts = load_parts()
    wb = openpyxl.Workbook()
    wb.remove(wb.active)

    summary = []
    for tier in ("经济", "均衡", "性能"):
        lines, gaps = build(tier, skus, parts)
        t, c = write_sheet(wb, tier, lines, gaps)
        summary.append((tier, len(lines), t, c, len(gaps)))

    # 对比页
    ws = wb.create_sheet("与专家对比")
    ws["A1"] = "本引擎输出 vs 专家人工配单成品（案例1）"
    ws["A1"].font = Font(bold=True, size=13)
    rows = [
        ("设备类别", "专家人工成品", "本引擎", "结论"),
        ("无线 AP", "MODEL-0300(G) V2 ×26", "经济 EAP102(E)-V2 / 均衡 EAP262(E) / 性能 EAP272(MG)，均 ×26", "数量一致，型号按档位分"),
        ("POE 接入交换机", "MODEL-0512 ×5", "每间 1 台，按弱电间数 ×5", "台数一致"),
        ("非 POE 接入交换机", "MODEL-0511 ×7", "每间 1 台 ×5", "少 2 台，专家按楼层多留余量"),
        ("核心交换机", "MODEL-0540 机箱式 ×2（办公网 1 + 智能网 1，各 76.8Tbps，双主控双电源）",
         "MODEL-0537 机箱组合 ×1（38.4Tbps）",
         "少 1 台是因为引擎只算一张网；两张网是物理隔离的办公网与智能网，不是主备冗余"),
        ("防火墙", "MODEL-0617 MODEL-0035", "MODEL-0617 MODEL-0035", "完全一致"),
        ("上网行为管理", "MODEL-0614 MODEL-0104", "经济/均衡 U3100，性能 U3210", "经济/均衡一致"),
        ("路由器", "MODEL-0477（2000 台）", "经济 N7205-E(500) / 均衡 N7305-EA(500) / 性能 N7820-E(2000)", "性能档一致，经济档选更省"),
        ("AC 控制器", "MODEL-0417 1200", "MODEL-0417 1200", "完全一致"),
        ("万兆光模块", "SFP+SM1310 ×57", "×40（10 条上联 ×4 芯）", "少 17 个，专家含冗余"),
    ]
    for i, row in enumerate(rows, 2):
        for j, v in enumerate(row, 1):
            cell = ws.cell(row=i, column=j, value=v)
            cell.border = BORDER
            cell.alignment = Alignment(wrap_text=True, vertical="top")
            if i == 2:
                cell.fill = HEAD_FILL
                cell.font = HEAD_FONT
    for col, w in zip("ABCD", (18, 38, 48, 34)):
        ws.column_dimensions[col].width = w

    # 差距页
    ws2 = wb.create_sheet("差距与缺口")
    ws2["A1"] = "引擎现在能算到哪、还差什么"
    ws2["A1"].font = Font(bold=True, size=13)
    gaps = [
        ("已补齐", "安全设备", "防火墙 / 上网行为管理 / AC 三类整机已能从库内选出，并按吞吐、带机量、可管理 AP 数判据", "与专家型号一致"),
        ("已补齐", "核心层容量", "同时看端口数和交换容量；需求写了 76.8Tbps 就按 76.8T 判，达不到会明确报缺口", "自动改走机箱式"),
        ("已补齐", "机箱组合", "主机箱 + 线卡 + 电源按需配齐，聚合为一行交付（D-112 的组合型整机）", "能配，但未按清单指定板卡配"),
        ("已补齐", "企业路由器", "MODEL-0446 系列按带机量纳入网关层，不再只有 SMB 网关", "2000 台机型可选"),
        ("已补齐", "光模块", "每条上联按近端 2 + 远端 2 = 4 芯算，比原来只算 2 芯准确", "40 个 vs 专家 57"),
        ("仍缺", "多平面（双网）", "清单是办公网 + 智能网两张物理隔离的网，设备成对；引擎把点位和 AP 全算成一张网", "需支持多平面拆分，影响核心/防火墙/接入全套"),
        ("仍缺", "照单执行", "清单第 48/49 行直接写明板卡配置（3块48万兆光板、1块24千兆电板、双主控双电源）；引擎按容量自行推断，与清单要求不符", "参数表式需求应照单核价，不是自己重算"),
        ("仍缺", "光模块冗余", "专家 57 个含备用，引擎按实算 40 个", "需加备件比例参数"),
        ("仍缺", "交换容量覆盖", "76.8Tbps 库内最高 38.4Tbps，只能选最高配并报偏离", "需库外机箱或向客户说明"),
        ("仍缺", "图纸分区", "弱电间数从机柜条数推，读不了图纸定分区", "需图纸解析"),
        ("仍缺", "库外物料", "网线、机柜、配线架不在报价单，未出行", "按 D-024 单独标注"),
    ]
    heads = ["状态", "能力项", "说明", "备注"]
    for j, h in enumerate(heads, 1):
        cell = ws2.cell(row=3, column=j, value=h)
        cell.fill = HEAD_FILL
        cell.font = HEAD_FONT
        cell.border = BORDER
    for i, g in enumerate(gaps, 4):
        for j, v in enumerate(g, 1):
            cell = ws2.cell(row=i, column=j, value=v)
            cell.border = BORDER
            cell.alignment = Alignment(wrap_text=True, vertical="top")
            if j == 1:
                cell.font = Font(bold=True,
                                 color="548235" if v == "已补齐" else "9C5700")
    for col, w in zip("ABCD", (8, 16, 66, 26)):
        ws2.column_dimensions[col].width = w

    out = "spikes/pick/out/案例1-三档方案.xlsx"
    os.makedirs("spikes/pick/out", exist_ok=True)
    wb.save(out)
    print("已生成:", out)
    for tier, n, t, c, g in summary:
        print(f"  {tier}: {n} 行，售价 {int(t):,}，成本 {int(c):,}，毛利 {int(t-c):,}，缺口 {g} 条")


if __name__ == "__main__":
    main()
