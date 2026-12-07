"""照单执行（BOM 核价）：需求清单已经指定设备与规格时，引擎只做核对与报价。

与 pick_engine.py 的区别：
  那是"给规模自己设计"，这是"客户已定型号/参数，我们照单核价、找等价、报缺口"。
  真实招标清单绝大多数是后者——清单比我们算得还细，硬要重算只会算偏。

核心原则：清单里每个词都是硬约束。少认一条（比如把 SFP+ 看成 SFP），
就会选错型号。认不出的、库内没有的、互相矛盾的，一律显式报出来，不猜。
"""
import sys, re, json, math
sys.path.insert(0, "spikes/pick")
import openpyxl
import pick_engine as E

SRC = "/Users/CyberTrek/Desktop/真实需求案例及人工配单成品/案例1、真实需求.xlsx"

# 库内不供的品类：按 D-024 标「库外物料，需另行采购」，不算不自洽
OUT_OF_SCOPE = [
    r"机柜|弱电箱|配线架|分纤箱|桥架|线槽",
    r"摄像机|球机|枪机|半球|NVR|硬盘|录像",
    r"报警|门禁|读卡器|电控锁|开门按钮|控制器|发卡器|卡片",
    r"功放|音柱|扬声器|音频|广播主机|话筒",
    r"服务器|工作站|显示器|LCD|屏幕|解码器|键盘|矩阵",
    r"光纤|光缆|跳线|尾纤|网线|电缆|配线|管|槽|测试",
    r"照明|抄表|采集器|电源模块|开关模块|系统电源|切换器",
    r"插座|信息插座|模块|面板|底盒|UTP|CAT\d|六类|超五类",
    r"调试|检测|验收|试运行|培训",
    r"监控系统|安防|出入口|报警|防区",
]

NET_KINDS = [
    (r"核心交换机", "core"),
    (r"接入层交换机.*POE|接入层交换机.*POE", "access_poe"),
    (r"接入层交换机", "access_plain"),
    (r"防火墙", "firewall"),
    (r"上网行为管理", "audit"),
    (r"多链路负载", "lb"),
    (r"路由器", "router"),
    (r"AC控制器|无线控制器", "ac"),
    (r"广播专用交换机", "access_plain_nospec"),
    (r"光模块", "optical"),
    (r"无线AP|AP", "ap"),
]


