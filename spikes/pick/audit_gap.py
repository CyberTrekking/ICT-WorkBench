"""核对「清单写了要求、实配不满足、但表上没标负偏离」的行。

和 doctor.py 的区别：doctor 查的是数据本身的一致性（价格倒挂、套包解析不了）；
这里查的是**判定结论是否可信**——表上一片干净不等于真的满足。

判定口径：
  1. 只查普通单机行（型号直接是 SKU），机箱组合行另算，避免把子件能力当整机；
  2. 清单要求取 parse_spec 的同源解析，保证和配单用的是同一套数字；
  3. 实配能力取 specs.json（官网参数），缺参数时不判「不满足」，只记「无法核对」——
     查不到不等于不满足，也不等于满足。
"""
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import json

import pick_any as P

ROOT = P.ROOT
SPECS = json.load(open(os.path.join(ROOT, "spikes/pick/specs.json"), encoding="utf-8"))


def _num(v):
    """官网参数可能是「根据实际业务卡类型和数量确定个数」这类文字，取不出数就返回 None。"""
    if v is None:
        return None
    if isinstance(v, (int, float)):
        return float(v)
    m = re.search(r"\d+", str(v))
    return float(m.group(0)) if m else None


def check(case):
    r = P.compute(case)
    feats = {}
    for ln in r["lines"]:
        feats.setdefault(P.real_name(ln), ln["feat"] or "")

    bad, unknown = [], []
    for x in r["rows"]:
        name, qty, model, note = x[0], x[1], x[2], x[7] or ""
        if "组合" in str(model) or "(" in str(model):
            continue
        feat = feats.get(name, "")
        if not feat:
            continue
        sp = P.B.parse_spec(feat)
        cap = SPECS.get(model)
        if not cap:
            if sp.get("ports") or sp.get("sw_cap") or sp.get("pps"):
                unknown.append((name, model, "官网参数缺失"))
            continue

        prob = []
        # 千兆电口
        need = sp.get("ports")
        if need:
            have = _num(cap.get("ge"))
            if have is not None and have < need:
                prob.append(f"电口要求 {need:.0f}、实配 {have:.0f}")
        # 万兆光口（SFP+ 与 xs 合并算）
        need = sp.get("sfp_plus")
        if need:
            have = sum(v for v in (_num(cap.get("xs")), _num(cap.get("xs25"))) if v)
            if have and have < need:
                prob.append(f"万兆口要求 {need:.0f}、实配 {have:.0f}")
        # 交换容量
        need = sp.get("sw_cap")
        if need:
            have = _num(cap.get("cap_g"))
            if have is not None and have < need:
                prob.append(f"容量要求 {need:.0f}G、实配 {have:.0f}G")
        # 包转发率
        need = sp.get("pps")
        if need:
            have = _num(cap.get("pps_m"))
            if have is not None and have < need:
                prob.append(f"包转发要求 {need:.0f}Mpps、实配 {have:.0f}Mpps")

        if prob:
            flagged = ("负偏离" in note) or ("实配" in note) or ("待确认" in note) or ("缺口" in note)
            if not flagged:
                bad.append((name, model, "；".join(prob)))
    return bad, unknown


def main():
    tot_bad = tot_unk = 0
    for n in range(1, 10):
        bad, unknown = check(n)
        if bad:
            print(f"=== 案例{n}：表上没标负偏离但实际不满足 {len(bad)} 行 ===")
            for a, b, c in bad:
                print(f"  {a[:22]:<24}{b:<26}{c}")
            tot_bad += len(bad)
        if unknown:
            print(f"--- 案例{n}：无法核对 {len(unknown)} 行（官网参数缺失）---")
            for a, b, c in unknown:
                print(f"  {a[:22]:<24}{b:<26}{c}")
            tot_unk += len(unknown)
    print()
    print(f"合计：判定不满足但未标注 {tot_bad} 行；无法核对 {tot_unk} 行")


if __name__ == "__main__":
    main()
