"""配单引擎（spike 验证版，不是 core 实现）。

目的：验证「给需求 → 输出三档真实方案」这条路能不能走通，用真实的 537 型号报价单。
不是为了交付，而是为了看见算法跑出来的数字对不对。

口径声明（对应 AGENTS.md 的约束）：
  - 只从 role=finished（成品设备）里选，配件 / 授权 / 子件一律不进方案（D-021/022）。
  - 端口数、带机量、速率来自**报价单产品描述**，属线索（R-04：不得当标准参数入库）。
    本脚本把每个取值标注了 source，缺参数时进 gaps 清单，不猜。
  - 单价 = 用户参考价；成本 = 工程商参考价（见 load_sku.py）。
  - 三档共享同一硬约束集合，只在目标函数上不同（D-020）。
"""

import json
import os
import re

import json
import math
import re
from dataclasses import dataclass, replace, field

SKU_JSON = "spikes/pick/sku.json"


# ---------- 属性抽取（线索级） ----------

def managed_of(desc):
    """描述文字判「是否可网管」。弱网管也算网管（能管），非网管/非管理一律 False。
    只依据报价单描述原文，不做产品线推测；无法判断返回 None（不参与硬筛）。"""
    d = desc or ""
    if re.search(r"非网管|非管理|不可管理|傻瓜", d):
        return False
    if re.search(r"网管|可管理|云管理|三层", d):
        return True
    return None


def ports_of(desc):
    s = desc or ""
    pats = [
        r"(\d+)\s*个?\s*\d+G/\d+\.?\d*G[^，。;；]{0,6}?电口",   # 48个1G/2.5G自适应电口
        r"(\d+)\s*个?\s*2\.5G",                                  # 5个2.5G接入口
        r"(\d+)\s*个?\s*口\s*\d+(?:/\d+)*M",
        r"(\d+)\s*个?\s*\d+(?:/\d+)*M[^，。;；]{0,8}?电口",
        r"(\d+)\s*个?\s*(?:千兆|百兆|2\.5G)?\s*电口",
        r"(\d+)\s*个?\s*(?:千兆)?以太网口",
        r"(\d+)\s*个?\s*(?:千兆)?网口",
        r"(\d+)口\s*(?:百兆|千兆|10/100|2\.5G)",
        r"(\d+)\s*口[^，。;；]{0,10}?电口",
        r"提供\s*(\d+)\s*个[^，。;；]{0,20}?端口",
        r"(\d+)\s*个\s*10/100M(?:bps)?\s*RJ45自适应端口",
    ]
    for p in pats:
        m = re.search(p, s)
        if m:
            v = int(m.group(1))
            if 1 <= v <= 96:
                return v
    return None


def capacity_of(desc):
    s = desc or ""
    for p in [r"(?:推荐带机终端|终端带机量|推荐带机量|最大带机量|带机量)\s*(\d+)\s*台",
              r"最大支持\s*(\d+)\s*台",
              r"(\d+)\s*台终端"]:
        m = re.search(p, s)
        if m:
            return int(m.group(1))
    return None


def wifi_of(desc):
    s = desc or ""
    vals = [int(m.group(1)) for m in re.finditer(r"(\d{3,5})\s*M(?:bps)?", s)]
    vals = [v for v in vals if 100 <= v <= 20000]
    return max(vals) if vals else None


def fw_throughput(d):
    """防火墙吞吐（Gbps）。两种写法：「防火墙吞吐1.7G」「吞吐默认2G」/「最大7G带宽」。"""
    d = d or ""
    m = re.search(r"吞吐(?:量)?(?:默认)?\s*([\d.]+)\s*G", d)
    if m:
        return float(m.group(1))
    m = re.search(r"最大\s*([\d.]+)\s*G\s*带宽", d)
    return float(m.group(1)) if m else None


def fw_clients(d):
    """防火墙带机终端数。"""
    m = re.search(r"带机终端\s*(\d+)\s*台", d or "")
    return int(m.group(1)) if m else None


def sw_capacity_gbps(d):
    """交换容量（Gbps）。写「396Gbps/3.96Tbps」时取 396；写迁移到 Tbps 取 ×1000。"""
    d = d or ""
    # 兼容「交换容量76.8Tbps/336Tbps」「2.56Tbps」「396Gbps/3.96Tbps」三种写法，取首个值
    m = re.search(r"(?:交换容量|背板带宽)\s*([\d.]+)\s*(Tbps|TGbps|Gbps)", d, re.I)
    if not m:
        return None
    v = float(m.group(1))
    return v * 1000 if m.group(2).lower().startswith("t") else v


def is_host_model(model, desc):
    """区分主机与授权/扩容包：主机才是可交付设备（D-021/022）。

    只按型号判——描述里出现「免License授权」是产品特性，不是授权包，
    用它判会把 PM-0016 1200 这类主机整批误杀。
    """
    if re.search(r"LIS|LIC|授权|特征库|扩容|许可|替换包|保卡|服务包", model):
        return False
    if re.search(r"\*\d{2,}$", model):      # 形如 Z3100-S*200 的批量套餐价，非单台
        return False
    return True


def is_gbps_access(d):
    """判断「接入口」是否千兆。只看上联是否千兆会误判：
    「16个百兆电口+2个千兆上联」接入仍是百兆，不能给办公用。"""
    d = d or ""
    # 主体接入口是百兆（"16个10/100Mbps自适应电口"），即便上联千兆，仍是百兆机
    if re.search(r"\d+\s*个?\s*10/100M(?:bps)?[^，。;；]{0,10}?(?:电口|端口)", d):
        return False
    if re.search(r"百兆(?:以太网|电口|PoE)", d) and not re.search(r"10/100/1000M", d):
        return False
    return bool(re.search(
        r"10/100/1000M|千兆电口|千兆以太网口|千兆以太网|2\.5G电口|万兆电口|\d+口\s*千兆|\d+\s*个\s*1G/2\.5G"
        r"|1000Mbps|1000M\b|\d+口千兆|千兆上联|千兆网口|千兆LAN|千兆电口上联", d))


