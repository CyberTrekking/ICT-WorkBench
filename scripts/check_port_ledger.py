#!/usr/bin/env python3
"""round 440（review 439 D-建议①）：端口账第一片——同口复用的不变量守卫。

背景：`combo_ports`（光电复用口）在库里只有 11 行，既没进结果页，也没有任何断言；
同一个物理口被同时登记成电口和光口这件事，之前只在 434 那 4 台 ONU 上偶然暴露过一次。
本脚本把「复用口不能比两边都多」「复用口必须有电口和光口行」做成数据断言，
先把口径钉住，再谈把它算进端口账。

不变量：
  A. `combo_ports ≤ min(copper_ports, fiber_ports)`——复用的是同一批物理口，
     不可能比任何一边还多。
  B. 有 `combo_ports` 就必须同时有 `copper_ports` 与 `fiber_ports` 行（否则无法解释复用的是什么）。
  C. `combo_ports ≥ 0`，且不是光口三槽之和的重复统计（combo 不许大于千兆光口数）。

没有 `.local/ictwb.db` 时直接判 OK（干净 clone 不拦人）。
`--self-test`：往内存里注入一行违例，必须被抓住；干净库必须全绿。
"""
from __future__ import annotations

import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DB = ROOT / ".local" / "ictwb.db"
SLOTS = ("copper_ports", "fiber_ports", "fiber_10g_ports", "fiber_40g_ports", "combo_ports")


def load(conn: sqlite3.Connection) -> dict[str, dict[str, float]]:
    """sku_model -> {slot: value}（同槽多行取最大，与取参口径一致）。"""
    rows = conn.execute(
        "select sku_model, slot_id, norm_value from sku_param where slot_id in (%s)"
        % ",".join("?" * len(SLOTS)),
        SLOTS,
    ).fetchall()
    out: dict[str, dict[str, float]] = {}
    for model, slot, raw in rows:
        try:
            v = float(str(raw).strip())
        except (TypeError, ValueError):
            continue
        m = out.setdefault(model, {})
        m[slot] = max(m.get(slot, 0.0), v)
    return out


def violations(data: dict[str, dict[str, float]]) -> list[str]:
    bad: list[str] = []
    for model, m in sorted(data.items()):
        combo = m.get("combo_ports")
        if combo is None:
            continue
        cu, fi = m.get("copper_ports"), m.get("fiber_ports")
        if combo < 0:
            bad.append(f"{model}: combo_ports={combo:.0f} 为负")
        if cu is None or fi is None:
            bad.append(
                f"{model}: 有 combo_ports={combo:.0f}，但缺 {'copper_ports' if cu is None else 'fiber_ports'} 行（复用的是什么说不清）"
            )
            continue
        if combo - min(cu, fi) > 1e-9:
            bad.append(
                f"{model}: combo_ports={combo:.0f} > min(电口 {cu:.0f}, 千兆光口 {fi:.0f})——复用口不可能比两边都多"
            )
        if combo - fi > 1e-9:
            bad.append(f"{model}: combo_ports={combo:.0f} > 千兆光口 {fi:.0f}——复用口也是光口，不能多于光口")
    return bad


def main() -> int:
    self_test = "--self-test" in sys.argv
    if not DB.exists():
        print("PORT_LEDGER_OK：没有 .local/ictwb.db，跳过（干净 clone 不拦人）")
        return 0
    conn = sqlite3.connect(str(DB))
    data = load(conn)
    if self_test:
        # 注入一行「复用口比两边都多」的违例：断言必须抓住它
        data.setdefault("__SELFTEST__", {"combo_ports": 9.0, "copper_ports": 8.0, "fiber_ports": 8.0})
    bad = violations(data)
    if self_test:
        hit = any("__SELFTEST__" in b for b in bad)
        if not hit:
            print("PORT_LEDGER_FAIL：自测注入的违例没被抓住（断言失效）")
            return 1
        bad = [b for b in bad if "__SELFTEST__" not in b]
        if bad:
            print("PORT_LEDGER_FAIL：自测时干净库也有违例：")
            for b in bad:
                print(f"  {b}")
            return 1
        print("PORT_LEDGER_SELFTEST_OK：注入违例被抓住，干净库全绿")
        return 0
    combos = sum(1 for m in data.values() if "combo_ports" in m)
    if bad:
        print(f"PORT_LEDGER_FAIL：{len(bad)} 处违例（combo 行 {combos} 台）")
        for b in bad:
            print(f"  {b}")
        return 1
    print(f"PORT_LEDGER_OK：combo 行 {combos} 台，三条不变量全过（复用口 ≤ min(电口, 千兆光口)）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
