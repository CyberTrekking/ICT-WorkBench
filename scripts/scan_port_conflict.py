#!/usr/bin/env python3
"""官网端口分项字段与「总光口数」的口径冲突筛查（v2）。

为什么要有这个脚本
------------------
一度想把「分项光口之和 == 总光口数」当成自洽校验的端口等式。实测并不成立，
而且**大部分不成立是我们自己的字段清单漏了项，不是官网缺参**。不把这两层分开，
校验器就会拿分项当物理口数，把 `MODEL-0120` 判成「只有 2 个光口」——
客户要 24 口时报「不够」，是**假淘汰**，方向反了（该放过的被拦）。

v2 相对 v1 的三处改动
---------------------
1. **补收录 combo 口**（`千兆光电复用口` / `万兆光电复用口`）。v1 漏了它，把 9 台
   本来能对上的机型（ES109DS V2、ES118S-LP、ES126S 系列、MODEL-0185*-P、MODEL-0666、
   RAP6260(G)）全判成字段缺失。
2. **补收录分光口**（`分光口数` / `2.5G SFP分光口`），且与 SFP 类**取大者不相加**。
   分光口是 SFP 口的子集：`MODEL-0167` 的 2 个口既是 2.5G SFP 又是分光口，
   官网分两个字段各记一遍。直接相加会重复（`MODEL-0149` 变 34、`MODEL-0174` 变 10）。
3. **「官网缺参」不再一刀切**：脚本只给机械分类与明细，**不内置归因结论**。
   `GAP` 类到底该怪官网模板、怪值填错、还是怪我们又漏了字段，由人看 `--detail`
   的「缺席字段 / 值为不支持的字段」两栏判定，结论写进 AGENTS.md L.31.4.9。

`MS` 的含义（用户 2026-12-03 当场确认 + 彩页佐证）
------------------------------------------------
**MS = 2.5G SFP 光口**，不是 Multi-Mode。型号名里 `4MS` = 4 个 2.5G SFP 口。
三方证据：
  - `MODEL-0193` 彩页：「4 个 1G/2.5G SFP 端口」/ 规格表「4个2.5G SFP端口」
  - `MODEL-0226` 产品页：「MODEL-0123（4个2.5G光口）五种业务板」
  - `SFP-2.5G-SM1310` 模块页的适配型号列表含 MODEL-0200 / MODEL-0123 /
    MODEL-0177 / MODEL-0157 —— 反向验证：2.5G 单模模块能插，
    说明那几个口就是 2.5G SFP 口。

combo 口的物理语义
------------------
`千兆光电复用口` 是**同一个物理口既能当电口又能当光口，不能同时用**。所以把它加进
光口侧能让 `总光口数` 对上，但 `总电口数` 也含它的电口侧（`ES126S V2`：百兆电口 24
+ combo 2 = 总电口 26）。配单时「可用口数」≠ 电口 + 光口。`MODEL-0204/8GT4XS`
等 3 台的官方原文「28（含 8 个光电复用口）」直接把这个口径写在了字段值里。

结论（配单判据该用哪一层）
--------------------------
- **物理口数量**：只信 `总光口数` / `总电口数`，且与型号名交叉核对。
- **速率**：只用二值判断（该机型有没有 ≥ 某速率的光口），**数量不作判据**。
- **`总光口数` 缺失或非数字**：报 `PORT_UNKNOWN`，不猜、不当 0。
- 端口真值在 `.local/board-ports.csv` / `port-profile.csv`，官网这组字段只作交叉核对。

两套账（V13-1）
---------------
`.local/spec-dump/` 按**文件**存，同一型号可能有多份（无前缀 / `MODEL-` 前缀各抓一次，
或重复抓）。所以「台数」有两个口径，**必须同时报，只报一个就是口径不明**：

  - **file 级**：dump 文件数，本期 186
  - **型号级**：按 `MODEL-` 前缀归一后去重，本期 177（9 组重复）

9 组构成：7 组是无前缀/有前缀双文件的模块化机箱（MODEL-0178 / MODEL-0180 / MODEL-0181 /
MODEL-0222 / MODEL-0229 / MODEL-0230 / MODEL-0232），2 组是同名重复抓（MODEL-0653 / MODEL-0659）。
去重取字段最多的那份（模块化机箱那条往往一份是空表）。`--dups` 列出全部重复组。

用法：
  python3 scripts/scan_port_conflict.py            # 汇总
  python3 scripts/scan_port_conflict.py --detail   # 逐台列出
  python3 scripts/scan_port_conflict.py --dups     # 列出重复抓的型号
"""

from __future__ import annotations