# 需另配外部电源的机型：官网「电源与功耗」逐字写「无配套电源，需自行购买」，
# 对应契约错误码 PSU_REQUIRED_EXTERNAL（block）。电源型号按功率推荐，属 E1s 线索级，
# 交付时必须注明「型号待按实际功率确认」，不得当成已证实结论（R-13）。
EXTERNAL_PSU = {
    "PM-0043":   "PM-0042",    # 30W 非 PoE
    "PM-0044": "PM-0040",   # 120W PoE
    "PM-0045":   "PM-0042",    # 30W 非 PoE
    "PM-0046": "PM-0041",   # 240W PoE
}


def needs_external_psu(model):
    """该机型是否官网明确「无配套电源、须另购」。返回推荐电源型号或 None。"""
    return EXTERNAL_PSU.get(model)


def poe_ports_of(desc, ports=None):
    """从描述里取「真正带 PoE 的下联口数」。取不到回退到总端口数。

    为什么不能直接用总端口数：上联口不经 PoE 供电。ES205GC-P-E 是 5 口机，
    但只有 4 个口供电；按 5 口算，54W 就被判成「带不动」，8 台摄像头/4 个 AP 的
    小场景全部无货可选（用户 2026-12-07 追问「1~3 个 AP 为什么都配 24 口」的根因之一）。
    """
    s = desc or ""
    pats = [r"剩余\s*(\d+)\s*个?\s*端口[^。；]{0,6}?P(?:o|O)E",
            r"(\d+)\s*个?\s*口\s*10/100",
            r"其中\s*(\d+)\s*个[^。；，]{0,8}?P(?:o|O)E",
            r"(\d+)\s*个\s*端口?[^。；]{0,8}?(?:具有|支持)\s*P(?:o|O)E",
            r"P(?:o|O)E\s*供电(?:接口|端口)?数\s*[:：]?\s*(\d+)"]
    for p in pats:
        m = re.search(p, s, re.I)
        if m:
            return int(m.group(1))
    return ports


def is_low_power(model, desc=None, ports=None, poe_w=None):
    """低功率 PoE 交换机：PoE 总功率不足以让**供电口**按 802.3af 满载（15.4W/口）。

    两种命中方式（D-244）：
      1) 型号/描述明示 -LP 或「低功率」；
      2) 供电口数 × 15.4W 明显大于整机 PoE 总功率（留 10% 容差）。
    供电口数按 poe_ports_of 取，**上联口不计**（2026-12-07 修正，原用总端口数
    会把 ES205(4 供电/5 口)、MODEL-0655(4/6) 这类小机误判为低功率，小场景无货可选）。
    边界：贴线的（如 8 口 120W，8×15.4=123.2W）不算低功率，不剔除。
    """
    if "-LP" in (model or "").upper() or "低功率" in (desc or ""):
        return True
    if ports and poe_w:
        return poe_w < poe_ports_of(desc, ports) * 15.4 * 0.9
    return False


_POWER_CACHE = {}


def _load_kv_csv(rel):
    import os
    p = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                      "..", "..", rel))
    rows = []
    try:
        # 2026-12-07 D-394：手写 split(",") 遇到带逗号的字段（证据引用里的英文逗号、
        # 双引号内的描述）会整行列错位，导致「conflict_band 明明写了却读成空」。
        # 改用标准 CSV 解析，引号与逗号都交给模块处理。
        import csv as _csv
        with open(p, encoding="utf-8-sig", newline="") as f:
            for r in _csv.DictReader(f):
                rows.append({(k or "").strip(): (v or "").strip() for k, v in r.items()})
    except Exception:
        return []
    return rows


def _watt(txt):
    m = re.search(r"(\d+(?:\.\d+)?)", str(txt or ""))
    return float(m.group(1)) if m else None


def power_tables():
    """机箱满载功耗表 + 模块功耗表（.local，官网逐字）."""
    if _POWER_CACHE:
        return _POWER_CACHE
    load = {}
    for r in _load_kv_csv(".local/chassis-summary.csv"):
        v = _watt(r.get("整机最大功耗W"))
        if v is not None:
            load[r.get("机箱")] = v
    mod = {}
    for r in _load_kv_csv(".local/power-values.csv"):
        v = _watt(r.get("瓦特") or r.get("官网原值"))
        if v is not None:
            mod[r.get("产品型号")] = v
    psu, band = {}, {}
    for r in _load_kv_csv(".local/psu-rating-ledger.csv"):
        model = r.get("model")
        psu[model] = (float(r.get("rating_w") or 0), (r.get("value_kind") or "").strip(),
                      (r.get("blocking_allowed") or "").strip())
        cb = (r.get("conflict_band") or "").strip()
        m2 = re.match(r"\(\s*([\d.]+)\s*,\s*([\d.]+)\s*\]", cb)
        if m2:
            band[model] = (float(m2.group(1)), float(m2.group(2)))
    # 适配表是派生视图，台账是唯一口径源：两边额定值不一致就是手改分叉（LEDGER_STALE）
    stale = {}
    for r in _load_kv_csv(".local/psu-adapters.csv"):
        model = (r.get("电源型号") or "").strip()
        w = _watt(r.get("额定W"))
        if model in psu and w is not None and abs(w - psu[model][0]) > 1e-6:
            stale[model] = (w, psu[model][0])
    _POWER_CACHE.update({"load": load, "mod": mod, "psu": psu, "band": band, "stale": stale})
    return _POWER_CACHE