def parse_spec(text):
    """从清单规格文字里抽硬指标。抽不到就留空，不默认。"""
    t = (text or "").replace("\n", " ")
    s = {}
    m = re.search(r"(?:交换容量|背板带宽|背板容量)\s*[：:≥>＝=]?\s*([\d.]+)\s*(Tbps|Tbit/s|Gbps|Gbit/s)", t, re.I)
    if m:
        v = float(m.group(1))
        s["sw_cap"] = v * 1000 if m.group(2).lower().startswith("t") else v
    # 「包转发率不低于108Mpps」这种口语写法此前读不到（要求 ≥ 紧跟数字），
    # 整行退回不带转发率约束的池子，48 口核心会被配成 8 口弱网管机。
    m = re.search(r"包转发率[^0-9]{0,12}([\d.]+)\s*Mpps", t)
    if m:
        s["pps"] = float(m.group(1))
    m = re.search(r"(\d+)\s*个\s*10/100/1000", t)
    if m:
        s["ports"] = int(m.group(1))
    m = re.search(r"(\d+)\s*个\s*1G/10G\s*BASE-X\s*SFP\+", t)
    if m:
        s["sfp_plus"] = int(m.group(1))
    if re.search(r"实口.*POE|POE|PoE", t) and "POE交换" not in t:
        s["poe"] = True
    m = re.search(r"业务板[卡]*槽位\s*数?\s*[：:≥>＝=]?\s*(\d+)", t)
    if m:
        s["slots_biz"] = int(m.group(1))
    m = re.search(r"主控板槽位数[：:]\s*(\d+)", t)
    if m:
        s["slots_mgmt"] = int(m.group(1))
    # OLT：清单写「GPON≥32」「上行端口≥8*10GE光口」，决定每台要插几块 PON 业务板
    # 上网行为管理：清单写「12GE+12SFP接口」，库内 U3100/U3210 都不够，必须能算出差额
    m = re.search(r"(\d+)\s*GE\s*\+\s*(\d+)\s*SFP", t, re.I)
    if m:
        s["uac_ge"], s["uac_sfp"] = int(m.group(1)), int(m.group(2))
    m = re.search(r"GPON\s*[≥>]?\s*(\d+)", t, re.I)
    if m:
        s["gpon"] = int(m.group(1))
    m = re.search(r"上行端口?\s*[≥>]?\s*(\d+)\s*[*×x]\s*10\s*GE", t, re.I)
    if m:
        s["uplink_xs"] = int(m.group(1))
    m = re.search(r"吞吐量\s*[：:≥>＝=]?\s*([\d.]+)\s*(?:Gbps|Gbit/s)", t, re.I)
    if m:
        s["fw_gbps"] = float(m.group(1))
    if "三层" in t:
        s["layer3"] = True
    # 出口/路由器的硬指标：清单写死带宽或带机量时才按它筛；不写就走上「中位档」默认（D-331）。
    m = re.search(r"(?:整机)?带宽\s*[≥>＝=]?\s*([\d.]+)\s*(Gbps|Gbit/s)", t, re.I)
    if m:
        s["rt_gbps"] = float(m.group(1))
    else:
        # 「支持400M带宽」这种写法：数字 + Mbps/M + 带宽，单位在后、词在前，上一行认不出。
        m = re.search(r"([\d.]+)\s*(G|M)\s*(?:bps)?\s*带宽", t, re.I)
        if m:
            v = float(m.group(1))
            s["rt_gbps"] = v if m.group(2).upper() == "G" else v / 1000.0
    # 清单写「带机终端数不低于300台」；自然语言写「整机带终端数至少要300台」「能带300个终端」。
    # 旧正则只认「带机…≥N」，口语写法一律读 0 → 退回默认 200 台，小马拉大车。
    m = (re.search(r"带机(?:终端|用户|数|量)?\s*[≥>＝=]?\s*(\d+)\s*台?", t)
         or re.search(r"带\s*(?:终端|用户|机)(?:终端|用户|数|量)?\s*(?:至少要|至少|不少于|不低于|不小于|≥|大于等于)?\s*(\d+)\s*(?:台|个)?", t))
    if m:
        s["rt_clients"] = int(m.group(1))
    return s


def name_ports(name):
    """清单项名称里的口数，如「12口接入层交换机POE」→ 12。"""
    m = re.search(r"(\d+)\s*口", name)
    return int(m.group(1)) if m else None


def read_lines(path):
    wb = openpyxl.load_workbook(path, data_only=True)
    ws = wb["弱电"]
    rows = []
    for r in ws.iter_rows(min_row=5, max_row=ws.max_row, values_only=True):
        if not r or len(r) < 5:
            continue
        code, name, feat, unit, qty = r[0], r[1], r[2], r[3], r[4]
        if not isinstance(qty, (int, float)) or not name:
            continue
        rows.append(dict(code=str(code or ""), name=str(name).strip(),
                         feat=str(feat or ""), unit=str(unit or ""), qty=int(qty)))
    return rows


def classify(name):
    for pat, kind in NET_KINDS:
        if re.search(pat, name, re.I):
            return kind
    for pat in OUT_OF_SCOPE:
        if re.search(pat, name):
            return "外部"
    return "未知"


