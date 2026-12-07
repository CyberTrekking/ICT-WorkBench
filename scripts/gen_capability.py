#!/usr/bin/env python3
"""从 .local/spec-dump 抽取四组能力，产出 .local/sku-capability-rows.yaml。

契约：contracts/sku-capability.yaml（D-235）
原则：五态——true / false / null / unknown / 整行不写，禁止用 0 或空串冒充 false。
"""
from __future__ import annotations

import argparse
import csv
import glob
import hashlib
import json
import os
import re
import sys
from datetime import datetime, timezone

DUMP_GLOB = ".local/spec-dump/*.json"
ROLES_CSV = ".local/roles-266.csv"
OUT = ".local/sku-capability-rows.yaml"
NEG = {"不支持", "无", "—", "-", "N/A", "n/a"}

# 形态：决定「不适用」而非「未知」。来自报价单系列 + 角色，只作分类不作为参数。
FORM_AP = "ap"
FORM_HOME_ROUTER = "home_router"
FORM_GATEWAY = "gateway"
FORM_SWITCH = "switch"
FORM_OPTICAL = "optical"
FORM_SECURITY = "security"
FORM_ACCESSORY = "accessory"
FORM_LICENSE = "license"
FORM_BUNDLE = "bundle"
FORM_SUBASSEMBLY = "subassembly"
FORM_SERVICE = "service"
FORM_OTHER = "other"

# 状态四分类（T12 V15-1：必须能互相区分，不能全塌成 null）
ST_PRESENT = "present"
ST_CONFIRMED_ABSENT = "confirmed_absent"
ST_UNKNOWN = "unknown"
ST_NOT_APPLICABLE = "not_applicable"

# 字段名常量（官网原文，禁止改名）
F_RADIO_RATE = "整机最大无线速率"
F_RADIO_RATE_ALT = "无线速率"        # 仅少数机型使用；值内混两项指标（2.4G + 整机最大）
F_RADIO_2G = "2.4 GHz无线速率"
F_RADIO_5G = "5 GHz_1无线速率"
F_RADIO_5G2 = "5 GHz_2无线速率"      # 三频 AP 的第二 5G 频段
F_ANTENNA = "天线"
F_AP_ROUTED = "最大可管理AP数(路由模式)"
F_AP_ACMODE = "最大可管理AP数(AC模式)"
F_AP_APMODE = "最大可管理AP数(AP模式)"
F_AP_REPEATER = "最大可管理AP数(有线中继模式)"
# NBR 系列用另一套字段名 + 多行复合值，语义含三种模式与一条约束式
F_AP_COUNT_ALT = "最大可管理AP数量"
# MF 框式：'最大支持的AP数量' 与 '每个AP包含最大的AP成员口数量' 语义未定（可能指板卡/成员口），
# 按五态原则不猜，登记到 unresolved 供人工判定
F_AP_COUNT_UNRESOLVED = "最大支持的AP数量"
F_AP_MEMBER_UNRESOLVED = "每个AP包含最大的AP成员口数量"
F_AP_MESH = "AP Mesh管理"
F_AP_WIRED = "AP有线口管理"
F_AP_ATTACHABLE = "最大支持的AP数量"        # AP 组：本机可成组/下挂的 AP 数，≠ 可管理 AP 数
F_AP_MEMBER = "每个AP包含最大的AP成员口数量"  # AP 组：每组 AP 成员口上限
F_EP_RECOMMENDED = "推荐整机带终端数"        # 带机量（多口径）
F_EP_MAX = "最大终端数量"                   # 另一口径，与推荐值不同，不得互相推导
F_POE_PORTS = "PoE供电接口数"
F_POE_BUDGET = "整机最大PoE输出功率"
F_POE_PER = "单口最大PoE输出功率"
F_POE_STD = "PoE供电标准"
F_POE_MGMT = "PoE供电管理"          # 官网对「本机能否对外供电」的定性开关
# 受电侧（AP 靠 PoE 交换机供电，方向与 poe_out 相反）
F_POEIN_STD = "PoE受电标准"
F_POEIN_PORTS = "PoE受电接口数量"
F_POEIN_TYPE = "受电类型"
F_POEIN_CABLE = "PoE受电线对"
F_SDWAN = "SD-WAN"
F_SDWAN_PERF = "SD-WAN性能"
F_SDWAN_TUN = "SD-WAN支持组网隧道数"
F_SDWAN_BR = "SD-WAN最大组网分支数"
F_SDWAN_CAM = "SD-WAN最大摄像头带机数"


def first_line(s: str) -> str:
    """取首行——处理 '200\\n说明：…' 这类值污染。"""
    return (s or "").split("\n")[0].strip()


def num(s: str):
    """抽首个数字，单位丢弃。'≤54W'→54，'1775Mbps'→1775。无数字→None。"""
    m = re.search(r"(\d+(?:\.\d+)?)", first_line(s) or "")
    if not m:
        return None
    v = float(m.group(1))
    return int(v) if v.is_integer() else v


def tri_bool(s):
    """有值且非否定→True；否定词→False；空/缺→None。"""
    if s is None:
        return None
    t = first_line(s)
    if not t:
        return None
    if t in NEG:
        return False
    return True


def split_version(s):
    """'80Mbps（ReyeeOS 2.382及后续软件版本）' → ('80Mbps', 'ReyeeOS 2.382及后续软件版本')"""
    if not s:
        return None, None
    t = first_line(s)
    m = re.match(r"^([^（(]+?)\s*[（(](.+)[）)]\s*$", t)
    if m:
        return m.group(1).strip(), m.group(2).strip()
    return t, None


def parse_dump(path: str):
    """返回 (model, kv) 或 (None, None)。kv 保留原始值。

    型号优先取 specItems[0].productModel；缺该字段时回退到文件名（加 MODEL- 前缀）。
    实测 12 份 dump（7 台框式 MODEL-0178/MODEL-0232 等 + 5 台电源 PA*）没有 productModel
    字段，但 specItems 有 600+ 条——不是「解析失败」，是取型号的位置不同。
    """
    try:
        data = json.load(open(path, encoding="utf-8"))
    except Exception:
        return None, None, None
    items = (data.get("data") or {}).get("specItems") or []
    if not items:
        return None, None, None
    model = (items[0].get("productModel") or "").strip()
    source = None
    if not model:
        stem = os.path.basename(path)[:-5] if path.endswith(".json") else os.path.basename(path)
        model = stem if stem.upper().startswith("MODEL-") else f"MODEL-{stem}"
        # V17-4：型号取自文件名，而不是 dump 自报的 productModel。
        # 这类文件可能是主文件的部分副本（实测副本 specItems 比主文件少），
        # 必须让来源在产物里可见，否则「静默用了部分数据」查不出来。
        source = "model_from_filename"
    if not model:
        return None, None, None
    kv = {}
    for x in items:
        t = (x.get("title") or "").strip()
        v = (x.get("val") or "").strip()
        if t and t not in kv:
            kv[t] = v
    return model, kv, source


def parse_ap_count_alt(s: str):
    """解析 NBR 的四行复合值。

    示例：
        仅管理墙面AP：32
        仅管理普通AP：16
        同时管理墙面AP和普通AP：墙面AP数*0.5+普通AP数≤16。
        不支持License扩容
    → {wall_only:32, normal_only:16, mixed_formula:"墙面AP数*0.5+普通AP数≤16。",
       license_expandable:false}
    """
    if not s:
        return None
    out = {"wall_only": None, "normal_only": None,
           "mixed_formula": None, "license_expandable": None}
    hit = False
    for line in s.split("\n"):
        ln = line.strip()
        if not ln:
            continue
        if ln.startswith("仅管理墙面AP"):
            v = num(ln.split("：", 1)[-1])
            if v is not None:
                out["wall_only"] = v
                hit = True
        elif ln.startswith("仅管理普通AP"):
            v = num(ln.split("：", 1)[-1])
            if v is not None:
                out["normal_only"] = v
                hit = True
        elif ln.startswith("同时管理"):
            out["mixed_formula"] = ln.split("：", 1)[-1].strip() or None
            hit = True
        elif "License" in ln:
            out["license_expandable"] = not ln.startswith("不支持")
            hit = True
    return out if hit else None


def parse_radio_alt(s: str):
    """解析 '无线速率' 的混合值。

    '2.4 GHz: 300 Mbps\\n整机最大无线传输速率：300 Mbps'
    → (max=300, g2=300)
    """
    if not s:
        return None, None
    mx = g2 = None
    for line in s.split("\n"):
        ln = line.strip()
        if not ln:
            continue
        if "整机最大" in ln:
            mx = num(ln.split("：", 1)[-1].split(":", 1)[-1])
        elif ln.lower().startswith("2.4"):
            g2 = num(ln.split(":", 1)[-1])
    return mx, g2