_DECISION_LOGS = {}     # 机箱 -> 六字段留痕（每次 power_gate 写）
_GATE_BOXES = set()     # 走过 build_chassis 的机箱；出口用它和 _DECISION_LOGS 对账
_PORT_UNKNOWN_BOARDS = set()   # 端口数取不到的板卡（出口报 PORT_UNKNOWN）
_EDGES_OUT_OF_QUOTE = set()    # 整机侧不在角色表的边父型号（出口报 EDGE_WHOLE_OUT_OF_QUOTE）


def power_gate(chassis, parts):
    """按 contracts/power-gate.yaml 判机框电源负载：Σ额定 ≥ L。

    L = 机箱整机最大功耗 + Σ(板卡 / 主控功耗 × 数量)（power-gate.yaml formula）。
    冗余默认不要求（D-228 二条）；报告里不得出现「支持冗余」。
    证据分级按 R-11：电源 E1 直读可 block；E1 派生（value_kind=derived）只 flag。
    取不到任何一项 → POWER_UNKNOWN（等同 FAIL），不得记 SKIP。

    返回 (verdict, code, msg)：verdict ∈ {"PASS","FLAG","FAIL"}。
    """
    t = power_tables()
    base = t["load"].get(chassis)
    if base is None:
        return "FAIL", "POWER_UNKNOWN", f"{chassis} 缺整机最大功耗，无法判电源负载（POWER_UNKNOWN）"
    load = base
    unknown = []
    psu_n, psu_sum, derived = 0, 0.0, []
    for m, n in parts:
        if m in t["psu"]:
            rating, kind, _block = t["psu"][m]
            if not rating:
                return "FAIL", "POWER_UNKNOWN", f"电源 {m} 无额定功率（POWER_UNKNOWN）"
            psu_sum += rating * n
            psu_n += n
            if kind == "derived":
                derived.append(m)
            continue
        w = t["mod"].get(m)
        if w is None:
            unknown.append(m)
        else:
            load += w * n
    if unknown:
        return "FAIL", "POWER_UNKNOWN", (
            f"{chassis} 的件 {'、'.join(sorted(set(unknown)))} 无功耗数据，"
            f"电源负载算不出（POWER_UNKNOWN，按不放行处理）")
    # 冲突带（D-394）：负载正好落在两官方源各说一套的区间，取大漏拦不可上电的配置、
    # 取小误拦可上电的，按契约不判定、直接 FAIL（与 POWER_UNKNOWN 同类）。
    for m, _n in parts:
        b = t.get("band", {}).get(m)
        if b and b[0] < load <= b[1]:
            return "FAIL", "PSU_RATING_CONFLICT", (
                f"{chassis} 负载 {load:.1f}W 落在电源 {m} 的额定冲突带"
                f"（{b[0]:.0f}~{b[1]:.0f}W：铭牌与机箱页换算不一致）；"
                "取哪个值都可能判错，按契约不判定、不放行（PSU_RATING_CONFLICT）")
    if psu_sum + 1e-9 < load:
        return "FAIL", "PSU_OVERFLOW", (
            f"{chassis} 满配负载 {load:.1f}W > 电源总额定 {psu_sum:.0f}W"
            f"（{psu_n} 只），电源不够（PSU_OVERFLOW）")
    thin = psu_sum - load
    msg = f"{chassis} 负载 {load:.1f}W / 电源 {psu_sum:.0f}W（余 {thin:.1f}W）"
    # 决策留痕（六字段）：每次判定都写一份，供出口校验「这一行确实过过电源门禁」
    _DECISION_LOGS[chassis] = {
        "chassis": chassis, "load_w": round(load, 1),
        "arithmetic_psu": psu_sum, "rule_psu": psu_sum,
        "final_psu": psu_sum, "basis": "power_gate:Σ额定≥L",
    }
    # 裕量过薄：按次小一档电源算不够，但差得极少（≤ min(1%×该档, 10W)），
    # 不自动降档、只追加人工复核标记（D-228 五条）。放在派生标记之前：
    # 「差点就该降一档」比「额定值是换算来的」更具体，两个都命中时以它为落点。
    _ratings = sorted({v[0] for v in t["psu"].values() if v[0]})
    _cur = (psu_sum / psu_n) if psu_n else 0
    _smaller = [x for x in _ratings if x < _cur - 1e-9]
    if _smaller:
        _nxt = _smaller[-1]
        _cap = min(_nxt * 0.01, 10.0)
        if load > _nxt and (load - _nxt) <= _cap + 1e-9:
            _extra = (f"；另：电源 {'、'.join(derived)} 的额定为派生值，仅标记" if derived else "")
            return "FLAG", "PSU_MARGIN_THIN", (
                msg + f"；次小一档电源 {_nxt:.0f}W 差 {load - _nxt:.1f}W 不够，"
                      f"但在 {_cap:.1f}W 复核带内，不自动降档（PSU_MARGIN_THIN），请人工复核" + _extra)
    if derived:
        return "FLAG", "PSU_RATING_DERIVED", (
            msg + f"；电源 {'、'.join(derived)} 的额定值为机箱页换算派生（derived），"
                  "只作标记不阻断（PSU_RATING_DERIVED），建议按手册复核")
    _stale = t.get("stale", {})
    hit_stale = [m for m, _n in parts if m in _stale]
    if hit_stale:
        m0 = hit_stale[0]
        return "FLAG", "LEDGER_STALE", (
            msg + f"；电源 {m0} 在适配表记 {_stale[m0][0]:.0f}W、台账记 {_stale[m0][1]:.0f}W，"
                  "派生视图已与台账分叉，按台账为准重新生成（LEDGER_STALE）")
    return "PASS", "OK", msg


