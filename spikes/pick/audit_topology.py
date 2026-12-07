"""拓扑连通性校验：上下级端口是否能连上。

现状：方案里每一行都是独立选型，没有任何「哪台接哪台」的信息。
D-023 要求整网自洽，但此前只核了数量与端口总数，**没有核连接关系**：
可能出现「汇聚只有 2 个下联光口，下面却挂了 16 台接入交换机」这种物理上接不上的方案。

本脚本按层推导：
  核心（core） ← 汇聚（agg） ← 接入（acc）
每台下级向上级上联 1 条，校验上级的可用光口数是否够接。
访问层设备（AP / 摄像头 / ONU）挂在接入交换机的电口上，单独核电口数。

用法：python3 spikes/pick/audit_topology.py
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_any as P  # noqa: E402


def tier_of(name, model):
    n = name or ""
    if re.search(r"核心", n):
        return "core"
    if re.search(r"汇聚", n):
        return "agg"
    if re.search(r"接入|POE|PoE|交换机", n) and not re.search(r"光模块", n):
        return "acc"
    return None


def optics_of(model):
    sp = P.E.load_specs().get(model) or {}
    def n(k):
        v = re.sub(r"\D", "", str(sp.get(k) or ""))
        return int(v) if v else 0
    return n("xs"), n("sfp")


def main():
    total_bad = 0
    for case in (1, 2, 3, 5, 6, 7, 8, 9):
        try:
            d = P.compute(case)
        except Exception as e:
            print(f"案例{case}: 跑不动 {e}")
            continue
        tiers = {"core": [], "agg": [], "acc": []}
        for r in d["rows"]:
            t = tier_of(r[0], r[2])
            if t and not re.search(r"光模块", r[0]):
                tiers[t].append((r[0][:16], r[1], r[2]))
        need_ports = {"core": 0, "agg": 0, "acc": 0}
        # 汇聚上联核心、接入上联汇聚
        need_ports["core"] = sum(q for _, q, _ in tiers["agg"]) or sum(q for _, q, _ in tiers["acc"])
        need_ports["agg"] = sum(q for _, q, _ in tiers["acc"])
        print(f"案例{case}: 核心 {sum(q for _,q,_ in tiers['core'])} / "
              f"汇聚 {sum(q for _,q,_ in tiers['agg'])} / 接入 {sum(q for _,q,_ in tiers['acc'])} 台")
        for lvl, upper in (("agg", "core"), ("acc", "agg")):
            if not tiers[lvl]:
                continue
            ups = tiers[upper] or tiers["core"]
            if not ups:
                print(f"    · {lvl} 有设备但无上级（{upper}），链路不完整")
                total_bad += 1
                continue
            cap = 0
            for _, q, m in ups:
                x, s = optics_of(m)
                cap += (x + s) * q
            need = need_ports[upper]
            flag = "✓" if cap >= need else "✗"
            if cap < need:
                total_bad += 1
            print(f"    {flag} {upper} 需接 {need} 台下级（{lvl}层），可用光口 {cap} 个"
                  + ("" if cap >= need else f"，缺 {need-cap} 个，物理上接不上"))
    print(f"\n拓扑不通点 {total_bad} 处")


if __name__ == "__main__":
    main()
