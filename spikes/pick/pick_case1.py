"""清单模式配单：真实需求是"工程量清单"（点位 + 设备条数），不是"几层几间"。

用案例1（乐广高速源潭服务区）实跑，和人工成品对比。
关键真实约束：弱电间/机柜数量决定接入交换机台数（每间一台），不是总端口数除一下。
"""
import sys, json, math, re
sys.path.insert(0, "spikes/pick")
import pick_engine as E

TIER_AP = {"经济": 1000, "均衡": 2900, "性能": 3500}


def load_parts():
    """光模块/电源/授权这类子件不进 E.load()（那里只吃成品），单独从 sku.json 取。"""
    rows = json.load(open("spikes/pick/sku.json", encoding="utf-8"))
    return {r["model"]: r for r in rows}


class Part:
    def __init__(self, d):
        self.model = d["model"]
        self.price = d["price"]
        self.cost = d["cost"]
        self.desc = d["desc"]
        self.ports = d.get("ports")
        self.fam = "子件"


def pick_ap_inventory(skus, count, tier):
    cand = [s for s in skus if s.fam == "AP" and not s.outdoor and not s.panel and s.poe]
    gate = TIER_AP[tier]
    pool = [s for s in cand if (s.wifi or 0) >= gate] or cand
    if tier == "经济":
        s = min(pool, key=lambda x: x.price)
    elif tier == "均衡":
        s = min(pool, key=lambda x: abs((x.wifi or 0) - gate) * 1000 + x.price / 100)
    else:
        s = max(pool, key=lambda x: (x.wifi or 0, x.price))
    return s, count


def pick_access(skus, zones, ap_total, wired_total, tier):
    """每个弱电间：一台 POE 交换机供本区 AP，一台（可省）供电有线。"""
    ap_per_zone = math.ceil(ap_total / zones)
    wired_per_zone = math.ceil(wired_total / zones)
    need_poe = max(ap_per_zone + 2, 8)
    need_plain = max(wired_per_zone + 1, 8)

    poe_cand = [s for s in skus if s.fam == "交换机" and s.poe and s.gbps and s.ports]
    plain_cand = [s for s in skus if s.fam == "交换机" and not s.poe and s.gbps
                  and s.ports and "三层" not in s.desc]

    def choose(cands, need, t):
        ok = [s for s in cands if s.ports >= need] or cands
        if t == "经济":
            return min(ok, key=lambda x: x.price)
        if t == "均衡":
            return min(ok, key=lambda x: (x.ports - need) * 60 + x.price / 10)
        # 性能：端口不超过需求 2 倍，再比 PoE 预算 / 管理级别 / 价格
        cap = [s for s in ok if s.ports <= need * 2] or ok

        def grade(s):
            d = s.desc
            if "非网管" in d:
                return 1
            if "弱网管" in d:
                return 2
            if "三层" in d:
                return 4
            return 3
        return max(cap, key=lambda x: (x.poe_w or 0, grade(x), -x.price))

    sw_poe = choose(poe_cand, need_poe, tier)
    spare = sw_poe.ports - need_poe
    if spare >= wired_per_zone:
        return [(sw_poe, zones, f"每间 1 台，POE 口余量 {spare} ≥ 本间有线 {wired_per_zone}，有线直连")]
    sw_plain = choose(plain_cand, need_plain, tier)
    return [(sw_poe, zones, f"每间 1 台，供本间 {ap_per_zone} 个 AP"),
            (sw_plain, zones, f"每间 1 台，供本间 {wired_per_zone} 个有线点位")]


def pick_core(skus, uplinks, access_ports_total, tier, need_cap_req=None, parts=None):
    """核心：端口吃得下上联（硬约束）+ 交换容量够汇聚（硬约束）。

    容量判据：全双工按每口 2Gbps 估，核心交换容量须 ≥ 接入总端口 × 2。
    只数端口不数容量，会把 396G 的机型放到 768G 的需求上——专家是按 598G 选的。
    """
    need_ports = uplinks + 2
    # 需求清单明确写了交换容量（如"76.8Tbps"）就以清单为准，硬指标不能拿估算值顶替
    need_cap = max(access_ports_total * 2, need_cap_req or 0)
    cand = [s for s in skus if s.fam == "交换机" and not s.poe and s.ports
            and re.search(r"三层", s.desc)]
    if not cand:
        return None, "库内没有三层交换机"

    port_ok = [s for s in cand if s.ports >= need_ports] or cand
    cap_ok = [s for s in port_ok if (s.sw_cap or 0) >= need_cap]
    if not cap_ok:
        best = max(port_ok, key=lambda s: (s.sw_cap or 0, s.ports))
        chassis = pick_core_chassis(parts, need_ports) if parts else None
        top = max(best.sw_cap or 0, chassis["cap"] if chassis else 0)
        # 满足（top >= need_cap）就不算缺口；只有真满足不了才报负偏离
        gap = None
        if top < need_cap:
            gap = (f"需求交换容量 {int(need_cap)}G（{need_cap/1000:.0f}Tbps），"
                   f"库内最大仅 {int(top)}G（{top/1000:.0f}Tbps），需向客户说明偏离")
        if chassis and chassis["cap"] > (best.sw_cap or 0):
            return {"chassis": chassis}, gap
        return best, gap

    if tier == "经济":
        return min(cap_ok, key=lambda s: s.price), None
    if tier == "均衡":
        return min(cap_ok, key=lambda s: (s.sw_cap - need_cap) * 5 + s.price / 20), None
    return max(cap_ok, key=lambda s: (s.sw_cap or 0, s.ports)), None