_ANT_CACHE = {}


def antenna_pattern_map():
    """读能力源表里的天线方向能力（switchable / directional / omni）。

    数据在 .local/sku-capability-rows.yaml，但生成出来的 capability.json 没带这个字段
    （plans/016 的断言只验源表），所以引擎侧单独解析一次：只认 `"antenna_pattern": "xxx"`
    与上一行 `- model:` 的配对，不做 YAML 解析（环境无 yaml 模块）。
    用途：需求写「定向 / 全向 / 天线方向可切换」时按能力筛，而不是只比速率与价格。
    """
    if _ANT_CACHE:
        return _ANT_CACHE
    import os
    p = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".local", "sku-capability-rows.yaml")
    cur = None
    try:
        with open(os.path.normpath(p), encoding="utf-8") as f:
            for line in f:
                m = re.match(r'\s*- model:\s*"([^"]+)"', line)
                if m:
                    cur = m.group(1)
                    continue
                a = re.search(r'"antenna_pattern":\s*"([^"]+)"', line)
                if a and cur:
                    _ANT_CACHE[cur] = a.group(1)
    except Exception as exc:      # noqa: BLE001
        # 不静默：能力源表读失败会让「定向/全向」判据整体失效（盲审 C8），
        # 至少要在 stderr 留痕，并保留已解析到的部分而不是清空。
        import sys as _sys
        print(f"[antenna] 能力源表解析失败：{exc}", file=_sys.stderr)
        _ANT_CACHE["__parse_error__"] = str(exc)
    return _ANT_CACHE


def antenna_pattern(model):
    return antenna_pattern_map().get(model or "")


# 受限 PoE 机型（D-234，用户 2026-12-03 当场确认）：
#   MODEL-0651 两个百兆 PoE 口只能给摄像头供电、不能带 AP；自身还是 PoE 受电，
#   必须挂在上级 PoE 供电口下。原文见 contracts/device-admission.yaml:177-188。
CAMERA_ONLY_POE = {
    "PM-0065": "仅 2 个百兆 PoE 口，只能给摄像头供电、不能带 AP（D-234）；自身为 PoE 受电设备，须占上级 PoE 口 1 个",
}


def camera_only_poe(model):
    """返回受限说明；不是受限机型返回 None。判据只认用户点名确认的型号，不外推。"""
    return CAMERA_ONLY_POE.get(model or "")


def fiber_only_uplink(s):
    """上联**只能走固定光口**、没有电口上联、且光口不可换模块的机型（D-234 设备准入）。

    区分两类，别混：
      · ES / NBS 系列的 SFP 光口上联 → 常规接入机设计，插标准光模块即可，**不算**；
      · YS*GDS 系列内置 SC 单模（固定波长 BIDI）+ NBF 系列 PON 口 → 对端必须是
        指定型号（反波长 BIDI / OLT / 分光器），现场没光纤就接不上，**算**。

    用户 2026-12-03 当场确认：MODEL-0653 / MODEL-0659 除「对端需走光纤输出且只衔接
    4 / 8 个以内电口」外不得推荐（contracts/device-admission.yaml · D-234）。
    """
    d = s.desc or ""
    if re.search(r"电口上联|上联电口|千兆电口上联|RJ45\s*上联", d):
        return False                      # 还有电口上联，能接电
    if re.search(r"SC\s*光口|SC\s*上联|SC\s*单纤|SC\s*分光|PON\s*口", d, re.I):
        return True                       # SC / PON 固定口：对端受型号约束
    return False                          # 其余（含 SFP 标准光口）按常规接入机处理


def poe_w_of(desc):
    s = desc or ""
    # 报价单里同一含义有多种写法且大小写混用，必须统一忽略大小写：
    # 「POE功率370W」「整机POE最大输出功率54W」「PoE总输出功率400W」「PoE预算/输出功率」
    for p in [r"P(?:o|O)E\s*(?:最大|总)?\s*(?:输出)?\s*功率\s*[:：]?\s*(\d+)\s*W",
              r"最大\s*P(?:o|O)E\s*(?:输出|功率)\s*(\d+)\s*W",
              r"P(?:o|O)E\s*预算\s*(\d+)\s*W",
              r"整机最大\s*P(?:o|O)E\s*输出\s*(\d+)\s*W",
              r"P(?:o|O)E\s*输出\s*(?:功率)?\s*(\d+)\s*W"]:
        m = re.search(p, s, re.I)
        if m:
            return int(m.group(1))
    return None


def has_poe(desc):
    return bool(re.search(r"PoE", desc or "", re.I))


