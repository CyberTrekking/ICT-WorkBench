#!/usr/bin/env python3
"""产出引擎 Top1 预测，供 `eval_top1.py --predictions` 使用。

## 这个脚本是什么，不是什么

- **只读 golden 的「编号」与「需求原文」**，绝不读 `expected_top1`。读了答案再填预测，
  就是自证；`load_predictions` 的来源列能把「无 build、无时间戳」的手抄件挡住，
  但挡不住有来源的手抄件，所以这条纪律只能写在代码里、由人守住。
- 输出 `.local/predictions.csv`（业务数据，按 R-18 不进仓库）。

## 口径限定（必须跟着数字一起引用）

golden 200 条是**单点选型**题。需求原文 → 设备类别，目前由本脚本的规则桩给出：
引擎入口还没有「整段自然语言 → 单点 lines」的解析层（该层属 M3 内置最小模型的职责，
见 D-027）。所以这个成绩是**给定类别之后的选型层成绩**，不是端到端自然语言理解成绩。
把它当成「模型好不好」会误读；把它当成「选型规则对不对」才有意义。

用法：
  python3 scripts/gen_predictions.py            # 写 .local/predictions.csv
  python3 scripts/gen_predictions.py --dry-run  # 只打印统计，不落盘
"""

from __future__ import annotations

import argparse
import csv
import datetime as _dt
import hashlib
import subprocess
import sys
import warnings
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
sys.path.insert(0, str(ROOT / "spikes" / "pick"))

PROVENANCE_COLUMNS = ("build_id", "run_at", "weights_version")


def classify(text: str) -> str:
    """需求原文 → 引擎能吃的设备类别词（外部规则桩，不是引擎能力）。

    按「主体设备」判：最早出现的设备词决定。旧实现按固定顺序判断、交换机排在网关
    前面，「出口网关千兆电口至少10个，不然接完交换机就没口了」这类句子会被判成交换机
    （054 因此配了台接入交换机顶网关）。
    """
    hits = []
    for kw, kind in (("网桥", "网桥"), ("收发器", "光模块"), ("交换机", "交换机"),
                     ("一体机", "网关"), ("网关", "网关"),
                     ("总路由", "路由器"), ("路由器", "路由器")):
        i = text.find(kw)
        if i >= 0:
            hits.append((i, kind))
    if hits:
        return min(hits)[1]
    return "AP"


def build_id() -> str:
    try:
        sha = subprocess.check_output(
            ["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"], text=True
        ).strip()
        dirty = subprocess.check_output(
            ["git", "-C", str(ROOT), "status", "--porcelain"], text=True
        ).strip()
        return f"{sha}{'-dirty' if dirty else ''}"
    except Exception:
        return "no-git"


def weights_version() -> str:
    cfg = ROOT / "config" / "weights.yaml"
    if not cfg.exists():
        return "rules:no-weights-file"
    digest = hashlib.sha256(cfg.read_bytes()).hexdigest()[:8]
    return f"rules:{digest}"


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", default=str(ROOT / ".local" / "predictions.csv"))
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args(argv)

    warnings.filterwarnings("ignore")
    from golden_common import load_golden
    import pick_any as P

    items = load_golden()[0]
    bid, wv = build_id(), weights_version()
    run_at = _dt.datetime.now().astimezone().isoformat(timespec="seconds")

    rows = []
    empty = 0
    for item in items:
        # 只用这两列。expected_top1 在下面这行里也必须不出场。
        rid = str(item["编号"]).strip()
        demand = item["需求原文"] or ""
        kind = classify(demand)
        # D-395：单点选型按需求线索定产品线（强线索→睿网络、弱线索→厂商甲·线二、无线索→厂商甲·线二优先）
        result = P.compute_lines([{"name": kind, "feat": demand, "qty": "1"}], case="G", exp={},
                                 line_want=(P.line_hint(demand) or "__auto__"))
        picked = (result.get("rows") or [])
        model = str(picked[0][2]) if picked else ""
        if not model:
            empty += 1
        rows.append({"row_id": rid, "model": model, "build_id": bid,
                     "run_at": run_at, "weights_version": wv})

    print(f"预测 {len(rows)} 行，其中出不了型号 {empty} 行；build={bid} weights={wv}")
    if args.dry_run:
        return 0
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    with out.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=("row_id", "model") + PROVENANCE_COLUMNS)
        writer.writeheader()
        writer.writerows(rows)
    print(f"已写 {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