# 机箱式核心的配套关系（厂商配置知识，spike 内硬编码；正式版应落 contracts/composition-graph.yaml）
CHASSIS = {
    "MODEL-0540": dict(cap=76800.0, cm="MODEL-0138", psu="MODEL-0572",
                       line=["MODEL-0132", "MODEL-0130"],
                       line_ports={"MODEL-0132": 2, "MODEL-0130": 16}),
    "MODEL-0537": dict(cap=38400.0, cm=None, psu="MODEL-0569",
                       line=["MODEL-0125", "MODEL-0124", "MODEL-0127"],
                       line_ports={"MODEL-0125": 8, "MODEL-0124": 4, "MODEL-0127": 8}),
}


def pick_core_chassis(parts, need_ports):
    """机箱式核心：主机箱 + 线卡 + 电源，凑够上联端口；按最大交换容量选。

    这是 D-112 说的"组合型整机"：子件参数必须参与校验，聚合为单行交付。
    """
    best = None
    for model, cfg in CHASSIS.items():
        if model not in parts:
            continue
        # 用万兆线卡凑上行，不够再补
        xs = cfg["line"][1]
        xs_ports = cfg["line_ports"][xs]
        n_xs = math.ceil(need_ports / xs_ports)
        combo = [(model, 1)]
        if cfg["cm"]:
            combo.append((cfg["cm"], 1))
        combo.append((xs, n_xs))
        combo.append((cfg["psu"], 2))
        cand = dict(cap=cfg["cap"], combo=combo)
        if best is None or cand["cap"] > best["cap"]:
            best = cand
    return best


def pick_optical(parts, links, tier):
    """接入上联光模块：每条上联双纤 → 近端 2 + 远端 2 = 4 个。"""
    want = ["SFP+SM1310", "SFP-SM1310", "SFP+MM850", "SFP-MM850"]
    cand = [Part(parts[m]) for m in want if m in parts]
    if not cand:
        return None, 0
    if tier == "经济":
        s = min(cand, key=lambda x: x.price)
    elif tier == "均衡":
        s = next((c for c in cand if c.model == "SFP+SM1310"), min(cand, key=lambda x: x.price))
    else:
        s = next((c for c in cand if c.model == "SFP+SM1310"), max(cand, key=lambda x: x.price))
    return s, links * 4


INV = dict(name="乐广高速源潭服务区", ap=26, wired=109, voice=6,
           cabinets_42u=2, cabinets_12u=3,
           optical_in_boq=57,       # 工程量清单里直接给了 57 个
           terminals=326,
           fw_gbps_req=10.0,        # 清单写明"网络层吞吐量：10Gbps"
           core_cap_req=76800.0,    # 清单写明"交换容量 76.8Tbps"
           need_fw=True, need_audit=True, need_ac=True)
ZONES = INV["cabinets_42u"] + INV["cabinets_12u"]


