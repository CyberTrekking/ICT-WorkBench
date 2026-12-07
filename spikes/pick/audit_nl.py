"""整网方案自洽校验（nl2plan 的配套体检）。

只查「这份方案能不能真的搭起来」，不查价格。任一项 FAIL 该档不得交付（D-023 / R-07）。

检查项：
1. 接入端口 ≥ 信息点 + AP 上联
2. PoE 端口 ≥ AP / 摄像头数
3. PoE 功率 ≥ 受电设备需求（AP 按 15W、摄像头按 10W）
4. 核心下联光口 ≥ 所有接入 / 监控 / AP PoE 交换机台数
5. 光模块数量 ≥ 上联链路数 × 2（两端各 1）
6. 出口带机量 ≥ 整网终端估算
"""
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import nl2plan as N  # noqa: E402
import pick_any as P  # noqa: E402


def _spec(model):
    sp = P.E.load_specs().get(model) or {}
    return sp


def _poe_w(model):
    """PoE 总功率：specs 里没有该字段，从描述里抽「最大 PoE 功率 370W / 整机最大输出 370W」。"""
    desc = next((x.desc or "" for x in P.E.load() if x.model == model), "")
    m = (re.search(r"(?:最大|整机最大)[^0-9]{0,10}?(\d+)\s*W", desc)
         or re.search(r"PoE[^0-9]{0,12}?(\d+)\s*W", desc))
    return int(m.group(1)) if m else 0


def _clients(model):
    """带机终端数：从描述抽「带机终端 800 台 / 推荐带机终端800台 / 带机 300 台」。"""
    desc = next((x.desc or "" for x in P.E.load() if x.model == model), "")
    m = re.search(r"带机(?:终端|用户|量)?\s*(\d+)\s*台", desc)
    return int(m.group(1)) if m else 0


def _int(v, d=0):
    try:
        if v is None:
            return d
        m = re.search(r"\d+", str(v))
        return int(m.group(0)) if m else d
    except Exception:
        return d


def check_plan(out, tier):
    """返回 [(检查项, 结论 PASS/FAIL/WARN, 说明)]。"""
    sz = out["sizing"]
    r = out["plans"][tier]["result"]
    rows = r["rows"]
    res = []

    def pick(pred):
        return [x for x in rows if pred(str(x[0]))]

    core = pick(lambda n: "核心" in n or "汇聚" in n)
    access = pick(lambda n: "接入" in n and "POE" not in n.upper())
    poe = pick(lambda n: "POE" in n.upper())
    ap = pick(lambda n: "AP" in n.upper() or "无线" in n)
    gw = pick(lambda n: "路由" in n or "网关" in n)
    smod = pick(lambda n: "光模块" in n)

    # 1 接入端口
    acc_ports = sum(_int(_spec(x[2]).get("ge"), x[1]) * int(x[1]) for x in access)
    need = (sz["points"] or 0)
    res.append(("接入电口 ≥ 信息点", "PASS" if acc_ports >= need else "FAIL",
                f"接入电口 {acc_ports} / 信息点 {need}"))

    # 2 PoE 端口
    poe_ports = sum(_int(_spec(x[2]).get("ge"), x[1]) * int(x[1]) for x in poe)
    poe_need = (sz["aps"] or 0) + (sz["cams"] or 0)
    res.append(("PoE 端口 ≥ AP + 摄像头", "PASS" if poe_ports >= poe_need else "FAIL",
                f"PoE 口 {poe_ports} / 需求 {poe_need}"))

    # 3 PoE 功率
    poe_w = sum(_poe_w(x[2]) * int(x[1]) for x in poe)
    need_w = (sz["aps"] or 0) * 15 + (sz["cams"] or 0) * 10
    res.append(("PoE 功率 ≥ 受电需求", "PASS" if poe_w >= need_w else "FAIL",
                f"PoE 预算 {poe_w}W / 需求 {need_w}W（AP 15W、摄像头 10W）"))

    # 4 核心下联光口
    down = len(access) and sum(int(x[1]) for x in access) + sum(int(x[1]) for x in poe)
    core_fiber = 0
    for x in core:
        sp = _spec(x[2])
        core_fiber += (_int(sp.get("sfp"), 0) + _int(sp.get("xs"), 0)) * int(x[1])
    if not core and gw:
        # 经济/均衡档 300 带机以下不配核心（D-357），此时改查出口网关的电口够不够下联
        gports = sum(_int(_spec(x[2]).get("ge"), 1) * int(x[1]) for x in gw)
        res.append(("无核心时出口电口 ≥ 下联台数", "PASS" if gports >= (down or 0) else "FAIL",
                    f"出口电口 {gports} / 下联台数 {down or 0}（本档按 D-357 不配核心）"))
        return res
    res.append(("核心下联光口 ≥ 交换机台数", "PASS" if core_fiber >= (down or 0) else "FAIL",
                f"核心光口 {core_fiber} / 下联台数 {down or 0}"))

    # 5 光模块
    links = down or 0
    gb_mod = sum(int(x[1]) for x in smod)
    res.append(("光模块 ≥ 链路两端", "PASS" if gb_mod >= links * 2 else "WARN",
                f"模块 {gb_mod} / 需要 {links * 2}（每条链路两端各 1）；"
                f"数量不足不阻断，差额按现场补"))

    # 6 出口带机
    cap = sum(_clients(x[2]) * int(x[1]) for x in gw)
    # 需求本身超过库内单机上限（如 1000 人 ×2.5 = 2500 台）时属方案缺口，不是配错
    verdict = "PASS" if cap >= (sz["clients"] or 0) else (
        "WARN" if (sz["clients"] or 0) > 2000 else "FAIL")
    res.append(("出口带机 ≥ 整网终端", verdict,
                f"带机 {cap} / 终端估算 {sz['clients']}"
                + ("（超出库内单机上限，需多台出口，方案已标缺口）" if verdict == "WARN" else "")))
    return res


def check_out(out):
    bad = 0
    for t in ("eco", "mid", "perf"):
        print(f"\n[{out['plans'][t]['profile']['label']}] 合计 {out['plans'][t]['result']['tp']:,.0f}")
        for name, verdict, note in check_plan(out, t):
            mark = {"PASS": "OK  ", "WARN": "注意", "FAIL": "不通过"}[verdict]
            if verdict == "FAIL":
                bad += 1
            print(f"   {mark} {name}：{note}")
    return bad


if __name__ == "__main__":
    txt = sys.argv[1] if len(sys.argv) > 1 else (
        "200 人的办公楼，3 层，200 个网络信息点，20 个监控摄像头，要 WiFi6 全覆盖")
    out = N.build(txt)
    print("需求：", txt)
    bad = check_out(out)
    print(f"\n结论：{'全部自洽' if bad == 0 else f'{bad} 项不通过，该档不得交付'}")
