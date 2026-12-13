#!/usr/bin/env python3
"""端口账三源对齐表（round 444）：官网 dump / 库 / 结果页，把「复用口」这三个口径摆在一张表上。

为什么需要：443 之前各处的复用口事实是分头验的——端口账查 dump↔库，结果页那一跳靠人肉看探针。
表的意义不是「好看」，而是任何一处对不上都能一眼指到是哪一跳断的：
  · dump 有、库里无 → 补参缺行（数据活）
  · 库里有、dump 无 → 来源不明（要么人工补录、要么官网改版）
  · 两边都有但数不同 → 口径冲突（必须先查清再谈计价）
  · 库里有、结果页不显示 → 展示缺口（round 444 前的状态）

`--write` 写到 `临时/port-ledger-three-source.tsv`（不进仓库：里面是真实型号与网站取值）。
"""
from __future__ import annotations

import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_port_ledger as ledger  # noqa: E402


def collect(db: Path) -> tuple[list[tuple], dict[str, int]]:
    conn = sqlite3.connect(str(db))
    data = ledger.load(conn)
    models = sorted(data) + sorted(r[0] for r in conn.execute("select sku_id from sku"))
    dumps, tens, _stats = ledger.dump_combo(models)
    db_combo = {m: v["combo_ports"] for m, v in data.items() if "combo_ports" in v}
    # round 446：万兆复用单列一栏。它今天 0 台，摆出来是为了「出现时会自己冒头」，
    # 而不是等有人想起来加一行——三源表的意义就是三个口径同处一张。
    db_combo10 = {m: v["combo_10g_ports"] for m, v in data.items() if "combo_10g_ports" in v}
    rows: list[tuple] = []
    stat = {"一致": 0, "仅库": 0, "仅官网": 0, "不一致": 0, "零值": 0}
    for model in sorted(set(db_combo) | set(dumps) | set(db_combo10) | set(tens)):
        have_db = db_combo.get(model)
        have_dump = dumps.get(model, (None, ""))[0]
        if have_db is not None and have_dump is not None:
            same = abs(float(have_db) - float(have_dump)) < 1e-9
            stat["一致" if same else "不一致"] += 1
            verdict = "一致" if same else "数不同"
        elif have_db is not None and float(have_db) == 0.0:
            # 0 值行等于「没有复用口」：留着只会让「13 台有复用口」这句话虚高，建议清理。
            stat["零值"] += 1
            verdict = "0 值行（等于无复用口，建议清理）"
        elif have_db is not None:
            stat["仅库"] += 1
            verdict = "库里独有（来源待查）"
        else:
            stat["仅官网"] += 1
            verdict = "官网有、库里无（缺行）"
        d10 = tens[model][0] if model in tens else "-"
        db10 = int(float(db_combo10[model])) if model in db_combo10 else "-"
        rows.append(
            (
                model,
                "-" if have_dump is None else int(have_dump),
                "-" if have_db is None else int(float(have_db)),
                dumps.get(model, (None, "-"))[1] or "-",
                d10,
                db10,
                "会（选中即打印端口账行）" if (have_db or model in db_combo10) else "不会",
                verdict,
            )
        )
    return rows, stat


def main() -> int:
    db, _explicit = ledger.db_path()
    if not db.exists():
        print(f"THREE_SOURCE_FAIL：没有库 {db}")
        return 1
    rows, stat = collect(db)
    header = (
        "型号", "官网 dump 复用口", "库 combo_ports", "官网依据",
        "官网 dump 万兆复用", "库 combo_10g_ports", "结果页", "判定",
    )
    if "--write" in sys.argv:
        out = Path("临时/port-ledger-three-source.tsv")
        out.parent.mkdir(exist_ok=True)
        out.write_text(
            "\t".join(header) + "\n" + "\n".join("\t".join(str(c) for c in r) for r in rows) + "\n",
            encoding="utf-8",
        )
        print(f"已写 {out}（{len(rows)} 行）")
    bad = stat["不一致"] + stat["仅官网"]
    print(
        "THREE_SOURCE_OK：" f"表 {len(rows)} 行｜一致 {stat['一致']} / 仅库 {stat['仅库']} / "
        f"仅官网 {stat['仅官网']} / 数不同 {stat['不一致']} / 零值 {stat['零值']}"
    )
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