def build(tier, skus, parts):
    lines, gaps = [], []

    ap, n = pick_ap_inventory(skus, INV["ap"], tier)
    lines.append(("无线接入点", ap, n, "清单 26 台，室内吸顶 PoE"))

    acc = pick_access(skus, ZONES, INV["ap"], INV["wired"], tier)
    for sw, units, why in acc:
        lines.append(("接入交换机", sw, units, why))

    uplinks = sum(u for _, u, _ in acc)
    ports_total = sum(sw.ports * u for sw, u, _ in acc)

    core, core_gap = pick_core(skus, uplinks, ports_total, tier,
                               INV.get("core_cap_req"), parts)
    if isinstance(core, dict) and "chassis" in core:
        ch = core["chassis"]
        desc = " + ".join(f"{m}×{n}" for m, n in ch["combo"])
        sub_price = sum(parts[m]["price"] * n for m, n in ch["combo"] if m in parts)
        sub_cost = sum(parts[m]["cost"] * n for m, n in ch["combo"] if m in parts)
        core = Part(dict(model=ch["combo"][0][0], price=sub_price, cost=sub_cost,
                         desc="机箱组合", ports=ch["cap"]))
        lines.append(("核心交换机", core, 1, f"机箱组合：{desc}（聚合为单行）"))
    elif core:
        lines.append(("核心交换机", core, 1,
                      f"三层，端口 {core.ports} ≥ 上联 {uplinks}+2；"
                      f"容量 {int(core.sw_cap or 0)}G ≥ {ports_total}口×2G"))
    if core_gap:
        gaps.append(f"核心层：{core_gap}")

    gw, gw_gap = E.pick_gateway(skus, INV["terminals"], tier)
    if gw:
        lines.append(("网关/路由", gw, 1, f"带机量 {gw.capacity} ≥ 终端 {INV['terminals']}×1.3"))
    if gw_gap:
        gaps.append(f"网关：{gw_gap}")

    if INV["need_fw"]:
        fw, fw_gap = E.pick_firewall(skus, INV["terminals"], INV["fw_gbps_req"], tier)
        if fw:
            lines.append(("防火墙", fw, 1,
                          f"吞吐 {fw.fw_gbps}G / 需求 {INV['fw_gbps_req']}G"
                          + (f"，带机 {fw.fw_clients} 台" if fw.fw_clients else "")))
        if fw_gap:
            gaps.append(f"防火墙：{fw_gap}")

    if INV["need_audit"]:
        au, au_gap = E.pick_audit(skus, INV["terminals"], tier)
        if au:
            lines.append(("上网行为管理", au, 1, f"终端 {INV['terminals']} 台规模"))
        if au_gap:
            gaps.append(f"上网行为管理：{au_gap}")

    if INV["need_ac"]:
        ac, ac_gap = E.pick_ac(skus, INV["ap"], tier)
        if ac:
            lines.append(("无线AC控制器", ac, 1, f"可管理 {ac.ac_cap} 台 ≥ AP {INV['ap']} 台"))
        if ac_gap:
            gaps.append(f"AC：{ac_gap}")

    opt, opt_n = pick_optical(parts, uplinks, tier)
    if opt:
        lines.append(("上联光模块", opt, opt_n,
                      f"{uplinks} 条上联 ×4 芯（近端+远端）；清单原给 {INV['optical_in_boq']} 个"))

    return lines, gaps


def main():
    skus = E.load()
    parts = load_parts()
    print(f"清单模式实跑：{INV['name']}")
    print(f"  输入：AP {INV['ap']} / 有线点位 {INV['wired']} / 弱电间 {ZONES}"
          f"（42U×{INV['cabinets_42u']} + 12U×{INV['cabinets_12u']}）"
          f" / 终端 {INV['terminals']} / 防火墙需求 {INV['fw_gbps_req']}G\n")

    out = {}
    for tier in ("经济", "均衡", "性能"):
        lines, gaps = build(tier, skus, parts)
        total = sum(s.price * u for _, s, u, _ in lines)
        cost = sum(s.cost * u for _, s, u, _ in lines)
        out[tier] = (lines, gaps, total, cost)
        print("=" * 84 + f"\n【{tier}】")
        for role, s, u, why in lines:
            print(f"  {role:10s} {s.model:30s} ×{u:<4d} 单价{int(s.price):>7d} "
                  f"小计{int(s.price*u):>8d}  {why}")
        for g in gaps:
            print(f"  ! 缺口：{g}")
        print(f"  {'-'*78}")
        print(f"  合计售价 {int(total):,} 元   成本 {int(cost):,} 元   "
              f"毛利 {int(total-cost):,} 元（{(total-cost)/total*100:.1f}%）\n")

    print("=" * 84)
    print("与专家人工成品对比")
    print("-" * 84)
    expert = [("无线AP", "MODEL-0300(G) V2", 26), ("POE接入", "MODEL-0512", 5),
              ("非POE接入", "MODEL-0511", 7), ("光模块", "SFP+SM1310", 57),
              ("防火墙", "MODEL-0617 MODEL-0035", 1),
              ("上网行为", "MODEL-0614 MODEL-0104", 1),
              ("路由器", "MODEL-0477", 1), ("AC", "MODEL-0417 1200", 1),
              ("核心", "MODEL-0540 机箱式", 2)]
    for role, m, n in expert:
        print(f"  专家 {role:10s} {m:26s} ×{n}")
    print()
    for tier in ("经济", "均衡", "性能"):
        lines, gaps, total, _ = out[tier]
        print(f"  本引擎[{tier}]  {len(lines):2d} 行，售价 {int(total):>8,} 元，缺口 {len(gaps)} 条")


if __name__ == "__main__":
    main()