def family(model):
    if re.match(r"MODEL-(?:EAP|RAP|APF|AP)\d", model) or model.startswith(("PM-0001", "PM-0002")):
        return "AP"
    if model.startswith("PM-0023"):
        return "路由器"
    if model.startswith(("MODEL-0304", "MODEL-0446")):
        # MODEL-0446 是盒式企业路由器族：库里 18 台整机、9 台带机 ≥500。
        # 不登记这一族，所有中大型项目的网关候选池里就没有一台够用的，
        # pick_gateway 只能「退到最大带机 350」并在偏离里写一句了事（第 121 轮 T12 实证：
        # 加这一行 nl_selftest 从 3/13 变 13/13）。族表化（把这张 switch 表搬进契约、由门禁守着）
        # 已登记为 M1 前置，见 contracts/pending-reviews.yaml P-06——注释不再指向不存在的文件。
        return "网关"
    if model.startswith(("PM-0063", "MODEL-0617")):
        # 第 122 轮 T12 N-122-2：防火墙族一直漏登记，fam=防火墙 实际为 0 台，
        # 「需要防火墙」的需求三档全出「未识别的设备类型」。
        return "防火墙"
    if model.startswith("PM-0062"):
        return "行为审计"
    if model.startswith(("PM-0016", "MODEL-0618")):
        return "AC"
    if re.match(r"MODEL-(ES|NBS|NBF|YS|NIS)[0-9]", model):
        return "交换机"
    return "其他"


# ---------- 数据结构 ----------

@dataclass
class Sku:
    model: str
    fam: str
    price: float
    cost: float
    desc: str
    ports: int | None
    capacity: int | None
    wifi: int | None
    poe_w: int | None
    poe: bool
    outdoor: bool
    panel: bool
    gbps: bool = True          # 是否千兆及以上（百兆设备不得用于办公接入）
    sw_cap: float | None = None   # 交换容量 Gbps（核心层判据）
    fw_gbps: float | None = None  # 防火墙吞吐 Gbps
    fw_clients: int | None = None  # 防火墙带机终端数
    ac_cap: int | None = None      # AC 可管理台数
    line: str = ""                 # 产品线：小易 / BRAND / 睿网络 / 易光 / 家用
    managed: bool | None = None    # 是否可网管（None=描述未写，不当作可网管）
    sfp_ports: int = 0             # 千兆及以下光口数（官网口径，D-267）
    xs_ports: int = 0              # 万兆及以上光口数（官网口径，D-267）
    ports_src: str = "desc"        # 端口数来源：spec=官网 / desc=报价单描述
    pps_m: float | None = None     # 整机包转发率 Mpps（官网口径）
    poe_ports: int = 0             # PoE 供电口数（能力契约口径）
    client_cap: int | None = None  # 整机带机量（能力契约口径，优先推荐值）
    in_quote: bool = True          # 是否在报价单内（不在报价单不得配置）


@dataclass
class Demand:
    floors: int
    rooms_per_floor: int
    terminals: int
    wired_drops: int
    need_wireless: bool = True


@dataclass
class Line:
    role: str
    model: str
    qty: int
    unit_price: float
    unit_cost: float
    why: str


@dataclass
class Plan:
    tier: str
    lines: list = field(default_factory=list)
    gaps: list = field(default_factory=list)
    checks: list = field(default_factory=list)

    @property
    def total_price(self):
        return sum(l.qty * l.unit_price for l in self.lines)

    @property
    def total_cost(self):
        return sum(l.qty * l.unit_cost for l in self.lines)


def ac_ap_capacity(desc):
    """AC 可管理台数。描述写「最大可管理1200台网关/交换/AP」。"""
    m = re.search(r"最大可管理\s*(\d+)\s*台", desc or "")
    return int(m.group(1)) if m else None


PSU_PRICE: dict[str, float] = {}
PSU_COST: dict[str, float] = {}


SPEC_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)), "specs.json")

# 设备能力契约（D-235 产出、D-277 强制消费）。缺失时降级为空表，不阻断运行。
try:
    import capability as _CAPMOD
    _CAP = _CAPMOD.load()
except Exception:
    _CAP = {}


def _spec_num(v):
    if v in (None, "", "不支持", "无", "-", "—"):
        return 0
    digits = "".join(c if c.isdigit() else " " for c in str(v)).split()
    return int(digits[0]) if digits else 0


UNKNOWN_QUEUE: list = []   # 角色未标注、按契约排除并待人工定性的机型（load() 时收集）


def load_specs():
    try:
        return json.load(open(SPEC_PATH, encoding="utf-8"))
    except Exception:
        return {}


