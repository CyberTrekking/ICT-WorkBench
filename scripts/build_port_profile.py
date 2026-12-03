#!/usr/bin/env python3
"""从官网参数页抽「已证的光口速率上界」，产出 .local/port-profile.csv。

为什么只抽「上界」不建完整速率剖面：
  MODEL-0120 型号名有 24 个 SFP，官网却写「千兆SFP光口=不支持」，
  而「总光口数=26」把 24 个光电复用口算进去了（第 12 轮已证「按类型求和不可靠」）。
  也就是说：某个速率档位写「不支持」**不代表**这机器没有该速率的物理口。
  因此这里只回答一个能站住的问题：「这台机器上，官方**逐字写明**了多少个某速率的光口」，
  取其中最高的一档作上界。低于上界的模块能不能插（降速、复用口兼容）——不判，不猜。

用法：python3 scripts/build_port_profile.py [--out .local/port-profile.csv]
"""
from __future__ import annotations

import argparse
import csv
import json
import re
from pathlib import Path

RATE_FIELDS = {
    "百兆SC光口": 0.1, "千兆SC光口": 1, "千兆SFP光口": 1,
    "2.5G SFP光口": 2.5, "2.5G SC光口": 2.5,
    "万兆SFP+光口": 10, "25G SFP光口": 25, "40G SFP光口": 40, "100G SFP光口": 100,
}


def _num(v: str) -> int:
    s = (v or "").strip()
    if not s or "不支持" in s:
        return 0
    m = re.search(r"\d+", s)
    return int(m.group()) if m else 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--spec-dump", default=".local/spec-dump")
    ap.add_argument("--out", default=".local/port-profile.csv")
    a = ap.parse_args()
    rows = []
    for f in sorted(Path(a.spec_dump).glob("*.json")):
        try:
            items = json.load(open(f))["data"]["specItems"]
        except Exception:
            continue
        vals = {}
        for it in items:
            t = str(it.get("title") or "").strip()
            if t in RATE_FIELDS or t in ("总光口数", "总电口数"):
                vals.setdefault(t, str(it.get("val") or ""))
        total = _num(vals.get("总光口数", ""))
        per = {t: _num(v) for t, v in vals.items() if t in RATE_FIELDS}
        proved = [g for t, g in RATE_FIELDS.items() if per.get(t, 0) > 0]
        # 「没有光口」和「没抓到」必须分开：前者是事实（纯电口板），后者是缺口。
        # 混成一个 0 会让下游把「确实没光口」当成「数据缺失」再报一次 UNKNOWN。
        copper = _num(vals.get("总电口数", ""))
        if total == 0 and not proved:
            if not copper:
                continue             # 电源 / 注入器：跟接口无关，不该进这张表
            state = "none"           # 纯电口板：官方明写总光口数为 0
        elif total and sum(per.values()) >= total:
            state = "known"
        elif not total and proved:
            state = "fixed"          # 机箱固化口：总数写「根据业务卡…」，档位写死（如 6206 的 8×万兆）
        elif total and not per:
            state = "unknown"        # 写了总数却一个速率档位都没有（MODEL-0123：总光口数=4，仅此一项）
        else:
            state = "ambiguous"      # 有复用口：档位分布不全，但上界仍是已证最高档
        model = f.stem
        rows.append({
            "model": model,
            "fiber_total": total,
            "sum_by_type": sum(per.values()),
            "max_rate_g": max(proved) if proved else "",
            "fiber_state": state,
            **{f"n_{t}": per.get(t, 0) for t in RATE_FIELDS},
            "source": "https://BRAND.com/anno/api/spec/specTable?productModel="
                      f"{model if model.startswith('MODEL-') else 'MODEL-' + model}&software=%E4%B8%8D%E6%B6%89%E5%8F%8A",
        })
    with open(a.out, "w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=list(rows[0].keys()))
        w.writeheader()
        w.writerows(rows)
    gap = [r["model"] for r in rows
           if r["fiber_state"] == "ambiguous" and r["sum_by_type"] > 0]
    by_state = {k: sum(1 for r in rows if r["fiber_state"] == k)
                for k in ("known", "fixed", "ambiguous", "unknown", "none")}
    print(f"port-profile {len(rows)} 台；有速率上界 {sum(1 for r in rows if r['max_rate_g'])} 台；"
          f"光口状态 known {by_state['known']} / fixed {by_state['fixed']} / "
          f"ambiguous {by_state['ambiguous']} / unknown {by_state['unknown']} / none {by_state['none']}")
    print(f"  按类型之和 < 总光口数（复用口）{len(gap)} 台：{gap}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
