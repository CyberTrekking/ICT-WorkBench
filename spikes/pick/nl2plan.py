"""自然语言需求 → 整网方案（full_network 意图）。

输入一段中文描述，例如：
    「200 人的办公楼，3 层，60 个网络信息点，20 个监控摄像头，要 WiFi6 全覆盖」

输出三档整网方案（经济 / 均衡 / 性能），每档是独立完整可交付方案：
逐项型号 + 数量 + 单价 + 成本 + 小计 + 说明，并附「需求推算依据」与「缺口/偏离」。

设计边界（D-281）：
- 只做设备清单与配单，不做接线设计、不做拓扑图、不做施工工艺。
- 选型全部复用 pick_any.compute_lines，不在此处重写任何匹配/打分逻辑（D-101）。
- 价格口径：选型与内部比价一律成本价（D-343 / R-32），售价只用于对外展示列。
"""
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pick_any as P  # noqa: E402

CN = {"一": 1, "二": 2, "两": 2, "三": 3, "四": 4, "五": 5, "六": 6,
      "七": 7, "八": 8, "九": 9, "十": 10}


def _num(s):
    """'200' / '两百' / '3层' 里的数字。"""
    if s is None:
        return None
    s = str(s)
    m = re.search(r"\d+", s)
    if m:
        return int(m.group(0))
    for ch in s:
        if ch in CN:
            return CN[ch]
    return None


def parse_nl(text):
    """把一段自然语言需求拆成槽位。缺的留 None，由 sizing() 按行业惯例补并标注假设。"""
    t = text.strip()
    req = {
        "raw": t,
        "scene": None,
        "terminals": None,
        "points": None,
        "aps": None,
        "cams": None,
        "area": None,
        "floors": None,
        "bandwidth_m": None,
        "wifi": None,
        "outdoor_ap": False,
        "need_fw": False,
        "need_ac": False,
        "redundancy": False,
        "poe_cams": True,
        "fiber": False,
        "rooms": None,
        "sqm_per_ap": None,
        "points_per_person": None,
    }

    if re.search(r"酒店|宾馆|客房", t):
        req["scene"] = "hotel"
    elif re.search(r"学校|校园|教室|教学楼", t):
        req["scene"] = "school"
    elif re.search(r"医院|门诊|病房", t):
        req["scene"] = "hospital"
    elif re.search(r"工厂|车间|厂房|工业", t):
        req["scene"] = "factory"
    elif re.search(r"园区|厂区|院区", t):
        req["scene"] = "campus"
    elif re.search(r"商场|超市|门店|商铺", t):
        req["scene"] = "retail"
    elif re.search(r"办公楼|办公|写字楼|公司", t):
        req["scene"] = "office"
    else:
        req["scene"] = "office"

    m = re.search(r"(\d+)\s*(?:个)?\s*(?:人|员工|用户|终端|工位)", t)
    if m:
        req["terminals"] = int(m.group(1))
    m = re.search(r"(\d+)\s*(?:间)?\s*(?:客房|房间|包厢|诊室|教室|宿舍)", t)
    if m:
        req["rooms"] = int(m.group(1))
    elif re.search(r"酒店|宾馆|客房|宿舍", t):
        m = re.search(r"(\d+)\s*间", t)          # 「400 间」「120 间」量词在后
        if m:
            req["rooms"] = int(m.group(1))
    m = re.search(r"(\d+)\s*(?:个)?\s*(?:信息点|网络点|点位|网口|网络端口|数据点|点(?![位击]))", t)
    if m:
        req["points"] = int(m.group(1))
        per = re.search(r"每层\s*(\d+)\s*(?:个)?\s*点", t)
        fl = re.search(r"(\d+)\s*(?:层|楼)", t)
        if per and fl:                              # 「8 层，每层 40 个点」→ 320
            req["points"] = int(per.group(1)) * int(fl.group(1))
    m = re.search(r"(\d+)\s*(?:个|台)?\s*(?:室外|室内|高密|面板|吸顶|放装)?\s*(?:AP|无线接入点|无线AP)", t, re.I)
    if m:
        req["aps"] = int(m.group(1))
    m = re.search(r"(\d+)\s*(?:个|台|路)?\s*(?:摄像头|摄像机|监控点|监控)", t)
    if m:
        req["cams"] = int(m.group(1))
    # 「每 80 平方米一个 AP」里的 80 是密度不是面积，不能当成总面积（会把 2400㎡ 的楼算成 80㎡）
    for m in re.finditer(r"(\d+)\s*(?:平方米|平米|㎡|m2|平方)", t, re.I):
        tail = t[m.end():m.end() + 8]
        if re.search(r"AP", tail, re.I):
            continue
        req["area"] = int(m.group(1))
        break
    m = re.search(r"(\d+)\s*(?:层|楼)", t)
    if m:
        req["floors"] = int(m.group(1))
    m = re.search(r"(\d+)\s*(?:M|兆|Mbps)\s*(?:带宽|宽带|出口|专线)", t, re.I)
    if m:
        req["bandwidth_m"] = int(m.group(1))

    if re.search(r"wifi\s*7|Wi-Fi\s*7", t, re.I):
        req["wifi"] = 7
    elif re.search(r"wifi\s*6|Wi-Fi\s*6|wifi6", t, re.I):
        req["wifi"] = 6
    req["outdoor_ap"] = bool(re.search(r"室外|户外|立杆|园区覆盖|操场", t))
    req["need_fw"] = bool(re.search(r"防火墙|等保|安全|入侵|上网行为|审计", t))
    req["need_ac"] = bool(re.search(r"无线控制器|统一管理|AC\b", t, re.I))
    req["redundancy"] = bool(re.search(r"冗余|双机|双核心|高可用|不能断", t))
    req["fiber"] = bool(re.search(r"光纤到|全光|光进铜退|POL", t, re.I))

    # 用户自己给了密度就以用户为准，不套行业默认值（D-356 的前提是「缺参数才推算」）
    m = re.search(r"(\d+)\s*(?:平方|平米|㎡|m2)[^0-9。，,]{0,4}?AP", t, re.I)
    if m:
        req["sqm_per_ap"] = int(m.group(1))
    m = re.search(r"每\s*人\s*(\d+(?:\.\d+)?)\s*个?\s*(?:点|信息点|网口)", t)
    if m:
        req["points_per_person"] = float(m.group(1))
        req["points"] = None          # 给了人均密度就以密度为准，不被「1.5 个点」里的 5 误导
    m = re.search(r"每\s*(\d+)\s*(?:个)?\s*(?:人|工位)[^0-9。，,]{0,4}?(?:点|信息点|网口)", t)
    if m:
        req["points_per_person"] = 1.0 / int(m.group(1))
    return req


