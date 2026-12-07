"""检查同类设备选型一致性：同一案例里，清单项相同的行是否被配成同一型号。

业务上：一个项目里「24口接入交换机」有多行，必须统一型号；
若引擎给出 3 种型号，采购、备件、后期维护都会出问题，专家配单从来不会这样。

用法：python3 spikes/pick/audit_uniform.py
"""
import os
import re
import sys
from collections import defaultdict

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_any as P  # noqa: E402


def norm(s):
    s = re.sub(r"[\s（）()【】\[\]、,，:：]+", "", s or "")
    return s


def main():
    total = 0
    for case in (1, 2, 3, 5, 6, 7, 8, 9):
        try:
            d = P.compute(case)
        except Exception as e:
            print(f"案例{case}: 跑不动 {type(e).__name__}: {e}")
            continue
        groups = defaultdict(list)
        for r in d["rows"]:
            name, qty, model, note = r[0], r[1], r[2], r[7]
            groups[norm(name)].append((qty, model, note))
        bad = 0
        for k, items in groups.items():
            models = {m for _, m, _ in items if m}
            if len(items) > 1 and len(models) > 1:
                bad += 1
                print(f"✗ 案例{case}「{k}」{len(items)} 行 → {len(models)} 种型号")
                for qty, m, note in items:
                    print(f"     ×{qty:<4} {m:<28} {note[:36]}")
        # 第二轮：按「设备类型 + 口数 + 是否 PoE」归组，不看名称怎么写。
        # 清单里同一档设备常有两种叫法（「24口P O E 交 换 机」/「24+2口POE交换机」），
        # 只看名称会漏掉「同类不同档」——案例9 就出现 5 台千兆 + 1 台百兆同时出现。
        ln_feat = {}
        for _l in P.read_lines(case):
            ln_feat[P.real_name(_l)] = _l.get("feat") or ""
            ln_feat.setdefault(_l.get("name") or "", _l.get("feat") or "")
        spec_groups = defaultdict(list)
        for r in d["rows"]:
            name, qty, model, note = r[0], r[1], r[2], r[7]
            if not model:
                continue
            k = P.kind_of(name, "")
            if k not in ("switch", "poe"):
                continue
            # 「8+2口」「24+2口」取主口数（前面的数），不是上联口
            m = re.search(r"(\d+)\s*(?:\+\s*\d+\s*)?口", name)
            port = int(m.group(1)) if m else 0
            is_poe = bool(re.search(r"POE|Pi?o?E", name, re.I)) or k == "poe"
            feat = ln_feat.get(name, "")
            # 先判主体口速率：写了「8个百兆电口+2个千兆上联」是百兆机，
            # 不能因为出现「千兆」二字就判成千兆（上联口速率 ≠ 接入速率）。
            if re.search(r"百兆|10/100M", feat) and not re.search(r"10/100/1000M", feat):
                tier = "百兆"
            elif re.search(r"千兆|1000M|10/100/1000M", feat):
                tier = "千兆"
            else:
                tier = ""
            spec_groups[(k, port, is_poe, tier)].append((name, qty, model))
        tier_bad = 0
        for key, items in spec_groups.items():
            models = {m for _, _, m in items if m}
            if len(models) > 1:
                tier_bad += 1
                k, port, poi, _tier = key
                print(f"⚠ 案例{case} 同类不同档：{k} {port}口 {'PoE' if poi else '非PoE'} {_tier or '未标明速率'} → {len(models)} 种型号")
                for nm, qty, m in items:
                    print(f"     ×{qty:<4} {m:<30} ← {nm}")
        if tier_bad:
            print()
        total += bad
        print(f"案例{case}: {len(d['rows'])} 行 / {len(groups)} 组，名称不一致 {bad} 组，档次不一致 {tier_bad} 组\n")
    print(f"合计不一致分组 {total}")


if __name__ == "__main__":
    main()