import argparse
import glob
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DUMP = ROOT / ".local" / "spec-dump"

SC_FIELDS = ["千兆SC光口", "百兆SC光口", "2.5G SC光口", "千兆SC上联分光口", "2.5G SC上联分光口"]
RATE_FIELDS = ["千兆SFP光口", "2.5G SFP光口", "万兆SFP+光口", "25G SFP光口", "40G SFP光口", "100G SFP光口"]
COMBO_FIELDS = ["千兆光电复用口", "万兆光电复用口"]
SPLIT_FIELDS = ["分光口数", "2.5G SFP分光口"]  # 同一批口的两种写法，取大者
DEAD = {"", "-", "不支持", "无", "0"}

EXACT = re.compile(r"^\s*(\d+)\s*$")
LEAD = re.compile(r"^\s*(\d+)")


def num(v: str | None) -> int:
    """字段值转数量。只认纯数字，'2.5G' 之类不猜。"""
    if v is None:
        return 0
    m = EXACT.match(str(v))
    return int(m.group(1)) if m else 0


def load() -> list[dict]:
    out = []
    for f in sorted(glob.glob(str(DUMP / "*.json"))):
        items = (json.load(open(f)).get("data") or {}).get("specItems") or []
        if not items:
            continue
        kv: dict[str, str] = {}
        keys: set[str] = set()
        raw_total: str | None = None
        for x in items:
            t = (x.get("title") or "").strip()
            v = (x.get("val") or "").strip()
            if not t:
                continue
            keys.add(t)
            if t == "总光口数":
                raw_total = v
                continue
            if v not in DEAD:
                kv.setdefault(t, v)
        if raw_total is None:
            continue
        out.append(
            {
                "model": items[0].get("productModel") or Path(f).stem,
                "kv": kv,
                "keys": keys,
                "raw_total": raw_total,
                "n_fields": len(kv) + 1,
            }
        )
    return out


def norm_model(m: str) -> str:
    """型号归一：去 `MODEL-` 前缀、去空白、转大写。仅用于去重，不改展示名。"""
    m = re.sub(r"^MODEL-", "", str(m or "").strip(), flags=re.I)
    return re.sub(r"\s+", "", m).upper()


def dedupe(recs: list[dict]) -> tuple[list[dict], dict[str, list[str]]]:
    """同一型号有多份 dump 时只留一份（字段最多的），返回 (去重后, 重复组)。

    为什么要去重：`.local/spec-dump/` 是按文件存的，无前缀与 `MODEL-` 前缀会各抓一份，
    还有重复抓的。直接数文件会把同一台机器算两次，报出去的「台数」就没有唯一含义。
    """
    groups: dict[str, list[dict]] = {}
    for r in recs:
        groups.setdefault(norm_model(r["model"]), []).append(r)
    out, dups = [], {}
    for k, g in groups.items():
        pick = max(g, key=lambda x: x["n_fields"])
        if len(g) > 1:
            dups[k] = [x["model"] for x in g]
        pick = dict(pick)
        pick["_dup_files"] = len(g)
        out.append(pick)
    return out, dups


def classify(rec: dict) -> tuple[str, int | None, dict]:
    """返回 (分类, 总光口数, 各项明细)。分类 OK* 不报为冲突。"""
    kv, total_raw = rec["kv"], rec["raw_total"]
    total = None if not EXACT.match(total_raw) else int(EXACT.match(total_raw).group(1))

    sc = sum(num(kv.get(k)) for k in SC_FIELDS)
    sfp = sum(num(kv.get(k)) for k in RATE_FIELDS)
    combo = sum(num(kv.get(k)) for k in COMBO_FIELDS)
    split = max([num(kv.get(k)) for k in SPLIT_FIELDS] + [0])
    got = sc + combo + max(sfp, split)
    det = {"sc": sc, "sfp": sfp, "combo": combo, "split": split, "got": got}

    if total is None:
        # 「总光口数」不是纯数字时，三种情况处置完全不同，不能混成一堆
        raw = total_raw
        if LEAD.match(raw) and len(raw) > len(LEAD.match(raw).group(1)) + 1:
            return "TOTAL_ANNOTATED", None, det  # 「28（含8个光电复用口）」有数字带说明
        if any(w in raw for w in ("业务卡", "板卡", "插槽", "确定个数")):
            return "TOTAL_MODULAR", None, det  # 模块化机箱，端口由板卡决定，不判
        if "不支持" in raw:
            return "TOTAL_NO_PORT", None, det  # AP/RAP/NBC，本来没光口
        return "TOTAL_NOT_NUMERIC", None, det
    if sc + sfp == total:
        return "OK", total, det
    if sc + combo + sfp == total:
        return "OK_COMBO", total, det
    if sc + max(sfp, split) == total:
        return "OK_SPLIT", total, det
    if got == total:
        return "OK_BOTH", total, det
    if total == 0 and (sc + sfp + combo + split) > 0:
        return "TOTAL_SUSPECT", total, det
    if got > total:
        return "RATE_OVERLAY", total, det
    if len(kv) <= 2:
        return "TOTAL_ONLY", total, det
    return "GAP", total, det


