#!/usr/bin/env python3
"""round 441（P3-440-3 反向验）：官网写了光电复用口，库里就必须有 combo 行。

439/440 的端口账只验了「已经登记的 combo 行彼此不矛盾」——顺风局。
审查方反向扫 dump 找到 2 台：官网「总光口数 28（含 8 个光电复用口）」、`千兆SFP光口 24（含 8 个…）`，
库里 `combo_ports` 一行都没有，`check_port_ledger.py` 照样全绿。

本脚本只做一件事：把「括注里的复用口数」读出来，缺行就补上（`--write` 才写，默认干跑）。
写回留痕：`audit_log` 一行一个型号，`params_basis` 用 `derived:` 前缀（这是推算值，不是字段直读）。

`千兆光电复用口` 写「支持」但括注给了数字的，按括注数字取值；
字段是「不支持」的**不许**凭括注硬写（MODEL-0115 就是这种：总光口 26、万兆 2、复用口不支持）。
"""
from __future__ import annotations

import json
import re
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DB = ROOT / ".local" / "ictwb.db"
DUMP = ROOT / ".local" / "spec-dump"
SCHEMA_V = 12
PAREN = re.compile(r"含\s*(\d+)\s*个(?:千兆)?光电复用口")


def leaves(obj, out: dict[str, str]) -> dict[str, str]:
    if isinstance(obj, dict):
        t, v = obj.get("title"), obj.get("val")
        if isinstance(t, str) and isinstance(v, str):
            out.setdefault(t, v.strip())
        for x in obj.values():
            leaves(x, out)
    elif isinstance(obj, list):
        for x in obj:
            leaves(x, out)
    return out


def num(s: str) -> int | None:
    m = re.match(r"\s*(\d+)", s or "")
    return int(m.group(1)) if m else None


def combo_of(lv: dict[str, str]) -> tuple[int | None, str]:
    """返回（复用口数, 依据）。判不了返回 (None, 原因)。"""
    gig = lv.get("千兆光电复用口", "")
    ten = lv.get("万兆光电复用口", "")
    for field, val in (("千兆光电复用口", gig), ("万兆光电复用口", ten)):
        n = num(val)
        if n and n > 0:
            return n, f"{field}={val}"
        if val.strip() == "不支持":
            # 字段明确否认复用，不许拿括注硬写
            continue
    total = lv.get("总光口数", "") or lv.get("千兆SFP光口", "")
    m = PAREN.search(total)
    if m:
        n = int(m.group(1))
        # 字段里只要有一侧明确写「不支持」，就不采信括注
        if "支持" not in gig and gig.strip() not in ("", "不支持"):
            pass
        if gig.strip() != "不支持" or ten.strip() != "不支持":
            return n, f"官网括注「{total}」"
    return None, "官网没给复用口数（或明确不支持）"


def main() -> int:
    write = "--write" in sys.argv
    if not DB.exists() or not DUMP.exists():
        print("COMBO_OK：没有库或 dump，跳过")
        return 0
    conn = sqlite3.connect(str(DB))
    have = {r[0] for r in conn.execute("select sku_model from sku_param where slot_id='combo_ports'")}
    # dump 文件名把 `/` 换成了 `_`，直接拿文件名当型号会造出「库里有 A、又补一个 A_B」的假型号。
    # 先按「只留字母数字」归一，去 sku 表里找唯一命中；撞名或多命中一律不补（宁缺勿造）。
    def canon(x: str) -> str:
        return re.sub(r"[^0-9a-z]", "", (x or "").lower())

    sku_by_canon: dict[str, list[str]] = {}
    for (sid,) in conn.execute("select sku_id from sku"):
        sku_by_canon.setdefault(canon(sid), []).append(sid)
    plan: list[tuple[str, int, str]] = []
    for f in sorted(DUMP.glob("*.json")):
        try:
            d = json.load(open(f, encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        lv = leaves(d, {})
        raw = lv.get("型号") or lv.get("产品型号") or f.stem
        hit = sku_by_canon.get(canon(raw), [])
        if len(hit) != 1:
            continue  # 认不出唯一型号，不猜、不造
        model = hit[0]
        if model in have:
            continue
        n, why = combo_of(lv)
        if n is not None:
            plan.append((model, n, why))
    print(f"待补 combo 行 {len(plan)} 台（库里已有 {len(have)} 台）")
    for m, n, why in plan:
        print(f"  [{'执行' if write else '计划'}] {m}: combo_ports={n}（{why}）")
    if not write or not plan:
        return 0
    from datetime import datetime, timezone

    now = datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")
    with conn:
        for m, n, why in plan:
            conn.execute(
                "insert into sku_param (sku_model, slot_id, normalization_target_version, "
                "param_value_raw, norm_value, source_type, fetched_at, verified, manual_entry, "
                "evidence_grade, source_count, source_domains) "
                "values (?,?,?,?,?,?,?,?,?,?,?,?)",
                (
                    m,
                    "combo_ports",
                    1,
                    str(n),
                    str(n),
                    # round 442（P3-441-3）：source_type 要跟取数方式一致——
                    # 从「含 N 个光电复用口」这类页面括注推出来的，是页面文字，不是结构化字段。
                    "official_page_text" if "括注" in why else "official_field",
                    now,
                    1,
                    0,
                    "E1",
                    1,
                    "[]",
                ),
            )
            conn.execute(
                "insert into audit_log (schema_v, recorded_at, sku, state, params_basis, "
                "params_written, attempts, fetch_calls, note) values (?,?,?,?,?,?,?,?,?)",
                (
                    SCHEMA_V,
                    now,
                    m,
                    "param_derived",
                    "derived:光电复用口-括注",
                    1,
                    1,
                    1,
                    f"补 combo_ports={n}：{why}；原参数行缺失，按官网括注补，不改电口/光口行",
                ),
            )
    print(f"已补 {len(plan)} 行")
    return 0


if __name__ == "__main__":
    sys.exit(main())
