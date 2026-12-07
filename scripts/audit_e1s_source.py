#!/usr/bin/env python3
"""E1s 边的第二来源台账核验（V10-1）。

背景：T12 第 10 轮指出，42+6 条 E1s 边只能支撑「文字提到过这个 SKU」，
不能支撑「这块卡真能装进这台机箱」。要升 E1，必须拿到**第二个独立来源的断言**。

这条线最容易出的两种错，本脚本专门拦：
  ① 把「同框」当「断言」——订购表把授权和机型列在同一张表里，不等于写了「适用于」。
  ② 把渠道文案当厂商来源——京东/天猫的「适用于」是渠道抄写的，不算独立第二源。
两种都不许升 E1，只许记 result=no_assertion / channel_only。

另一种错是「试了忘了升级」：台账里 result=assertion_ok，边却还是 E1s
→ 报 STALE_E1S（可升级未升级），避免有人手工改过台账但没改边表。

用法：python3 scripts/audit_e1s_source.py [--ledger ...] [--edges ...]
"""
from __future__ import annotations

import argparse
import csv
from pathlib import Path

# 对外唯一写法（D-404）。历史数据（`.local/composition-edges.csv`）里仍写无连字符形式，
# 本脚本直读 CSV，必须自己归一；否则每条都判成「不是 E1s」。
E1S = "E1-s"
_ALIASES = {"E1s": E1S}


def _grade(raw) -> str:
    g = (raw or "").strip()
    return _ALIASES.get(g, g)

VALID_ATTEMPT = {"spec_api", "product_page", "order_table", "manual", "channel"}
VALID_RESULT = {"assertion_ok", "partial", "no_assertion", "no_page", "channel_only"}
# 这几种结果都不构成第二独立来源，不许把边升成 E1
NO_UPGRADE = {"no_assertion", "no_page", "channel_only"}


def _key(r: dict) -> tuple[str, str, str]:
    return (r["relation"].strip(), r["parent_sku"].strip(), r["child_sku"].strip())


def audit(ledger_path: Path, edges_path: Path) -> dict:
    led: list[dict] = []
    bad: list[str] = []
    if ledger_path.is_file():
        for r in csv.DictReader(open(ledger_path, encoding="utf-8")):
            if r.get("attempt") not in VALID_ATTEMPT:
                bad.append(f"{_key(r)} attempt 非法：{r.get('attempt')}")
            if r.get("result") not in VALID_RESULT:
                bad.append(f"{_key(r)} result 非法：{r.get('result')}")
            if not (r.get("source_url") or "").strip():
                bad.append(f"{_key(r)} 缺 source_url——没有 URL 的尝试等于没试")
            led.append(r)

    edges = {}
    if edges_path.is_file():
        for r in csv.DictReader(open(edges_path, encoding="utf-8")):
            edges[_key(r)] = r

    orphan = [k for k in {_key(r) for r in led} if k not in edges]
    not_e1s = [k for k in {_key(r) for r in led}
               if k in edges and _grade(edges[k].get("evidence_grade")) != E1S]
    # 只有真正拿到第二独立断言的才允许升级；混着一条 no_assertion 就不能算
    by_pair: dict[tuple, set] = {}
    for r in led:
        by_pair.setdefault(_key(r), set()).add(r["result"])
    stale = [k for k, rs in by_pair.items()
             if k in edges and _grade(edges[k].get("evidence_grade")) == E1S
             and "assertion_ok" in rs and not (rs & NO_UPGRADE)]

    tried = len(by_pair)
    ok = sum(1 for rs in by_pair.values() if "assertion_ok" in rs and not (rs & NO_UPGRADE))
    partial = sum(1 for rs in by_pair.values() if "partial" in rs)
    e1s_total = sum(1 for e in edges.values() if _grade(e.get("evidence_grade")) == E1S)
    return {
        "tried": tried, "assertion_ok": ok, "partial": partial,
        "e1s_total": e1s_total, "untried": max(0, e1s_total - tried),
        "bad": bad, "orphan": orphan, "not_e1s": not_e1s, "stale": stale,
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--ledger", default=".local/e1s-second-source.csv")
    ap.add_argument("--edges", default=".local/composition-edges.csv")
    a = ap.parse_args()
    r = audit(Path(a.ledger), Path(a.edges))
    print(f"E1s 第二来源：台账 {r['tried']} 组 / 断言成立 {r['assertion_ok']} / "
          f"部分支撑 {r['partial']}；E1s 边 {r['e1s_total']} 条，未试 {r['untried']}")
    for label, items in (("台账格式错", r["bad"]), ("台账指向不存在的边", r["orphan"]),
                         ("台账指向的边不是 E1s", r["not_e1s"]),
                         ("已得断言但仍记 E1s", r["stale"])):
        for x in items:
            print(f"  {label}：{x}")
    return 1 if (r["bad"] or r["orphan"] or r["not_e1s"] or r["stale"]) else 0


if __name__ == "__main__":
    raise SystemExit(main())
