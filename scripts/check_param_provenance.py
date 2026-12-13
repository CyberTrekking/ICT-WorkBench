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
        # round 450（review 449 Q3）：`--update` 不许当洗白口——先把逐槽「旧 → 新」打出来，
        # 只要有一个槽的无出处条数变多就拒绝写基线（那等于给「新值不带 URL」盖章）。
        old = load_baseline()
        if old:
            worse = []
            for slot in SLOTS:
                n, s = now[slot]
                bn, bs = old.get(slot, (0, 0))
                print(f"  {slot:16s} 有值 {bn}→{n} / 有出处 {bs}→{s} / 无出处 {bn - bs}→{n - s}")
                if (n - s) > (bn - bs):
                    worse.append(slot)
            if worse:
                print("PARAM_PROVENANCE_REFUSE：这几个槽的无出处条数变多了，不给写基线——先补 URL：")
                for w in worse:
                    print(f"  {w}")
                return 1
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
    # round 450（review 449 唯一的洞）：449 的判据是 `elif n > bn:` —— 只看「有没有涨」，
    # **没比「无出处的那部分涨没涨」**。实测插 3 条（2 条无 URL、1 条有 URL）：
    # 有值 197→200、有出处 32→33、无出处 165→167，脚本照样印「新增值都带了出处」并 rc=0。
    # 一句假话，而且是**打印出来的结论**，不是沉默。
    # 现在改成比「无出处数」：只要无出处条数比基线多，就红。这比「比两个 delta」更稳——
    # 它同时挡住「涨 3 / 有出处涨 1」和「涨 3 / 有出处涨 3 但把原有出处的两条删了」这种掩盖。
    bad: list[str] = []
    for slot in SLOTS:
        n, s = now[slot]
        bn, bs = base.get(slot, (0, 0))
        dn, ds = n - bn, s - bs
        dmiss = (n - s) - (bn - bs)
        if ds < 0:
            bad.append(f"{slot}：有出处从 {bs} 掉到 {s}（出处被回退）")
        elif dmiss > 0:
            bad.append(
                f"{slot}：无出处从 {bn - bs} 涨到 {n - s}（+{dmiss}）"
                f"——有值 +{dn}、有出处只 +{ds}，新增的值里有没有 URL 的"
            )
        elif dn or ds:
            print(f"{slot:16s} 有值 {bn}→{n} / 有出处 {bs}→{s}（新增的值都带了出处）")
        print(f"{slot:16s} 有值 {n:4d} / 有出处 {s:4d} / 无出处 {n - s:4d}")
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