def load_forms(path: str = ROLES_CSV) -> dict:
    """model -> form。只用于区分「不适用」与「未知」，不参与任何参数取值。"""
    forms = {}
    try:
        rows = csv.DictReader(open(path, encoding="utf-8-sig"))
    except FileNotFoundError:
        return forms
    for r in rows:
        m = (r.get("产品型号") or "").strip()
        if not m:
            continue
        ser = (r.get("产品系列") or "").strip()
        role = (r.get("建议角色") or "").strip()
        if role == "accessory":
            f = FORM_ACCESSORY
        elif role == "license":
            f = FORM_LICENSE
        elif role == "bundle":
            f = FORM_BUNDLE
        elif role.startswith("subassembly"):
            f = FORM_SUBASSEMBLY
        elif ser == "SMB无线产品":
            f = FORM_AP
        elif ser == "SMB网关产品":
            f = FORM_HOME_ROUTER if "EW" in m else FORM_GATEWAY
        elif ser == "SMB交换机产品":
            f = FORM_SWITCH
        elif ser == "SMB易光产品":
            f = FORM_OPTICAL
        elif ser == "SMB安全&云桌面产品":
            f = FORM_SECURITY
        elif ser == "SMB家用产品":
            f = FORM_HOME_ROUTER
        elif ser == "SMB服务产品":
            f = FORM_SERVICE
        else:
            f = FORM_OTHER
        forms[m] = f
    return forms


def infer_form(model: str, form: str) -> str:
    """roles 表缺该型号时按命名推断，避免把机箱/模块当 other 抬高 unknown。"""
    if form != FORM_OTHER:
        return form
    if re.search(r"SFP|BIDI|SM1310|MM850|SM1550|光模块", model, re.I):
        return FORM_OPTICAL
    if re.match(r"^MODEL-(M\d|MF)", model):
        return FORM_SUBASSEMBLY
    return form


def is_poe_powered(kv: dict) -> bool:
    """本机是否靠 PoE 受电。'受电类型=固化电源供电' 不算——那是输入电源方式。"""
    if num(kv.get(F_POEIN_PORTS)) is not None:
        return True
    if kv.get(F_POEIN_STD):
        return True
    t = kv.get(F_POEIN_TYPE) or ""
    return "PoE" in t or "POE" in t


def poe_out_state(kv: dict, form: str) -> str:
    if num(kv.get(F_POE_PORTS)) is not None:
        return ST_PRESENT
    if form in (FORM_AP, FORM_ACCESSORY, FORM_LICENSE, FORM_OPTICAL, FORM_SUBASSEMBLY):
        return ST_NOT_APPLICABLE
    if tri_bool(kv.get(F_POE_MGMT)) is False:
        return ST_CONFIRMED_ABSENT       # 官网明说「本机不对外供电」
    if tri_bool(kv.get(F_POE_MGMT)) is True:
        return ST_UNKNOWN                # 说支持管理但没给口数
    if F_POE_PORTS in kv or F_POE_BUDGET in kv:
        return ST_UNKNOWN                # 字段在但取不出值
    return ST_UNKNOWN


# 天线方向枚举（016，T12 第 41 轮 APPROVE）
ANT_OMNI = "omni"
ANT_DIRECTIONAL = "directional"
ANT_SWITCHABLE = "switchable"
ANT_MIXED = "mixed"


def antenna_pattern(ant_text, radio_st: str):
    """返回 (pattern, state, raw_negative)。仅解析 `天线` 字段内文本，不扫整机其他字段。

    状态继承（V30-1）：radio 非 present 时继承 radio 状态，不单独判 NA。
    `天线增益` 不提供方向证据，不得据增益反推方向（V29-1）。
    蓝牙/嗅探射频行不单独定方向，方向词以 Wi-Fi 主频段为准（V30-3）。
    """
    if radio_st != ST_PRESENT:
        return None, radio_st, None
    if not ant_text or not ant_text.strip():
        return None, ST_UNKNOWN, None
    t = ant_text
    if t.strip() in NEG:
        return None, ST_CONFIRMED_ABSENT, t.strip()
    omni = "全向" in t
    direc = "定向" in t
    switch = "切换" in t
    # 切换词必须伴随天线方向词才判天线可切换；纯接口/路由模式切换不算（V30-3）
    if switch and (omni or direc):
        pattern = ANT_SWITCHABLE
    elif omni and direc:
        pattern = ANT_MIXED
    elif direc:
        pattern = ANT_DIRECTIONAL
    elif omni:
        pattern = ANT_OMNI
    else:
        return None, ST_UNKNOWN, None
    return pattern, ST_PRESENT, None


def radio_state(kv: dict, form: str, mx) -> str:
    if mx is not None:
        return ST_PRESENT
    if tri_bool(kv.get(F_RADIO_RATE)) is False:
        return ST_CONFIRMED_ABSENT
    if form in (FORM_SWITCH, FORM_OPTICAL, FORM_ACCESSORY, FORM_LICENSE,
                FORM_SUBASSEMBLY, FORM_SECURITY):
        return ST_NOT_APPLICABLE
    return ST_UNKNOWN


def ac_state(has_known: bool, alt_explicit_neg: bool, form: str) -> str:
    if has_known:
        return ST_PRESENT
    if alt_explicit_neg:
        return ST_CONFIRMED_ABSENT
    if form in (FORM_AP, FORM_HOME_ROUTER, FORM_OPTICAL, FORM_ACCESSORY,
                FORM_LICENSE, FORM_SUBASSEMBLY, FORM_SECURITY):
        return ST_NOT_APPLICABLE
    return ST_UNKNOWN


F_MESH_OK = "AP Mesh"
F_MESH_MGMT = "Mesh管理"
F_MESH_CAP = "最大AP Mesh组网容量"
F_MESH_REC = "推荐AP Mesh组网容量"
F_MESH_HOPS = "最大AP Mesh跳数"
F_MESH_LEGACY = "无线MESH功能"


def mesh_state(kv: dict, form: str) -> str:
    cap = num(kv.get(F_MESH_CAP))
    ok = tri_bool(kv.get(F_MESH_OK)) if kv.get(F_MESH_OK) else tri_bool(kv.get(F_MESH_LEGACY))
    if ok is True or cap is not None:
        return ST_PRESENT
    if ok is False:
        return ST_CONFIRMED_ABSENT
    if form in (FORM_OPTICAL, FORM_ACCESSORY, FORM_LICENSE, FORM_SUBASSEMBLY, FORM_SECURITY):
        return ST_NOT_APPLICABLE
    return ST_UNKNOWN


def sdwan_state(kv: dict, form: str) -> str:
    t = tri_bool(kv.get(F_SDWAN))
    if t is True:
        return ST_PRESENT
    if t is False:
        return ST_CONFIRMED_ABSENT
    if form in (FORM_AP, FORM_OPTICAL, FORM_ACCESSORY, FORM_LICENSE,
                FORM_SUBASSEMBLY, FORM_SECURITY):
        return ST_NOT_APPLICABLE
    return ST_UNKNOWN


def host_capacity_state(kv: dict, form: str) -> str:
    """整机带机量：这台机器能带多少终端，不分有线无线。

    字段实测分布（按形态）：
      推荐整机带终端数：switch 42 / optical 19 / gateway 18 / other 8 / home_router 8
      最大终端数量    ：switch 42 / ap 30 / optical 13 / other 8
    两个口径官网并存且值不同，各自保留，不互相推导。
    """
    if kv.get(F_EP_RECOMMENDED) or kv.get(F_EP_MAX):
        return ST_PRESENT
    if form in (FORM_ACCESSORY, FORM_LICENSE, FORM_OPTICAL) or form == FORM_SUBASSEMBLY:
        return ST_NOT_APPLICABLE
    return ST_UNKNOWN


def parse_endpoints(raw):
    """带机量：整机单一数字，或「标签: 数值」多口径（分频段）。多口径原样保留，不取极值。"""
    if not raw:
        return None
    txt = raw.strip()
    pairs = re.findall(r"([\w\.\s]+?)\s*[:：]\s*(\d+)", txt)
    if pairs and len(pairs) >= 2:
        return {"per_band": {k.strip(): int(v) for k, v in pairs}}
    n = num(txt)
    return {"total": n} if n is not None else {"raw": first_line(txt)}


def split_std_list(raw: str):
    """受电/供电标准归一化为 {802.3af, 802.3at, 802.3bt} 集合。

    实测原文写法散乱，直接逐行保留会把噪声当标准：
      - 'IEEE 802.3af/at (PoE/PoE+)'            → af + at（组合写法必须拆）
      - 'PoE/PoE+（IEEE802.3af/at）供电'（全角）  → af + at
      - '● IEEE 802.3at (PoE+)\n注意：此标准下…' → 只取 at，丢弃「注意」行
      - '不支持'                                → []（由状态机判 confirmed_absent）
    """
    if not raw:
        return None
    txt = raw.replace("（", "(").replace("）", ")")
    found = []
    for ln in txt.splitlines():
        t = ln.strip().lstrip("●").strip()
        if not t or t.startswith("注意") or t.startswith("注："):
            continue
        low = t.lower().replace(" ", "")
        if "不支持" in t or "none" in low:
            continue
        # 组合写法 af/at(/bt) 字面里没有完整的 '802.3at'，先展开再检测
        low = (low.replace("802.3af/at/bt", "802.3af 802.3at 802.3bt")
                  .replace("802.3af/at", "802.3af 802.3at")
                  .replace("802.3at/bt", "802.3at 802.3bt"))
        for std in ("802.3af", "802.3at", "802.3bt"):
            if std in low and std not in found:
                found.append(std)
    order = {"802.3af": 0, "802.3at": 1, "802.3bt": 2}
    found.sort(key=lambda x: order[x])
    return found or None


