#!/usr/bin/env python3
"""随包 Qwen3.5-0.8B 语义抽取训练集生成器（D-876 扩展，程序化中性模板）。

只生成**规则引擎直接解析不了**的中文自然语言需求：每条候选都调用
`parse_demand_text --rule-only` 验证（返回 0 的一律丢弃并重抽），确保训练集
补的是规则盲区，而不是重复规则已覆盖的说法。

产物（默认 fixtures/semantic-training/）：
- field-templates.json：每种场景的固定字段模板（输出结构唯一来源）
- train.jsonl / val.jsonl：1600 / 400 条，按模板族隔离（同族只落一侧）
- train_sft.jsonl / val_sft.jsonl：同上，转成 system/user/assistant 对话格式，可直接 SFT
- manifest.json：固定 seed、计数、哈希、规则拒答统计

不读取任何真实客户文本 / 品牌 / 型号 / 价格；纯标准库；固定 seed 字节可复现。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import subprocess
import sys
from collections import Counter

ROOT = pathlib.Path(__file__).resolve().parent.parent
GEN_VERSION = "semantic-training-dataset-v1"
SEED_DEFAULT = 20261221
TOTAL_ROWS = 2000
PER_INTENT = 125
FAMILIES_PER_INTENT = 5
PER_FAMILY = 25
TRAIN_FAMILIES = 4
VAL_FAMILY = 4  # 每个意图第 5 个模板族进验证集：16×25=400

FIELD_TEMPLATES = {
    "multi_site_cctv": {
        "description": "多门店/多营业点，每个点有若干摄像头，画面回传总部显示/上墙。",
        "fields": {"stores": "int>=1", "cameras_per_store": "int>=1", "hq_display": "bool"},
    },
    "cross_site_cctv": {
        "description": "异地/跨城组网，把一处的一批摄像头传到另一处显示或保存。",
        "fields": {"cameras": "int>=1（模糊量取下限）", "cameras_fuzzy": "bool", "wan_mbps": "int|null"},
    },
    "office_wifi": {
        "description": "办公室/写字楼无线覆盖，可能带人数、隔间数、AP 形态与数量。",
        "fields": {"people": "int|null", "rooms": "int|null", "ap_form": "ceiling|panel|mixed|unspecified", "ap_qty": "int|null"},
    },
    "hotel_wifi": {
        "description": "酒店/民宿/客栈每个住宿单元装无线 AP。",
        "fields": {"rooms": "int>=1", "ap_form": "panel|ceiling|unspecified", "ap_qty": "int|null"},
    },
    "cctv_poe_access": {
        "description": "监控摄像头集中接入，需要 PoE 交换机供电，带摄像头路数与端口速率要求。",
        "fields": {"cameras": "int>=1", "poe_required": "bool", "port_speed": "gigabit|fast_ethernet|unspecified", "switch_qty": "int|null"},
    },
    "wired_office_access": {
        "description": "办公/写字楼有线信息点接入，带信息点数量、速率与 PoE 需求。",
        "fields": {"points": "int>=1", "port_speed": "gigabit|fast_ethernet|unspecified", "poe_required": "bool", "switch_qty": "int|null"},
    },
    "core_aggregation_switch": {
        "description": "核心/汇聚层交换机需求，带下联交换机数量、三层、冗余、框式/盒式偏好。",
        "fields": {"downlink_switches": "int|null", "layer3_required": "bool", "redundancy": "bool", "chassis": "bool", "port_speed": "gigabit|10g|unspecified"},
    },
    "firewall_gateway": {
        "description": "出口防火墙/安全网关需求，带用户规模、出口带宽、吞吐量与行为审计/双机要求。",
        "fields": {"users": "int|null", "throughput_mbps": "int|null", "behavior_audit": "bool", "ha": "bool"},
    },
    "multi_wan_gateway": {
        "description": "多条外网宽带的出口路由器/网关需求，带逐条速率、终端规模与故障切换。",
        "fields": {"wan_lines": "int>=2", "wan_rates_mbps": "int[]", "terminals": "int|null", "failover": "bool"},
    },
    "pon_all_optical": {
        "description": "全光/光纤到房间场景，带楼栋、户数、OLT、ONU 与分光比。",
        "fields": {"buildings": "int>=1", "total_units": "int>=1", "units_per_building": "int|null", "olt_count": "int|null", "onu_per_unit": "int|null", "split_ratio": "int|null"},
    },
    "campus_fiber_link": {
        "description": "楼栋/园区间有线光纤互联或无线桥接。",
        "fields": {"buildings": "int>=2", "distance_m": "int>=1", "link_speed": "gigabit|10g|unspecified", "fiber_pairs": "int|null", "wireless_bridge": "bool"},
    },
    "outdoor_wireless": {
        "description": "室外无线覆盖，带室外 AP 数量、区域、供电方式、宽温与距离。",
        "fields": {"ap_qty": "int>=1", "coverage_area": "parking|construction|campus|scenic|logistics|unspecified", "power": "poe|dc|unspecified", "wide_temp": "bool", "max_distance_m": "int|null"},
    },
    "industrial_switch": {
        "description": "工业/恶劣环境交换机，带数量、每台端口数、PoE、宽温、安装方式与冗余。",
        "fields": {"switch_qty": "int>=1", "ports": "int>=1", "poe_required": "bool", "wide_temp": "bool", "mount": "din|rack|unspecified", "redundancy": "bool"},
    },
    "small_business_network": {
        "description": "小店/小微办公室整网需求，带面积、人数、网口、摄像头、无线与预算敏感。",
        "fields": {"area_m2": "int|null", "people": "int|null", "wired_points": "int|null", "cameras": "int|null", "wifi_required": "bool", "budget_sensitive": "bool"},
    },
    "unclear_need_clarify": {
        "description": "看得出是网络需求但关键数量缺失，不猜数字，只说明场景线索与缺项。",
        "fields": {"scene_hint": "multi_site_cctv|cross_site_cctv|office_wifi|cctv|wired_access|core|firewall|multi_wan|pon|campus_link|outdoor_wifi|industrial|small_business|unknown", "missing": "missing_field[]"},
    },
    "other_off_topic": {
        "description": "不是可执行的网络配单需求（知识提问、价格问题、闲聊或其他事情）。",
        "fields": {"reason": "knowledge_question|price_question|non_network|chitchat", "is_network_demand": "bool"},
    },
}

MISSING_ENUM = ["stores", "cameras_per_store", "cameras", "rooms", "people", "ports", "poe", "throughput_mbps", "wan_rates_mbps", "quantity", "location", "scene"]
def build_field_prompt() -> str:
    lines = []
    for intent, info in FIELD_TEMPLATES.items():
        lines.append(f"{intent}: " + ",".join(info["fields"].keys()))
    return (
        "你是网络需求结构化抽取器。只输出JSON：{\"intent\":\"...\",\"fields\":{...}}。"
        "未写字段填null，不猜数字；中文数字转阿拉伯数字；4Gbps→4000、1000M→1000；"
        "「20多个」填20且cameras_fuzzy=true；缺关键数量选unclear_need_clarify，非网络选other_off_topic。"
        "各场景字段名固定如下：\n" + "\n".join(lines)
    )

FIELD_PROMPT = build_field_prompt()


class Rng:
    def __init__(self, seed: int):
        s = seed & 0xFFFFFFFFFFFFFFFF
        self.state = s if s else 0x9E3779B97F4A7C15
        self._next()

    def _next(self) -> int:
        x = self.state
        x ^= (x >> 12) & 0xFFFFFFFFFFFFFFFF
        x ^= (x << 25) & 0xFFFFFFFFFFFFFFFF
        x ^= (x >> 27) & 0xFFFFFFFFFFFFFFFF
        self.state = x
        return (x * 2685821657736338717) & 0xFFFFFFFFFFFFFFFF

    def choice(self, seq):
        return seq[self._next() % len(seq)]

    def randint(self, a: int, b: int) -> int:
        return a + self._next() % (b - a + 1)

    def sample(self, seq, k):
        out = list(seq)
        for i in range(len(out) - 1, 0, -1):
            j = self._next() % (i + 1)
            out[i], out[j] = out[j], out[i]
        return out[:k]


LEADS = ["客户说，", "老板问，", "刚接了个需求，", "帮我看下，", "有个项目，", "销售转过来的：", "现场反馈：", "客户原话大概是这样，", "朋友店里要改造，", "新项目来了，"]
LEAD_EMPTY = ""
TAILS = ["预算别太高。", "能省则省。", "尽量别太贵。", "稳定就行。", "最好别折腾。", "先报个方案。", "你看着配一下。", "老板催得急。", "用起来简单点。", "别搞太复杂。"]


def lead(r, p=0.75):
    return r.choice(LEADS) if r.randint(0, 99) < int(p * 100) else LEAD_EMPTY


def tail(r, p=0.5):
    return r.choice(TAILS) if r.randint(0, 99) < int(p * 100) else ""


def f_multi_site(r, fam):
    s = r.randint(2, 24)
    c = r.randint(2, 12)
    shop = r.choice(["便利店", "小吃店", "服装店", "水果店", "药店", "奶茶店", "五金店", "汽修店", "母婴店", "烘焙店", "小超市", "营业厅", "烟酒店", "理发店"])
    probe = r.choice(["摄像头", "探头", "监控头", "监控"])
    disp = r.choice(["大屏", "电视墙", "显示器", "监控屏", "值班室屏幕"])
    if fam == 0:
        t = f"{lead(r)}在城东和城西一共开了{s}家{shop}，每家装了{c}个{probe}，画面都要汇总到总部{disp}上看。{tail(r)}"
    elif fam == 1:
        t = f"{lead(r)}{shop}一共{s}个店面，每个店面打算装{c}路监控，老板在总店{disp}要能随时看。{tail(r)}"
    elif fam == 2:
        t = f"{lead(r)}连锁{shop}有{s}家分店，每店{c}路摄像头，晚上要传到总部值班室{disp}。{tail(r)}"
    elif fam == 3:
        t = f"{lead(r)}公司下面{s}个营业点，每个点{c}个监控头，领导要求全部回传总部{disp}。{tail(r)}"
    else:
        t = f"{lead(r)}{s}家直营店要做远程看店，每店{c}个探头，画面统一汇总到总部{disp}。{tail(r)}"
    return t, {"intent": "multi_site_cctv", "fields": {"stores": s, "cameras_per_store": c, "hq_display": True}}


def f_cross_site(r, fam):
    a = r.choice(["城南仓库", "城北办公室", "东区厂区", "西区门店", "厦门分部", "福州仓库", "苏州站点", "成都办事处", "杭州门店", "南京分店"])
    b = r.choice(["总部", "城北总部", "深圳办公室", "上海机房", "北京总部", "广州监控室", "武汉总部", "总部值班室"])
    q = r.choice([8, 12, 15, 18, 20, 24, 30, 36, 40, 48, 60])
    fuzzy = r.randint(0, 1) == 1 and fam in (0, 2, 3, 4)
    if fuzzy:
        cnt_txt = r.choice([f"{q}多个", f"{q}余个", f"{q}来路", f"大概{q}多个"])
    else:
        cnt_txt = f"{q}个" if fam != 1 else f"{q}路"
    rate = r.choice([100, 200, 300, 500, 1000, 2000])
    has_rate = (fam != 4) or (r.randint(0, 1) == 1)
    wan = f"宽带是{rate}兆" if fam != 1 else f"一条{rate}M宽带"
    if not has_rate:
        wan = "没提宽带速率"
    cam = "摄像头" if fam not in (2, 3) else "探头"
    if fam == 0:
        t = f"{lead(r)}{a}那边有{cnt_txt}{cam}，{wan}，想全部传到{b}的{disp_txt(r)}上看。{tail(r)}"
    elif fam == 1:
        t = f"{lead(r)}{a}装了{cnt_txt}监控，{wan}，录像要回传到{b}保存和显示。{tail(r)}"
    elif fam == 2:
        t = f"{lead(r)}{a}和{b}异地，{a}这边大概{cnt_txt}{cam}，{wan}，要把画面送到{b}。{tail(r)}"
    elif fam == 3:
        t = f"{lead(r)}跨城组网：{a}办公室{cnt_txt}{cam}，{wan}，画面要传到{b}监控室。{tail(r)}"
    else:
        t = f"{lead(r)}{a}门店有{cnt_txt}监控，{wan}，老板在{b}要能实时看到。{tail(r)}"
    return t, {"intent": "cross_site_cctv", "fields": {"cameras": q, "cameras_fuzzy": fuzzy, "wan_mbps": rate if has_rate else None}}


def disp_txt(r):
    return r.choice(["电视", "大屏", "显示器", "监控屏"])


def f_office_wifi(r, fam):
    people = r.choice([15, 20, 30, 40, 50, 60, 80, 100, 120, 150, 200])
    rooms = r.choice([4, 6, 8, 10, 12, 16, 20, 24, 30])
    if fam == 0:
        t = f"{lead(r)}新办公室大概{people}个人，隔了{rooms}个小房间，想用面板式的那种无线，每间一个够不够。{tail(r)}"
        form, qty = "panel", rooms
    elif fam == 1:
        t = f"{lead(r)}公司搬了新楼，大概{people}号人办公，会议室也要WiFi，天花板装那种圆形的无线够不够用。{tail(r)}"
        form, qty = "ceiling", None
    elif fam == 2:
        t = f"{lead(r)}写字楼一层{rooms}个隔间，平时{people}人上班，手机电脑都要连WiFi，想装面板式无线。{tail(r)}"
        form, qty = "panel", None
    elif fam == 3:
        t = f"{lead(r)}办公室有{people}个座位，里面隔了几个小会议室，要求无线覆盖到每个角落，倾向吸顶式。{tail(r)}"
        form, qty, rooms = "ceiling", None, None
    else:
        t = f"{lead(r)}大概{people}人的设计公司，里面几个房间想做面板式，开放区想做吸顶式，帮看看怎么覆盖。{tail(r)}"
        form, qty, rooms = "mixed", None, None
    return t, {"intent": "office_wifi", "fields": {"people": people, "rooms": rooms, "ap_form": form, "ap_qty": qty}}


def f_hotel_wifi(r, fam):
    rooms = r.choice([12, 18, 24, 30, 36, 48, 60, 80, 96, 120])
    place = r.choice(["旅馆", "客栈", "民宿", "旅店", "招待所", "快捷酒店"])
    if fam == 0:
        t = f"{lead(r)}{place}翻新，住宿的地方一共{rooms}个，住客主要刷手机，打算每间墙上嵌个无线小盒子，别拉明线。{tail(r)}"
    elif fam == 1:
        t = f"{lead(r)}{place}{rooms}个住处，住客晚上刷视频，想每个住处墙上装个面板式无线，信号要稳。{tail(r)}"
    elif fam == 2:
        t = f"{lead(r)}{place}有{rooms}个住处，旅客进门就想连WiFi，每个住处里面装一个墙上插的小方块。{tail(r)}"
    elif fam == 3:
        t = f"{lead(r)}{place}一共{rooms}个住处，住客手机连WiFi经常卡，打算每个住处装一个墙面无线盒子。{tail(r)}"
    else:
        t = f"{lead(r)}{rooms}个住宿点要无线，每个住宿点装一个插墙上的无线小盒子，住客刷视频别卡。{tail(r)}"
    return t, {"intent": "hotel_wifi", "fields": {"rooms": rooms, "ap_form": "panel", "ap_qty": rooms}}


def f_cctv_poe(r, fam):
    cams = r.choice([8, 12, 16, 18, 20, 24, 26, 30, 32, 36, 40, 48])
    if fam == 0:
        t = f"{lead(r)}仓库装了{cams}个监控头，想买带网线供电的交换机，端口要够插{cams}个探头再加一个上联。{tail(r)}"
        speed, qty = "unspecified", None
    elif fam == 1:
        t = f"{lead(r)}厂区有{cams}路摄像头，打算走网线供电，交换机要能同时带得动这些头。{tail(r)}"
        speed, qty = "unspecified", None
    elif fam == 2:
        t = f"{lead(r)}{cams}个摄像头集中接到机房，想用千兆PoE交换机，最好一台搞定。{tail(r)}"
        speed, qty = "gigabit", 1
    elif fam == 3:
        t = f"{lead(r)}超市监控改造，{cams}个探头都要网线供电，交换机端口至少要比探头多一个。{tail(r)}"
        speed, qty = "unspecified", None
    else:
        t = f"{lead(r)}{cams}路监控要接PoE交换机，摄像头是百兆的，不需要千兆，省钱为主。{tail(r)}"
        speed, qty = "fast_ethernet", None
    return t, {"intent": "cctv_poe_access", "fields": {"cameras": cams, "poe_required": True, "port_speed": speed, "switch_qty": qty}}


def f_wired_office(r, fam):
    points = r.choice([24, 30, 36, 48, 60, 72, 80, 96, 120, 144, 160, 192, 240])
    if fam == 0:
        t = f"{lead(r)}新办公楼有{points}个工位要插网线，还要留几个给打印机和门禁，想用千兆的接入交换。{tail(r)}"
        speed, poe, qty = "gigabit", False, None
    elif fam == 1:
        t = f"{lead(r)}设计公司几十个人办公，每人桌上要网口，会议室前台另外还要几个，一共{points}个位置要插网线，全部千兆到位。{tail(r)}"
        speed, poe, qty = "gigabit", False, None
    elif fam == 2:
        t = f"{lead(r)}写字楼刚装修完，{points}个座位都要插网线，其中有十几个点给打印机门禁，统一千兆。{tail(r)}"
        speed, poe, qty = "gigabit", False, None
    elif fam == 3:
        t = f"{lead(r)}公司按每人一个桌面网口再留二十个机动，总共有{points}个位置要接网线，要千兆接入，最好一台交换机搞定。{tail(r)}"
        speed, poe, qty = "gigabit", False, 1
    else:
        t = f"{lead(r)}{points}个网线插孔要接摄像头并供电，用百兆PoE交换机就行，接入层能省就省。{tail(r)}"
        speed, poe, qty = "fast_ethernet", True, None
    return t, {"intent": "wired_office_access", "fields": {"points": points, "port_speed": speed, "poe_required": poe, "switch_qty": qty}}


def f_core(r, fam):
    down = r.choice([8, 10, 12, 16, 20, 24, 30, 36, 40])
    if fam == 0:
        t = f"{lead(r)}园区三栋楼，每栋{r.randint(4, 8)}层，想做一个三层架构，核心和汇聚都要能跑路由，下联大概{down}台。{tail(r)}"
        chassis, redundancy, speed = False, False, "unspecified"
    elif fam == 1:
        t = f"{lead(r)}公司网络想升级，出口下面接{down}台交换机，核心要做双机热备，三层功能必须有。{tail(r)}"
        chassis, redundancy, speed = False, True, "unspecified"
    elif fam == 2:
        t = f"{lead(r)}医院新院区，下联交换机{down}台，核心层要求三层、冗余，机框式也可以考虑，上联要万兆。{tail(r)}"
        chassis, redundancy, speed = True, True, "10g"
    elif fam == 3:
        t = f"{lead(r)}{down}台接入交换机要汇聚到核心，核心得是三层交换，预算允许的话双机。{tail(r)}"
        chassis, redundancy, speed = False, True, "unspecified"
    else:
        t = f"{lead(r)}学校网络改造，核心要跑OSPF，下联{down}台交换机，先按单台核心报，不要框式。{tail(r)}"
        chassis, redundancy, speed = False, False, "unspecified"
    return t, {"intent": "core_aggregation_switch", "fields": {"downlink_switches": down, "layer3_required": True, "redundancy": redundancy, "chassis": chassis, "port_speed": speed}}


def f_firewall(r, fam):
    users = r.choice([80, 120, 200, 300, 500, 800, 1000, 1500, 2000])
    rate = r.choice([100, 200, 500, 1000, 2000])
    thr = r.choice([1, 2, 4, 5, 8, 10, 20])
    if fam == 0:
        t = f"{lead(r)}总部要换出口安全盒子，用户大概{users}人，出口带宽{rate}M，问了好几家说吞吐要{thr}Gbps的。{tail(r)}"
        audit, ha, out_thr = False, False, thr * 1000
    elif fam == 1:
        t = f"{lead(r)}客户问安全盒子能不能防勒索，公司{users}人，出口{rate}M，需要上网行为管理。{tail(r)}"
        audit, ha, out_thr = True, False, None
    elif fam == 2:
        t = f"{lead(r)}等保整改，要一台出口安全设备，{users}人规模，出口{rate}M，要求吞吐不低于{thr}Gbps，还要双机热备。{tail(r)}"
        audit, ha, out_thr = True, True, thr * 1000
    elif fam == 3:
        t = f"{lead(r)}{users}人的企业，互联网出口{rate}M，想买出口安全网关，带行为审计和入侵防护，吞吐{thr}Gbps以上。{tail(r)}"
        audit, ha, out_thr = True, False, thr * 1000
    else:
        t = f"{lead(r)}出口安全设备选型：{users}人办公，{rate}M专线，主要做上网行为管理，吞吐量没特别要求。{tail(r)}"
        audit, ha, out_thr = True, False, None
    return t, {"intent": "firewall_gateway", "fields": {"users": users, "throughput_mbps": out_thr, "behavior_audit": audit, "ha": ha}}


def f_multi_wan(r, fam):
    term = r.choice([20, 30, 50, 80, 100, 150, 200, 300, 400, 600])
    r1, r2 = r.choice([(100, 100), (200, 200), (500, 500), (1000, 1000), (1000, 500), (2000, 1000), (300, 100), (1000, 200)])
    if fam == 0:
        t = f"{lead(r)}公司拉了两条宽带，电信{r1}兆联通{r2}兆，办公室{term}台设备同时上网，想要一条断了另一条自动顶上。{tail(r)}"
        fail = True
    elif fam == 1:
        t = f"{lead(r)}门店有电信和联通两条{r1}M宽带，想自动切换，店里还有{term}个手机和收银机要上网。{tail(r)}"
        fail = True
    elif fam == 2:
        t = f"{lead(r)}办公室有{term}台手机电脑要上网，拉了两条宽带，一条{r1}兆一条{r2}兆，想搞个能分流的路由盒子。{tail(r)}"
        fail = False
    elif fam == 3:
        t = f"{lead(r)}客户要双线接入，两条都是{r1}M宽带，下面大概{term}个终端，要求一条断了自动切另一条。{tail(r)}"
        fail = True
    else:
        t = f"{lead(r)}{term}人的公司，两条宽带分别是{r1}M和{r2}M，想买个盒子同时用两条线，不要无线功能。{tail(r)}"
        fail = False
    return t, {"intent": "multi_wan_gateway", "fields": {"wan_lines": 2, "wan_rates_mbps": [r1, r2], "terminals": term, "failover": fail}}


def f_pon(r, fam):
    buildings = r.choice([3, 4, 6, 8, 10, 12, 16])
    per = r.choice([12, 16, 20, 24, 30, 32, 40, 48])
    total = buildings * per
    olt = r.choice([1, 2, 3, 4])
    ratio = r.choice([8, 16, 32, 64])
    if fam == 0:
        t = f"{lead(r)}新小区一共{buildings}栋楼，共{total}户，打算做全光，每栋放一分光，住户家里装光猫，具体怎么配。{tail(r)}"
        out = {"buildings": buildings, "total_units": total, "units_per_building": None, "olt_count": None, "onu_per_unit": 1, "split_ratio": None}
    elif fam == 1:
        t = f"{lead(r)}学校宿舍做光纤到房间，{buildings}栋楼，每栋{per}户，一共{total}户，OLT放机房，每间一个光终端。{tail(r)}"
        out = {"buildings": buildings, "total_units": total, "units_per_building": per, "olt_count": None, "onu_per_unit": 1, "split_ratio": None}
    elif fam == 2:
        t = f"{lead(r)}园区{total}个房间要光纤入户，{buildings}栋楼各放一台OLT，每个房间一个ONU，分光器按一比{ratio}配。{tail(r)}"
        out = {"buildings": buildings, "total_units": total, "units_per_building": None, "olt_count": buildings, "onu_per_unit": 1, "split_ratio": ratio}
    elif fam == 3:
        t = f"{lead(r)}酒店{total}个住处想上全光，{buildings}栋楼，机房一共放{olt}台OLT，每个住处一个光猫。{tail(r)}"
        out = {"buildings": buildings, "total_units": total, "units_per_building": None, "olt_count": olt, "onu_per_unit": 1, "split_ratio": None}
    else:
        t = f"{lead(r)}{buildings}栋公寓做全光覆盖，共{total}户，OLT集中放机房，用户端每户一台ONU。{tail(r)}"
        out = {"buildings": buildings, "total_units": total, "units_per_building": None, "olt_count": None, "onu_per_unit": 1, "split_ratio": None}
    return t, {"intent": "pon_all_optical", "fields": out}


def f_campus_link(r, fam):
    dist = r.choice([80, 150, 300, 500, 800, 1000, 1500, 2000, 3000])
    buildings = r.choice([2, 3, 4, 5, 6])
    if fam == 0:
        t = f"{lead(r)}A栋和B栋隔了{dist}米，想拉光纤把两边网络接起来，预算有限，要千兆够用还是万兆。{tail(r)}"
        out = {"buildings": 2, "distance_m": dist, "link_speed": "unspecified", "fiber_pairs": None, "wireless_bridge": False}
    elif fam == 1:
        t = f"{lead(r)}两个厂房相距{dist}米，中间没有现成管道，想无线桥接，传监控画面和办公网络。{tail(r)}"
        out = {"buildings": 2, "distance_m": dist, "link_speed": "unspecified", "fiber_pairs": None, "wireless_bridge": True}
    elif fam == 2:
        t = f"{lead(r)}{buildings}栋楼之间相距{dist}米左右，打算楼间拉光缆互联，每栋楼各出一对纤芯，要求万兆。{tail(r)}"
        out = {"buildings": buildings, "distance_m": dist, "link_speed": "10g", "fiber_pairs": 1, "wireless_bridge": False}
    elif fam == 3:
        t = f"{lead(r)}园区机房到门卫室{dist}米，想接一条光纤，传办公和监控，千兆就够，需要几芯光缆。{tail(r)}"
        out = {"buildings": 2, "distance_m": dist, "link_speed": "gigabit", "fiber_pairs": None, "wireless_bridge": False}
    else:
        t = f"{lead(r)}仓库和办公楼隔了{dist}米，有线拉不过去，想用无线网桥连起来，带宽要求不高。{tail(r)}"
        out = {"buildings": 2, "distance_m": dist, "link_speed": "unspecified", "fiber_pairs": None, "wireless_bridge": True}
    return t, {"intent": "campus_fiber_link", "fields": out}


def f_outdoor_wifi(r, fam):
    qty = r.choice([4, 6, 8, 10, 12, 16, 20, 24, 30])
    dist = r.choice([60, 80, 100, 120, 150, 200, 300])
    if fam == 0:
        t = f"{lead(r)}工地门口和材料场需要无线覆盖，一共{qty}个室外AP，风吹日晒，温度零下十几度也要用。{tail(r)}"
        out = {"ap_qty": qty, "coverage_area": "construction", "power": "unspecified", "wide_temp": True, "max_distance_m": None}
    elif fam == 1:
        t = f"{lead(r)}园区停车场{qty}个点要做室外WiFi，立杆安装，PoE供电，离机房最远{dist}米。{tail(r)}"
        out = {"ap_qty": qty, "coverage_area": "parking", "power": "poe", "wide_temp": False, "max_distance_m": dist}
    elif fam == 2:
        t = f"{lead(r)}景区步道想覆盖无线，共{qty}个室外接入点，山上取电不方便，考虑DC供电。{tail(r)}"
        out = {"ap_qty": qty, "coverage_area": "scenic", "power": "dc", "wide_temp": False, "max_distance_m": None}
    elif fam == 3:
        t = f"{lead(r)}学校操场和广场要{qty}个室外无线AP，需要防雨防雷，温度范围要宽一点。{tail(r)}"
        out = {"ap_qty": qty, "coverage_area": "campus", "power": "unspecified", "wide_temp": True, "max_distance_m": None}
    else:
        t = f"{lead(r)}物流园露天堆场{qty}个区域要做WiFi，室外AP由机房PoE供电，最远不超过{dist}米。{tail(r)}"
        out = {"ap_qty": qty, "coverage_area": "logistics", "power": "poe", "wide_temp": False, "max_distance_m": dist}
    return t, {"intent": "outdoor_wireless", "fields": out}


def f_industrial(r, fam):
    qty = r.choice([2, 4, 6, 8, 10, 12])
    ports = r.choice([5, 8, 16, 24])
    if fam == 0:
        t = f"{lead(r)}车间环境粉尘大温度高，帮找一款能放导轨上的机子，每只要{ports}个网线插孔，千兆，双电源、能环网，先来{qty}只。{tail(r)}"
        out = {"switch_qty": qty, "ports": ports, "poe_required": False, "wide_temp": True, "mount": "din", "redundancy": True}
    elif fam == 1:
        t = f"{lead(r)}厂房环境差，需要导轨安装的网管机，每台{ports}个网线插孔，双电源，能宽温工作，数量{qty}套。{tail(r)}"
        out = {"switch_qty": qty, "ports": ports, "poe_required": False, "wide_temp": True, "mount": "din", "redundancy": True}
    elif fam == 2:
        t = f"{lead(r)}矿区机房要{ports}个网线插孔，千兆，带环网和双电源，环境差要能宽温工作，先要{qty}只。{tail(r)}"
        out = {"switch_qty": qty, "ports": ports, "poe_required": False, "wide_temp": True, "mount": "unspecified", "redundancy": True}
    elif fam == 3:
        t = f"{lead(r)}车棚要装{qty}只网管盒子，每只带{ports}个网线插孔和供电，能扛零下20度到60度，还得卡导轨。{tail(r)}"
        out = {"switch_qty": qty, "ports": ports, "poe_required": True, "wide_temp": True, "mount": "din", "redundancy": False}
    else:
        t = f"{lead(r)}码头户外机柜里要{qty}台工业级设备，每台{ports}个网线插孔，千兆PoE，双电源环网，机架安装。{tail(r)}"
        out = {"switch_qty": qty, "ports": ports, "poe_required": True, "wide_temp": True, "mount": "rack", "redundancy": True}
    return t, {"intent": "industrial_switch", "fields": out}


def f_small_business(r, fam):
    area = r.choice([30, 50, 80, 100, 120, 160, 200, 260, 300])
    people = r.choice([4, 6, 8, 12, 15, 20, 25, 30, 40])
    cams = r.choice([1, 2, 3, 4, 6, 8])
    if fam == 0:
        t = f"{lead(r)}小公司刚租了{area}平办公室，{people}个人，想做无线加有线，顺便装几个监控，预算不高。{tail(r)}"
        out = {"area_m2": area, "people": people, "wired_points": None, "cameras": None, "wifi_required": True, "budget_sensitive": True}
    elif fam == 1:
        t = f"{lead(r)}奶茶店新开张，店里{area // 3 + 10}平，2个收银台，想做WiFi给客人用，后厨装{cams}个摄像头。{tail(r)}"
        out = {"area_m2": area // 3 + 10, "people": None, "wired_points": 2, "cameras": cams, "wifi_required": True, "budget_sensitive": True}
    elif fam == 2:
        t = f"{lead(r)}新开的理发店{area}平，{people}个座位，想装WiFi、每个座位旁边留个网线插孔，门口再放{cams}个监控，预算有限。{tail(r)}"
        out = {"area_m2": area, "people": people, "wired_points": people, "cameras": cams, "wifi_required": True, "budget_sensitive": True}
    elif fam == 3:
        t = f"{lead(r)}小超市{area}平，2个收银台要网线，想做无线给顾客，另外装{cams}路监控，想一次配齐。{tail(r)}"
        out = {"area_m2": area, "people": None, "wired_points": 2, "cameras": cams, "wifi_required": True, "budget_sensitive": True}
    else:
        t = f"{lead(r)}小办公室{area}平，{people}个人，每人配一个网线插孔，想做稳定点的WiFi，监控暂时不装。{tail(r)}"
        out = {"area_m2": area, "people": people, "wired_points": people, "cameras": None, "wifi_required": True, "budget_sensitive": False}
    return t, {"intent": "small_business_network", "fields": out}


SCENE_HINTS = ["multi_site_cctv", "cross_site_cctv", "office_wifi", "cctv", "wired_access", "core", "firewall", "multi_wan", "pon", "campus_link", "outdoor_wifi", "industrial", "small_business", "unknown"]


def f_unclear(r, fam):
    if fam == 0:
        t = f"{lead(r)}老板说想搞个网络方案，你看着配就行，什么规模都没讲。{tail(r)}"
        out = {"scene_hint": "unknown", "missing": ["scene", "quantity"]}
    elif fam == 1:
        t = f"{lead(r)}客户要做无线覆盖，没说多少间房，也没说多少人，怎么报价。{tail(r)}"
        out = {"scene_hint": "office_wifi", "missing": ["rooms", "people"]}
    elif fam == 2:
        t = f"{lead(r)}几家分店要装摄像头并回传总部上墙，没说几家也没说每店几路。{tail(r)}"
        out = {"scene_hint": "multi_site_cctv", "missing": ["stores", "cameras_per_store"]}
    elif fam == 3:
        t = f"{lead(r)}异地组网要把摄像头传到总部，没说多少路也没说宽带多少。{tail(r)}"
        out = {"scene_hint": "cross_site_cctv", "missing": ["cameras", "wan_rates_mbps"]}
    else:
        variants = [
            (f"{lead(r)}要换防火墙，不知道多少人用，也不知道出口多大。{tail(r)}", "firewall", ["people", "throughput_mbps"]),
            (f"{lead(r)}车间要几台宽温交换机，但没说要几个网口，也没说数量。{tail(r)}", "industrial", ["ports", "quantity"]),
            (f"{lead(r)}新办公楼想做有线，没说多少个信息点，也没说要不要供电。{tail(r)}", "wired_access", ["quantity", "poe"]),
            (f"{lead(r)}园区想做核心交换，不知道下联多少台，也没说要不要双机。{tail(r)}", "core", ["quantity", "scene"]),
            (f"{lead(r)}小区想做全光，不知道多少户，也不知道几栋楼。{tail(r)}", "pon", ["quantity", "location"]),
            (f"{lead(r)}停车场想做室外无线，没说几个点，也没说最远多远。{tail(r)}", "outdoor_wifi", ["quantity", "location"]),
        ]
        t, scene, miss = r.choice(variants)
        out = {"scene_hint": scene, "missing": miss}
    return t, {"intent": "unclear_need_clarify", "fields": out}


def f_other(r, fam):
    if fam == 0:
        base = r.choice(["WiFi 6和WiFi 7有什么区别，家用选哪个好？", "PoE供电网线最长能拉多少米？", "三层交换机和二层交换机区别大吗？", "全光网络和普通以太网哪个更适合酒店？", "千兆宽带测速只有五百兆是什么原因？", "交换机背板带宽是什么意思？", "网线超五类和六类差别大吗？", "AP面板发热正常吗？", "家用路由器和商用路由器有什么区别？", "防火墙和杀毒软件是一回事吗？"])
        out = {"reason": "knowledge_question", "is_network_demand": False}
    elif fam == 1:
        base = r.choice(["这个方案大概多少钱，能便宜点吗？", "预算三千能不能做全屋WiFi？", "就这点需求，一万块够不够？", "能不能先报个最低价，我再对比一下？", "你们这个比网上贵不少吧？", "同样的东西别家报价低一半，能降吗？", "这点预算够配几台设备？", "能不能先出个免费方案看看？", "价格能不能再打个折？", "后期维护还要另外收费吗？"])
        out = {"reason": "price_question", "is_network_demand": False}
    elif fam == 2:
        base = r.choice(["今天天气怎么样，适合出去爬山吗？", "帮我写一段开业朋友圈文案。", "Excel里怎么把两列数据合并？", "打印机一直显示脱机怎么解决？", "帮我订一张明天去上海的高铁票。", "电脑开机特别慢怎么清理？", "帮我写一封请假邮件。", "周末附近有什么好吃的推荐？", "手机连不上蓝牙耳机怎么办？", "帮我翻译一段英文合同。"])
        out = {"reason": "non_network", "is_network_demand": False}
    elif fam == 3:
        base = r.choice(["在吗？", "你好，先介绍一下你们公司。", "周末有空一起吃个饭吗？", "收到，辛苦了。", "哈哈，这个方案看着挺高级。", "今天忙不忙？", "谢谢，改天请你喝咖啡。", "你们团队几个人啊？", "最近怎么样？", "先这样，回头再聊。"])
        out = {"reason": "chitchat", "is_network_demand": False}
    else:
        base = r.choice(["交换机需要定期重启吗？", "网线水晶头自己压难不难？", "路由器放弱电箱会不会影响信号？", "无线信道选自动还是手动好？", "光纤入户的猫能不能自己换？", "PoE交换机不用会不会省电？", "什么是VLAN，有什么用？", "AC控制器是干嘛的？", "机柜散热风扇一直转正常吗？", "断网先查光猫还是路由器？"])
        out = {"reason": "knowledge_question", "is_network_demand": False}
    pref = r.choice(["问个问题：", "顺便问一下，", "咨询一下，", "有人问：", "客户问：", "帮朋友问：", "我想问问，", "麻烦解答一下："])
    suff = r.choice(["谢谢。", "麻烦看下。", "", "你知道不？", "给点建议。", "在线等。"])
    return f"{pref}{base}{suff}", {"intent": "other_off_topic", "fields": out}

GENERATORS = {
    "multi_site_cctv": f_multi_site,
    "cross_site_cctv": f_cross_site,
    "office_wifi": f_office_wifi,
    "hotel_wifi": f_hotel_wifi,
    "cctv_poe_access": f_cctv_poe,
    "wired_office_access": f_wired_office,
    "core_aggregation_switch": f_core,
    "firewall_gateway": f_firewall,
    "multi_wan_gateway": f_multi_wan,
    "pon_all_optical": f_pon,
    "campus_fiber_link": f_campus_link,
    "outdoor_wireless": f_outdoor_wifi,
    "industrial_switch": f_industrial,
    "small_business_network": f_small_business,
    "unclear_need_clarify": f_unclear,
    "other_off_topic": f_other,
}
INTENT_ORDER = list(FIELD_TEMPLATES.keys())


def rule_rejects(rule_bin: pathlib.Path, text: str) -> bool:
    p = subprocess.run([str(rule_bin), "--rule-only", "--text", text], capture_output=True, text=True)
    return p.returncode != 0


def compact_output(out: dict) -> str:
    return json.dumps(out, ensure_ascii=False, separators=(",", ":"), sort_keys=False)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default="fixtures/semantic-training")
    ap.add_argument("--seed", type=int, default=SEED_DEFAULT)
    ap.add_argument("--rule-bin", default=str(ROOT / "target/debug/parse_demand_text"))
    args = ap.parse_args()
    out_dir = pathlib.Path(args.out)
    if not out_dir.is_absolute():
        out_dir = ROOT / out_dir
    out_dir.mkdir(parents=True, exist_ok=True)
    rule_bin = pathlib.Path(args.rule_bin)
    if not rule_bin.is_file():
        print(f"missing rule binary: {rule_bin}（先 cargo build -p ictwb-ingest --bin parse_demand_text）", file=sys.stderr)
        return 2

    rng = Rng(args.seed)
    rows = []
    seen = set()
    rejected_total = 0
    generated_total = 0
    for intent in INTENT_ORDER:
        gen = GENERATORS[intent]
        for fam in range(FAMILIES_PER_INTENT):
            split = "val" if fam == VAL_FAMILY else "train"
            got = 0
            attempts = 0
            while got < PER_FAMILY:
                attempts += 1
                if attempts > 900:
                    print(f"cannot fill {intent}/f{fam} (got {got})", file=sys.stderr)
                    return 1
                text, out = gen(rng, fam)
                generated_total += 1
                if text in seen:
                    continue
                if not rule_rejects(rule_bin, text):
                    continue
                rejected_total += 1
                seen.add(text)
                got += 1
                rows.append({
                    "id": f"{intent}-{split[0]}{fam}-{got:02d}",
                    "intent": intent,
                    "family": f"{intent}/f{fam}",
                    "split": split,
                    "text": text,
                    "output": out,
                    "rule_check": "refused",
                    "field_template": f"field-templates.json#{intent}",
                })

    # 固定顺序，字节可复现
    rows.sort(key=lambda r: r["id"])
    train_rows = [r for r in rows if r["split"] == "train"]
    val_rows = [r for r in rows if r["split"] == "val"]
    if len(rows) != TOTAL_ROWS or len(train_rows) != 1600 or len(val_rows) != 400:
        print(f"unexpected counts total={len(rows)} train={len(train_rows)} val={len(val_rows)}", file=sys.stderr)
        return 1
    train_fams = {r["family"] for r in train_rows}
    val_fams = {r["family"] for r in val_rows}
    overlap = sorted(train_fams & val_fams)
    if overlap:
        print(f"FAMILY_OVERLAP {overlap}", file=sys.stderr)
        return 1

    def dump_jsonl(path: pathlib.Path, items: list[dict]) -> str:
        data = "".join(json.dumps(r, ensure_ascii=False, sort_keys=True) + "\n" for r in items)
        path.write_text(data, encoding="utf-8")
        return hashlib.sha256(data.encode("utf-8")).hexdigest()

    def to_sft(r: dict) -> dict:
        return {
            "id": r["id"],
            "split": r["split"],
            "intent": r["intent"],
            "family": r["family"],
            "messages": [
                {"role": "system", "content": FIELD_PROMPT},
                {"role": "user", "content": r["text"]},
                {"role": "assistant", "content": compact_output(r["output"])},
            ],
        }

    templates = {
        "schema_version": "semantic-field-templates-v1",
        "description": "随包 Qwen3.5-0.8B 语义抽取的固定字段模板；输出统一为 {intent, fields}，字段未写明填 null。",
        "intents": FIELD_TEMPLATES,
        "enum_values": {
            "missing": MISSING_ENUM,
            "scene_hint": SCENE_HINTS,
        },
    }
    (out_dir / "field-templates.json").write_text(json.dumps(templates, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    train_sha = dump_jsonl(out_dir / "train.jsonl", train_rows)
    val_sha = dump_jsonl(out_dir / "val.jsonl", val_rows)
    train_sft_sha = dump_jsonl(out_dir / "train_sft.jsonl", [to_sft(r) for r in train_rows])
    val_sft_sha = dump_jsonl(out_dir / "val_sft.jsonl", [to_sft(r) for r in val_rows])
    per_intent = Counter(r["intent"] for r in rows)
    manifest = {
        "gen_version": GEN_VERSION,
        "seed": args.seed,
        "total_rows": len(rows),
        "train_rows": len(train_rows),
        "val_rows": len(val_rows),
        "intents": len(FIELD_TEMPLATES),
        "per_intent": PER_INTENT,
        "per_intent_counts": dict(sorted(per_intent.items())),
        "families_per_intent": FAMILIES_PER_INTENT,
        "val_family_index": VAL_FAMILY,
        "family_overlap": overlap,
        "rule_check": "parse_demand_text --rule-only（rc!=0 才收录）",
        "rule_direct_parsed_rows": 0,
        "candidates_generated": generated_total,
        "candidates_rule_refused": rejected_total,
        "train_sha256": train_sha,
        "val_sha256": val_sha,
        "train_sft_sha256": train_sft_sha,
        "val_sft_sha256": val_sft_sha,
        "note": "程序化中性模板 + 固定 seed；不含真实客户/品牌/型号/价格；所有行均经规则引擎直接解析拒答验证（规则盲区样本）。",
    }
    (out_dir / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
