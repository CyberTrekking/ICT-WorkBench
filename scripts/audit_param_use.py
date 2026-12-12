#!/usr/bin/env python3
"""参数接入引擎的覆盖率台账（可机检，不靠体感）。

回答一个问题：采回来的参数，究竟有多少真的落在「引擎能拿来判」的槽位上？

口径（D-420）：
  · 采集目标   = 官网规格页里的字段标题总数（835）
  · 判定槽位   = 直接从权威注册表 `core/registry/slot-registry.yaml` 读：consumer=rule_only
                 的（上下文槽、只入库待拍板的槽）不算判定槽
  · 参数值     = `sku_param` 里「型号 × 判定槽位」的行（817 行、11 个槽位）
  · 没进判定的 = 营销文案 / 外观 / 包装 / 认证等，按 D-420 只作展示，不是漏接

输出：槽位 → 有值型号数 / 型号总数 → 覆盖率；再给「型号覆盖不足」的红线清单。
用法：python3 scripts/audit_param_use.py [--db .local/ictwb.db] [--json out.json]
退出码：0 一律 PASS（这是台账，不是门禁）；只对「在册判定槽位一条值都没有」报 1。
"""
import argparse
import json
import sqlite3
import subprocess
import sys
from pathlib import Path

REGISTRY = Path(__file__).resolve().parent.parent / "core" / "registry" / "slot-registry.yaml"


def load_slots() -> tuple[list[str], list[str]]:
    """从权威注册表读槽位，别在脚本里手抄一份。

    为什么改：原来这里硬编码 14 个槽，注释写着「与 REGISTERED_SLOTS 对齐」，但注册表
    早已涨到 35 个判定槽——脚本仍报「在册判定槽位全部有值」，实际只看了 14 个
    （review 347 ①）。手抄清单必然漂移，改成读源（与 check_slot_registry_parity.py 同一读法）。
    consumer=rule_only 的（上下文槽 / 只入库待拍板的槽）不算判定槽。
    """
    out = subprocess.run(
        ["ruby", "-ryaml", "-rjson", "-e",
         f"puts JSON.generate(YAML.load_file({json.dumps(str(REGISTRY))}))"],
        capture_output=True, text=True, check=False)
    if out.returncode != 0:
        raise RuntimeError(f"注册表解析失败 {REGISTRY}: {out.stderr.strip()}")
    slots = json.loads(out.stdout).get("slots") or []
    judge = [s["id"] for s in slots if (s.get("consumer") or "") != "rule_only"]
    ctx = [s["id"] for s in slots if (s.get("consumer") or "") == "rule_only"]
    if not judge:
        raise RuntimeError("注册表里 0 个判定槽，读法或文件有问题")
    return judge, ctx


JUDGE_SLOTS, CONTEXT_SLOTS = load_slots()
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
    # 分子也得只算整机：AP / license / 配件也有参数行，混进来会算出「覆盖率 100.8%」
    # 这种比 100% 还高的数（round 348 实测）。分母分子同口径才有意义。
    # 分子分母同口径：都只算整机（role=finished）
    rows = c.execute(
        "SELECT p.slot_id, COUNT(*), COUNT(DISTINCT p.sku_model) FROM sku_param p "
        "JOIN sku s ON s.sku_id = p.sku_model WHERE s.role='finished' GROUP BY p.slot_id"
    ).fetchall()
    by_slot = {s: (n, m) for s, n, m in rows}
    total_rows = sum(v[0] for v in by_slot.values())
    # 另有整槽只落在子件/配件上的（如机框业务卡档位），整机侧天然为 0：
    # 这类不是覆盖缺口，单独标出来，别当成「一条值都没有」的 FAIL。
    any_rows = {
        s: (n, m) for s, n, m in c.execute(
            "SELECT slot_id, COUNT(*), COUNT(DISTINCT sku_model) FROM sku_param GROUP BY slot_id"
        ).fetchall()
    }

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
        if s not in DEMAND_SIDE and s not in any_rows:
            # 整张表都没有这个槽位 = 真缺口（登记了却从不写库）
            missing.append(s)
        elif s not in DEMAND_SIDE and m == 0:
            note = note or f"只有子件/配件有值（{any_rows[s][1]} 个型号），整机侧天然为 0"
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
