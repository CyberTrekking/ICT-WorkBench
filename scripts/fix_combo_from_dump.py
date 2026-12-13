#!/usr/bin/env python3
"""round 441（P3-440-3 反向验）+ round 446（拆万兆槽）：官网写了光电复用口，库里就必须有对应行。

439/440 的端口账只验了「已经登记的 combo 行彼此不矛盾」——顺风局。
审查方反向扫 dump 找到 2 台：官网「总光口数 28（含 8 个光电复用口）」、`千兆SFP光口 24（含 8 个…）`，
库里 `combo_ports` 一行都没有，`check_port_ledger.py` 照样全绿。

round 446：千兆与万兆复用分两个槽写（`combo_ports` / `combo_10g_ports`）。
445 之前两侧字段都往 `combo_ports` 写，等于把万兆口算成千兆口——结果页和联合账都按千兆减，
物理口会算少。今天官网 0 台万兆复用，所以这条改的是「一条错路」，不是「一批错数」。

本脚本只做一件事：把官网写的复用口数读出来，缺行就补上（`--write` 才写，默认干跑）。
写回留痕：`audit_log` 一行一个型号一个槽，`params_basis` 用 `derived:` 前缀（这是推算值，不是字段直读）。

`千兆光电复用口` 写「支持」但括注给了数字的，按括注数字取值；
字段是「不支持」的**不许**凭括注硬写（MODEL-0115 就是这种：总光口 26、万兆 2、复用口不支持）。
"""
from __future__ import annotations

import json
import re
import sqlite3
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DB = ROOT / ".local" / "ictwb.db"
DUMP = ROOT / ".local" / "spec-dump"
SCHEMA_V = 12
# 千兆侧的括注写法：「含 8 个光电复用口」「含 8 个千兆光电复用口」
PAREN = re.compile(r"含\s*(\d+)\s*个(?:千兆)?光电复用口")
# 万兆侧的括注写法：「含 4 个万兆光电复用口」
PAREN10 = re.compile(r"含\s*(\d+)\s*个万兆光电复用口")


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


def gig_combo_of(lv: dict[str, str]) -> tuple[int | None, str]:
    """千兆复用口数。**只认千兆侧字段与千兆括注**，万兆一律不看（round 446）。"""
    gig = lv.get("千兆光电复用口", "")
    n = num(gig)
    if n and n > 0:
        return n, f"千兆光电复用口={gig}"
    ten = lv.get("万兆光电复用口", "")
    total = lv.get("总光口数", "") or lv.get("千兆SFP光口", "")
    m = PAREN.search(total)
    if m:
        # 千兆字段只要明确写「不支持」，就不采信括注
        if gig.strip() == "不支持":
            return None, "官网千兆复用写「不支持」"
        return int(m.group(1)), f"官网括注「{total}」"
    if gig.strip() == "不支持" or ten.strip() == "不支持":
        return None, "官网没给千兆复用口数（或明确不支持）"
    return None, "官网没给千兆复用口数"


def ten_combo_of(lv: dict[str, str]) -> tuple[int | None, str]:
    """万兆复用口数。**只认万兆侧字段与万兆括注**（round 446）。"""
    ten = lv.get("万兆光电复用口", "")
    n = num(ten)
    if n and n > 0:
        return n, f"万兆光电复用口={ten}"
    total = lv.get("总光口数", "") or lv.get("万兆SFP光口", "")
    m = PAREN10.search(total)
    if m:
        if ten.strip() == "不支持":
            return None, "官网万兆复用写「不支持」"
        return int(m.group(1)), f"官网括注「{total}」"
    return None, "官网没给万兆复用口数"


TARGETS = (
    ("combo_ports", gig_combo_of, "derived:光电复用口-括注"),
    ("combo_10g_ports", ten_combo_of, "derived:万兆光电复用口-括注"),
)


def main() -> int:
    write = "--write" in sys.argv
    if not DB.exists() or not DUMP.exists():
        print("COMBO_OK：没有库或 dump，跳过")
        return 0
    conn = sqlite3.connect(str(DB))

    # dump 文件名把 `/` 换成了 `_`，直接拿文件名当型号会造出「库里有 A、又补一个 A_B」的假型号。
    # 先按「只留字母数字」归一，去 sku 表里找唯一命中；撞名或多命中一律不补（宁缺勿造）。
    def canon(x: str) -> str:
        return re.sub(r"[^0-9a-z]", "", (x or "").lower())

    sku_by_canon: dict[str, list[str]] = {}
    for (sid,) in conn.execute("select sku_id from sku"):
        sku_by_canon.setdefault(canon(sid), []).append(sid)

    parsed: list[tuple[str, dict[str, str]]] = []
    for f in sorted(DUMP.glob("*.json")):
        try:
            lv = leaves(json.load(open(f, encoding="utf-8")), {})
        except (OSError, json.JSONDecodeError):
            continue
        raw = lv.get("型号") or lv.get("产品型号") or f.stem
        hit = sku_by_canon.get(canon(raw), [])
        if len(hit) != 1:
            continue  # 认不出唯一型号，不猜、不造
        parsed.append((hit[0], lv))

    now = datetime.now(timezone.utc).astimezone().isoformat(timespec="seconds")
    total = 0
    for slot, fn, basis in TARGETS:
        have = {r[0] for r in conn.execute("select sku_model from sku_param where slot_id=?", (slot,))}
        plan: list[tuple[str, int, str]] = []
        for model, lv in parsed:
            if model in have:
                continue
            n, why = fn(lv)
            if n is not None:
                plan.append((model, n, why))
        print(f"[{slot}] 待补 {len(plan)} 台（库里已有 {len(have)} 台）")
        for m, n, why in plan:
            print(f"  [{'执行' if write else '计划'}] {m}: {slot}={n}（{why}）")
        total += len(plan)
        if not write or not plan:
            continue
        with conn:
            for m, n, why in plan:
                conn.execute(
                    "insert into sku_param (sku_model, slot_id, normalization_target_version, "
                    "param_value_raw, norm_value, source_type, fetched_at, verified, manual_entry, "
                    "evidence_grade, source_count, source_domains) "
                    "values (?,?,?,?,?,?,?,?,?,?,?,?)",
                    (
                        m,
                        slot,
                        1,
                        str(n),
                        str(n),
                        # round 442（P3-441-3）：source_type 要跟取数方式一致——
                        # 从「含 N 个…复用口」这类页面括注推出来的，是页面文字，不是结构化字段。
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
                        basis,
                        1,
                        1,
                        1,
                        f"补 {slot}={n}：{why}；原参数行缺失，按官网取值补，不改电口/光口行",
                    ),
                )
    if write:
        print(f"已补 {total} 行")
    return 0


if __name__ == "__main__":
    sys.exit(main())