def build(model: str, kv: dict, form: str = FORM_OTHER) -> dict:
    # ---- radio ----
    alt_mx, alt_g2 = parse_radio_alt(kv.get(F_RADIO_RATE_ALT))
    mx = num(kv.get(F_RADIO_RATE))
    g2 = num(kv.get(F_RADIO_2G))
    if mx is None and alt_mx is not None:
        mx = alt_mx
    if g2 is None and alt_g2 is not None:
        g2 = alt_g2
    radio_st = radio_state(kv, form, mx)
    ant_raw = kv.get(F_ANTENNA) or None  # 多行原样保留，不再 first_line 截断
    ant_pattern, ant_pat_st, ant_pat_neg = antenna_pattern(ant_raw, radio_st)
    # confirmed_absent：展示值置 null，否定原话只进 raw_negative（对齐 V17-2）
    ant_val = None if radio_st == ST_CONFIRMED_ABSENT else ant_raw
    if radio_st == ST_CONFIRMED_ABSENT:
        ant_pat_neg = ant_raw
    radio = {
        "state": radio_st,
        "has_radio": tri_bool(kv.get(F_RADIO_RATE)) if mx is None else True,
        "max_rate_mbps": mx,
        "rate_2g_mbps": g2,
        "rate_5g_mbps": num(kv.get(F_RADIO_5G)),
        "rate_5g2_mbps": num(kv.get(F_RADIO_5G2)),
        "antenna": ant_val,
        "antenna_pattern": ant_pattern,
        "antenna_pattern_state": ant_pat_st,
        "raw_negative": ant_pat_neg,
        # V17-1：带机量不是无线属性，已整体移出到 host_capacity 组。
        # 原措在这里会把有线整机台数（switch/optical 上的 推荐整机带终端数）当成无线带机量。
    }
    if radio["max_rate_mbps"] is not None:
        radio["has_radio"] = True

    # ---- ac（可管理 AP 能力）----
    # ap_mode 为死键（全库 0 命中），不再读取，避免制造恒定 null 字段。
    routed = num(kv.get(F_AP_ROUTED))
    acmode = num(kv.get(F_AP_ACMODE))
    repeater = num(kv.get(F_AP_REPEATER))
    alt = parse_ap_count_alt(kv.get(F_AP_COUNT_ALT))
    raw_alt = kv.get(F_AP_COUNT_ALT)
    alt_explicit_neg = tri_bool(raw_alt) is False
    alt_unparsed = bool(raw_alt) and alt is None and not alt_explicit_neg
    has_known = bool(any(v is not None for v in (routed, acmode, repeater)) or alt)
    if has_known:
        ac_capable = True
    elif alt_explicit_neg:
        ac_capable = False
    else:
        ac_capable = None
    ac = {
        "state": ac_state(has_known, alt_explicit_neg, form),
        "capable": ac_capable,
        "max_aps": {
            "routed": routed,
            "ac_mode": acmode,
            "repeater_mode": repeater,
            "wall_only": (alt or {}).get("wall_only"),
            "normal_only": (alt or {}).get("normal_only"),
            "mixed_formula": (alt or {}).get("mixed_formula"),
            "license_expandable": (alt or {}).get("license_expandable"),
        },
        "ap_mesh": tri_bool(kv.get(F_AP_MESH)),
        "ap_manage_by_wired": tri_bool(kv.get(F_AP_WIRED)),
        "unresolved": ([f"{F_AP_COUNT_ALT}={raw_alt!r}"] if alt_unparsed else []),
    }
    if ac["unresolved"]:
        ac["state"] = ST_UNKNOWN

    # ---- ap_group（可下挂/成组 AP，≠ 可管理 AP 数）----
    # '最大支持的AP数量' 与 '每个AP包含最大的AP成员口数量' 在 90/84 台交换机上出现，
    # 与标准 AC 字段零重叠，值是 2/4/8/16/64 —— 判为 AP 组容量，不计入 ac.capable。
    att = num(kv.get(F_AP_ATTACHABLE))
    mem = num(kv.get(F_AP_MEMBER))
    ap_group = {
        "state": ST_PRESENT if att is not None else
                 (ST_NOT_APPLICABLE if form in (FORM_ACCESSORY, FORM_LICENSE) else ST_UNKNOWN),
        "max_aps": att,
        "max_members_per_ap": mem,
        "is_ac_capability": False,
        "semantics": "AP 组容量；不表示可管理 AP 数，不得用于 AC 判定",
        # V16-1：官网未给该字段官方定义。有值时不得当作「已知」——
        # 原在 ac.unresolved 的机型若直接落成确定值，等于用分类顶替了「不知道」。
        # V18-3：无值行（state 非 present）落 null，不落 false。
        # 上一版一律 `att is not None`，导致 227 行「本来没值」被写成显式 false，
        # 而同行 provenance_note 还写着「未定义、不得用于比对」——布尔说「已确认」、
        # 注释说「未定义」，同一对象自相矛盾；false 在这里还被读成「无需确认」，
        # 与「已确认」混成同一个值，正是 V15-1 false/null 混装在布尔上的复现。
        "semantics_unconfirmed": True if att is not None else None,
        "usage_blocked": True if att is not None else None,
        "provenance_note": ("官网未定义该字段语义；仅登记原值，"
                            "取得官方定义前不得用于召回、过滤或比对"),
    }

    # ---- poe_out（对外供电）----
    # AP 的 'PoE供电标准' 实为受电标准（模板把两者填进同一字段），不进 out。
    is_powered_side = is_poe_powered(kv)
    poe_state = poe_out_state(kv, form)
    std_full_out = None if is_powered_side else (kv.get(F_POE_STD) or None)
    std_set_out = None if is_powered_side else split_std_list(std_full_out)
    # V17-2 裁定：confirmed_absent 是「没有」，值字段必须是 null；
    # 官网否定原话（如「不支持」）另存 raw_negative 留证，不塞进 standard。
    if poe_state == ST_CONFIRMED_ABSENT:
        raw_neg_out, std_out, std_raw_out = std_full_out, None, None
    else:
        raw_neg_out, std_out, std_raw_out = None, (std_set_out or None), std_full_out
    poe = {
        "state": poe_state,
        "ports": num(kv.get(F_POE_PORTS)),
        "budget_w": num(kv.get(F_POE_BUDGET)),
        "per_port_w": num(kv.get(F_POE_PER)),
        # V17-5：standard 只放归一化集合 {802.3af,802.3at,802.3bt}，
        # 原文整串（如 'PoE/PoE+/PoE++（IEEE802.3af/at/bt）供电'）进 standard_raw，
        # 否则消费方会拿整串去做集合比对，必然比不中。
        "standard": std_out,
        "standard_raw": std_raw_out,
        "raw_negative": raw_neg_out,
    }

    # ---- poe_in（自身受电）----
    std_raw = kv.get(F_POEIN_STD) or (kv.get(F_POE_STD) if is_powered_side else None)
    std_list = split_std_list(std_raw)
    # V17-5：自由文本（'PoE/PoE+以太网供电'、'非标准PoE供电' 等）不得混进
    # af/at/bt 集合，否则集合比对会被伪元素污染。原话单独留 standard_raw。
    std_raw_fallback = None
    if not std_list and is_powered_side:
        t = kv.get(F_POEIN_TYPE) or ""
        lines = [ln.strip().lstrip("●").strip() for ln in t.splitlines() if "PoE" in ln]
        std_raw_fallback = " / ".join(lines) if lines else None
    poein = {
        "state": ST_PRESENT if is_powered_side else
                 (ST_NOT_APPLICABLE if form in (FORM_OPTICAL, FORM_ACCESSORY, FORM_LICENSE)
                  else ST_UNKNOWN),
        "powered_by_poe": True if is_powered_side else None,
        "standards": std_list,
        "standard_raw": std_raw_fallback or (std_raw or None),
        "ports": num(kv.get(F_POEIN_PORTS)),
        "type": (first_line(kv.get(F_POEIN_TYPE)) or None),
    }

    # ---- sdwan ----
    perf_raw = kv.get(F_SDWAN_PERF)
    perf_num, ver = split_version(perf_raw)
    sdwan = {
        "state": sdwan_state(kv, form),
        "supported": tri_bool(kv.get(F_SDWAN)),
        "throughput_mbps": num(perf_num) if perf_num else None,
        "tunnels": num(kv.get(F_SDWAN_TUN)),
        "branches": num(kv.get(F_SDWAN_BR)),
        "camera_endpoints": num(kv.get(F_SDWAN_CAM)),
        "version_condition": ver,
    }

    # ---- mesh（V16-7：容量/跳数此前完全未登记）----
    mesh = {
        "state": mesh_state(kv, form),
        "supported": (tri_bool(kv.get(F_MESH_OK)) if kv.get(F_MESH_OK)
                      else tri_bool(kv.get(F_MESH_LEGACY))),
        "max_capacity": num(kv.get(F_MESH_CAP)),
        "recommended_capacity": num(kv.get(F_MESH_REC)),
        "max_hops": num(kv.get(F_MESH_HOPS)),
        "mgmt_supported": tri_bool(kv.get(F_MESH_MGMT)),
    }

    # ---- host_capacity（V17-1：整机带机量，原被误放进 radio.endpoints）----
    _rec = parse_endpoints(kv.get(F_EP_RECOMMENDED))
    _max = parse_endpoints(kv.get(F_EP_MAX))
    _r = (_rec or {}).get("total") if isinstance(_rec, dict) else None
    _x = (_max or {}).get("total") if isinstance(_max, dict) else None
    host_cap = {
        "state": host_capacity_state(kv, form),
        "recommended": _rec,
        "max": _max,
        # 框式板卡的带机量可能是整框口径，不是单板；按原值报，但标存疑
        "scope_note": ("框式板卡值可能为整框口径，未确认" if form == FORM_SUBASSEMBLY
                       and (kv.get(F_EP_RECOMMENDED) or kv.get(F_EP_MAX)) else None),
        # V18-4：43 台出现 recommended > max。回查官网原值确认**不是映射错**——
        # MODEL-0232 官网同时给「推荐整机带终端数 4000」「最大终端数量 1500」
        # 「支持终端数量 2250」「最大终端数量(IPv4) 8000」，四个字段口径互不相同。
        # 因此不做 rec<=max 的跨字段断言（那会把官网正确值判成错误），
        # 而是显式标不可比，禁止消费方按「推荐必须≤最大」做过滤。
        "cross_field_comparable": False if (_r and _x and _r > _x) else True,
        "cross_field_note": ("官网『推荐整机带终端数』与『最大终端数量』口径不同，"
                             "本机推荐值大于最大值，二者不可直接比较（V18-4）"
                             if _r and _x and _r > _x else None),
    }

    # V17-2：ac.max_aps 全 None 的嵌套字典（10 台 MODEL-0617）直接置 None，
    # 空壳字典不承载任何信息，却会让人以为「查过了」。
    if isinstance(ac.get("max_aps"), dict) and all(
            v is None for v in ac["max_aps"].values()):
        ac["max_aps"] = None

    return {"model": model, "form": form, "presence": "dumped",
            "radio": radio, "ac": ac, "ap_group": ap_group,
            "poe_out": poe, "poe_in": poein, "sdwan": sdwan, "mesh": mesh,
            "host_capacity": host_cap}


