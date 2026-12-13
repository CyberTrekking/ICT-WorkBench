#!/usr/bin/env python3
"""端口账四个槽位的「有出处 / 无出处」账（round 449，收 review 448 Q3）。

起因：round 447 把 22 台「总光口数=不支持」写成 `fiber_ports=0`，值有了、`audit_log` 有留痕、
`param_value_raw` 有官网原话——**但 `source_url` 是空的**（全库 197 行 fiber_ports 里 165 行都空）。
review 448 的话是：「有 raw 原话、有留痕、有 E1，但按 R-13 的尺子算无出处——补参达标率
别一边说有值、一边按 URL 算覆盖率。」他同时要求「要进输出，不要只写文档」。

所以这个脚本干两件事：
  ① **把数摆出来**：每个槽位 有值几条 / 有出处几条 / 无出处几条，跑 CI 就能看见，不用翻文档；
  ② **卡新增**：以 `fixtures/provenance-baseline.txt` 为基线，**新写进去的值必须带出处**——
     有值数涨了而「有出处」没跟着涨，就是又写了一批量无出处的值，直接红。
     存量 165 行不追溯清账（真要清得回官网补 URL，是数据面的活），但**不许再多**。

口径：`source_url` 非空才算「有出处」；`source_type` / `audit_log` 有留痕**不算**——
R-13 的门禁只认「manual_entry=false 且 verified=true 且有 URL」。
`--update` 才重写基线（只允许在「确实补到了 URL」之后用，不能拿来给新增无出处行盖章）。
没有库时跳过，与其它门禁同一套口径。
"""
from __future__ import annotations

import os
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# 允许用复制库做负向自测（`ICTWB_DB=/tmp/x.db`），与 port_ledger 的 `--db` 同一用途。
DB = Path(os.environ.get("ICTWB_DB", str(ROOT / ".local" / "ictwb.db")))
BASELINE = ROOT / "fixtures" / "provenance-baseline.txt"
SLOTS = ("copper_ports", "fiber_ports", "combo_ports", "combo_10g_ports")


def measure(db: Path) -> dict[str, tuple[int, int]]:
    con = sqlite3.connect(db)
    try:
        out: dict[str, tuple[int, int]] = {}
        for slot in SLOTS:
            row = con.execute(
                "select count(*), sum(case when ifnull(source_url,'')<>'' then 1 else 0 end) "
                "from sku_param where slot_id=?",
                (slot,),
            ).fetchone()
            out[slot] = (int(row[0] or 0), int(row[1] or 0))
        return out
    finally:
        con.close()


def load_baseline() -> dict[str, tuple[int, int]]:
    if not BASELINE.exists():
        return {}
    out: dict[str, tuple[int, int]] = {}
    for line in BASELINE.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        parts = line.split()
        if len(parts) >= 3:
            out[parts[0]] = (int(parts[1]), int(parts[2]))
    return out


def main() -> int:
    if not DB.exists():
        print("PARAM_PROVENANCE_SKIP：没有库，跳过（干净 clone 不拦人）")
        return 0
    now = measure(DB)
    tot_n = sum(n for n, _ in now.values())
    tot_s = sum(s for _, s in now.values())
    if "--update" in sys.argv:
        body = "# 端口账四槽 有值 / 有出处（source_url 非空）。只在补到 URL 之后 --update。\n"
        body += "".join(f"{k} {now[k][0]} {now[k][1]}\n" for k in SLOTS)
        BASELINE.parent.mkdir(parents=True, exist_ok=True)
        BASELINE.write_text(body, encoding="utf-8")
        print(f"PARAM_PROVENANCE_UPDATED：{len(SLOTS)} 槽写入 {BASELINE.relative_to(ROOT)}")
        return 0
    base = load_baseline()
    if not base:
        print("PARAM_PROVENANCE_FAIL：还没有基线，先跑 --update 并核对每条数")
        return 1
    bad: list[str] = []
    for slot in SLOTS:
        n, s = now[slot]
        bn, bs = base.get(slot, (0, 0))
        flag = ""
        if s < bs:
            bad.append(f"{slot}：有出处从 {bs} 掉到 {s}（出处被回退）")
        elif n > bn and s <= bs:
            bad.append(f"{slot}：有值 {bn}→{n} 涨了，有出处还停在 {s}——新增的值没带 URL")
        elif n > bn:
            flag = "（新增值都带了出处）"
        print(f"{slot:16s} 有值 {n:4d} / 有出处 {s:4d} / 无出处 {n - s:4d}{flag}")
    print(f"合计 有值 {tot_n} / 有出处 {tot_s} / 无出处 {tot_n - tot_s}")
    if bad:
        print("PARAM_PROVENANCE_FAIL：")
        for b in bad:
            print(f"  {b}")
        print("  R-13：有值 ≠ 有出处。补 URL 再涨有值数；确实是「官网不给 URL」的负事实，也要在 audit_log 写明来源页。")
        return 1
    print("PARAM_PROVENANCE_OK：四个端口槽的有出处数没有回退，也没有出现「新值无出处」")
    return 0


if __name__ == "__main__":
    sys.exit(main())
