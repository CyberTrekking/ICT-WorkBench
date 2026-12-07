#!/usr/bin/env python3
"""价格与结构自洽反查（D-314）。

audit_gap.py 查的是「规格够不够」，本文件查另一个维度——**表自身是否自洽**：
  1. 小计 = 单价 × 数量（两列各自对内）
  2. 单价 / 成本 = 报价单原值（防止某个分支取错列、或组合行漏算子件）
  3. 同一案例里同一型号出现多次时，单价是否一致
  4. 成本高于售价（倒挂）
  5. 型号是否在成品设备池内（配件 / 授权 / 板卡被当整机推荐）
  6. 表上数量 = 清单数量

用法：python3 spikes/pick/audit_cross.py
"""
import os
import sys

ROOT = "/Users/CyberTrek/Coding/WorkBench"
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes/pick"))

import re

import pick_any as P
import pick_engine as E

_CASES = [str(i) for i in range(1, 10)]

# 配套子件：光模块、授权、电源、分光器，允许作为子件行
SUB_RE = __import__("re").compile(r"模块|授权|电源|分光|辅材")


def check(case):
    r = P.compute(case)
    rows = r["rows"]
    lines = r["lines"]

    # 清单里「名称 → 数量」，用于核对表上数量没被改写
    demand = {}
    lcnt = {}
    for ln in lines:
        nm = P.real_name(ln)
        demand[nm] = demand.get(nm, 0) + int(ln["qty"])
        lcnt[nm] = lcnt.get(nm, 0) + 1

    pool = {s.model: s for s in E.load()}
    raw = P.RAW

    issues = []
    seen_price = {}

    for x in rows:
        nm, q, model, price, cost, sub_p, sub_c, note = x[:8]
        is_combo = "组合" in str(model)

        # 1. 小计自洽
        if abs(price * q - sub_p) > 0.5:
            issues.append((nm, model, "小计(售价)≠单价×数量",
                           f"{price:,.0f}×{q} ≠ {sub_p:,.0f}"))
        if abs(cost * q - sub_c) > 0.5:
            issues.append((nm, model, "小计(成本)≠成本×数量",
                           f"{cost:,.0f}×{q} ≠ {sub_c:,.0f}"))

        # 2. 价格取原值（组合行是同步累加，单独核）
        if not is_combo and model in raw:
            rc = raw[model].get("cost")
            rp = raw[model].get("price")
            if rc is not None and abs(float(rc) - float(cost)) > 0.5:
                issues.append((nm, model, "成本与报价单不符",
                               f"表上 {cost:,.0f}，报价单 {float(rc):,.0f}"))
            if rp is not None and abs(float(rp) - float(price)) > 0.5:
                issues.append((nm, model, "单价与报价单不符",
                               f"表上 {price:,.0f}，报价单 {float(rp):,.0f}"))

        # 3. 同型号多次出现价不一致
        if model in seen_price:
            op, oc = seen_price[model]
            if abs(op - price) > 0.5 or abs(oc - cost) > 0.5:
                issues.append((nm, model, "同型号在本案例内价不一致",
                               f"前 {op:,.0f}/{oc:,.0f}，本次 {price:,.0f}/{cost:,.0f}"))
        else:
            seen_price[model] = (price, cost)

        # 4. 成本倒挂
        if cost and price and cost > price:
            issues.append((nm, model, "成本高于售价（倒挂）",
                           f"成本 {cost:,.0f} > 售价 {price:,.0f}"))

        # 5. 角色：必须在成品设备池。
        # 但光模块 / 授权 / 电源模块本来就该作为配套子件单独成行（D-299 / D-300），
        # 名称里带这些字样的行放行，只有「名称看着像整机、型号却是子件」才算错。
        _m0 = re.match(r"([A-Za-z0-9][\w\-\s]*?)（", str(model))
        _is_combo2 = is_combo or bool(_m0 and _m0.group(1).strip() in raw)
        if not _is_combo2 and model not in pool:
            if not SUB_RE.search(str(nm)):
                issues.append((nm, model, "不在成品设备池内",
                               "名称像整机、型号却是配件 / 授权 / 板卡，或型号名对不上报价单"))

    # 6. 数量：按「同名总量」核对。
    # 清单里同名多行是常态（不同楼层 / 不同网络平面各一行），逐行比会把
    # 公平的 1:1 对应误报成漏配（案例6 两个「核心交换机」各 1 台，表上也各 1 台）。
    got = {}
    for x in rows:
        if str(x[2] or "").startswith("（"):
            continue
        got[x[0]] = got.get(x[0], 0) + x[1]
    # 缺口里也登记了数量：某行没配价但已进缺口（机柜 / 摄像机 / 硬盘这类库外物料属正常），
    # 真正的错是「既不在表上、也不在缺口里」——那才是被静默丢掉的行。
    gapq = {}
    for g in r["gaps"]:
        gapq[g[0]] = gapq.get(g[0], 0) + (g[1] or 0)
    for nm, need in demand.items():
        has = got.get(nm, 0)
        ingap = gapq.get(nm, 0)
        if has >= need:
            continue          # 表上数量已够，缺口只是附加说明，不重复计数
        if has + ingap >= need:
            continue          # 部分配价 + 部分库外，合计够
        if has == 0 and ingap == 0:
            issues.append((nm, "—", "行既没配价也没进缺口（疑似被静默丢弃）",
                           f"清单 {need}"))
        else:
            issues.append((nm, "—", "数量不足且无缺口覆盖",
                           f"清单 {need}，表 {has}，缺口 {ingap}"))

    # 7. 缺口重名：同一清单项挂了两条缺口，客户会以为漏了两份
    from collections import Counter
    # 清单本身可能有两行同名同规格（案例5「电气配管 JDG20」208 米 + 222 米），
    # 缺口条数不超过清单同名行数就不算重复。
    _dup = {k: v for k, v in Counter(g[0] for g in r["gaps"]).items()
            if v > max(1, lcnt.get(k, 1))}
    for nm, cnt in _dup.items():
        issues.append((nm, "—", f"缺口重复登记 {cnt} 次", "同一清单项挂多条缺口"))

    return rows, issues


def main():
    total = 0
    for c in _CASES:
        rows, issues = check(c)
        if not issues:
            print(f"案例{c}：{len(rows)} 行，价格与结构全部自洽")
            continue
        print(f"\n=== 案例{c}：{len(rows)} 行，{len(issues)} 处不自洽 ===")
        for nm, model, kind, detail in issues:
            print(f"  · [{kind}] {nm[:22]:<22} {model:<26} {detail}")
        total += len(issues)
    print(f"\n合计不自洽 {total} 处")


if __name__ == "__main__":
    main()
