#!/usr/bin/env python3
"""对 golden 未命中行做四桶分层，供修复排期与第 37 轮审查 §六 的机检口径使用。

分桶（按第 37 轮独立审查给出的口径，顺序即优先级）：
  ① 明文约束未解析——原文写了数字/口径，解析函数抽不出来
  ② 已解析但分支未消费——解析出来了，选型分支不读这个字段
  ③ 档位 / 预算 / 频段 / 形态选择缺陷——需要档位或形态字段才能判
  ④ 确属推断层缺口——原文没写，要由「终端数→端口数」「场景→速率档」推

只读，不改任何数据。输出 .local/miss-buckets.csv（业务数据，按 R-18 不进仓库）。

用法：
  python3 scripts/diagnose_miss.py            # 分桶并写 CSV
  python3 scripts/diagnose_miss.py --print     # 只打印统计与样例
"""

from __future__ import annotations

import argparse
import csv
import re
import sys
import warnings
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "spikes" / "pick"))

CN_NUM = {"零": 0, "一": 1, "两": 2, "二": 2, "三": 3, "四": 4, "五": 5,
          "六": 6, "七": 7, "八": 8, "九": 9, "十": 10}

# 明文硬约束线索（任一命中即「原文写过」）
CUES = [
    ("ports", r"(\d+)\s*个?\s*(?:千兆|百兆|2\.5G|万兆|10/100/1000)?\s*(?:电口|端口|接口)"),
    ("ports_rev", r"(?:电口|端口)[^，。;；]{0,8}?(?:至少|不少于|不低于|不小于|≥|大于等于|有)\s*(\d+)\s*个?"),
    ("sfp", r"SFP\+?\s*(?:光?口|端口)?[^，。;；]{0,8}?(?:至少|不少于|不低于|≥)\s*(\d+)"),
    ("pps", r"包转发率[^0-9]{0,10}([\d.]+)\s*Mpps"),
    ("poe_w", r"PoE\s*(?:输出)?功率[^0-9]{0,10}([\d.]+)\s*W"),
    ("rate", r"(?:无线|整机|接入)?\s*速率[^0-9]{0,10}([\d.]+)\s*[GM]bps"),
    ("band", r"(2\.4\s*GHz|5\s*GHz)"),
    ("speed", r"(2\.5G|百兆|千兆|万兆)"),
    ("form", r"(机架|上架|机柜|导轨|桌面|塑壳|壁挂)"),
    ("cn_num", r"([零一两二三四五六七八九十]+)\s*(?:来)?\s*(?:路|个|台|间|层)"),
]


def has(t: str, pat: str) -> bool:
    return bool(re.search(pat, t, re.I))


def bucket_of(text: str, pf: dict, kind: str, spec: dict) -> tuple[str, list[str]]:
    """返回 (桶, 命中的线索名列表)。"""
    t = text or ""
    cues = [name for name, pat in CUES if has(t, pat)]
    pf_ok = any(pf.values())

    # ② 已解析但分支未消费：需按「当前分支是否真的读了这个字段」判。
    # 2026-12-07 起 router 分支已消费 ge/xs/sfp 与无线速率，故网关/路由器读到值仍不命中
    # 属档位选择问题，归 ③，不能再用 ② 记账。

    # ② 已解析但分支仍未消费：PoE 单口功率（「单口最大PoE输出功率至少30W」）当前无数可校验
    if re.search(r"单口.{0,6}PoE.{0,6}功率[^0-9]{0,8}(\d+)\s*W", t, re.I):
        return "②已解析未消费", cues

    # ③ 档位 / 预算 / 频段 / 形态
    if has(t, r"(2\.5G|百兆)") or has(t, r"PoE\s*(?:输出)?功率.?\s*\d+\s*W") or has(t, r"(机架|上架|机柜|导轨)"):
        return "③档位形态预算", cues
    if kind == "AP" and (has(t, r"2\.4\s*GHz|5\s*GHz") or has(t, r"速率.?\s*[\d.]+\s*[GM]bps")):
        return "③档位形态预算", cues

    # ① 明文约束未解析
    if any(k in cues for k in ("ports", "ports_rev", "sfp", "pps", "poe_w", "rate")) and not pf_ok:
        return "①明文未解析", cues

    # ④ 推断层：只有中文数词 / 场景 / 终端数
    if "cn_num" in cues or has(t, r"台(?:电脑|机器|学生机|终端)") or has(t, r"摄像头|监控|AP"):
        return "④推断层", cues
    return "④推断层", cues


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", default=str(ROOT / ".local" / "miss-buckets.csv"))
    ap.add_argument("--print", action="store_true", dest="do_print")
    args = ap.parse_args(argv)

    warnings.filterwarnings("ignore")
    from golden_common import load_golden
    import pick_any as P
    from gen_predictions import classify  # 与评测入口同一条桩，避免口径漂移

    items = load_golden()[0]
    pred = {}
    with (ROOT / ".local" / "predictions.csv").open(encoding="utf-8") as fh:
        for r in csv.DictReader(fh):
            pred[str(r["row_id"]).strip()] = (r.get("model") or "").strip()

    rows, stat = [], {}
    for it in items:
        rid = str(it["编号"]).strip()
        text = it["需求原文"] or ""
        exp = str(it["expected_top1"]).strip()
        got = pred.get(rid, "")
        if got == exp:
            continue
        kind = classify(text)
        pf = P.ports_from_feat(text)
        spec = P.B.parse_spec(text)
        b, cues = bucket_of(text, pf, kind, spec)
        stat[b] = stat.get(b, 0) + 1
        rows.append({"row_id": rid, "kind": kind, "bucket": b, "cues": "/".join(cues),
                     "pf": f"ge{pf['ge']}/sfp{pf['sfp']}/xs{pf['xs']}",
                     "expected": exp, "got": got, "text": text[:120]})

    total = len(rows)
    print(f"未命中 {total} 条；分桶：")
    for k in sorted(stat):
        print(f"  {k}: {stat[k]} 条 ({stat[k] / max(total, 1) * 100:.1f}%)")

    if args.do_print:
        for b in sorted(stat):
            print(f"\n—— {b} ——")
            for r in [x for x in rows if x["bucket"] == b][:6]:
                print(f"  {r['row_id']} expect={r['expected']} got={r['got']} pf={r['pf']}")
                print(f"      {r['text'][:70]}")

    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("w", encoding="utf-8-sig", newline="") as fh:
        w = csv.DictWriter(fh, fieldnames=list(rows[0].keys()) if rows else ["row_id"])
        w.writeheader()
        w.writerows(rows)
    print(f"已写 {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
