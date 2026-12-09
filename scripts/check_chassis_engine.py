#!/usr/bin/env python3
"""机框主控方案门禁（D-556）。

判据只有一条：**凡是官网写了 ≥2 个业务接口板插槽的成品，都必须有一个能装出来的办法**——
要么有 `engine_for` 边（买独立主控卡），要么在免主控名单（官网本来没有主控槽），
要么在业务板兼任名单（官网说任意业务板插 slot1 即是主控）。

三条都不命中 = 这台机器既不能装配、也不该当整机卖（业务槽全空，卖的就是空壳价）。
它只能进 `.local/chassis-known-gap.tsv` 作为**已登记的已知缺口**；不在名单里就是新缺口，门禁红。

D-562（round 199/200 两条 P2）：
1. **单槽机框也要抓**。原来只认「≥2 个业务接口板插槽」，而 `is_chassis_form`（板卡边 ≥2）
   也要 ≥2——单槽机框两条判据全落空，会进普通池当整机卖。库里现在 0 台，但那是数据运气。
   现在判据改成「官网『模块插槽』原文命中『N 个业务接口板插槽』，N ≥ 1」，
   `card_slots` 只作兜底；带「扩展插槽」的盒式整机不命中，不受影响。
2. **已知缺口不许变成永久豁免**。名单加 `reason_code` 与 `review_by` 两列：
   - `reason_code = no_engine_by_design`（官网本来就没有主控槽）**必须同时出现在免主控名单**，
     否则红——防止拿「已知缺口」绕过登记；
   - `missing_engine_sku`（官网有主控槽、库里没主控件）**必须写复查日期**，过期即红；
   - 每次运行打印「已知缺口 N 条、最近到期 X 天」，让到期这件事故意吵。

为什么要单独一条门禁：round198 审查发现，这类机型在引擎里是「不入池也不剔」——
装配侧因为「没有主控就不出价」静默跳过，普通池因为「没有装配路径就不剔除」留着，
两头都能碰到。引擎侧已经改成「真机框一律不进普通池 + 点名」，
这条门禁负责防它再从别的地方漏回来（比如新导入一批型号）。
"""
import os
import re
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DB = Path(os.environ.get("ICTWB_DB", ROOT / ".local" / "ictwb.db"))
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


def known_gap_rows(path):
    """读已知缺口：型号 / reason_code / review_by / 说明。缺列或格式不对就是配置错误，直接红。"""
    if not path.exists():
        return {}
    import datetime as dt
    today = dt.date.today()
    out = {}
    bad = []
    for i, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#") or line.lower().startswith("model\t"):
            continue
        parts = line.split("\t")
        model = re.sub(r"\s+", "", parts[0]).upper()
        if len(parts) < 3:
            bad.append(f"{parts[0]}：缺 reason_code / review_by 两列（第 {i} 行）")
            continue
        code, due = parts[1].strip(), parts[2].strip()
        if code not in ("missing_engine_sku", "no_engine_by_design"):
            bad.append(f"{parts[0]}：reason_code「{code}」不在允许值内")
            continue
        try:
            day = dt.date.fromisoformat(due)
        except ValueError:
            bad.append(f"{parts[0]}：review_by「{due}」不是 YYYY-MM-DD")
            continue
        if day < today:
            bad.append(f"{parts[0]}：复查日期 {due} 已过期（今天 {today.isoformat()}）——补数据或重新登记")
            continue
        out[model] = (code, day)
    return {"rows": out, "bad": bad}


def main():
    if not DB.exists():
        print(f"CHASSIS_ENGINE_SKIP: 没有 {DB}（开源版首次运行），跳过")
        return 0
    db = sqlite3.connect(DB)
    # 「模块插槽」原文就存在 card_slots 这条参数的原值里（多行文本）。
    # D-562：优先按原文判，单槽也要抓；原文没有这条参数时才退回数值。
    slots_raw = {
        r[0]: r[1]
        for r in db.execute(
            "SELECT sku_model, param_value_raw FROM sku_param WHERE slot_id = 'card_slots'"
        )
    }
    rows = db.execute(
        """
        SELECT DISTINCT s.sku_id
          FROM sku s JOIN sku_param p ON p.sku_model = s.sku_id
         WHERE s.role = 'finished' AND p.slot_id = 'card_slots'
        """
    ).fetchall()
    all_finished = [r[0] for r in db.execute("SELECT sku_id FROM sku WHERE role = 'finished'")]
    engine_parents = {
        r[0] for r in db.execute("SELECT parent_sku FROM composition_edge WHERE relation = 'engine_for'")
    }
    no_engine = names(NO_ENGINE)
    shared = names(SHARED)
    gap_info = known_gap_rows(KNOWN_GAP)
    known_gap = set(gap_info["rows"])
    bad_gaps = gap_info["bad"]

    if slots_raw:
        candidates = all_finished
    else:
        candidates = [r[0] for r in rows]
    chassis, gaps = [], []
    for sku in candidates:
        raw = slots_raw.get(sku)
        # D-562：≥1 就抓——带「扩展插槽」的盒式整机不写「业务接口板插槽」，不会命中
        found = [int(x) for x in re.findall(r"(\d+)\s*个业务接口板插槽", raw or "")]
        count = sum(found) if found else None
        if count is None:
            got = db.execute(
                "SELECT norm_value FROM sku_param WHERE sku_model = ? AND slot_id = 'card_slots'",
                (sku,),
            ).fetchone()
            try:
                count = int(float(got[0])) if got and got[0] is not None else None
            except (TypeError, ValueError):
                count = None
        if not count or count < 1:
            continue
        chassis.append(sku)
        k = re.sub(r"\s+", "", sku).upper()
        ok = sku in engine_parents or k in no_engine or k in shared
        if not ok:
            gaps.append(sku)

    new_gaps = [g for g in gaps if re.sub(r"\s+", "", g).upper() not in known_gap]
    print(f"  机框（≥1 业务槽）：{len(chassis)} 台；无主控方案：{len(gaps)} 台；其中已登记缺口：{len(gaps) - len(new_gaps)} 台")
    if gap_info["rows"]:
        import datetime as dt
        soon = min(d for _, d in gap_info["rows"].values())
        print(f"  已知缺口 {len(gap_info['rows'])} 条，最近到期 {(soon - dt.date.today()).days} 天（{soon.isoformat()}）")
    # 拿「已知缺口」绕过登记：说自己设计上没主控，却没进免主控名单
    for model, (code, _) in gap_info["rows"].items():
        if code == "no_engine_by_design" and model not in no_engine:
            bad_gaps.append(f"{model}：reason_code=no_engine_by_design 但不在免主控名单里——这种是登记缺失，不是缺口")
    for g in gaps:
        tag = "已知缺口" if re.sub(r"\s+", "", g).upper() in known_gap else "**新缺口**"
        print(f"    · {g}  —— {tag}")
    for b in bad_gaps:
        print(f"    ! {b}")
    if new_gaps or bad_gaps:
        if new_gaps:
            print(f"CHASSIS_ENGINE_FAIL: {len(new_gaps)} 台机框没有主控方案且未登记（补 engine_for 边 / 免主控名单 / 兼任名单，或写进 {KNOWN_GAP.name}）")
        if bad_gaps:
            print(f"CHASSIS_ENGINE_FAIL: 已知缺口名单有 {len(bad_gaps)} 处不合规（缺列 / 过期 / 绕过登记）")
        return 1
    print("CHASSIS_ENGINE_OK: 每台机框都有主控方案或已登记的已知缺口")
    return 0


if __name__ == "__main__":
    sys.exit(main())
