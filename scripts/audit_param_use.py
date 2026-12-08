#!/usr/bin/env python3
"""参数接入引擎的覆盖率台账（可机检，不靠体感）。

回答一个问题：采回来的参数，究竟有多少真的落在「引擎能拿来判」的槽位上？

口径（D-420）：
  · 采集目标   = 官网规格页里的字段标题总数（835）
  · 判定槽位   = 16 个在册槽位，其中 14 个参与判定、2 个是上下文
  · 参数值     = `sku_param` 里「型号 × 判定槽位」的行（817 行、11 个槽位）
  · 没进判定的 = 营销文案 / 外观 / 包装 / 认证等，按 D-420 只作展示，不是漏接

输出：槽位 → 有值型号数 / 型号总数 → 覆盖率；再给「型号覆盖不足」的红线清单。
用法：python3 scripts/audit_param_use.py [--db .local/ictwb.db] [--json out.json]
退出码：0 一律 PASS（这是台账，不是门禁）；只对「在册判定槽位一条值都没有」报 1。
"""
import argparse
import json
import sqlite3
import sys

# 与 core/match/src/lib.rs 的 REGISTERED_SLOTS 对齐（14 判定 + 2 上下文）
JUDGE_SLOTS = [
    "copper_ports", "fiber_ports", "form", "poe", "poe_budget_w", "poe_in_w",
    "uplink_media", "load_type", "need_wireless", "need_ac", "ap_capacity",
    "wifi_rate_mbps", "poe_port_w", "uplink_speed",
]
CONTEXT_SLOTS = ["scene", "scene_area_band"]
# 需求侧槽位：由客户回答 / 需求推出，不该有产品参数值
DEMAND_SIDE = {"load_type", "need_wireless", "need_ac"}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", default=".local/ictwb.db")
    ap.add_argument("--json", default=".local/param-coverage.json")
    a = ap.parse_args()

    c = sqlite3.connect(a.db)
    # 分母只算「整机」（role=finished）：license / 配件 / 子件本来就没这些参数
    total_models = c.execute("SELECT COUNT(*) FROM sku WHERE role='finished'").fetchone()[0]
    rows = c.execute(
        "SELECT slot_id, COUNT(*), COUNT(DISTINCT sku_model) FROM sku_param GROUP BY slot_id"
    ).fetchall()
    by_slot = {s: (n, m) for s, n, m in rows}
    total_rows = sum(v[0] for v in by_slot.values())

    print(
        f"整机型号 {total_models} / 参数值 {total_rows} 行 / 落在 {len(by_slot)} 个槽位上"
        "（分母只算整机，license 与配件本就没有这些参数）\n"
    )
    print(f"{'槽位':<18}{'有值型号':>8}{'覆盖率':>9}  说明")
    print("-" * 64)
    missing = []
    for s in JUDGE_SLOTS:
        n, m = by_slot.get(s, (0, 0))
        cover = (m / total_models * 100) if total_models else 0.0
        note = "需求侧槽位，产品侧本就没有值" if s in DEMAND_SIDE else ""
        if s not in DEMAND_SIDE and m == 0 and s in by_slot:
            missing.append(s)
        if s not in DEMAND_SIDE and m == 0:
            note = note or "！一条值都没有"
        print(f"{s:<18}{m:>8}{cover:>8.1f}%  {note}")

    thin = sorted(
        ((s, by_slot[s][1]) for s in JUDGE_SLOTS if s in by_slot and s not in DEMAND_SIDE),
        key=lambda x: x[1],
    )[:4]
    print("\n覆盖最薄的判定槽位（型号少 = 可比较的候选少 = 三档拉不开）：")
    for s, m in thin:
        print(f"  {s}：{m}/{total_models} 型号 ({m / total_models * 100:.0f}%)")

    out = {
        "finished_models": total_models,
        "param_rows": total_rows,
        "slots": {s: {"rows": v[0], "models": v[1]} for s, v in by_slot.items()},
        "judge_slots": JUDGE_SLOTS,
        "context_slots": CONTEXT_SLOTS,
        "demand_side": sorted(DEMAND_SIDE),
        "thin": [{"slot": s, "models": m} for s, m in thin],
    }
    with open(a.json, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
    print(f"\n明细已写入 {a.json}")
    if missing:
        print(f"FAIL：这些在册判定槽位一条值都没有 {missing}")
        return 1
    print("结论：在册判定槽位全部有值（需求侧槽位不在此列）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
