#!/usr/bin/env python3
"""统计 SC 固化光口判据（SUSPECT_FIXED_OPTICAL_UPLINK）在全量 spec-dump 上的成绩。

判据：SC 类光口 > 0 且 SFP 类光口 = 0
用途：回答「这个启发式换机型还能不能命中」，需要两个数：
  - 召回：全库有多少台符合该形态（命中几台）
  - 误报：命中的机型里，有多少其实不是固化口（靠「光口工作波长」等旁证交叉检验）

只读 .local/spec-dump，不写任何业务文件。
"""

from __future__ import annotations

import csv
import glob
import json
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCAL = ROOT / ".local"
DUMP = LOCAL / "spec-dump"

# SC 类口径：**同一物理结构在参数表里有三种写法**，缺一种就漏报。
# ① 通用写法（交换机 / 收发器 / ONU）：千兆SC光口 / 百兆SC光口 / 2.5G SC光口
# ② 光 AP 写法（APF 系列）：千兆SC上联分光口 / 2.5G SC上联分光口
#   —— 第一版只写了 ①，导致 APF1250/1250-S/1261(MG)/2261(MG) 四台全漏（已修）
# ③ 上联口描述（兜底）：上联口 文本里带 "SC"
# 注意：SPL 分路器虽然有 SC 口，但参数表不按端口计（67 字段无光口计数），
#      判据抓不到它们是正常的，不是漏报——它们的 role 本就不该是 finished。
SC_FIELDS = [
    "千兆SC光口", "百兆SC光口", "2.5G SC光口",
    "千兆SC上联分光口", "2.5G SC上联分光口",
]
SFP_FIELDS = [
    "千兆SFP光口", "万兆SFP+光口", "25G SFP光口",
    "40G SFP光口", "100G SFP光口", "2.5G SFP光口",
]


def num(v) -> int:
    try:
        return int(str(v).strip())
    except (TypeError, ValueError):
        return 0


def load_roles() -> dict[str, str]:
    f = LOCAL / "roles-266.csv"
    if not f.is_file():
        return {}
    with f.open(encoding="utf-8", newline="") as fh:
        return {r["产品型号"].strip(): (r.get("建议角色") or "").strip() for r in csv.DictReader(fh)}


def main() -> int:
    roles = load_roles()
    files = sorted(glob.glob(str(DUMP / "*.json")))
    rows = []
    seen_model: dict[str, dict] = {}
    for f in files:
        try:
            d = json.load(open(f, encoding="utf-8"))
        except json.JSONDecodeError:
            continue
        items = (d.get("data") or {}).get("specItems") or []
        # 真名从 json 内容取：文件名里的 `/` 被替换成 `_`，靠文件名会对不上 roles
        raw = (items[0].get("productModel") if items else "") or ""
        model = raw[3:] if raw.upper().startswith("MODEL-") else raw
        if not model:
            model = os.path.basename(f)[:-5]
        g = {it.get("title"): it.get("val") for it in items}
        sc = sum(num(g.get(k)) for k in SC_FIELDS)
        # 兜底：上联口字段是文本（如 "1 x 千兆SC分光口"），前面都在 0 时才用
        if sc == 0 and "SC" in str(g.get("上联口") or "").upper():
            sc = 1
            sc_from_text = True
        sfp = sum(num(g.get(k)) for k in SFP_FIELDS)
        tot = num(g.get("总光口数"))
        if sc == 0 and sfp == 0:
            continue
        # 同一型号可能有两份 dump（旧的手工命名 MODEL-0653.json + 新的 MODEL-0629.json），
        # 按 productModel 去重，保留字段更多的那份
        if model in seen_model:
            if len(items) <= seen_model[model]["_n"]:
                continue
            rows = [r for r in rows if r["model"] != model]  # 新的一份更全，替换旧的
        seen_model[model] = {"_n": len(items)}
        rows.append({
            "model": model,
            # roles 表里型号带 MODEL- 前缀，两种写法都试
            "role": roles.get(model) or roles.get(f"MODEL-{model}") or "?" ,
            "sc": sc,
            "sfp": sfp,
            "optical_total": tot,
            "copper": num(g.get("总电口数")),
            "poe": num(g.get("PoE供电接口数")),
            "wavelength": str(g.get("光口工作波长") or "").replace("\n", " ")[:40],
            "has_wavelength": bool(str(g.get("光口工作波长") or "").strip()
                                   and str(g.get("光口工作波长")).strip() != "不支持"),
        })

    pure = [r for r in rows if r["sc"] > 0 and r["sfp"] == 0]
    mixed = [r for r in rows if r["sc"] > 0 and r["sfp"] > 0]
    sfp_only = [r for r in rows if r["sc"] == 0 and r["sfp"] > 0]

    print(f"dump 总数 {len(files)}；含光口字段的 {len(rows)}")
    print(f"  纯 SC 固化口（判据命中）: {len(pure)}")
    print(f"  SC + SFP 混合           : {len(mixed)}")
    print(f"  纯 SFP 笼（判据不命中） : {len(sfp_only)}")

    print("\n=== 判据命中明细（SC>0 且 SFP=0）===")
    hdr = f"{'model':30s} {'role':18s} {'SC':>3s} {'光口':>4s} {'电口':>4s} {'PoE':>4s}  波长旁证"
    print(hdr)
    for r in sorted(pure, key=lambda x: (-x["sc"], x["model"])):
        caveat = "有固定波长→支持『内置』" if r["has_wavelength"] else "无波长字段→只算『SC 口』"
        print(f"{r['model']:30s} {r['role']:18s} {r['sc']:3d} {r['optical_total']:4d} "
              f"{r['copper']:4d} {r['poe']:4d}  {caveat}")

    print("\n=== 混合型（既报 SC 又报 SFP，不能一刀切）===")
    for r in mixed:
        print(f"{r['model']:30s} {r['role']:18s} SC={r['sc']} SFP={r['sfp']} 光口={r['optical_total']}")

    # 一致性校验：总光口数 是否 = SC + SFP
    bad = [r for r in rows if r["sc"] + r["sfp"] != r["optical_total"]]
    print(f"\n=== 自洽校验：SC+SFP == 总光口数 → 不符 {len(bad)} / {len(rows)} ===")
    for r in bad[:12]:
        print(f"  {r['model']:30s} SC={r['sc']} SFP={r['sfp']} 总={r['optical_total']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