def hint(rec: dict) -> str:
    """GAP 台数的可核查线索：哪些端口字段名缺席、哪些存在但值为不支持。"""
    keys, kv = rec["keys"], rec["kv"]
    core = ["千兆SFP光口", "2.5G SFP光口", "万兆SFP+光口"]
    absent = [k for k in core if k not in keys]
    dead = [k for k in core if k in keys and k not in kv]
    parts = []
    if absent:
        parts.append(f"无字段名{absent}")
    if dead:
        parts.append(f"值为不支持{dead}")
    return "；".join(parts) or "分项对不上但字段齐"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--detail", action="store_true")
    ap.add_argument("--dups", action="store_true", help="列出重复抓的型号（同一型号多份 dump）")
    a = ap.parse_args()

    raw = load()
    recs, dups = dedupe(raw)
    if a.dups:
        print(f"重复抓的型号 {len(dups)} 组（file 级 {len(raw)} → 型号级 {len(recs)}）")
        for k, v in sorted(dups.items()):
            print(f"  {k:<28} {v}")
        return 0

    buckets: dict[str, list[dict]] = {}
    for r in recs:
        c, total, det = classify(r)
        r["_c"], r["_total"], r["_det"] = c, total, det
        buckets.setdefault(c, []).append(r)

    def n(k: str) -> int:
        return len(buckets.get(k) or [])

    conflict = n("RATE_OVERLAY") + n("TOTAL_SUSPECT") + n("TOTAL_ONLY") + n("GAP")
    numeric = sum(1 for r in recs if r["_total"] is not None)
    print(f"规格表里有『总光口数』字段：file 级 {len(raw)} 份 / 型号级 {len(recs)} 个"
          f"（{len(dups)} 组重复抓，--dups 看明细）")
    print(f"型号级里纯数字 {numeric} 个；分项对不上 {conflict} 个\n")

    print("口径归因（v1 会把 OK_COMBO / OK_SPLIT 误报成缺参）")
    for k, desc in (
        ("OK", "SC+SFP 直接对上"),
        ("OK_COMBO", "补『光电复用口』后对上"),
        ("OK_SPLIT", "分光口取大者（不与 SFP 相加）后对上"),
        ("OK_BOTH", "combo 与分光都补上后对上"),
    ):
        if n(k):
            print(f"  {k:<14} {n(k):>3} 台    {desc}")
    print()

    for k, desc in (
        ("RATE_OVERLAY", "速率分层字段重复计同一批口"),
        ("TOTAL_SUSPECT", "总光口数与分项矛盾"),
        ("TOTAL_ONLY", "整份规格只有总数（多为模块/板卡）"),
        ("GAP", "分项确实不够，看 detail 判归因"),
        ("TOTAL_ANNOTATED", "总数带括号说明（官方自述口径，数字可提但须带说明）"),
        ("TOTAL_MODULAR", "模块化机箱，端口由插的板卡决定，不判"),
        ("TOTAL_NO_PORT", "确无光口的产品（AP/RAP/NBC），合理"),
        ("TOTAL_NOT_NUMERIC", "其它占位文本，按 PORT_UNKNOWN 处理"),
    ):
        v = buckets.get(k) or []
        if not v:
            continue
        print(f"{k}（{len(v)} 台）— {desc}")
        for r in v:
            d = r["_det"]
            t = r["_total"] if r["_total"] is not None else r["raw_total"]
            print(
                f"  {r['model']:<32} 总={str(t):<26} SC={d['sc']} SFP={d['sfp']} "
                f"combo={d['combo']} 分光={d['split']} → {d['got']}"
            )
            if a.detail and k in ("GAP", "RATE_OVERLAY", "TOTAL_SUSPECT"):
                print(f"      线索: {hint(r)}")
        print()

    print("结论：物理口数量只信『总光口数』；速率只用二值；总光口数缺失或非数字报 PORT_UNKNOWN，不猜。")
    print("GAP 类不等于『官网缺参』——先看线索栏，再判是模板缺项、值填错，还是我们又漏了字段。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