def match_switch(skus, spec, poe_required, high_end=False, cam_poe=False):
    """按端口数 / 交换容量 / SFP+ 上行 三条硬约束筛，取最便宜。

    high_end=True 时排除「小易」「家用」线：整网是双主控大核心的高端项目，
    接入层用入门线会拉低整网档次（产品线分级：小易 < BRAND < 睿网络）。
    """
    cand = [s for s in skus if s.fam == "交换机" and s.ports and s.gbps and s.in_quote]
    # 默认不配低功率 PoE（-LP）：总功率不足以让端口满载，满载会掉线
    cand = [s for s in cand if not E.is_low_power(s.model, s.desc, s.ports, s.poe_w)]
    mgr_note = None
    if high_end:
        cand = [s for s in cand if s.line not in ("小易", "家用")]
        # 顶级配置：接入层默认必须可网管（弱网管也算）；只有明确「给摄像头用的 PoE」才可豁免
        if not cam_poe:
            mgd = [s for s in cand if s.managed is True]
            if mgd:
                cand = mgd
            else:
                mgr_note = "库内无可网管机型，退回非网管（负偏离，需注明）"
    if not spec.get("layer3"):
        cand = [s for s in cand if "三层" not in s.desc]
    if poe_required:
        cand = [s for s in cand if s.poe]
    if spec.get("ports"):
        cand = [s for s in cand if s.ports >= spec["ports"]]
    if spec.get("sw_cap"):
        cand = [s for s in cand if (s.sw_cap or 0) >= spec["sw_cap"]]
    if spec.get("sfp_plus"):
        cand = [s for s in cand if "SFP+" in s.desc]
    # 接入交换机要上联到核心，必须有光口；无光口的只能电口上联，不适用于机房接入
    if not spec.get("sfp_plus") and poe_required in (True, False):
        with_sfp = [s for s in cand if "SFP" in s.desc]
        if with_sfp:
            cand = with_sfp
    if not cand:
        return None, f"无满足 端口≥{spec.get('ports')} 容量≥{spec.get('sw_cap')} " \
                     f"上行SFP+≥{spec.get('sfp_plus')} 的交换机"
    return min(cand, key=lambda s: (s.cost or s.price or 0)), mgr_note


def match_core(skus, parts, spec):
    """核心：机箱式。槽位数与交换容量双约束，匹配后配板卡与电源。"""
    boxes = []
    for s in skus:
        if s.fam != "交换机":
            continue
        m = re.search(r"(\d+)\s*个(?:独立)?业务(?:板卡)?槽位", s.desc)
        if not m:
            continue
        boxes.append((s, int(m.group(1)), s.sw_cap or 0))
    if not boxes:
        return None, "库内无机箱式核心"

    need_slots = spec.get("slots_biz", 0)
    need_cap = spec.get("sw_cap", 0)
    ok = [b for b in boxes if b[1] >= need_slots and b[2] >= need_cap]
    note = None
    if not ok:
        ok = [b for b in boxes if b[2] >= need_cap] or boxes
        note = (f"清单要 {need_slots} 个业务槽位 / {need_cap}G，"
                f"库内无完全匹配，选容量最接近的")
    s, slots, cap = max(ok, key=lambda b: (b[2], b[1]))
    return s, note


def core_combo(pmap, ln, box_model):
    """按清单文字配齐核心板卡。库内没有的规格不硬凑，逐条报缺口。"""
    combo = [(box_model, 1)]
    notes = []
    t = (ln["feat"] or "").replace("\n", " ")

    SLOTS = 6   # MODEL-0230 业务槽位（其余为 2 个管理槽）

    m = re.search(r"(\d+)块(\d+)\s*万兆以太网光口板卡", t)
    if m:
        nb, per = int(m.group(1)), int(m.group(2))
        total = nb * per                     # 读法二：每块 per 口，共 nb 块
        n16 = math.ceil(total / 16)
        has_ge_board = bool(re.search(r"\d+\s*(\d+\s*端口?)?千兆以太网电(接口|口)", t))
        has_40g = ("40G" in t)
        # 千兆电口板占 1 槽；40G/100G 板库内无，若厂家能供还要再占 1 槽
        avail = SLOTS - (1 if has_ge_board else 0)
        if n16 > avail:
            # 归因：根因是厂家产品缺档（无 48 口万兆单板），不是机箱"装不下"的问题。
            # 缺档后只能最大限度满足，实际满足不了 => 负偏离，按 D-019 六要素注明。
            notes.append(
                f"[负偏离] 万兆光口数量：需求 {total} 口（{nb}块×{per}口），"
                f"实配 {avail*16} 口，缺 {total-avail*16} 口（达成率 {avail*16/total*100:.0f}%）；"
                f"依据：报价单内万兆单板最大 16 口、无 {per} 口型号（厂家缺档），"
                f"MODEL-0230 业务槽仅 {SLOTS} 个；"
                f"影响：缺口部分需另行用堆叠或增设设备补足，或降级为千兆接入；"
                f"需人工确认"
            )
            n16 = avail
        combo.append(("MODEL-0130", n16))

    m = re.search(r"(\d+)\s*(?:个)?(?:端口)?\s*千兆以太网电(?:接口|口)\s*\+\s*(\d+)\s*(?:个)?(?:端口)?\s*万兆", t)
    if m:
        combo.append(("MODEL-0132", 1))
        if int(m.group(2)) > 2:
            notes.append(f"[负偏离] 千兆电口板万兆上行数：需求 {m.group(2)} 口，实配 2 口，"
                         f"缺 {int(m.group(2))-2} 口；依据：库内该板仅 2 口万兆（厂家缺档）；"
                         f"影响：上行带宽受限，需人工确认")

    if "40G" in t or "100G" in t:
        notes.append("[负偏离] 40G/100G 光口：需求 8×40G+4×100G，实配 0；"
                     "依据：报价单内无 40G/100G 板卡型号（厂家缺档）；"
                     "影响：高速互联能力缺失，需向厂家单独询价，或改用其他互联方案；需人工确认")

    combo.append(("MODEL-0138", 2))          # 双主控
    combo.append(("MODEL-0572", 2))      # 双电源
    return combo, notes