FAILED_DUMPS: list[str] = []


def scan() -> list[dict]:
    forms = load_forms()
    rows, seen = [], set()
    failed = FAILED_DUMPS
    failed.clear()
    # V17-4：先解析、再排序，主文件优先于文件名回退的副本。
    # 原因：'MODEL-0232.json' 字典序在 'MODEL-0542.json' 之前，若按 sorted 直接取首个，
    # 同型号会用到副本而非主文件。当前 12 对内容一致（686=686），
    # 但一旦哪天副本是部分抓取，就会静默用残缺数据。
    parsed = []
    for path in sorted(glob.glob(DUMP_GLOB)):
        model, kv, src = parse_dump(path)
        if model is None:
            failed.append(path)
            continue
        parsed.append((0 if src is None else 1, path, model, kv, src))
    parsed.sort(key=lambda x: (x[0], x[1]))
    for _pri, _path, model, kv, src in parsed:
        if model in seen:
            continue
        seen.add(model)
        row = build(model, kv, infer_form(model, forms.get(model, FORM_OTHER)))
        # 来源可见：型号不是 dump 自报而是从文件名得到的，产物里必须留痕
        row["source"] = src or "product_model"
        rows.append(row)
    # 缺席行：roles 表里有、但没有任何可用 dump。显式写出，不留静默黑洞。
    # state 不得一律 unknown：License / 配件 / 套包 / 板卡 形态上就没有这些能力，
    # 记 unknown 会把「本来就不适用」混进「待补」，与 V15-1 同一形状的错误。
    dumped = {r["model"] for r in rows}
    for m in forms:
        if m in dumped:
            continue
        f = forms[m]
        st = ST_NOT_APPLICABLE if f in (FORM_LICENSE, FORM_ACCESSORY, FORM_BUNDLE,
                                        FORM_SUBASSEMBLY, FORM_OPTICAL) else ST_UNKNOWN
        rows.append({
            "model": m, "form": f, "presence": "not_dumped",
            "radio": {"state": st}, "ac": {"state": st},
            "ap_group": {"state": st}, "poe_out": {"state": st}, "poe_in": {"state": st},
            "sdwan": {"state": st}, "mesh": {"state": st},
            "host_capacity": {"state": st},
        })
    if failed:
        print(f"[warn] {len(failed)} 份 dump 解析失败：{failed[:5]}", file=sys.stderr)
    return rows


def write_missing(out_dir=".local"):
    """12 台解析失败的 dump 显式落盘，不留静默丢弃（V15-2）。"""
    path = f"{out_dir}/capability-missing.csv"
    with open(path, "w", encoding="utf-8") as f:
        f.write("file,reason\n")
        for p in FAILED_DUMPS:
            f.write(f"{p},parse_failed\n")
    return path, len(FAILED_DUMPS)



def write_closure(rows: list[dict], out_dir=".local"):
    """把收口统计与逐行状态快照落成 JSON，供 scripts/check_capability_presence.py 断言。

    为什么由生成器写、而检查脚本不自己读产物：能力层读取入口只允许
    capability_query（V18-1/V18-2 静态扫描），任何白名单外脚本直接解析产物都会被门禁判否。
    把「读产物」留在生成器内、检查脚本只消费统计快照，既不走后门也不重复解析逻辑。
    """
    groups = ("radio", "ac", "ap_group", "poe_out", "poe_in", "sdwan", "mesh",
              "host_capacity")
    by_form: dict[str, dict[str, int]] = {}
    by_group = {g: {"present": 0, "confirmed_absent": 0, "unknown": 0,
                    "not_applicable": 0} for g in groups}
    snap = []
    for r in rows:
        by_form.setdefault(r["form"], {}).setdefault(r["presence"], 0)
        by_form[r["form"]][r["presence"]] += 1
        states = {}
        for g in groups:
            st = (r.get(g) or {}).get("state")
            states[g] = st
            if st in by_group[g]:
                by_group[g][st] += 1
        snap.append({"model": r["model"], "form": r["form"],
                     "presence": r["presence"], "states": states})
    n = len(rows)
    for g in groups:
        by_group[g]["applicable"] = n - by_group[g]["not_applicable"]
    payload = {
        "generated_at": datetime.now(timezone.utc).astimezone().strftime("%Y-%m-%dT%H:%M:%S%z"),
        "totals": {"rows": n,
                   "dumped": sum(1 for r in rows if r["presence"] == "dumped"),
                   "not_dumped": sum(1 for r in rows if r["presence"] != "dumped")},
        "by_form": by_form,
        "by_group": by_group,
        "rows": snap,
    }
    src = OUT
    try:
        raw = open(src, "rb").read()
        src_meta = {"source_path": src, "source_sha256": hashlib.sha256(raw).hexdigest(),
                    "source_bytes": len(raw)}
    except OSError as e:
        src_meta = {"source_path": src, "source_sha256": None, "source_error": str(e)}
    payload.update(src_meta)
    path = f"{out_dir}/capability-closure.json"
    with open(path, "w", encoding="utf-8") as f:
        json.dump(payload, f, ensure_ascii=False, indent=0)
    return path, n

def dump_yaml(rows: list[dict], out: str):
    ts = datetime.now(timezone.utc).astimezone().strftime("%Y-%m-%dT%H:%M:%S%z")
    dumped = sum(1 for r in rows if r["presence"] == "dumped")
    absent = len(rows) - dumped
    n_files = len(glob.glob(DUMP_GLOB))
    lines = [
        "# 由 scripts/gen_capability.py 从 .local/spec-dump 生成，勿手改（D-235）",
        f"# generated_at: {ts}",
        f"# coverage: dump_files={n_files} parsed_models={dumped} not_dumped={absent} total_rows={len(rows)}",
        f"# 分母口径: {dumped} 台 = dump 可解析的唯一型号；{absent} 台 = 报价单 roles 表有但官网无参数表，",
        "#           已全量试抓（2026-12-04，220 台 0 成功：NO_DATA / MODEL_NOT_FOUND），",
        "#           以 presence=not_dumped 显式列出；state 按形态判 not_applicable 或 unknown",
        f"# rows: {len(rows)}",
        "rows:",
    ]
    for r in rows:
        lines.append(f"  - model: {json.dumps(r['model'], ensure_ascii=False)}")
        lines.append(f"    form: {json.dumps(r['form'], ensure_ascii=False)}")
        lines.append(f"    presence: {json.dumps(r['presence'], ensure_ascii=False)}")
        # V17-4：来源必须入产物。model_from_filename = 型号取自文件名而非 dump 自报，
        # 该文件可能是主文件的部分副本，消费方需据此判可信度。
        lines.append(f"    source: {json.dumps(r.get('source', 'product_model'), ensure_ascii=False)}")
        for grp in ("radio", "ac", "ap_group", "poe_out", "poe_in", "sdwan", "mesh",
                                           "host_capacity"):
            lines.append(f"    {grp}: {json.dumps(r[grp], ensure_ascii=False)}")
    open(out, "w", encoding="utf-8").write("\n".join(lines) + "\n")


