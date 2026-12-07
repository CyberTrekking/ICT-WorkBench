"""上联光模块交叉校验：交换机光口 vs 配出的光模块，是否够搭链路。

规则（整网自洽，D-023）：
  1. 一条上联链路两端各要 1 个光模块 → 每台向上联的交换机至少 1 个，上级设备对应端口再 1 个
  2. 模块速率必须与光口速率匹配（万兆口配万兆模块，千兆口配千兆模块）
  3. 模块数量不得超过该设备可用的光口数量（插不进去就是配错）
  4. 清单未列光模块时必须按链路推算，不能一个都不配

用法：python3 spikes/pick/audit_optics.py
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_any as P  # noqa: E402


def main():
    for case in (1, 2, 3, 5, 6, 7, 8, 9):
        try:
            d = P.compute(case)
        except Exception as e:
            print(f"案例{case}: 跑不动 {e}")
            continue
        sfp_used = xs_used = 0
        optics_1g = optics_10g = 0
        detail = []
        for r in d["rows"]:
            name, qty, model = r[0], r[1], r[2]
            if re.search(r"光模块|模块", name) and not re.search(r"交换机|路由|网关", name):
                if re.search(r"万兆|10G|\+", model):
                    optics_10g += qty
                else:
                    optics_1g += qty
                continue
            if not re.search(r"MODEL-", model):
                continue
            sp = P.RAW.get(model, {}) or {}
            desc = sp.get("desc") or ""
            if not re.search(r"电口|光口|SFP|Combo", desc):
                continue
            # 光口数优先用官网
            spec = P.E.load_specs().get(model) or {}
            s_ = spec.get("sfp") if spec.get("sfp") not in (None, "不支持") else None
            x_ = spec.get("xs") if spec.get("xs") not in (None, "不支持") else None
            n_s = int(re.sub(r"\D", "", str(s_)) or 0) if s_ else P._count_ports(desc, "SFP")
            n_x = int(re.sub(r"\D", "", str(x_)) or 0) if x_ else P._count_ports(desc, "XS")
            sfp_used += n_s * qty
            xs_used += n_x * qty
            detail.append((name[:14], qty, model, n_s, n_x))
        print(f"案例{case}: 设备光口 千兆{sfp_used} / 万兆{xs_used} | 配出模块 千兆{optics_1g} / 万兆{optics_10g}")
        if optics_1g > sfp_used:
            print(f"    ✗ 千兆模块 {optics_1g} 个 > 可用千兆光口 {sfp_used} 个，插不进去")
        if optics_10g > xs_used:
            print(f"    ✗ 万兆模块 {optics_10g} 个 > 可用万兆光口 {xs_used} 个，插不进去")
        if (sfp_used or xs_used) and not (optics_1g or optics_10g):
            print("    ✗ 有光口但一个模块都没配，链路搭不起来")


if __name__ == "__main__":
    main()