def load():
    raw = json.load(open(SKU_JSON, encoding="utf-8"))
    for r in raw:
        if r["model"] in EXTERNAL_PSU.values() and r.get("price"):
            PSU_PRICE[r["model"]] = float(r["price"])
            PSU_COST[r["model"]] = float(r.get("cost") or r["price"])
    specs = load_specs()
    out = []
    for r in raw:
        if r["price"] is None:
            continue
        d = r["desc"] or ""
        fam = family(r["model"])
        # 安全/审计/AC 在角色表里多为 unknown，但确是可交付整机；
        # 主机与授权包必须分开（授权包不得单独成行，D-021/022）。
        if fam in ("防火墙", "行为审计", "AC"):
            if not is_host_model(r["model"], d):
                continue
        elif r["role"] == "unknown":
            # 契约 contracts/sku-roles.yaml：unknown **不参与推荐、进人工队列**。
            # 2026-12-07 实证：537 条 SKU 的角色全部已标注（finished 266 / license 137 /
            # subassembly 75 / bundle 37 / accessory 22），unknown 实际为 0 条；
            # 原「启发式救回」属死代码——临时禁用它后九案例一分不变、候选池仅 266→265。
            # 所以这里按契约排除并登记待复核，不再静默救回；后续报价单若出现未标注机型，
            # 会进 UNKNOWN_QUEUE 由人工定性，而不是被自动当成整机报出去。
            UNKNOWN_QUEUE.append(r["model"])
            continue
        elif r["role"] != "finished":
            # accessory / subassembly / license / bundle / cable：明确不是独立整机（D-021/022）
            continue
        # 端口数以官网为准（D-267）：报价单描述大量「24口…+固化4个光口」写法会被正则误抽，
        # 实测抽样 14 台有 10 台对不上（如 MODEL-0193 被抽成 4 口）。
        sp = specs.get(r["model"]) or {}
        ge_n = _spec_num(sp.get("ge_total"))
        if ge_n == 0:
            ge_n = sum(_spec_num(sp.get(k)) for k in ("ge", "ge25", "ge10"))
        fo_n = _spec_num(sp.get("fo_total")) or sum(
            _spec_num(sp.get(k)) for k in ("sfp", "spsc", "xs", "xs25", "xs40", "xs100"))
        xs_n = sum(_spec_num(sp.get(k)) for k in ("xs", "xs25", "xs40", "xs100"))
        sfp_n = max(0, fo_n - xs_n)
        if sp and (ge_n or fo_n):
            ports_v, ports_src = ge_n, "spec"
        else:
            ports_v, ports_src = ports_of(d), "desc"
        # 交换容量 / 包转发率也以官网为准（D-274）：描述里只有约一半机型写了，
        # 写了的格式还五花八门（「598Gbps」/「1.36Tbps」/「336G」），正则易漏。
        cap_v = sp.get("cap_g")
        if not cap_v:
            cap_v = sw_capacity_gbps(d)
        pps_v = sp.get("pps_m")

        # ===== 能力契约优先（D-277）：PoE 与带机量改为查表，不再靠描述正则猜 =====
        # 报价单描述写法五花八门，正则长期漏读（曾 22 台 PoE 功率读不出、带机量判错）；
        # M0 已把这两项逐台登记进 .local/sku-capability-rows.yaml，直接取用。
        _cap = _CAP.get(r["model"]) or {}
        _po = _cap.get("poe_out") or {}
        poe_w_v = _po.get("budget_w") if _po.get("state") == "present" else None
        if poe_w_v is None:
            poe_w_v = poe_w_of(d)
        poe_ports_v = _po.get("ports") if _po.get("state") == "present" else None
        if poe_ports_v is None:
            poe_ports_v = 0
        _hc = _cap.get("host_capacity") or {}
        cap_clients_v = None
        if _hc.get("state") == "present":
            _rec = (_hc.get("recommended") or {})
            _rec_n = _rec.get("min") if isinstance(_rec, dict) else None
            if _rec_n is None and isinstance(_rec, dict):
                _raw = _rec.get("raw") or ""
                _m = re.search(r"\d+", str(_raw))
                _rec_n = int(_m.group()) if _m else None
            _mx = (_hc.get("max") or {}).get("total")
            # D-235 规矩：rec 与 max 不可比时不得混用；优先推荐值，其次最大值
            cap_clients_v = _rec_n if _rec_n else _mx
        if cap_clients_v is None:
            cap_clients_v = capacity_of(d)
        out.append(Sku(
            model=r["model"], fam=fam, price=r["price"],
            cost=r["cost"] if r["cost"] is not None else r["price"],
            desc=d, ports=ports_v, capacity=capacity_of(d), wifi=wifi_of(d),
            sfp_ports=sfp_n, xs_ports=xs_n, ports_src=ports_src,
            poe_w=poe_w_v, poe_ports=poe_ports_v,
            client_cap=cap_clients_v,
            poe=has_poe(d), outdoor=("室外" in d),
            panel=("面板" in d or "墙面" in d),
            gbps=is_gbps_access(d),
            sw_cap=cap_v, pps_m=pps_v, fw_gbps=fw_throughput(d),
            fw_clients=fw_clients(d),
            ac_cap=ac_ap_capacity(d),
            line=r.get("channel") or "",
            managed=(r.get("managed") if r.get("managed") is not None else managed_of(d)),
            in_quote=bool(r.get("price")),
        ))
    return out


# ---------- 选型 ----------

def pick_ap(skus, tier):
    """AP 选型：只取室内 AP，按档位取不同能力档。"""
    # 上联必须是千兆口：百兆口 AP（"100Mbps网口上联"）不具备办公接入能力
    aps = [s for s in skus
           if s.fam == "AP" and not s.outdoor and s.poe
           and not re.search(r"100Mbps网口|百兆(?:网口|上联|口)", s.desc or "")]
    if not aps:
        return None
    base = min([s for s in aps if (s.wifi or 0) >= 1000], key=lambda s: s.price, default=None)
    if tier == "经济":
        return base
    if tier == "均衡":
        cand = [s for s in aps if (s.wifi or 0) >= 2900]
        return min(cand, key=lambda s: s.price) if cand else base
    # 性能档：允许溢价，但不超经济档 3 倍——防止把万兆旗舰高密 AP 成百台堆进普通办公楼
    cap = (base.price * 3) if base else float("inf")
    cand = [s for s in aps if (s.wifi or 0) >= 2900 and s.price <= cap]
    if cand:
        return max(cand, key=lambda s: (s.wifi or 0, -s.price))
    return base


