#!/usr/bin/env python3
"""同档等价候选探测（D-395，REFERENCE，不作放行凭证）。

背景：D-019 明确本领域没有唯一正确答案；裁定表 equivalent_allowed 列 200 行全空，
同档换个型号在评测里一律算错，会把真实选型能力压低。用户 2026-12-07 拍板：
「同一档里几个型号都对，可以算互相替代，但必须标出差异」。

本脚本不替任何人登记等价关系（等价是人工裁定口径，机器代填等于造假），只做两件事：
1) 按可机检判据找出「引擎选的 vs 人选的」属同档的候选对，写出差异清单，供人工确认后回填；
2) 给出「若这些全部确认为等价」时的命中率上限，口径写死、可复算。

判据（全部来自 SKU 属性，可机检）：
  同 fam（都交换机/都 AP）+ 同形态（panel/outdoor 一致）+ 同产品线（line 一致）
  严口径：wifi 完全相同（含都为 0/None）
  宽口径：再放宽到 wifi 差 ≤ 20%、端口数差 ≤ 8、成本差 ≤ 30%

用法：
  python3 scripts/equiv_probe.py            # 打印统计
  python3 scripts/equiv_probe.py --write    # 另外写 .local/equiv-suggestions.csv
"""

from __future__ import annotations

import argparse
import csv
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "spikes" / "pick"))

from golden_common import load_golden  # noqa: E402


def _load_skus():
    import pick_engine as E

    return {s.model: s for s in E.load()}


def _diff(sp, se):
    """返回差异描述列表；空列表 = 无差异（同型号不可能走到这里）。"""
    out = []
    if sp.cost != se.cost:
        d = (se.cost or 0) - (sp.cost or 0)
        out.append(f"成本{'高' if d > 0 else '低'}{abs(d):.0f}元")
    if (sp.ports or 0) != (se.ports or 0):
        out.append(f"端口{(sp.ports or 0)}→{(se.ports or 0)}")
    if (sp.wifi or 0) != (se.wifi or 0):
        out.append(f"速率{(sp.wifi or 0)}→{(se.wifi or 0)}M")
    if sp.model.rstrip("0123456789 ")[:8] != se.model.rstrip("0123456789 ")[:8]:
        out.append("代次/型号族不同")
    return out or ["仅型号串不同"]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true")
    args = ap.parse_args()

    items = {str(r["编号"]): r for r in load_golden()[0]}
    S = _load_skus()
    miss_path = ROOT / ".local" / "miss-queue.csv"
    if not miss_path.exists():
        print("缺 .local/miss-queue.csv，先跑 gen_predictions.py + eval_top1.py")
        return 2
    miss = list(csv.DictReader(miss_path.open(encoding="utf-8")))

    strict, loose, rows = 0, 0, []
    for r in miss:
        exp = (items.get(r["row_id"]) or {}).get("expected_top1") or ""
        sp, se = S.get(r["predicted"]), S.get(exp)
        if not sp or not se:
            continue
        if sp.fam != se.fam or (sp.panel, sp.outdoor) != (se.panel, se.outdoor):
            continue
        if (sp.line or "") != (se.line or ""):
            continue
        strict_ok = (sp.wifi or 0) == (se.wifi or 0)
        wifi_gap = abs((sp.wifi or 0) - (se.wifi or 0)) / max(se.wifi or 1, 1)
        port_gap = abs((sp.ports or 0) - (se.ports or 0))
        cost_gap = abs((sp.cost or 0) - (se.cost or 0)) / max(se.cost or 1, 1)
        loose_ok = wifi_gap <= 0.20 and port_gap <= 8 and cost_gap <= 0.30
        if not (strict_ok or loose_ok):
            continue
        if strict_ok:
            strict += 1
        else:
            loose += 1
        rows.append({
            "row_id": r["row_id"],
            "引擎选": r["predicted"],
            "人工选": exp,
            "口径": "严（速率完全相同）" if strict_ok else "宽（速率≤20%、端口≤8、成本≤30%）",
            "差异": "；".join(_diff(sp, se)),
            "需人工确认": "是",
        })

    total = len(miss)
    hit = 200 - total
    print(f"miss 总数: {total}  当前命中: {hit}/200 ({hit/200:.1%})")
    print(f"同档候选对（严）: {strict}")
    print(f"同档候选对（宽，不含严）: {loose}")
    print(f"若全部确认为等价，命中上限: {hit + strict + loose}/200 "
          f"({(hit + strict + loose)/200:.1%})")
    print("口径为 REFERENCE：等价关系须人工逐条确认后回填裁定表，脚本不代填、不作放行凭证。")

    if args.write and rows:
        out = ROOT / ".local" / "equiv-suggestions.csv"
        with out.open("w", encoding="utf-8-sig", newline="") as f:
            w = csv.DictWriter(f, fieldnames=list(rows[0].keys()))
            w.writeheader()
            w.writerows(rows)
        print(f"已写 {out}（{len(rows)} 行，供人工确认）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