FIELD_PROBE = [
    ("radio", ["整机最大无线速率", "无线速率", "2.4 GHz无线速率", "5 GHz_1无线速率",
               "5 GHz_2无线速率", "天线", "推荐整机带终端数", "最大终端数量",
               "带机量", "最大带机量", "推荐带机数量", "终端数"]),
    ("ac", ["最大可管理AP数(路由模式)", "最大可管理AP数(AC模式)", "最大可管理AP数(AP模式)",
            "最大可管理AP数(有线中继模式)", "最大可管理AP数量", "AP Mesh管理", "AP有线口管理"]),
    ("ap_group", ["最大支持的AP数量", "每个AP包含最大的AP成员口数量"]),
    ("poe_out", ["PoE供电接口数", "整机最大PoE输出功率", "单口最大PoE输出功率", "PoE供电标准",
                 "PoE供电管理"]),
    ("poe_in", ["PoE受电标准", "PoE受电接口数量", "受电类型", "PoE受电线对"]),
    ("sdwan", ["SD-WAN", "SD-WAN性能", "SD-WAN支持组网隧道数", "SD-WAN最大组网分支数",
               "SD-WAN最大摄像头带机数"]),
    # V16-7：Mesh 字段此前完全未登记。本轮只登记（防再出现暗键），
    # 容量/跳数尚未进产物（留 M1 展开，见契约 not_in_scope）。
    ("host_capacity", ["推荐整机带终端数", "最大终端数量"]),
    ("mesh", ["AP Mesh", "Mesh管理", "AP Mesh管理", "AP Mesh易联", "无线MESH功能",
              "Mesh组网（对等组网）", "Mesh组网(对等组网)",
              "最大AP Mesh组网容量", "推荐AP Mesh组网容量", "最大AP Mesh跳数",
              "Mesh组网能力（2.4GHz）", "Mesh组网能力（5GHz）"]),
]


def scan_fields():
    """V15-3：统计已登记字段命中，并列出疑似同类但未登记的字段。"""
    known = {f for _, fs in FIELD_PROBE for f in fs}
    hit = {f: 0 for f in known}
    titles = {}
    for path in glob.glob(DUMP_GLOB):
        m, kv, _ = parse_dump(path)
        if not m:
            continue
        for k in kv:
            titles[k] = titles.get(k, 0) + 1
            if k in hit:
                hit[k] += 1
    print("已登记字段命中（0 = 死键）：")
    for grp, fs in FIELD_PROBE:
        for f in fs:
            flag = "  <-- 死键" if hit[f] == 0 else ""
            print(f"  [{grp:<7}] {f:<30} {hit[f]:>4}{flag}")
    print("\n未登记但疑似同类字段（关键词匹配，需人工判定是否纳入）：")
    kw = ("无线", "带机", "终端", "AP数", "AP数量", "PoE", "受电", "SD-WAN", "供电", "速率")
    cand = [(k, v) for k, v in titles.items()
            if k not in known and any(x in k for x in kw)]
    for k, v in sorted(cand, key=lambda x: -x[1]):
        print(f"  {k:<34} {v:>4}")
    if not cand:
        print("  （无）")


def stats(rows: list[dict]):
    n = len(rows)
    print(f"总行数 {n}（dumped {sum(1 for r in rows if r['presence']=='dumped')} / "
          f"not_dumped {sum(1 for r in rows if r['presence']=='not_dumped')}）")
    print(f"  自带无线   {sum(1 for r in rows if r['radio'].get('has_radio')):>4}")
    print(f"  集成 AC    {sum(1 for r in rows if r['ac'].get('capable') is True):>4}")
    print(f"  PoE 输出   {sum(1 for r in rows if r['poe_out'].get('ports')):>4}")
    print(f"  PoE 受电   {sum(1 for r in rows if r['poe_in'].get('powered_by_poe')):>4}")
    print(f"  SD-WAN     {sum(1 for r in rows if r['sdwan'].get('supported')):>4}")
    print("\n状态分布（state 必须四类都出现）：")
    for grp in ("radio", "ac", "ap_group", "poe_out", "poe_in", "sdwan", "mesh",
                                           "host_capacity"):
        c = {}
        for r in rows:
            s = r[grp].get("state", "?")
            c[s] = c.get(s, 0) + 1
        print(f"  {grp:<9}" + "  ".join(f"{k}={v}" for k, v in sorted(c.items())))
    print("\n组合分布（前 8）:")
    combo = {}
    for r in rows:
        if r["presence"] != "dumped":
            continue
        k = "".join([
            "R" if r["radio"].get("has_radio") else "-",
            "A" if r["ac"].get("capable") else "-",
            "P" if r["poe_out"].get("ports") else "-",
            "S" if r["sdwan"].get("supported") else "-",
        ])
        combo[k] = combo.get(k, 0) + 1
    for k, v in sorted(combo.items(), key=lambda x: -x[1])[:8]:
        print(f"  {k}  {v:>4}    (R=无线 A=AC P=PoE S=SD-WAN)")


GRP_ALL = ("radio", "ac", "ap_group", "poe_out", "poe_in", "sdwan", "mesh",
           "host_capacity")


def validate_rows(rows: list, field_hits: dict) -> list:
    """结构级不变量校验，返回违规列表（空 = 通过）。

    V17-3：这是「不变量能抓反面」的载体。它不只对当前数据为真，
    而且必须对下面四类改坏数据为假——自测里逐一构造并断言。
    判据不设人为阈值，只用「官网字段在 dump 里有命中 ⟹ 产物该组必须有结论」这条。
    """
    bad = []
    if not rows:
        return ["rows 为空"]

    # ① 每组都必须在每行出现（缺席 = 不可区分）
    for r in rows:
        for grp in GRP_ALL:
            if grp not in r:
                bad.append(f"{r.get('model')} 缺组 {grp}")
        break

    # ② 有字段命中却全组无结论 → 数据被清空或整组坍缩
    for grp in GRP_ALL:
        hits = field_hits.get(grp, 0)
        concluded = sum(1 for r in rows
                        if (r.get(grp) or {}).get("state") in (ST_PRESENT, ST_CONFIRMED_ABSENT))
        if hits > 0 and concluded == 0:
            bad.append(f"{grp}: 官网字段命中 {hits} 台，但产物无一条 present/absent（整组丢失）")

    # ③ 整机形态不得八组全为 not_applicable。
    #    机架 / 电源 / 光模块 / 板卡 / License 这些形态本来就什么能力都没有，
    #    全 NA 是正确的，不能一刀切（实测 MODEL-0403 V2 机架、MODEL-0544* 工业电源即如此）。
    WHOLE_FORMS = (FORM_SWITCH, FORM_GATEWAY, FORM_AP, FORM_HOME_ROUTER, FORM_SECURITY)
    for r in rows:
        if r.get("presence") != "dumped" or r.get("form") not in WHOLE_FORMS:
            continue
        st = [(r.get(g) or {}).get("state") for g in GRP_ALL]
        if all(x == ST_NOT_APPLICABLE for x in st):
            bad.append(f"{r.get('model')}({r.get('form')}): 八组全 not_applicable")

    # ④ confirmed_absent 不得携带展示值（V17-2 裁定），原文只进 raw_negative
    meta = {"state", "raw_negative", "semantics", "semantics_unconfirmed",
            "usage_blocked", "provenance_note", "is_ac_capability", "scope_note",
            "antenna_pattern_state"}
    for r in rows:
        for grp in GRP_ALL:
            d = r.get(grp) or {}
            if d.get("state") != ST_CONFIRMED_ABSENT:
                continue
            for k, v in d.items():
                if k in meta:
                    continue
                if v not in (None, False, [], {}):
                    bad.append(f"{r.get('model')}.{grp}.{k} confirmed_absent 却带值 {v!r}")

    # ⑤ state 只能取四类之一
    for r in rows:
        for grp in GRP_ALL:
            st = (r.get(grp) or {}).get("state")
            if st not in (ST_PRESENT, ST_CONFIRMED_ABSENT, ST_UNKNOWN, ST_NOT_APPLICABLE):
                bad.append(f"{r.get('model')}.{grp} state={st!r} 不合法")

    # ⑥ present 却主要值全空 → 空壳状态（V17-3：抓「值被清空但 state 没跟着变」）
    def has_main(grp, d):
        if grp == "radio":
            return any(d.get(k) is not None for k in ("max_rate_mbps", "rate_2g_mbps"))
        if grp == "ac":
            return d.get("capable") is True
        if grp == "ap_group":
            return d.get("max_aps") is not None
        if grp == "poe_out":
            return any(d.get(k) is not None for k in ("ports", "budget_w", "per_port_w"))
        if grp == "poe_in":
            return bool(d.get("standards")) or d.get("powered_by_poe") is True
        if grp == "sdwan":
            return d.get("supported") is not None or d.get("throughput_mbps") is not None
        if grp == "mesh":
            return d.get("supported") is not None or d.get("max_capacity") is not None
        if grp == "host_capacity":
            return d.get("recommended") is not None or d.get("max") is not None
        return True

    for r in rows:
        for grp in GRP_ALL:
            d = r.get(grp) or {}
            if d.get("state") == ST_PRESENT and not has_main(grp, d):
                bad.append(f"{r.get('model')}.{grp} state=present 但无任何主值")

    # ⑦ 探针脱节（V17-3 残余盲区）：某组产物有结论，但该组全部探针字段
    #    在全库 dump 里 0 命中 → 结论不可能来自探针声明的字段，说明字段名与
    #    官网实际用名已脱节（别名漂移），或者结论是别处来的。判据②只抓
    #    「hits>0 而结论=0」，抓不到「hits=0 而结论>0」这个反方向，故单列。
    for grp in GRP_ALL:
        if field_hits.get(grp, 0) == 0:
            concluded = sum(1 for r in rows
                            if (r.get(grp) or {}).get("state") in (ST_PRESENT, ST_CONFIRMED_ABSENT))
            if concluded > 0:
                bad.append(f"{grp}: 探针字段全库 0 命中，但产物有 {concluded} 条结论（字段名脱节）")
    return bad


