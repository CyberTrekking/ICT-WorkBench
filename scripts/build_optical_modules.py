#!/usr/bin/env python3
"""
从报价单抽光模块属性表（速率 / 系列 / 介质），供端口匹配使用。

为什么不做机型级边（optical_module_for 的真实边数 = 0，不是缺数据）：
  官网对光模块只描述「封装 + 速率 + 波长 + 距离」，对交换机只描述「有几个 SFP+ 口」。
  没有任何一处写「这个模块配那台机型」。硬建 266 × 20 条边全是推断，撞 R-13（无出处）。
  模块与机型的对应是**端口类型匹配**（SFP/SFP+/SFP28 封装 + 速率），不是组合依赖。
  所以本表只产出模块属性，边由「板卡/机箱的端口类型」在装配时匹配。

速率判定的坑（实测踩到）：只认数字 `10G` 会把 `SFP+MM850`（描述写「万兆」）判成 1G，
  于是万兆口配上千兆模块——过配看不出、欠配看不出的那种错。
  必须同时认中文「万兆 / 千兆」与数字 `10G / 1G`，并用型号名里的 `SFP+ / SFP28` 兜底。
"""
from __future__ import annotations

import csv
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCAL = ROOT / ".local"
ROLES = LOCAL / "roles-266.csv"
OUT = LOCAL / "optical-modules.csv"

COLUMNS = ["model", "rate", "series", "medium", "note"]


def rate_of(name: str, desc: str) -> str:
    text = f"{name} {desc}"
    for token, val in (("100G", "100G"), ("40G", "40G"), ("25G", "25G"),
                       ("10G", "10G"), ("万兆", "10G"),
                       ("2.5G", "2.5G"), ("2.5千兆", "2.5G"),
                       ("千兆", "1G"), ("1G", "1G")):
        if token in text:
            return val
    if re.search(r"(^|-)GE(-|$)", name):   # GE = Gigabit Ethernet，型号名里的段
        return "1G"
    if name.startswith(("SFP+", "SFP28")):
        return "10G" if name.startswith("SFP+") else "25G"
    return "?"


def series_of(name: str, desc: str) -> str:
    if "工业级" in desc or name.startswith("MODEL-0233"):
        return "industrial"
    if name.startswith("OM-"):
        return "OLT-PON"
    if name.startswith("OS-"):
        return "ONU-PON"
    return "general"


def medium_of(name: str, desc: str) -> str:
    if "单模" in desc or re.search(r"SM\d{4}", name):
        return "SM"
    if "多模" in desc or re.search(r"MM\d{3}", name):
        return "MM"
    return "?"


def main() -> int:
    rows = list(csv.DictReader(open(ROLES, encoding="utf-8-sig")))
    mods = [r for r in rows if (r["建议角色"] or "").strip() == "subassembly-optical"]

    out = []
    for r in mods:
        name = (r["产品型号"] or "").strip()
        desc = (r["产品描述"] or "").strip()
        rate, series, medium = rate_of(name, desc), series_of(name, desc), medium_of(name, desc)
        note = ""
        if series == "industrial":
            note = "工业温度档；机型级对应未取证"
        elif series in ("OLT-PON", "ONU-PON"):
            note = "PON 侧分光模块；须与 OLT/ONU 侧成对使用"
        elif medium == "SM" and not desc:
            note = "介质由型号名判定"
        out.append({"model": name, "rate": rate, "series": series,
                    "medium": medium, "note": note})

    # 断言：SFP+ 封装不得判成 1G；未知速率必须为 0
    bad = [e for e in out if e["model"].startswith("SFP+") and e["rate"] != "10G"]
    unknown = [e for e in out if e["rate"] == "?" or e["medium"] == "?"]
    if bad or unknown:
        print(f"[FATAL] 速率/介质判定异常：SFP+ 非 10G {len(bad)} 条，未知 {len(unknown)} 条")
        for e in (bad + unknown)[:5]:
            print("  ", e)
        return 2

    with open(OUT, "w", newline="", encoding="utf-8") as fh:
        w = csv.DictWriter(fh, fieldnames=COLUMNS)
        w.writeheader()
        w.writerows(sorted(out, key=lambda x: (x["series"], x["rate"], x["model"])))
    print(f"光模块 {len(out)} 条 → {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
