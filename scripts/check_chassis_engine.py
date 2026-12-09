#!/usr/bin/env python3
"""机框主控方案门禁（D-556）。

判据只有一条：**凡是官网写了 ≥2 个业务接口板插槽的成品，都必须有一个能装出来的办法**——
要么有 `engine_for` 边（买独立主控卡），要么在免主控名单（官网本来没有主控槽），
要么在业务板兼任名单（官网说任意业务板插 slot1 即是主控）。

三条都不命中 = 这台机器既不能装配、也不该当整机卖（6 个业务槽全空，卖的就是空壳价）。
它只能进 `.local/chassis-known-gap.tsv` 作为**已登记的已知缺口**；不在名单里就是新缺口，门禁红。

为什么要单独一条门禁：round198 审查发现，这类机型在引擎里是「不入池也不剔」——
装配侧因为「没有主控就不出价」静默跳过，普通池因为「没有装配路径就不剔除」留着，
两头都能碰到。引擎侧已经改成「真机框一律不进普通池 + 点名」，
这条门禁负责防它再从别的地方漏回来（比如新导入一批型号）。
"""
import re
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DB = ROOT / ".local" / "ictwb.db"
NO_ENGINE = ROOT / ".local" / "chassis-no-engine.tsv"
SHARED = ROOT / ".local" / "chassis-shared-engine.tsv"
KNOWN_GAP = ROOT / ".local" / "chassis-known-gap.tsv"


def names(path):
    if not path.exists():
        return set()
    out = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        out.add(re.sub(r"\s+", "", line.split("\t")[0]).upper())
    return out


def main():
    if not DB.exists():
        print(f"CHASSIS_ENGINE_SKIP: 没有 {DB}（开源版首次运行），跳过")
        return 0
    db = sqlite3.connect(DB)
    rows = db.execute(
        """
        SELECT s.sku_id, p.param_value_raw
          FROM sku s JOIN sku_param p ON p.sku_model = s.sku_id
         WHERE s.role = 'finished' AND p.slot_id = 'card_slots'
        """
    ).fetchall()
    engine_parents = {
        r[0] for r in db.execute("SELECT parent_sku FROM composition_edge WHERE relation = 'engine_for'")
    }
    no_engine = names(NO_ENGINE)
    shared = names(SHARED)
    known_gap = names(KNOWN_GAP)

    chassis, gaps = [], []
    for sku, raw in rows:
        # 只认「≥2 个业务接口板插槽」——带 1 个扩展槽的整机（防火墙等）不算机框
        m = re.search(r"(\d+)\s*个业务接口板插槽", raw or "")
        if not m or int(m.group(1)) < 2:
            continue
        chassis.append(sku)
        k = re.sub(r"\s+", "", sku).upper()
        ok = sku in engine_parents or k in no_engine or k in shared
        if not ok:
            gaps.append(sku)

    new_gaps = [g for g in gaps if re.sub(r"\s+", "", g).upper() not in known_gap]
    print(f"  机框（≥2 业务槽）：{len(chassis)} 台；无主控方案：{len(gaps)} 台；其中已登记缺口：{len(gaps) - len(new_gaps)} 台")
    for g in gaps:
        tag = "已知缺口" if re.sub(r"\s+", "", g).upper() in known_gap else "**新缺口**"
        print(f"    · {g}  —— {tag}")
    if new_gaps:
        print(f"CHASSIS_ENGINE_FAIL: {len(new_gaps)} 台机框没有主控方案且未登记（补 engine_for 边 / 免主控名单 / 兼任名单，或写进 {KNOWN_GAP.name}）")
        return 1
    print("CHASSIS_ENGINE_OK: 每台机框都有主控方案或已登记的已知缺口")
    return 0


if __name__ == "__main__":
    sys.exit(main())