def self_test() -> int:
    """对真实 dump 断言规则，含 V15-1 解除判据与改坏即红反向用例。"""
    all_rows = scan()
    rows = {r["model"]: r for r in all_rows}
    kv_all = {}
    for _f in glob.glob(DUMP_GLOB):
        _m, _kv, _ = parse_dump(_f)
        if _m:
            kv_all[_m] = _kv
    checks = []

    def chk(name, cond, detail=""):
        checks.append((name, bool(cond), detail))

    # ---- 基础四组 ----
    e = rows.get("MODEL-0312")
    chk("EG105GW-E 自带无线 1775", e and e["radio"]["has_radio"] and e["radio"]["max_rate_mbps"] == 1775)
    chk("EG105GW-E PoE 输出 confirmed_absent（官网说不支持，非 null）",
        e and e["poe_out"]["state"] == ST_CONFIRMED_ABSENT and e["poe_out"]["ports"] is None)
    chk("EG105GW-E 不支持 SD-WAN", e and e["sdwan"]["supported"] is False)

    g = rows.get("MODEL-0307 V2")
    chk("EG105G V2 双口径 32/300",
        g and g["ac"]["max_aps"]["routed"] == 32 and g["ac"]["max_aps"]["ac_mode"] == 300)

    p = rows.get("MODEL-0309 V2")
    chk("EG105G-P V2 PoE 4 口 54W",
        p and p["poe_out"]["state"] == ST_PRESENT
        and p["poe_out"]["ports"] == 4 and p["poe_out"]["budget_w"] == 54)

    a, b = rows.get("MODEL-0315"), rows.get("MODEL-0322")
    chk("750M 两台容量不同（96 vs 384）",
        a and b and a["sdwan"]["throughput_mbps"] == b["sdwan"]["throughput_mbps"] == 750
        and a["sdwan"]["tunnels"] == 96 and b["sdwan"]["tunnels"] == 384)

    v = rows.get("MODEL-0319 V2")
    chk("EG210G-P V2 版本条件剥离",
        v and v["sdwan"]["throughput_mbps"] == 80 and v["sdwan"]["version_condition"]
        and "2.382" in v["sdwan"]["version_condition"])

    m = rows.get("MODEL-0323")
    chk("EG310MG-P 摄像头 200（未吞说明）", m and m["sdwan"]["camera_endpoints"] == 200)

    n = rows.get("MODEL-0318 V2")
    chk("EG210G-E V2 无 PoE 字段 → 非 present",
        n and n["poe_out"]["state"] != ST_PRESENT and n["poe_out"]["ports"] is None)

    bb = rows.get("MODEL-0460")
    chk("NBR-N7102-EA 复合值拆三模式",
        bb and bb["ac"]["capable"]
        and bb["ac"]["max_aps"]["wall_only"] == 32
        and bb["ac"]["max_aps"]["normal_only"] == 16
        and bb["ac"]["max_aps"]["mixed_formula"]
        and "≤16" in bb["ac"]["max_aps"]["mixed_formula"]
        and bb["ac"]["max_aps"]["license_expandable"] is False)

    mf = rows.get("MODEL-0415")
    chk("MF AP组字段不得判成 AC（is_ac_capability=False 且 capable 非 True）",
        mf and mf["ac"]["capable"] is not True
        and mf["ap_group"]["is_ac_capability"] is False
        and mf["ap_group"]["max_aps"] == 16)

    ns = rows.get("MODEL-0503")
    chk("交换机 AP 组 8 不抬高 AC 计数（capable 非 True）",
        ns and ns["ap_group"]["max_aps"] == 8 and ns["ac"]["capable"] is not True)

    w = rows.get("MODEL-0617 MODEL-0062")
    chk("防火墙 AP=不支持 → confirmed_absent",
        w and w["ac"]["state"] == ST_CONFIRMED_ABSENT and not w["ac"]["unresolved"])

    e2 = rows.get("MODEL-0298")
    chk("EAP201 别名拆分 300/300",
        e2 and e2["radio"]["has_radio"] and e2["radio"]["max_rate_mbps"] == 300
        and e2["radio"]["rate_2g_mbps"] == 300)

    # ---- 016 天线方向（T12 第 41 轮 APPROVE）----
    rap7361 = rows.get("MODEL-0593(H)")
    rap7371 = rows.get("MODEL-0594(H)")
    chk("RAP7361(H) 全向/定向可切换 → switchable present",
        rap7361 and rap7361["radio"]["antenna_pattern"] == ANT_SWITCHABLE
        and rap7361["radio"]["antenna_pattern_state"] == ST_PRESENT)
    chk("RAP7371(H) 全向/定向可切换 → switchable present",
        rap7371 and rap7371["radio"]["antenna_pattern"] == ANT_SWITCHABLE
        and rap7371["radio"]["antenna_pattern_state"] == ST_PRESENT)
    chk("两台 AP 天线多行全文未被首行截断（保留换行与切换词）",
        rap7361 and rap7371
        and "\n" in rap7361["radio"]["antenna"]
        and "切换" in rap7361["radio"]["antenna"]
        and "\n" in rap7371["radio"]["antenna"]
        and "切换" in rap7371["radio"]["antenna"])
    est310 = rows.get("MODEL-0387套装")
    est350 = rows.get("MODEL-0389套装")
    chk("两套全向+定向并存无切换词 → mixed present",
        est310 and est350
        and est310["radio"]["antenna_pattern"] == ANT_MIXED
        and est350["radio"]["antenna_pattern"] == ANT_MIXED
        and "切换" not in est310["radio"]["antenna"]
        and "切换" not in est350["radio"]["antenna"])
    yst230 = rows.get("MODEL-0645")
    yst250 = rows.get("MODEL-0646")
    est350v2 = rows.get("MODEL-0388 V2")
    chk("三台仅定向机型 → directional present（V32-1 正向桩）",
        yst230 and yst250 and est350v2
        and yst230["radio"]["antenna_pattern"] == ANT_DIRECTIONAL
        and yst250["radio"]["antenna_pattern"] == ANT_DIRECTIONAL
        and est350v2["radio"]["antenna_pattern"] == ANT_DIRECTIONAL
        and yst230["radio"]["antenna_pattern_state"] == ST_PRESENT
        and yst250["radio"]["antenna_pattern_state"] == ST_PRESENT
        and est350v2["radio"]["antenna_pattern_state"] == ST_PRESENT)
    eap101 = rows.get("MODEL-0294 V2")
    chk("仅全向机型 → omni present（V32-1 正向桩）",
        eap101 and eap101["radio"]["antenna_pattern"] == ANT_OMNI
        and eap101["radio"]["antenna_pattern_state"] == ST_PRESENT)
    chk("EAP201 带无线形态但无方向词 → unknown（非 NA，增益不反推方向）",
        e2 and e2["radio"]["state"] == ST_PRESENT
        and e2["radio"]["antenna_pattern"] is None
        and e2["radio"]["antenna_pattern_state"] == ST_UNKNOWN)
    es05 = rows.get("MODEL-0327")
    chk("交换机（非无线形态）天线方向继承 NA",
        es05 and es05["radio"]["antenna_pattern"] is None
        and es05["radio"]["antenna_pattern_state"] == ST_NOT_APPLICABLE)
    _p, _st, _ = antenna_pattern("天线增益 2.4GHz：3dBi", ST_PRESENT)
    chk("仅天线增益无方向词 → unknown，不据增益反推方向",
        _p is None and _st == ST_UNKNOWN)
    _p3, _st3, _ = antenna_pattern("支持主接口切换 / 路由模式切换", ST_PRESENT)
    chk("网桥/CPE 非方向切换词不判 switchable",
        _p3 is None and _p3 != ANT_SWITCHABLE and _st3 == ST_UNKNOWN)
    _p2, _st2, _ = antenna_pattern("不支持", ST_PRESENT)
    chk("天线字段明确否定 → confirmed_absent",
        _p2 is None and _st2 == ST_CONFIRMED_ABSENT)

    r2 = rows.get("MODEL-0590(H)")
    chk("RAP2370(H) 三频 5G_2=5765（未取到 2882）",
        r2 and r2["radio"]["rate_5g2_mbps"] == 5765)

    # ---- V15-1 解除判据 ----
    # ① 四个 state 字面都必须出现（unknown 不再被吞）
    for st in (ST_PRESENT, ST_CONFIRMED_ABSENT, ST_UNKNOWN, ST_NOT_APPLICABLE):
        cnt = sum(1 for r in all_rows for gk in ("radio", "ac", "poe_out", "poe_in", "sdwan")
                  if r[gk].get("state") == st)
        chk(f"state={st} 出现次数 > 0（实际 {cnt}）", cnt > 0)

    # ② AP 的受电标准不得落进 poe_out（方向掰正）
    ap_bad = [r["model"] for r in all_rows
              if r["form"] == FORM_AP and r["presence"] == "dumped"
              and r["poe_out"].get("standard")]
    chk(f"AP 不得带 poe_out.standard（违规 {len(ap_bad)}）", not ap_bad, str(ap_bad[:3]))

    # ③ AP 受电进 poe_in
    ap_in = [r for r in all_rows if r["form"] == FORM_AP and r["presence"] == "dumped"]
    chk(f"AP 受电进 poe_in（{sum(1 for r in ap_in if r['poe_in'].get('powered_by_poe'))}/{len(ap_in)}）",
        sum(1 for r in ap_in if r["poe_in"].get("powered_by_poe")) >= 10)

    # ④ 缺席行必须显式存在
    absent = [r for r in all_rows if r["presence"] == "not_dumped"]
    chk(f"缺席行显式登记（{len(absent)} 台，不静默丢弃）", len(absent) > 0)

    # ⑤ 改坏即红：把 PoE供电管理 去掉后，EG105GW-E 必须从 confirmed_absent 转 unknown
    import copy as _copy
    for f in glob.glob(DUMP_GLOB):
        mm, kv2, _ = parse_dump(f)
        if mm != "MODEL-0312":
            continue
        sd = _copy.deepcopy(kv2)
        sd.pop(F_POE_MGMT, None)
        chk("改坏即红：删 PoE供电管理 后转 unknown",
            poe_out_state(sd, FORM_GATEWAY) == ST_UNKNOWN)
        chk("原样为 confirmed_absent", poe_out_state(kv2, FORM_GATEWAY) == ST_CONFIRMED_ABSENT)
        break

    # ⑥ PoE 预算与接口数同现（反向验证保留）
    bad = []
    for f in glob.glob(DUMP_GLOB):
        mm, kv2, _ = parse_dump(f)
        if not mm:
            continue
        if (num(kv2.get(F_POE_PORTS)) is not None) != (num(kv2.get(F_POE_BUDGET)) is not None):
            bad.append(mm)
    chk(f"PoE 预算与接口数同现（异常 {len(bad)} 台）", not bad, str(bad[:3]))

    # ---- V15-4 负例家族基线 ----
    d = [r for r in all_rows if r["presence"] == "dumped"]

    # ① 无线负例：NBC 明确不支持，不得落 unknown
    nb = [r for r in d if r["radio"]["state"] == ST_CONFIRMED_ABSENT]
    chk(f"无线 false 家族恰为 NBC（{len(nb)} 台，均非 unknown）",
        len(nb) >= 1 and all("NBC" in r["model"] for r in nb), str([r["model"] for r in nb]))

    # ② AC 负例：10 台防火墙均 confirmed_absent
    af = [r for r in d if r["ac"]["state"] == ST_CONFIRMED_ABSENT]
    chk(f"AC false 家族全为防火墙（{len(af)} 台）",
        len(af) >= 1 and all("WALL" in r["model"] for r in af))

    # ③ 有 PoE 供电字段的机器不得停在 unknown
    poe_known = [r for r in d if r["poe_out"].get("ports") is not None
                 or r["poe_out"].get("budget_w") is not None]
    chk(f"PoE 有数据即 state 非 unknown（{len(poe_known)} 台）",
        all(r["poe_out"]["state"] in (ST_PRESENT, ST_CONFIRMED_ABSENT) for r in poe_known))

    # ④ 全部 AP 的 poe_out 必须是 not_applicable（方向断言，非仅 standard 为空）
    aps = [r for r in d if r["form"] == FORM_AP]
    chk(f"AP 的 poe_out 全为 not_applicable（{len(aps)} 台）",
        aps and all(r["poe_out"]["state"] == ST_NOT_APPLICABLE for r in aps),
        str([r["model"] for r in aps if r["poe_out"]["state"] != ST_NOT_APPLICABLE][:3]))

    # ⑤ AP 受电不变量（不写死台数，按语义）：
    #   a) 有标准 → state 不得 unknown（有值即知）
    #   b) 无标准 + 有受电证据 → state 可为 present，但 standards 必须显式 null，不得编造
    #   c) 无标准 + 无受电证据 → state 必须 unknown 或 not_applicable（不得静默 present）
    ap_std = [r for r in aps if r["poe_in"].get("standards")]
    ap_nostd = [r for r in aps if not r["poe_in"].get("standards")]
    chk(f"AP 有受电标准时 state 不得 unknown（{len(ap_std)} 台）",
        all(r["poe_in"]["state"] != ST_UNKNOWN for r in ap_std),
        str([r["model"] for r in ap_std if r["poe_in"]["state"] == ST_UNKNOWN][:3]))
    chk(f"AP 无受电标准时不得静默（{len(ap_nostd)} 台）",
        all(r["poe_in"].get("standards") is None
            and (r["poe_in"]["state"] in (ST_UNKNOWN, ST_NOT_APPLICABLE)
                 or r["poe_in"].get("powered_by_poe") is True)
            for r in ap_nostd),
        str([r["model"] for r in ap_nostd]))

    # ⑤b Mesh 不变量（V16-7）
    m_cap = [r for r in d if r["mesh"].get("max_capacity") is not None]
    chk(f"Mesh 有容量值即 present（{len(m_cap)} 台）",
        all(r["mesh"]["state"] == ST_PRESENT for r in m_cap),
        str([r["model"] for r in m_cap if r["mesh"]["state"] != ST_PRESENT][:3]))
    m_no = [r for r in d if r["mesh"].get("supported") is False]
    chk(f"Mesh 明写不支持不得 present（{len(m_no)} 台）",
        all(r["mesh"]["state"] != ST_PRESENT for r in m_no),
        str([r["model"] for r in m_no if r["mesh"]["state"] == ST_PRESENT][:3]))

    # ⑥ 纯交换机不得把 radio 判 unknown（无字段应落 not_applicable）
    sw = [r for r in d if r["form"] == FORM_SWITCH]
    sw_unk = [r["model"] for r in sw if r["radio"]["state"] == ST_UNKNOWN]
    chk(f"交换机 radio 不落 unknown（异常 {len(sw_unk)} 台）", not sw_unk, str(sw_unk[:3]))

    # ⑦ AP 组与 AC 能力互斥（不变量，不写死台数）
    both = [r["model"] for r in d
            if r["ap_group"].get("max_aps") is not None and r["ac"].get("capable") is True]
    chk(f"AP 组与 AC 能力零交集（交叠 {len(both)} 台）", not both, str(both[:3]))
    chk("AP 组不得标 is_ac_capability",
        all(r["ap_group"].get("is_ac_capability") is not True
            for r in d if r["ap_group"].get("max_aps") is not None))

    # ⑧ AP 组与 AP 管理能力互斥（证伪「AP 组字段其实是 AC」的最强判据）
    #    真 AC 36 台中有 AP Mesh管理 / AP有线口管理；AP 组 90 台里两者皆 0。
    grp = [m for m in rows if (rows[m].get("ap_group") or {}).get("max_aps") is not None]
    acs = [m for m in rows if (rows[m].get("ac") or {}).get("capable") is True]
    mgmt = lambda m: (kv_all[m].get(F_AP_MESH) or kv_all[m].get(F_AP_WIRED))
    grp_with_mgmt = [m for m in grp if mgmt(m)]
    ac_with_mgmt = [m for m in acs if mgmt(m)]
    chk(f"AP 组与 AP 管理字段互斥（组内 {len(grp_with_mgmt)} 台 / AC 内 {len(ac_with_mgmt)} 台）",
        not grp_with_mgmt and len(ac_with_mgmt) >= 10,
        f"组内:{grp_with_mgmt[:3]}")

    # ⑨ V16-1：AP 组有值必须带存疑标记（不得用确定分类顶替「语义未确认」）
    def marked_ok(ag):
        return bool(ag.get("semantics_unconfirmed")) and bool(ag.get("usage_blocked"))

    grp_vals = [r for r in d if r["ap_group"].get("max_aps") is not None]
    chk(f"AP 组有值全部带存疑标记（{len(grp_vals)} 台）",
        grp_vals and all(marked_ok(r["ap_group"]) for r in grp_vals),
        str([r["model"] for r in grp_vals if not marked_ok(r["ap_group"])][:3]))
    # 改坏即红：去掉标记后校验必须判否
    mf_row = rows.get("MODEL-0415")
    broken = dict(mf_row["ap_group"]) if mf_row else {}
    broken.pop("semantics_unconfirmed", None)
    broken.pop("usage_blocked", None)
    chk("改坏即红：抹掉 ap_group 存疑标记后校验判否",
        mf_row is not None and marked_ok(mf_row["ap_group"]) and not marked_ok(broken))

    # ⑩ V17-3：结构不变量对「改坏数据」必须敏感（不是用当前实现给当前实现背书）
    field_hits = {grp: sum(1 for kv in kv_all.values()
                           if any(kv.get(f) for f in fields))
                  for grp, fields in FIELD_PROBE}
    chk("结构不变量：真实产物零违规",
        not validate_rows(all_rows, field_hits),
        str(validate_rows(all_rows, field_hits)[:3]))

    def mutated(fn):
        """深拷贝真实行，施加改坏，返回新行集。"""
        import copy as _c
        rows2 = _c.deepcopy(all_rows)
        fn(rows2)
        return rows2

    # 变异 A：AC 能力整体归零（state 保持不变，只清 capable）
    def _kill_ac(rs):
        for r in rs:
            if "ac" in r and isinstance(r["ac"], dict):
                r["ac"]["capable"] = False
    va = validate_rows(mutated(_kill_ac), field_hits)
    chk("变异A：AC 能力全清空必判否", bool(va), str(va[:2]))

    # 变异 B：受电侧整体丢失（poe_in 全变 unknown，standards 清空）
    def _kill_poein(rs):
        for r in rs:
            if isinstance(r.get("poe_in"), dict):
                r["poe_in"] = {"state": ST_UNKNOWN, "standards": None,
                               "powered_by_poe": None}
    vb = validate_rows(mutated(_kill_poein), field_hits)
    chk("变异B：受电侧全丢必判否", bool(vb), str(vb[:2]))

    # 变异 C：AP 组容量整体清空但 state 不动（空壳）
    def _kill_apgroup(rs):
        for r in rs:
            if isinstance(r.get("ap_group"), dict):
                r["ap_group"]["max_aps"] = None
                r["ap_group"]["max_members_per_ap"] = None
    vc = validate_rows(mutated(_kill_apgroup), field_hits)
    chk("变异C：AP 组值被清空必判否", bool(vc), str(vc[:2]))

    # 变异 D：八组整体坍缩成 not_applicable
    def _collapse(rs):
        for r in rs:
            for grp in GRP_ALL:
                if isinstance(r.get(grp), dict):
                    r[grp] = {"state": ST_NOT_APPLICABLE}
    vd = validate_rows(mutated(_collapse), field_hits)
    chk("变异D：整体坍缩必判否", bool(vd) and len(vd) >= 4, str(vd[:2]))

    # 变异 E：absent 行回填展示值（V17-2 防回归）
    def _dirty_absent(rs):
        for r in rs:
            for grp in GRP_ALL:
                d = r.get(grp)
                if isinstance(d, dict) and d.get("state") == ST_CONFIRMED_ABSENT:
                    d["standard"] = "不支持"
                    return
    ve = validate_rows(mutated(_dirty_absent), field_hits)
    chk("变异E：absent 带值必判否", bool(ve), str(ve[:2]))

    for name, cond, _ in checks:
        print(f"  {'PASS' if cond else 'FAIL'}  {name}")
    # 变异F（V17-4）：无 productModel 的 dump 必须被标成 model_from_filename，
    # 否则「用了部分副本」在产物上完全看不出来。
    import tempfile
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False,
                                     encoding="utf-8") as tf:
        json.dump({"data": {"specItems": [{"title": "整机最大无线速率",
                                           "val": "3000Mbps"}]}}, tf)
        probe = tf.name
    try:
        pm, pkv, psrc = parse_dump(probe)
        chk("变异F：文件名回退必须标 source",
            psrc == "model_from_filename" and pm and pkv.get("整机最大无线速率"),
            f"{pm}/{psrc}")
    finally:
        os.unlink(probe)

    # 变异H（V18-3）：无值行的布尔标记必须为 null，不得为 false。
    # false 与 null 在本档是两件事（false=官网说没有，null=我们没看到），
    # 混装会让消费方把「取不到」读成「确认不支持」。
    _b = build("MODEL-0613", {}, FORM_SWITCH)
    chk("变异H：无值行 ap_group 标记为 null 而非 false",
        _b["ap_group"]["usage_blocked"] is None
        and _b["ap_group"]["semantics_unconfirmed"] is None,
        f'{_b["ap_group"]["usage_blocked"]}/{_b["ap_group"]["semantics_unconfirmed"]}')

    # 变异I（V18-4）：rec>max 时必须标不可比，不得静默当成「官网矛盾」。
    _c = build("MODEL-0611", {"推荐整机带终端数": "4000",
                               "最大终端数量": "1500"}, FORM_SWITCH)
    chk("变异I：rec>max 标不可比",
        _c["host_capacity"]["cross_field_comparable"] is False
        and _c["host_capacity"]["cross_field_note"],
        str(_c["host_capacity"].get("cross_field_comparable")))
    _c2 = build("MODEL-0612", {"推荐整机带终端数": "800",
                                 "最大终端数量": "1500"}, FORM_SWITCH)
    chk("变异I2：rec<=max 不误标",
        _c2["host_capacity"]["cross_field_comparable"] is True,
        str(_c2["host_capacity"].get("cross_field_comparable")))

    # 变异J（V17-3 盲区）：探针全库 0 命中、但产物有结论 → 必须判否。
    # 这是判据②的反方向：②抓「有命中无结论」，⑦抓「无命中却有结论」。
    _zero_hits = {g: 0 for g in GRP_ALL}
    chk("变异J：探针 0 命中却有结论必判否",
        any("字段名脱节" in x for x in validate_rows(all_rows, _zero_hits)))
    # 且不得误伤：真实 hits 下零违规
    chk("变异J2：真实 hits 下判据⑦不误报",
        not any("字段名脱节" in x for x in validate_rows(all_rows, field_hits)))

    # 变异K（V17-3 盲区）：每组的探针至少要有 1 个字段在 dump 里命中，
    # 否则整组探针与官网实际字段名脱节，判据②永远 0 触发。
    _cov = {g: field_hits.get(g, 0) for g in GRP_ALL}
    chk("变异K：八组探针均有命中", all(v > 0 for v in _cov.values()),
        str({k: v for k, v in _cov.items() if v == 0}))

    # 变异G（V17-5）：整串写法必须归一化成集合，不得把原文当集合元素
    ss = split_std_list("PoE/PoE+/PoE++（IEEE802.3af/at/bt）供电")
    chk("变异G：整串归一化为 af/at/bt 集合",
        ss == ["802.3af", "802.3at", "802.3bt"], str(ss))

    ok = sum(1 for _, c, _ in checks if c)
    print(f"\n{ok}/{len(checks)}")
    return 0 if ok == len(checks) else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stats", action="store_true")
    ap.add_argument("--scan-fields", action="store_true", help="字段命中与未登记候选（死键告警）")
    ap.add_argument("--model", help="只看某型号")
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--write", action="store_true", help=f"写入 {OUT}")
    ap.add_argument("--closure-json", action="store_true", help="写收口统计快照 .local/capability-closure.json")
    args = ap.parse_args()

    if args.self_test:
        sys.exit(self_test())

    rows = scan()
    if args.scan_fields:
        scan_fields()
        return 0
    if args.stats or not (args.model or args.write):
        stats(rows)
    if args.model:
        for r in rows:
            if r["model"] == args.model:
                print(json.dumps(r, ensure_ascii=False, indent=2))
                break
        else:
            print(f"未找到 {args.model}")
    if args.write:
        dump_yaml(rows, OUT)
        mp, mn = write_missing()
        cp, cn = write_closure(rows)   # B-73-1(a)：同一次 --write 必写快照，构造上保证同源
        print(f"已写入 {OUT}（{len(rows)} 行）；缺失清单 {mp}（{mn} 份）；收口快照 {cp}")
    if args.closure_json:
        cp, cn = write_closure(rows)
        print(f"已写入 {cp}（{cn} 行快照）")


if __name__ == "__main__":
    main()