# 各场景的信息点密度与 AP 覆盖面积（㎡/AP），只作缺参数时的默认假设，全部写进方案说明
SCENE = {
    "office":   {"sqm_per_point": 10, "sqm_per_ap": 100, "ap_per_terminal": 300},
    "hotel":    {"sqm_per_point": 12, "sqm_per_ap": 45, "ap_per_terminal": 300},
    "school":   {"sqm_per_point": 12, "sqm_per_ap": 60, "ap_per_terminal": 300},
    "hospital": {"sqm_per_point": 12, "sqm_per_ap": 55, "ap_per_terminal": 300},
    "factory":  {"sqm_per_point": 25, "sqm_per_ap": 120, "ap_per_terminal": 300},
    "campus":   {"sqm_per_point": 20, "sqm_per_ap": 100, "ap_per_terminal": 300},
    "retail":   {"sqm_per_point": 15, "sqm_per_ap": 80, "ap_per_terminal": 300},
}

TIERS = {
    # D-357：三档按产品线 + 无线制式 + 冗余度区分（用户 2026-12-07 拍板）
    "eco":  {"label": "经济", "line": "BRAND", "ap": "Wi-Fi 5", "access": "千兆非网管",
             "core_switch": "盒式", "cores": 0, "core_rule": "带机 300 以上必加核心，300 以下不配"},
    "mid":  {"label": "均衡", "line": "BRAND", "ap": "Wi-Fi 6", "access": "千兆网管",
             "core_switch": "盒式", "cores": 1, "core_rule": "300 带机以下可不配核心，以上单核心"},
    "perf": {"label": "性能", "line": "睿网络", "ap": "Wi-Fi 7", "access": "千兆 + 万兆上联",
             "core_switch": "盒式", "cores": 1,
             "core_rule": "按下联规模配核心，默认不做 1+1（客户明说不能断/冗余才做）"},
}
def sizing(req):
    """把槽位推成「需求画像」：信息点、AP、摄像头、交换机台数、核心台数、出口带机量。
    每一步缺参数都用行业惯例补，并在 assumptions 里写明，方案里会原样展示。"""
    sc = SCENE[req["scene"]]
    a = []   # assumptions

    terminals = req["terminals"]
    area = req["area"]
    if area is None and terminals:
        area = terminals * 12
        a.append(f"未给面积，按 {terminals} 人 × 12㎡ 估 {area}㎡")
    if terminals is None and area:
        terminals = max(10, area // 12)
        a.append(f"未给人数，按 {area}㎡ ÷ 12 估 {terminals} 人")

    points = req["points"]
    rooms = req.get("rooms")
    if points is None and rooms:
        # 客房类项目：一间客房按 2 个点（网络 + IPTV/电话）计，这是酒店/医院病房的通行做法
        points = rooms * 2
        a.append(f"按 {rooms} 间客房 × 2 点（网络 + IPTV/电话）取 {points} 个信息点")
    if points is None and req["aps"]:
        points = req["aps"] * 2            # 只给了 AP 数：按 1 AP 带 2 个有线点估
        a.append(f"未给信息点，按 {req['aps']} 台 AP × 2 个有线点估 {points} 个")
    if points is None:
        if terminals:
            k = req.get("points_per_person")
            points = int(terminals * k) if k else terminals
            a.append(f"未给信息点，按 1 人 {k:g} 点取 {points} 个" if k else
                     f"未给信息点，按 1 人 1 点取 {points} 个")
        elif area:
            points = max(8, area // sc["sqm_per_point"])
            a.append(f"未给信息点，按 {area}㎡ ÷ {sc['sqm_per_point']}㎡/点 估 {points} 个")

    # 只给了点位数、没给人数的（如「8 层，每层 40 个点」）：先按 1 人 1 点反推人数与面积，
    # 否则下面算 AP 时人数和面积都是 0，会退化成一栋楼一台 AP 的荒谬结果。
    if points and not terminals:
        terminals = points
        a.append(f"未给人数，按 1 人 1 点反推 {terminals} 人")
    if points and not area:
        area = points * sc["sqm_per_point"]
        a.append(f"未给面积，按 {points} 点 × {sc['sqm_per_point']}㎡ 反推 {area}㎡")

    aps = req["aps"]
    if aps is None and rooms:
        aps = int(-(-rooms // 2))          # 客房走廊覆盖：1 AP / 2 间
        a.append(f"客房按 1 AP / 2 间覆盖 → {aps} 台")
    if aps is None:
        spa = req.get("sqm_per_ap") or sc["sqm_per_ap"]
        by_area = int(-(-(area or 0) // spa)) if area else 0
        by_user = int(-(-(terminals or 0) // sc["ap_per_terminal"])) if terminals else 0
        aps = max(by_area, by_user, 1)
        a.append(f"未给 AP 数，按覆盖（{req.get('sqm_per_ap') or sc['sqm_per_ap']}㎡/AP）"
                 f"与容量（{sc['ap_per_terminal']} 人/AP）取大 → {aps} 台")

    cams = req["cams"] or 0

    # 接入端口 = 信息点 ×1.1（有线点位留 10% 余量）+ AP 上联口（D-356）
    access_ports = int(points * 1.1) + aps if points else aps
    access_sw = int(-(-access_ports // 24)) if access_ports else 0

    # 摄像头：16 个以内并入办公 PoE，超过 16 个单独一组（D-359）
    cam_sw = int(-(-cams // 22)) if cams > 16 else 0

    # 出口带机量按人头 ×2.5（D-356）
    clients = int((terminals or 0) * 2.5) + cams
    return {
        "scene": req["scene"], "terminals": terminals, "area": area, "points": points,
        "aps": aps, "cams": cams, "access_ports": access_ports,
        "access_sw": access_sw, "cam_sw": cam_sw, "clients": clients,
        "assumptions": a,
    }


def _lines_for(req, prof, sz):
    """按档位生成虚拟清单行（走 pick_any 的同一套分类/选型）。
    这里只决定「要什么」，不决定「用哪个型号」——型号由引擎按库与硬约束选。"""
    lines = []
    C = sz["clients"]
    LINE = prof["line"]

    # 出口路由器：带机量按人头 ×2.5（D-356）
    lines.append({"name": "出口路由器",
                  "feat": f"6个千兆电口，带机量≥{max(200, C)}台，{LINE}",
                  "qty": "1"})

    # 防火墙：提到防火墙 / 安全设备 / 等保才配（D-360）
    if req["need_fw"]:
        lines.append({"name": "防火墙",
                      "feat": "千兆Combo接口≥8，吞吐量≥4Gbps，睿网络",
                      "qty": "1"})

    ap_poe_sw = max(1, int(-(-sz["aps"] // 22))) if sz["aps"] else 0
    down = sz["access_sw"] + sz["cam_sw"] + ap_poe_sw
    sfp_req = 8 if down <= 8 else (16 if down <= 16 else 24)

    # 核心：D-378（用户 2026-12-07 拍板"性能档取消双核心"）——
    # 三档一律按规模配核心：台数 = max(1, ceil(下联/24))，默认不做 1+1、不上框式。
    # 只有客户明说「不能断 / 冗余 / 双机 / 高可用」时，才升级为双核心（下联 ≤24 盒式双归，>24 框式）。
    # 小微场景：带机 ≤100 台且下联 ≤6 台（单栋别墅/小门店/30 人办公），见 D-375 / D-380
    _tiny = (C <= 100 and down <= 6)
    prof["tiny"] = _tiny
    # 是否配核心：300 带机以上、或下联超过 4 台才配；性能档因接入是万兆上联通常要核心汇聚，
    # 但小微场景（一栋楼三五台接入）再塞一台 24 口光核心纯属过配——网关直连即可（D-380）。
    need_core = C > 300 or down > 4 or (prof.get("label") == "性能" and not _tiny)
    core_qty = max(1 if prof.get("label") == "性能" else 0,
                   int(-(-down // 24)) if down > 20 else 0)
    # D-379（用户 2026-12-07 拍板）：经济档即便客户写了"不能断"也不做双核心——
    # 经济档的定位就是「便宜、允许中断」，冗余要求只由均衡档与性能档响应。
    _want_ha = (bool(req.get("redundancy")) and prof.get("label") != "经济"
                and ((C >= 500) or (down >= 10)))
    _frame = _want_ha and down > 24          # 客户要冗余且下联 >24 → 框式 1+1
    _real_ha = _want_ha and not _frame       # 下联 ≤24 → 盒式 2 台双归
    if _real_ha:
        core_qty = max(2, core_qty)
        prof["core_rule"] = ("客户要求不中断：2 台盒式核心 1+1 主备"
                             "（核心间 2 条万兆直连，接入交换机双归上联）")
    elif not _frame:
        if req.get("redundancy") and prof.get("label") == "经济":
            prof["core_rule"] = (f"按规模配 {max(core_qty, 1)} 台核心，不做 1+1 主备——"
                                 f"经济档定位便宜可用、允许中断，不响应冗余要求"
                                 f"（冗余由均衡档与性能档承担）")
        else:
            prof["core_rule"] = (f"按规模配 {max(core_qty, 1)} 台核心，不做 1+1 主备"
                                 f"（客户未要求冗余；要双核心请写「不能断」或「冗余」）")
    if need_core and _frame:
        # D-377（用户 2026-12-07 拍板"可以上箱式核心"）：下联 >24 台做真 1+1 必须上框式——
        # 逻辑核心两台，每台要接全部接入各 1 条上联，单台 7006 有 6 个业务槽（每板 24 光口），
        # 一箱装不下就两箱堆叠成一个逻辑核心。机箱/主控/板卡/电源由 build 统一追加（R-07 不许空铁盒）。
        # 光口板 24 口 / 48 口两条路，按总成本取低者（用户口径：内部比价一律成本，R-32）
        # T12 第 124 轮 C-124-1：接入是万兆上联时，下行板必须真带万兆口。
        # 过去一律按「全千兆 SFP 板（48 口 + 2 个万兆）」选，26 台接入 × 1 条万兆上联要 26 个万兆口，
        # 而每箱只有 2 个 —— 整单 4 个万兆口，链路一条都接不通，模块却按链路全买了。
        # 现在按「每逻辑核心要接全部接入各 1 条」算万兆口数，PoE 接入（只会千兆 SFP）另配一块千兆板。
        # N-127-2：框式「6 个业务槽」目前只有代码注释这一处依据，官网参数里槽位数写作
        # 「根据实际业务卡类型和数量确定个数」，没有确定值；主控是否占业务槽也未核实。
        # 这里按 6 槽算，同时挂 [待核]，不允许把它当成已验证事实。
        prof["slot_pending"] = ("[待核] 框式业务槽数按 6 个计（官网参数未给确定值，"
                                "主控是否占用业务槽未核实），装箱方案需人工复核")
        _wan_up = "万兆" in prof["access"]
        if _wan_up:
            n16 = int(-(-down // 16))                 # 每逻辑核心需要的 16 口万兆板数
            # 每逻辑核心的板数 = n16（万兆）+ 1（千兆，如有 PoE 接入）；机箱按「两逻辑核心各一箱」起算
            _per_core = n16 + (1 if ap_poe_sw else 0)
            _box = 2 * int(-(-_per_core // 6))
            prof["frame_fill"] = {"box_qty": _box, "mgmt": _box, "boards": 2 * n16,
                                  "psu": _box * 2, "board": "MODEL-0130",
                                  "board_extra": [("MODEL-0135", 2)] if ap_poe_sw else []}
        else:
            def _plan(model, ports):
                per = int(-(-down // ports))              # 每个逻辑核心需要几块
                boxes = 2 * int(-(-per // 6))             # 每箱 6 个业务槽，装不下就两箱堆叠
                d = P.RAW.get(model) or {}
                return per * 2 * (d.get("cost") or 0), per, boxes, model
            _p24 = _plan("MODEL-0133", 24)
            _p48 = _plan("MODEL-0135", 48)
            _sel = _p48 if _p48[0] < _p24[0] else _p24
            _cost, _per, _box, _board = _sel
            prof["frame_fill"] = {"box_qty": _box, "mgmt": _box, "boards": 2 * _per,
                                  "psu": _box * 2, "board": _board}
        _box_model = P.real_of("PM-0037")
        _ff = prof["frame_fill"]
        _bdesc = "、".join([f"{_ff['board']} ×{_ff['boards'] // 2}"]
                           + [f"{b[0]} ×{b[1] // 2}" for b in (_ff.get("board_extra") or [])])
        prof["core_rule"] = (f"框式核心 1+1 主备：{_ff['box_qty']} 台 {_box_model}，"
                             f"每逻辑核心 {_bdesc}，接入按各自上联口型对接")
        prof["cores"] = 2
        # 第 122 轮 T12 C-122-1：这里过去写 "feat": "PM-0037"——把占位名当需求文本去撞库，
        # 库里没有这个型号，兜底就选了最便宜的 24 口接入交换机（520 元）当机箱，少算 3.4 万。
        # 占位名只用于源码里不写品牌，撞库前必须换成真名。
        lines.append({"name": "框式核心机箱", "feat": _box_model, "qty": str(_box)})
    elif need_core:
        core_qty = max(core_qty, 1)
        core_line = "睿网络" if prof["line"] == "睿网络" else "BRAND"
        if prof["access"] == "千兆非网管":
            core_feat = (f"交换容量≥336Gbps，{sfp_req}个千兆SFP光口，2个万兆SFP+光口，"
                         f"电口≥8，{core_line}")
        else:
            core_feat = (f"交换容量≥598Gbps，{sfp_req}个千兆SFP光口，4个万兆SFP+光口，"
                         f"电口≥8，{core_line}")
        lines.append({"name": "核心交换机", "feat": core_feat, "qty": str(core_qty)})

    if sz["access_sw"]:
        if prof["access"] == "千兆非网管":
            feat = "24个千兆电口，2个千兆SFP光口，非网管，小易 BRAND"
        elif prof["access"] == "千兆网管":
            # 均衡档：BRAND为主；小易用于明确非网管/要性价比的低成本场景；
            # 睿网络只在BRAND口径达不到时才上（用户 2026-12-07 定稿，D-363）。
            # 三条线同时进候选，line_filter 保证BRAND/小易优先、睿网络兜底。
            feat = "24个千兆电口，4个千兆SFP光口，支持网管，小易 BRAND 睿网络"
        else:
            feat = "24个千兆电口，4个万兆SFP+光口，支持网管，BRAND"
        lines.append({"name": "24口接入交换机", "feat": feat, "qty": str(sz["access_sw"])})

    # AP 供电：监控 16 路以内与 AP 同组；超过 16 路时单独一台供摄像头（D-359）。
    # 引擎同一单里只处理第一行 PoE，第二行会掉进「未识别」，所以监控行放进 extras，
    # 由 build 单独跑一次同一引擎再合并——仍是同一套选型逻辑，不另写规则。
    extras = []
    if sz["aps"]:
        ap_line = "BRAND" if prof["access"] == "千兆 + 万兆上联" else "小易 BRAND 睿网络"
        # D-381（用户 2026-12-07 追问"4 个 AP 为什么配 24 口"）：按 AP 数选口数。
        # AP 单台按 20W 估算（WiFi6/7 实际 12~18W，802.3at 上限 30W），再留 20% 余量：
        #   4~5 台 ≤120W → 8 口 125W 机（MODEL-0196 V2，2,628）；再多就上 24 口 370W。
        # 名称必须写死「8口POE交换机」——引擎是从名称取端口需求的，写「POE交换机」会回退 24 口。
        if sz["aps"] <= 3:
            # D-382（用户 2026-12-07）：1~3 个 AP 用 4 口 PoE（PM-0066，4 PoE + 内置 3km 光模块，60W，450 元）。
            # 功率核算：WiFi7 AP 单台约 18W，3 台 54W，占 60W 预算 90%，不超。
            lines.append({"name": "4口POE交换机",
                          "feat": f"4个千兆电口（其中4个支持PoE/PoE+供电），2个千兆上联电口，整机最大输出PoE功率60W，{ap_line}",
                          "qty": "1"})
        elif sz["aps"] <= 5:
            ap_qty = 1
            lines.append({"name": "8口POE交换机",
                          "feat": f"8个千兆电口（其中8个支持PoE/PoE+供电），2个千兆SFP光口，整机最大输出PoE功率125W，{ap_line}",
                          "qty": "1"})
        else:
            ap_qty = max(1, int(-(-sz["aps"] // 22)))
            ap_w = 230 if sz["aps"] <= 22 else 370
            lines.append({"name": "24口POE交换机",
                          "feat": f"24个千兆POE端口，4个千兆SFP光口，整机最大输出PoE功率{ap_w}W，{ap_line}",
                          "qty": str(ap_qty)})

    if sz["cams"] > 16:
        cam_qty = int(-(-sz["cams"] // 22))
        per_sw = int(-(-sz["cams"] // cam_qty))
        cam_w = 130 if per_sw <= 12 else (230 if per_sw <= 20 else 370)
        # 明确给摄像头供电，不需要网管 → 优先小易（D-364）；小易口径不够时 line_filter 自动回退全池
        extras.append({"name": "监控POE交换机",
                       "feat": f"24个千兆POE端口，2个千兆SFP光口，整机最大输出PoE功率{cam_w}W，小易",
                       "qty": str(cam_qty)})

    if sz["aps"]:
        if prof["ap"] == "Wi-Fi 5":
            feat_ap = "Wi-Fi 5 双频，整机最大接入速率≥1.2Gbps，支持1个千兆以太网口"
        elif prof["ap"] == "Wi-Fi 7":
            # 性能档 AP 属接入层，按 D-357 用BRAND（EAP172/EAP272 均为BRAND Wi-Fi 7、2.5G 上联），
            # 不用睿网络 RAP，避免同一档内接入侧又贵一截。
            feat_ap = "Wi-Fi 7 双频，整机最大接入速率≥3.6Gbps，支持1个2.5G以太网口，BRAND"
        else:
            feat_ap = "Wi-Fi 6 双频，整机最大接入速率≥2.976Gbps，支持1个千兆以太网口，BRAND"
        lines.append({"name": "无线AP", "feat": feat_ap, "qty": str(sz["aps"])})

    # 无线控制器：AP 到 100 台才单独配（D-358）
    if sz["aps"] >= 100:
        lines.append({"name": "无线控制器",
                      "feat": f"可管理AP数≥{sz['aps'] + 20}台",
                      "qty": "1"})

    # 上联光模块（D-375 / C-125-1）：不在这一层下。这一层只知道「接入几台」，
    # 不知道每台实际选了什么型号、上联口是千兆 SFP 还是万兆 SFP+——
    # 凭「PoE 接入只会千兆」这种假设下模块，就是第 125 轮打出「文案说双归、采购按单归买一半」的根。
    # 现在改为：等选型落地、板卡补齐后，按每台接入交换机的真实口型与归系数生成（见 _emit_uplink_modules）。
    if down and not _tiny:
        prof["uplink_multi"] = 2 if (_real_ha or _frame) else 1   # 双归：每台接入各接两个逻辑核心
    else:
        prof["uplink_multi"] = 0                                   # 0 = 本档不配光模块（小微铜缆）
    if _real_ha:
        # 两台核心之间的 2 条万兆直连，各两端 = 4 个模块
        lines.append({"name": "万兆单模光模块", "feat": "万兆单模，10km", "qty": "4"})

    if not need_core:
        prof["core_note"] = (f"带机 {C} 台、下联 {down} 台，本档不配核心交换机，"
                             f"由出口网关直连接入交换机")
    return lines, extras

_NET_SIG = (r"\d+\s*(?:人|个信息点|信息点|点位|平方|㎡|层|栋|间房|间客房|终端|台电脑|台设备|台终端|个摄像头|个监控)"
            r"|整网|全屋|全覆盖|园区|大楼|楼层|办公楼|门诊楼|车间|三档|三套|经济.{0,3}均衡"
            r"|门店|店铺|别墅|办公室|学校|教学楼|酒店|宾馆|医院|工厂|仓库|超市|网吧|食堂|宿舍|阅览室|会议室|停车场|厂房|商场|营业厅")
_EXACT_SIG = (r"对标|替代|相当于|哪个型号|什么型号|选型|配哪台|哪一款|要一台|要1台|1\s*台|给我一台"
              r"|光模块|光电模块|收发器|SFP|GBIC|板卡|业务板|电源模块|机箱")


def classify_intent(text):
    """意图判定（D-025 / D-201）：exact_match / full_network / unsure。

    契约要求：不确定时**转人工确认，不默认按整网展开**（R-08 的反面）。
    以前 nl2plan 没有这个判断，任何一句话都直接展开整网——客户问「哪台 24 口交换机」，
    会收到一套含核心/汇聚/出口/AP 的整网方案，属典型的能力扩张。
    """
    t = (text or "").strip()
    if not t:
        return "unsure", "输入为空"
    net = re.findall(_NET_SIG, t)
    ex = re.findall(_EXACT_SIG, t)
    if net and not ex:
        return "full_network", f"规模/场景信号：{'、'.join(net[:3])}"
    if ex and not net:
        return "exact_match", f"单点信号：{'、'.join(ex[:3])}"
    if net and ex:
        return "unsure", f"同时出现整网信号（{'、'.join(net[:2])}）与单点信号（{'、'.join(ex[:2])}）"
    return "unsure", "既无规模也无单点信号"


def _emit_uplink_modules(r, prof):
    """按选型结果生成上联光模块行（C-125-1）。

    规则：
      · 只对「接入交换机」（本机有 ≥8 个电口或 ≥8 个光口）配；
      · 速率按该型号本机口型：有万兆口就上万兆模块，否则千兆——不再按「PoE 就是千兆」猜；
      · 数量 = 台数 × 归系数（双归 2）× 2（链路两端各一个）；
      · 满配模式（客户清单写了「满配」）：按本机该速率**全部口**插满；
      · 备件常量 OPTIC_SPARE：每速率只加 1 个，多出来的由光口账判是否插得进去。
    """
    multi = prof.get("uplink_multi") or 0
    if not multi:
        return
    rows = [x for x in (r.get("rows") or []) if "光模块" not in str(x[0])]   # 先摘掉旧的
    for x in (r.get("rows") or []):
        if "光模块" in str(x[0]):
            gap = (str(x[0]), 0, f"[说明] 旧口径按台数估算的光模块 {x[1]} 个已作废，"
                                 f"改按每台实际口型重算")
            r.setdefault("gaps", []).append(gap)
    r["rows"] = rows
    def _num(v):
        v = re.sub(r"\D", "", str(v if v is not None else ""))
        return int(v) if v else 0
    add = {"10g": 0, "1g": 0}
    for row in list(r["rows"]):
        n = int(row[1] or 0)
        if n <= 0:
            continue
        lbl, model = str(row[0]), row[2]
        if re.search(r"板|机箱|核心|主控|电源|授权|特征库|控制器", lbl):
            continue
        sp = P.E.load_specs().get(model) or {}
        s_n, x_n, g_n = _num(sp.get("sfp")), _num(sp.get("xs")), max(_num(sp.get("ge")),
                                                                     _num(sp.get("ports")))
        if not (s_n or x_n) or g_n < 8:
            continue                                   # AP / 光模块 / 非接入设备
        rate = "10g" if x_n else "1g"
        if prof.get("full"):
            # 满配 = 接入侧两个速率的口都插满（C-127-5：双光口机型不能只算主速率）
            # + 每条链路在核心侧的那一个（C-126-1：两端都算）
            add["10g"] += n * x_n
            add["1g"] += n * s_n
            add[rate] += n * multi
        else:
            add[rate] += n * multi * 2
    for rate, label, mdl in (("10g", "万兆单模光模块", "SFP+SM1310"),
                             ("1g", "千兆单模光模块", "SFP-SM1310")):
        qty = add[rate]
        if not qty:
            continue
        real = P.real_of(mdl)
        d = P.RAW.get(real) or {}
        pr, cs = d.get("price") or 0, d.get("cost") or 0
        why = (f"每台接入 ×{multi} 条双归链路 × 2 端" if not prof.get("full")
               else "客户要求满配：按接入侧该速率光口插满")
        r["rows"].append([label, qty, real, pr, cs, pr * qty, cs * qty, why])
        if not (pr or cs):
            r.setdefault("gaps", []).append((label, qty, f"[待确认] 光模块 {real} 在报价单内无价格"))


def build(text, tiers=("eco", "mid", "perf")):
    intent, _ev = classify_intent(text)
    if intent != "full_network":
        # 不在整网路径上硬展开：exact_match 只做单点，unsure 停下来问人（D-025 / R-08）。
        # 返回结构化结果而不是抛异常，调用方据此提示用户补一句规模/场景。
        _single = None
        if intent == "exact_match":
            # 单点意图直接给一台的选型结果（含缺口），不补核心/汇聚/出口/AP。
            # name 必须带设备类别词：pick_any 靠名称列判类别，写「单点选型」会判不出类型、出空表。
            # 顺序即优先级：先把「无线控制器」这类能同时含 AP 字样的类别认出来，
            # 否则「能带 60 个 AP 的无线控制器」会先命中 AP、配成一台 AP。
            # 必须按**优先级列表**逐个查，不能用 re.search 的多选一：
            # 「能带 60 个 AP 的无线控制器」里 AP 出现在左侧，正则最左匹配会先命中 AP。
            _ORDER = ["无线控制器", "AC控制器", "控制器", "防火墙", "上网行为", "审计", "网关",
                      "路由器", "交换机", "无线接入点", "OLT", "ONU", "光模块", "板卡", "电源", "机箱", "AP"]
            _nm = next((k for k in _ORDER if k.lower() in text.lower()), text[:20])
            # D-395：按需求线索定产品线（强线索→睿网络、弱线索→BRAND、无线索→BRAND优先）
            _lh = P.line_hint(text)
            _single = P.compute_lines(
                [{"name": _nm, "feat": text, "qty": "1"}], case="EXACT", exp={},
                line_want=(_lh or "__auto__"))
            if not _lh:
                _single["line_note"] = ("需求里没写明等保 / 不能断 / 关键行业这类可靠性要求，"
                                        "按BRAND（入门线）给出；如需企业级高可靠，可升级到睿网络，成本会上浮。")
        _note = ""
        if intent == "exact_match":
            if not (_single or {}).get("rows"):
                _note = ("库内未匹配到该单点需求的机型（对标注解 / 替代图谱未覆盖该型号时属正常），"
                         "请补充关键参数（端口数、速率、功率）或提供对标型号的规格")
        elif intent == "unsure":
            _note = "需求和「整网」还是「单点选型」都不够明确，请补一句规模（多少人、多少信息点）或明确类别"
        return {"intent": intent, "intent_evidence": _ev, "req": {"raw": text},
                "sizing": {}, "plans": {}, "blocked": True, "single": _single,
                "blocked_note": _note}
    req = parse_nl(text)
    sz = sizing(req)
    out = {"intent": intent, "intent_evidence": _ev, "req": req, "sizing": sz, "plans": {}}
    _want_full = bool(re.search(r"满配", text))     # 客户清单写「满配」= 光口全插，不按链路配
    for t in tiers:
        # D-373（2026-12-07）：客户**明确说了**无线制式（要 WiFi6 / 要 WiFi7）时，三档都不得低于该制式。
        # 早先经济档一律 Wi-Fi 5，客户说要 WiFi6 也给 WiFi5，等于没满足硬需求。
        # 客户没说时仍按三档默认（经济 WiFi5 / 均衡 WiFi6 / 性能 WiFi7）。
        prof = dict(TIERS[t])
        prof["full"] = _want_full
        _w = req.get("wifi")
        if _w:
            _order = {"Wi-Fi 5": 5, "Wi-Fi 6": 6, "Wi-Fi 7": 7}
            if _order.get(prof["ap"], 0) < _w:
                prof["ap"] = f"Wi-Fi {_w}"
                prof["ap_raised"] = f"客户明确要 Wi-Fi {_w}，本档由默认制式抬到 Wi-Fi {_w}"
        lines, extras = _lines_for(req, prof, sz)
        r = P.compute_lines(lines, case=f"NL-{t}", exp={})
        for e in extras:
            r2 = P.compute_lines([e], case=f"NL-{t}-x", exp={})
            r["rows"] += r2["rows"]
            r["gaps"] = (r.get("gaps") or []) + (r2.get("gaps") or [])
        # 数量 0 的「说明行」不是设备，从清单里摘出来放进方案说明，避免出现「某型号 ×0」
        notes = [x for x in r["rows"] if str(x[1]).strip() in ("0", "0.0")]
        r["rows"] = [x for x in r["rows"] if str(x[1]).strip() not in ("0", "0.0")]
        # D-380：小微场景不配光模块——引擎按「每条上联两端各 1」自动补的那部分也要压掉，
        # 否则 nl2plan 不补、引擎补，方案里照样出现几千块光纤钱（单栋内几十米用网线足够）。
        if prof.get("tiny"):
            _drop = [x for x in r["rows"] if "光模块" in str(x[0])]
            if _drop:
                r["rows"] = [x for x in r["rows"] if "光模块" not in str(x[0])]
                r["gaps"] = (r.get("gaps") or []) + [(
                    "上联光模块", 0,
                    f"[说明] 属小微场景（带机 ≤100、下联 ≤6 台），接入交换机全部网线铜缆上联，"
                    f"已去掉 {sum(int(x[1]) for x in _drop)} 个光模块")]
        if prof.get("slot_pending"):
            r["gaps"] = (r.get("gaps") or []) + [("框式核心机箱", 0, prof["slot_pending"])]
        if prof.get("core_note"):
            r["gaps"] = (r.get("gaps") or []) + [("核心交换机", 0, "[说明] " + prof["core_note"])]

        # 上联光模块要等选型落地后按真实口型生成（C-125-1），三档都要走，不能只挂在框式分支下
        _emit_uplink_modules(r, prof)
        r["gaps"] = [g for g in (r.get("gaps") or []) if "光模块配置" not in str(g[0])]
        r["gaps"] += P.optics_ledger(r["rows"], prof.get("uplink_multi") or 1, full=bool(prof.get("full")))

        # D-377：框式核心必配件（主控 + 光口业务板 + 1+1 电源），机箱不配件就是空铁盒（R-07）
        ff = prof.get("frame_fill")
        if ff:
            for nm, mdl, q, why in (
                    ("框式核心主控/管理板", "MODEL-0138", ff["mgmt"], "框式整机必配，缺则无法启动"),
                    ("核心下行光口业务板", ff.get("board", "MODEL-0133"), ff["boards"],
                     "每块接全部接入交换机双归上联（24/48 口按总成本择优）"),
                    ("框式核心电源模块", "PM-0053", ff["psu"], "每机箱 1+1 冗余")):
                real = P.real_of(mdl)          # 占位名 → 报价单真名，否则查不到价、静默 0 元
                d = P.RAW.get(real) or {}
                pr, cs = d.get("price") or 0, d.get("cost") or 0
                r["rows"].append([nm, q, real, pr, cs, pr * q, cs * q, why])
                if not (pr or cs):
                    r["gaps"] = (r.get("gaps") or []) + [
                        (nm, q, f"[待确认] 子件 {real} ×{q} 在报价单内无价格（或不在报价单），"
                                f"需另行采购报价，本行暂按 0 元计")]
            for _bm, _bn in (ff.get("board_extra") or []):
                real = P.real_of(_bm)
                d = P.RAW.get(real) or {}
                pr, cs = d.get("price") or 0, d.get("cost") or 0
                r["rows"].append(["核心下行千兆光口业务板", _bn, real, pr, cs,
                                  pr * _bn, cs * _bn, "PoE 接入只会千兆 SFP 上联，另配一块千兆板"])
                if not (pr or cs):
                    r["gaps"] = (r.get("gaps") or []) + [
                        ("核心下行千兆光口业务板", _bn,
                         f"[待确认] 子件 {real} ×{_bn} 在报价单内无价格（或不在报价单），"
                         f"需另行采购报价，本行暂按 0 元计")]
            # 补件后重算光口账（C-124-1）：板卡是这一步才进 rows 的，
            # 早算的话核心侧容量恒为 0，会把每一档都误判成「接不进核心」。
            r["gaps"] = [g for g in (r.get("gaps") or []) if "光模块配置" not in str(g[0])]
            r["gaps"] += P.optics_ledger(r["rows"], prof.get("uplink_multi") or 1, full=bool(prof.get("full")))
            # 补件后重算子件校验（D-388 补丁）：主控/板卡/电源是这一步才写进 rows 的，
            # compute_lines 阶段它们还不存在，沿用旧结论会把「已补齐」误报成缺件。
            # 只替换「缺必配子件」类结论，PoE 等其他阻断原样保留。
            try:
                # C-127-1：过去这里只重写 r["blocking"]，r["gaps"] 原封不动——
                # 于是导出报表（读 gaps）一边列着 4 个电源、一边写「缺电源、不得交付」。
                # 现在两个列表都按同一份判据重算：先把旧的「子件类」结论从**两个列表**里摘掉，
                # 再把新结论同时加进去，最后 blocking 由 gaps 派生（唯一真相）。
                _CH_ASSERT = ("缺必配子件", "属空机箱", "族属不符", "槽位", "未配电源",
                              "电源混型", "需主控")
                def _is_child_gap(x):
                    return any(k in str(x[2]) for k in _CH_ASSERT)
                r["gaps"] = [x for x in (r.get("gaps") or []) if not _is_child_gap(x)]
                _new = [(c[0], 0, str(c[1])) for c in P.check_required_children(r["rows"])]
                _new += [
                    (c[0], 0, str(c[1]))
                    for c in P.chassis_selfcheck(r["rows"])
                    if P.gap_is_blocking((c[0], 0, str(c[1])))
                ]
                r["gaps"] += _new
                # 唯一真相：blocking 一律由 gaps 派生，不再单独维护
                r["blocking"] = [g for g in r["gaps"] if P.gap_is_blocking(g)]
            except Exception:
                pass
        # C-127-1 唯一真相：三档一律由 gaps 派生 blocking，谁再单独维护一份就会再次两份打架
        r["blocking"] = [g for g in (r.get("gaps") or []) if P.gap_is_blocking(g)]
        r["tp"] = sum(x[5] for x in r["rows"])
        r["tc"] = sum(x[6] for x in r["rows"])
        out["plans"][t] = {"profile": prof, "lines": lines, "result": r, "notes": notes}
    # 阻断项汇总（D-388）：三档里任一档有 [阻断]，都提到方案首页，
    # 不允许「只写一行负偏离、单子照出」——盲审风险 1 的直接整改。
    _blk = []
    for t in tiers:
        for g in (out["plans"][t]["result"].get("blocking") or []):
            _blk.append((t, g[0], str(g[2])))
    out["blocking"] = _blk
    # D-392 / TIER_IDENTICAL：三档清单完全相同时必须报出来。
    # R-09 明令「不得把三档做成同一清单换价格」，但此前没有任何机器判据——
    # 只要引擎某天退化成「三档同一套配置、只是合计不同」，没人会发现。
    try:
        _sig = {}
        for _t in tiers:
            _rows = out["plans"][_t]["result"]["rows"]
            _sig[_t] = tuple(sorted((str(r[2]), int(float(r[1]) or 0)) for r in _rows))
        for _i in range(len(tiers)):
            for _j in range(_i + 1, len(tiers)):
                _a, _b = tiers[_i], tiers[_j]
                if _sig[_a] and _sig[_a] == _sig[_b]:
                    out["blocking"].append((
                        f"{_a}/{_b}", 0,
                        f"[阻断][TIER_IDENTICAL] {_a} 与 {_b} 清单完全相同（同型号同数量），"
                        f"属「同一清单换价格」，R-09 禁止；须让两档在目标函数上真正分开"))
    except Exception as _e:
        sys.stderr.write(f"[tier_identical] {_e}\n")
    return out


def render_xlsx(out, path):
    from openpyxl import Workbook
    from openpyxl.styles import Alignment, Font, PatternFill
    from openpyxl.utils import get_column_letter

    wb = Workbook()
    ws = wb.active
    ws.title = "需求与推算"
    bold = Font(bold=True)
    head = PatternFill("solid", fgColor="DCE6F1")

    sz = out["sizing"]
    _blk = out.get("blocking") or []
    if _blk:
        # 放在最上面，红底加粗：客户第一眼必须看到「这单还不能直接报」。
        _tiers = sorted({t for t, _n, _m in _blk})
        ws.append([f"⚠ 交付前置条件未满足：共 {len(_blk)} 项阻断（涉及档位 {'/'.join(_tiers)}），"
                   f"须整改后才可对外报价"])
        _c = ws.cell(row=1, column=1)
        _c.font = Font(bold=True, color="C00000")
        _c.fill = PatternFill("solid", fgColor="FDE9E9")
        ws.append([""])
    rows = [
        ("原始需求", out["req"]["raw"]),
        ("场景", {"office": "办公", "hotel": "酒店", "school": "学校", "hospital": "医院",
                  "factory": "工厂", "campus": "园区", "retail": "商业"}.get(sz["scene"], sz["scene"])),
        ("使用人数", sz["terminals"]),
        ("面积(㎡)", sz["area"]),
        ("网络信息点", sz["points"]),
        ("无线 AP", sz["aps"]),
        ("监控摄像头", sz["cams"]),
        ("接入总端口(含 15% 冗余)", sz["access_ports"]),
        ("接入交换机台数", sz["access_sw"]),
        ("监控 PoE 交换机台数", sz["cam_sw"]),
        ("出口带机终端(估)", sz["clients"]),
    ]
    _hrow = ws.max_row + 1
    ws.append(["项目", "值"])
    for c in ws[_hrow]:
        c.font, c.fill = bold, head
    for k, v in rows:
        ws.append([k, v])
    ws.append([])
    ws.append(["缺参数时的推算假设", ""])
    for c in ws[ws.max_row]:
        c.font = bold
    for a in sz["assumptions"] or ["（需求已给全，未做假设）"]:
        ws.append(["·", a])
    for col, w in (("A", 24), ("B", 64)):
        ws.column_dimensions[col].width = w

    for t in ("eco", "mid", "perf"):
        p = out["plans"][t]
        r = p["result"]
        s = wb.create_sheet(f"{p['profile']['label']}档")
        s.append([f"{p['profile']['label']}方案 —— 售价合计 {r['tp']:,.0f} 元"
                  f"（成本 {r['tc']:,.0f} 元）"])
        s["A1"].font = Font(bold=True, size=12)
        s.append([])
        # D-370（2026-12-07 拍板）：对外方案同样给「单价 + 成本价」两列，
        # 成本列标题固定带「内部价勿外发」，业务员按客户类型挑列给人看。
        s.append(["序号", "设备", "型号", "数量", "单价(元)", "小计(元)",
                  "成本价(元)·内部价勿外发", "成本小计(元)", "说明"])
        for c in s[4]:
            c.font, c.fill = bold, head
        for i, x in enumerate(r["rows"], 1):
            s.append([i, x[0], x[2], x[1], x[3], x[5], x[4], x[6], x[7] or ""])
        s.append(["", "合计", "", "", "", r["tp"], "", r["tc"], ""])
        s[s.max_row][1].font = bold
        s[s.max_row][5].font = bold
        s[s.max_row][7].font = bold
        # 第 120 轮 T12 §三.3：分流必须走判据，不能再靠 startswith("[说明]")——
        # 否则 "[说明] a；[电源] b" 在 Excel 里被当纯说明、在 blocking 里却是阻断，两套解释。
        real_gaps = [g for g in r["gaps"] if P.gap_is_blocking(g)]
        notes = [g for g in r["gaps"] if not P.gap_is_blocking(g)]
        if notes:
            s.append([])
            s.append(["方案说明", ""])
            s[s.max_row][0].font = bold
            for g in notes:
                s.append(["", f"{g[0]}：{str(g[2]).replace('[说明] ', '')}"])
        if real_gaps:
            s.append([])
            s.append(["缺口 / 需人工确认", ""])
            s[s.max_row][0].font = bold
            for g in real_gaps:
                s.append(["", f"{g[0]} ×{g[1]}：{g[2]}"])
        for col, w in (("A", 5), ("B", 20), ("C", 34), ("D", 6), ("E", 11), ("F", 12), ("G", 60)):
            s.column_dimensions[col].width = w
        for row in s.iter_rows(min_row=5, max_row=s.max_row):
            for c in row:
                c.alignment = Alignment(vertical="top", wrap_text=(c.column == 7))

    ws2 = wb.create_sheet("三档对比")
    ws2.append(["档位", "定位", "设备行数", "售价合计", "成本合计", "说明"])
    for c in ws2[1]:
        c.font, c.fill = bold, head
    for t in ("eco", "mid", "perf"):
        p = out["plans"][t]
        r = p["result"]
        ws2.append([p["profile"]["label"], f"接入 {p['profile']['access']} / AP {p['profile']['ap']}",
                    len(r["rows"]), r["tp"], r["tc"],
                    f"核心 {p['profile']['cores']} 台，{p['profile']['core_switch']}"])
    for col, w in (("A", 8), ("B", 34), ("C", 10), ("D", 14), ("E", 14), ("F", 26)):
        ws2.column_dimensions[col].width = w

    wb.save(path)
    return path


if __name__ == "__main__":
    text = sys.argv[1] if len(sys.argv) > 1 else (
        "200 人的办公楼，3 层，60 个网络信息点，20 个监控摄像头，要 WiFi6 全覆盖")
    out = build(text)
    print("需求：", text)
    sz = out["sizing"]
    print(f"推算：{sz['terminals']} 人 / {sz['points']} 点 / {sz['aps']} AP / {sz['cams']} 摄像头"
          f" → 接入选 {sz['access_sw']} 台、监控 {sz['cam_sw']} 台")
    for a in sz["assumptions"]:
        print("  假设：", a)
    for t in ("eco", "mid", "perf"):
        p = out["plans"][t]
        r = p["result"]
        print(f"\n[{p['profile']['label']}] 售价 {r['tp']:,.0f} / 成本 {r['tc']:,.0f}")
        for x in r["rows"]:
            print(f"   {x[0]:<16} x{x[1]:<3} {x[2]:<32} {x[3]:>9,.0f}")
        for g in r["gaps"]:
            print("   缺口：", g[0], g[2][:60])