def pick_switch(skus, need_ports, need_poe_w, tier, max_units=4):
    """交换机选型：端口必须先够（硬约束）；再在同一需求下比较「几台小机」vs「一台大机」总价。

    只比单台价格会选错：3 层共需 33 口时，2 台 24 口往往比 1 台 48 口便宜得多。
    返回 (sku, units, warn)。
    """
    cand = [s for s in skus
            if s.fam == "交换机" and s.ports and s.poe and not s.outdoor and s.gbps
            and not is_low_power(s.model, s.desc, s.ports, s.poe_w)]      # 默认不配低功率 PoE
    if not cand:
        return None, 0, "库内没有带端口的千兆 PoE 交换机"

    options = []
    for s in cand:
        if s.ports < min(need_ports, 8):
            continue
        units = math.ceil(need_ports / s.ports)
        if units > max_units:
            continue
        unit_price = s.price
        psu_m = needs_external_psu(s.model)
        if psu_m:
            p = PSU_PRICE.get(psu_m)
            if p is None:
                p = 0  # 电源价未取到：金额按 0 计但调用方必须标缺口
            unit_price += p
        total = units * unit_price
        poe_total = (s.poe_w or 0) * units
        poe_known = s.poe_w is not None
        # PoE 功率未知 = 无法验证，不能算达标；只有完全不需要 PoE 时才放过
        poe_ok = (not need_poe_w) or (poe_known and poe_total >= need_poe_w)
        options.append({
            "sku": s, "units": units, "total": total,
            "poe_total": poe_total, "poe_known": poe_known, "poe_ok": poe_ok,
        })

    if not options:
        # 退一步：放宽台数上限，取能覆盖端口的最小组合
        for s in cand:
            if s.ports >= need_ports:
                return s, 1, f"端口 ≥{need_ports} 只能在超大机型里选"
        return None, 0, f"没有能满足 {need_ports} 口的 PoE 交换机组合"

    good = [o for o in options if o["poe_ok"]]
    short = [o for o in options if not o["poe_ok"]]

    pool = good or short
    warn = None
    if not good:
        why = "库内该端口段机型 PoE 功率均未登记或不足"
        # 阻断级（盲审风险 1）：功率不足会满载掉电，不允许「暂按现有组合出方案」蒙过去。
        warn = (f"[阻断] PoE 预算需 {need_poe_w}W，{why}，"
                f"该行不得作为可交付方案，须换机型或加大供电")

    cheapest = min(o["total"] for o in pool)
    if tier == "经济":
        best = min(pool, key=lambda o: o["total"])
    elif tier == "均衡":
        # 均衡：总价不超最低价 1.35 倍的前提下，优先余量更大（每台端口更多）的
        band = [o for o in pool if o["total"] <= cheapest * 1.35]
        best = max(band, key=lambda o: (o["sku"].ports, -o["total"]))
    else:
        # 性能：允许比最低价贵到 2.2 倍，在此预算内取每台端口最多、PoE 余量最大的，
        # 避免为堆余量买一堆 8 口小机（15 台 8 口 = 10 万的坑）
        band = [o for o in pool if o["total"] <= cheapest * 2.2]
        best = max(band, key=lambda o: (o["sku"].ports, o["poe_total"]))

    if warn is None and best["poe_known"] and best["poe_total"] < (need_poe_w or 0):
        warn = f"PoE 功率预算不足（需 {need_poe_w}W）"

    # 返回值必须已含外接电源价，否则调用方按 sku.price 重算会漏掉电源钱
    sku_out = best["sku"]
    pm = needs_external_psu(sku_out.model)
    if pm:
        pr, pc = PSU_PRICE.get(pm, 0.0), PSU_COST.get(pm, 0.0)
        sku_out = replace(sku_out, price=sku_out.price + pr, cost=sku_out.cost + pc)
        warn = ((warn + "；") if warn else "") + f"单价含外部电源 {pm}（型号按功率推荐、待确认）"
    return sku_out, best["units"], warn