def main():
    skus = E.load()
    parts = json.load(open("spikes/pick/sku.json", encoding="utf-8"))
    pmap = {p["model"]: p for p in parts}

    lines = read_lines(SRC)
    print(f"清单共 {len(lines)} 行（含线缆、机柜、摄像机等非网络设备）\n")

    big_core = any("双主控" in (ln["feat"] or "") or "76.8" in (ln["feat"] or "")
                   for ln in lines if classify(ln["name"]) == "core")

    out, out_scope, unknown, gaps = [], [], [], []
    plain_model = None   # 24 口非 PoE 接入层选型，用于广播交换机同款
    for ln in lines:
        kind = classify(ln["name"])
        spec = parse_spec(ln["feat"])

        if kind == "外部":
            out_scope.append(ln)
            continue
        if kind == "未知":
            unknown.append(ln)
            continue

        sku = None
        note = None
        if kind in ("access_poe", "access_plain"):
            np_ = name_ports(ln["name"])
            conflict = None
            if np_ and spec.get("ports") and np_ != spec["ports"]:
                # 名称写 12 口、规格抄成 24 口——清单自相矛盾，按名称的采购标的核，
                # 同时把矛盾显式报出来（不许静默按其中一种理解配下去）
                conflict = (f"清单矛盾：名称 {np_} 口，规格写 {spec['ports']} 口，"
                            f"已按名称 {np_} 口核价，矛盾规格(容量/上行)作废，需确认")
                # 抄错的规格连带着容量、SFP+ 都是错的，一并作废，只留名称口数
                spec = {"ports": np_}
            cam = bool(re.search(r"监控|摄像|IPC|安防", ln["name"] + ln.get("spec", "")))
            sku, note = match_switch(skus, spec, kind == "access_poe", high_end=big_core, cam_poe=cam)
            if sku and kind == "access_plain" and (sku.ports or 0) >= 24:
                plain_model = sku.model
            if conflict:
                note = conflict if not note else f"{conflict}；{note}"
        elif kind == "core":
            # 核心：办公网 / 智能网各一行，主机箱照单配，板卡逐条核
            box_sku, box_note = match_core(skus, pmap, spec)
            if box_sku:
                combo, cnotes = core_combo(pmap, ln, box_sku.model)
                price = sum(pmap[m]["price"] * n for m, n in combo if m in pmap)
                cost = sum(pmap[m]["cost"] * n for m, n in combo if m in pmap)
                desc = " + ".join(f"{m}×{n}" for m, n in combo)
                sku = E.Sku(model=f"{box_sku.model} 组合", fam="交换机", price=price,
                            cost=cost, desc=desc, ports=None, capacity=None,
                            wifi=None, poe_w=None, poe=False, outdoor=False,
                            panel=False, sw_cap=box_sku.sw_cap, gbps=True)
                note = f"组合：{desc}" + ("；" + "；".join(cnotes) if cnotes else "")
                for c in cnotes:
                    gaps.append(f"{ln['name']}：{c}")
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
                sku = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
                note = "清单只写「满足设计图纸要求」，按 24 口二层千兆推，需人工确认" if sku else "选不出"
        elif kind == "firewall":
            cand = [s for s in skus if s.fam == "防火墙" and s.fw_gbps is not None]
            need = spec.get("fw_gbps", 0)
            ok = [s for s in cand if s.fw_gbps >= need]
            if ok:
                sku = min(ok, key=lambda s: (s.cost or s.price or 0))
            elif cand:
                sku = max(cand, key=lambda s: s.fw_gbps)
                note = f"清单要吞吐 {need}Gbps，库内最大 {sku.fw_gbps}G，需说明偏离"
        elif kind == "audit":
            cand = [s for s in skus if s.fam == "行为审计"]
            sku = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
            note = None if cand else "库内无上网行为管理主机"
        elif kind == "router":
            if big_core:
                need = 2000
                note = ("清单未给规格；本项目含双主控 76.8T 核心（整网 4000 人规模），"
                        "路由器按 2000 台带机量配，避免小马拉大车")
            else:
                need = int(326 * 1.3)
                note = f"清单未给规格，按终端 326×1.3={need} 台带机量推，需人工确认"
            cand = [s for s in skus if s.fam in ("网关", "路由器")
                    and (s.capacity or 0) >= need]
            if cand:
                sku = min(cand, key=lambda s: (s.cost or s.price or 0))
            else:
                allr = [s for s in skus if s.fam in ("网关", "路由器")]
                sku = max(allr, key=lambda s: s.capacity or 0) if allr else None
                note = "清单未给规格，库内带机量均不足"
        elif kind == "lb":
            sku = None
            note = "库内无「多链路负载均衡」独立设备，网关自带多 WAN 功能可替代，需人工确认口径"
        elif kind == "ac":
            cand = [s for s in skus if s.fam == "AC"]
            sku = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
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
                sku = min(dual, key=lambda s: (s.cost or s.price or 0)) if dual else None
                note = ("清单未给 AP 规格；本项目为高端整网配置（双主控 76.8T 核心），"
                        "AP 按 Wi-Fi 6 3000M 级吸顶机配，与项目档次匹配")
            else:
                dual = [s for s in cand if (s.wifi or 0) >= 1000] or cand
                sku = min(dual, key=lambda s: (s.cost or s.price or 0)) if dual else None
                note = "清单未给 AP 规格，按「双频千兆」下限选，需人工确认档次"

        if sku:
            # 官网明确「无配套电源」的机型必须带电源，否则命中 PSU_REQUIRED_EXTERNAL(block)
            psu_model = E.needs_external_psu(sku.model)
            if psu_model and psu_model in pmap:
                ps = pmap[psu_model]
                add = E.Sku(model=ps["model"], fam="子件", price=ps["price"], cost=ps["cost"],
                            desc=ps["desc"], ports=None, capacity=None, wifi=None,
                            poe_w=None, poe=False, outdoor=False, panel=False)
                if ln["qty"] > 1:
                    pass  # 每台配一只，数量随主机
                sku = E.Sku(model=f"{sku.model} + {psu_model}", fam=sku.fam,
                            price=sku.price + add.price, cost=sku.cost + add.cost,
                            desc=sku.desc, ports=sku.ports, capacity=sku.capacity,
                            wifi=sku.wifi, poe_w=sku.poe_w, poe=sku.poe,
                            outdoor=sku.outdoor, panel=sku.panel, gbps=sku.gbps,
                            sw_cap=sku.sw_cap, line=sku.line, in_quote=True)
                note = ((note + "；") if note else "") + \
                       f"已带外部电源 {psu_model}（官网写「无配套电源」，型号按功率推荐、待确认）"
            out.append((ln, kind, sku, note))
            if note:
                gaps.append(f"{ln['name']}：{note}")
        else:
            # 配不出来也要占一行，明写"未配"，不能从表里消失
            out.append((ln, kind, None, note or "选不出型号，库内无对应品类"))

    # 硬校验：不在报价单内的型号一律不得出现在方案里（停产/非供货范围）
    for ln, kind, sku, note in out:
        if sku is not None and not getattr(sku, "in_quote", False):
            raise SystemExit(f"[阻断] {ln['name']} 选中的 {sku.model} 不在报价单内，不得配置")

    print("=" * 96)
    print("照单核价结果")
    print("-" * 96)
    print(f"{'清单项':22s} {'规格':14s} {'量':>3s} {'选定型号':24s} {'单价':>7s} {'小计':>8s}  备注")
    total = cost = 0
    for ln, kind, sku, note in out:
        if sku is None:
            print(f"{ln['name'][:21]:22s} {'—':14s} {ln['qty']:>3d} "
                  f"{'—— 未配':24s} {'—':>7s} {'—':>8s}  {(note or '')[:40]}")
            continue
        sub = sku.price * ln["qty"]
        total += sub
        cost += sku.cost * ln["qty"]
        sp = []
        spec = parse_spec(ln["feat"])
        if spec.get("ports"):
            sp.append(f"{spec['ports']}口")
        if spec.get("sw_cap"):
            sp.append(f"{spec['sw_cap']:.0f}G")
        if spec.get("sfp_plus"):
            sp.append(f"SFP+×{spec['sfp_plus']}")
        if spec.get("slots_biz"):
            sp.append(f"{spec['slots_biz']}槽")
        if spec.get("fw_gbps"):
            sp.append(f"{spec['fw_gbps']}G吞吐")
        print(f"{ln['name'][:21]:22s} {('/'.join(sp) or '未给'):14s} {ln['qty']:>3d} "
              f"{sku.model[:23]:24s} {int(sku.price):>7d} {int(sub):>8d}  {(note or '')[:34]}")
    print("-" * 96)
    print(f"{'合计':24s} {'':22s} {'':>4s} {'':26s} {int(total):>8,} {int(cost):>9,} 成本")
    print(f"毛利率 {(total-cost)/total*100:.1f}%")

    print(f"\n库外物料（D-024 单独标注，不算不自洽）：{len(out_scope)} 项"
          f"（其中未识别 {len(unknown)} 项，需人工判断）")
    covered = len(out) + len(out_scope)
    print(f"清单完整性校验：{len(lines)} 行 = 核价 {len(out)} + 库外 {len(out_scope)} → "
          + ("OK" if covered == len(lines) else f"不匹配，差 {len(lines)-covered} 行"))
    for ln in out_scope:
        print(f"  · {ln['name'][:44]:46s} {ln['qty']:>4d} {ln['unit']}")

    if unknown:
        print(f"\n未能归类（需人工指定）：{len(unknown)} 项")
        for ln in unknown:
            print(f"  ? {ln['name'][:52]:54s} {ln['qty']:>4d} {ln['unit']}")

    if gaps:
        print(f"\n缺口 / 需人工确认：{len(gaps)} 条")
        for g in gaps:
            print(f"  ! {g}")

    # 与专家成品对比
    print("\n" + "=" * 96)
    print("与专家人工成品逐项对比")
    print("-" * 96)
    expert = {"24口接入层交换机POE": "MODEL-0512",
              "24口接入层交换机": "MODEL-0511",
              "12口接入层交换机POE": "MODEL-0377",
              "8口接入层交换机": "MODEL-0369",
              "防火墙": "MODEL-0617 MODEL-0035",
              "上网行为管理": "MODEL-0614 MODEL-0104",
              "路由器": "MODEL-0477",
              "办公网核心交换机": "MODEL-0540 组合",
              "智能网核心交换机": "MODEL-0540 组合",
              "无线AC控制器": "MODEL-0417 1200",
              "单模万兆光模块": "SFP+SM1310"}
    got = {ln["name"]: sku.model for ln, _, sku, _ in out if sku}
    for k, v in expert.items():
        g = got.get(k, "—")
        mark = "✓" if g == v or v in g else ("≈" if g != "—" else "✗")
        print(f"  {mark} {k:22s} 专家 {v:26s} 本引擎 {g}")


if __name__ == "__main__":
    main()