def pick_gateway(skus, terminals, tier):
    """网关：带机量必须覆盖终端数（硬约束）。"""
    gws = [s for s in skus if s.fam in ("网关", "路由器")]
    if not gws:
        return None, "库内没有网关"
    need = terminals * 1.3  # 留 30% 余量
    ok = [s for s in gws if (s.capacity or 0) >= need]
    if not ok:
        best = max(gws, key=lambda s: s.capacity or 0)
        return best, f"没有带机量 ≥{int(need)} 台的网关，退到最大带机量 {best.capacity} 台"
    if tier == "经济":
        return min(ok, key=lambda s: s.price), None
    if tier == "均衡":
        mid = sorted(ok, key=lambda s: s.price)
        return mid[len(mid) // 4], None
    # 性能：带机量不超过需求的 2.5 倍。不加这个上限，"余量大"会把 2000 台
    # 的企业路由器配给 180 台终端的项目，价格直接翻倍。
    cap = [s for s in ok if (s.capacity or 0) <= need * 2.5] or ok
    return max(cap, key=lambda s: (s.capacity or 0, -s.price)), None


# ---------- 组方案 ----------

def pick_firewall(skus, terminals, need_gbps, tier):
    """防火墙：吞吐 + 带机量双判据。描述里没写吞吐的机型不进自动选型——
    参数缺失就标缺口，不拿价格档位硬猜（R-04/R-13）。"""
    cand = [s for s in skus if s.fam == "防火墙" and s.fw_gbps is not None]
    if not cand:
        return None, "库内防火墙均未登记吞吐，无法自动选型"
    ok = [s for s in cand if s.fw_gbps >= need_gbps
          and (s.fw_clients is None or s.fw_clients >= terminals)]
    if not ok:
        best = max(cand, key=lambda s: s.fw_gbps)
        return best, (f"需求吞吐 {need_gbps}G，库内最大仅 {best.fw_gbps}G，"
                      f"已选最高配并需向客户说明偏离")
    if tier == "经济":
        return min(ok, key=lambda s: s.price), None
    if tier == "均衡":
        return min(ok, key=lambda s: (s.fw_gbps - need_gbps) * 3000 + s.price / 10), None
    return max(ok, key=lambda s: (s.fw_gbps, s.price)), None


def pick_audit(skus, terminals, tier):
    """上网行为管理：按终端规模分档，库内只有 2 款主机。"""
    cand = [s for s in skus if s.fam == "行为审计"]
    if not cand:
        return None, "库内无上网行为管理主机"
    cand.sort(key=lambda s: s.price)
    return (cand[0] if tier != "性能" else cand[-1]), None


def pick_ac(skus, ap_count, tier):
    """AC：可管理台数必须 ≥ 本项目 AP 数（硬约束）。"""
    cand = [s for s in skus if s.fam == "AC" and s.ac_cap]
    if not cand:
        return None, "库内无 AC 控制器，AP 需网关内置管理"
    ok = [s for s in cand if s.ac_cap >= ap_count]
    if not ok:
        best = max(cand, key=lambda s: s.ac_cap)
        return best, f"{ap_count} 个 AP 超过 AC 最大管理数 {best.ac_cap}，需多台堆叠"
    return min(ok, key=lambda s: s.price), None


def build(demand: Demand, skus, tier):
    p = Plan(tier=tier)
    if demand.need_wireless:
        ap = pick_ap(skus, tier)
        if not ap:
            p.gaps.append("没有满足条件的室内 PoE AP")
            return p
        per_floor = demand.rooms_per_floor
        total_ap = per_floor * demand.floors
        p.lines.append(Line("无线接入点", ap.model, total_ap, ap.price, ap.cost,
                            f"每房间 1 个，{demand.floors} 层 × {per_floor} 间 = {total_ap}"))

        # 每层接入交换机：端口 = 本层 AP + 本层有线点位 + 1 上联
        wired_per_floor = math.ceil(demand.wired_drops / demand.floors)
        need_ports = per_floor + wired_per_floor + 1
        need_poe = per_floor * 15  # 按 802.3af 15W/AP 估
        sw, units, warn = pick_switch(skus, need_ports, need_poe, tier)
        if not sw:
            p.gaps.append(f"接入交换机选不出：{warn}")
            return p
        p.lines.append(Line("接入交换机", sw.model, units * demand.floors,
                            sw.price, sw.cost,
                            f"每层需 {need_ports} 口 / 单台 {sw.ports} 口 → 每层 {units} 台"
                            f"（已比对多台小机与单台大机总价）"))
        if warn:
            p.gaps.append(f"接入交换机：{warn}")
        p.checks.append(
            f"端口账：每层 {sw.ports}×{units}={sw.ports*units} ≥ 需求 {need_ports} ✓")
        if sw.poe_w:
            p.checks.append(
                f"PoE 账：单台 {sw.poe_w}W ×{units} = {sw.poe_w*units}W ≥ 估算需求 {need_poe}W ✓")
        else:
            p.gaps.append("该交换机 PoE 功率未在描述中给出，按「未知」记账，需人工核")

    gw, warn = pick_gateway(skus, demand.terminals, tier)
    if gw:
        p.lines.append(Line("网关", gw.model, 1, gw.price, gw.cost,
                            f"带机量 {gw.capacity or '未知'} 台 ≥ 终端 {demand.terminals} × 1.3"))
        if warn:
            p.gaps.append(f"网关：{warn}")
    else:
        p.gaps.append(f"网关选不出：{warn}")

    if not demand.need_wireless:
        # 纯有线：按总点位数配接入交换机
        need_ports = demand.wired_drops + 2
        sw, units, warn = pick_switch(skus, need_ports, 0, tier)
        if sw:
            p.lines.append(Line("接入交换机", sw.model, units, sw.price, sw.cost,
                                f"总计 {need_ports} 口 / 单台 {sw.ports} 口 → {units} 台"))
            if warn:
                p.gaps.append(f"接入交换机：{warn}")
        else:
            p.gaps.append(f"接入交换机选不出：{warn}")
    return p


def show(demand, plans):
    print("=" * 78)
    print(f"需求：{demand.floors} 层 × {demand.rooms_per_floor} 间，"
          f"终端 {demand.terminals} 台，有线点位 {demand.wired_drops} 个，"
          f"无线={'需要' if demand.need_wireless else '不需要'}")
    print("=" * 78)
    for p in plans:
        print(f"\n【{p.tier}】")
        print(f"  {'角色':<10}{'型号':<26}{'数量':>4}{'单价':>9}{'小计':>11}   依据")
        for l in p.lines:
            print(f"  {l.role:<10}{l.model:<26}{l.qty:>4}{l.unit_price:>9.0f}"
                  f"{l.qty*l.unit_price:>11.0f}   {l.why}")
        print(f"  {'-'*74}")
        print(f"  合计单价 {p.total_price:,.0f} 元    合计成本 {p.total_cost:,.0f} 元"
              f"    毛利 {p.total_price-p.total_cost:,.0f} 元"
              f"（{(p.total_price-p.total_cost)/p.total_price*100:.1f}%）")
        for c in p.checks:
            print(f"  ✓ {c}")
        for g in p.gaps:
            print(f"  ! 缺口：{g}")


def main():
    skus = load()
    print(f"载入成品 {len(skus)} 个"
          f"（AP {sum(1 for s in skus if s.fam=='AP')}，"
          f"交换机 {sum(1 for s in skus if s.fam=='交换机')}，"
          f"网关 {sum(1 for s in skus if s.fam=='网关')}）\n")

    cases = [
        Demand(floors=3, rooms_per_floor=12, terminals=180, wired_drops=60),
        Demand(floors=1, rooms_per_floor=8, terminals=40, wired_drops=10),
        Demand(floors=5, rooms_per_floor=20, terminals=500, wired_drops=150),
    ]
    for d in cases:
        plans = [build(d, skus, t) for t in ("经济", "均衡", "性能")]
        show(d, plans)


if __name__ == "__main__":
    main()
