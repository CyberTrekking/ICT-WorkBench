#!/usr/bin/env python3
"""round 433（P1-口径-1）：光口三槽的口径守卫。

`fiber_ports` 从现在起只表示**千兆光口**，`fiber_10g_ports` 是万兆、`fiber_40g_ports` 是 25/40/100G。
本脚本断言：库里三槽之和 == 官网「总光口数」（排除 PON ONU——它的总数是分光口，不是以太网口）。

没有 `.local/ictwb.db` / `.local/spec-dump` 时直接判 OK（干净 clone 上不拦人）。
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
CLASS = ROOT / ".local" / "device-class.tsv"
SLOTS = ("fiber_ports", "fiber_10g_ports", "fiber_40g_ports")


def leaves(obj) -> dict[str, str]:
    """压成「字段名(title) -> 值(val)」，与 audit_stale_fiber.py 保持同一解析口径。"""
    out: dict[str, str] = {}
    if isinstance(obj, dict):
        title, val = obj.get("title"), obj.get("val")
        if isinstance(title, str) and isinstance(val, str) and title not in out:
            out[title] = val.strip()
        for x in obj.values():
            for k, v in leaves(x).items():
                out.setdefault(k, v)
    elif isinstance(obj, list):
        for x in obj:
            for k, v in leaves(x).items():
                out.setdefault(k, v)
    return out


def num(text: str) -> int | None:
    """官网值常带附件说明，如「28（含8个光电复用口）」——只认开头的整数。"""
    m = re.match(r"\s*(\d+)", text)
    return int(m.group(1)) if m else None


RATE_FIELDS = (
    "百兆SFP光口", "百兆SC光口", "千兆SFP光口", "千兆SC光口", "千兆光电复用口",
    "万兆SFP+光口", "25G SFP光口", "40G SFP光口", "100G SFP光口",
)


def _args() -> tuple[Path, Path]:
    argv = sys.argv[1:]
    db, dump = DB, DUMP
    i = 0
    while i < len(argv):
        if argv[i] == "--db" and i + 1 < len(argv):
            db = Path(argv[i + 1])
            i += 2
        elif argv[i] == "--dump" and i + 1 < len(argv):
            dump = Path(argv[i + 1])
            i += 2
        else:
            i += 1
    return db, dump


def _self_test() -> int:
    """三条变异：超总数、欠总数、ONU 改正数（不再整类豁免）。

    用例里的型号从库里现挑，不写死型号名（品牌中性棘轮只许降）。
    库副本用完即删（临时目录随上下文回收，不留 /tmp 过夜）。
    """
    import shutil
    import tempfile

    if not DB.exists() or not DUMP.exists():
        print("FIBER_CALIBER_SELFTEST_SKIP：没有 .local 数据")
        return 0

    conn = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
    rows = {m for (m,) in conn.execute("select distinct sku_model from sku_param where slot_id='fiber_ports'")}
    conn.close()
    # 斜杠被 dump 换成下划线，反查回库键
    by_stem = {m.replace("/", "_"): m for m in rows}

    with_two: tuple[str, int] | None = None      # 有万兆的机型：超总数用
    without_ten: tuple[str, int] | None = None   # 没万兆的机型：欠总数用
    onu_model: str | None = None                 # 类=onu 且带速率字段
    onu_set: set[str] = set()
    if CLASS.exists():
        for line in CLASS.read_text(encoding="utf-8").splitlines():
            parts = line.split("\t")
            if len(parts) >= 2 and parts[1].strip() == "onu":
                onu_set.add(parts[0].strip())

    for f in sorted(DUMP.glob("*.json")):
        model = by_stem.get(f.stem)
        if model is None:
            continue
        try:
            lv = leaves(json.loads(f.read_text(encoding="utf-8")))
        except (OSError, json.JSONDecodeError):
            continue
        total = num(lv.get("总光口数", ""))
        if total is None or not any(k in lv for k in RATE_FIELDS):
            continue
        ten = num(lv.get("万兆SFP+光口", "")) or 0
        if ten > 0 and with_two is None:
            with_two = (model, total)
        if ten == 0 and without_ten is None:
            without_ten = (model, total)
        if model in onu_set and onu_model is None:
            onu_model = model
        if with_two and without_ten and onu_model:
            break

    # 总数写「不支持」的机型里，挑一台已入库的：给它塞 1 个千兆口，必须判红
    no_support: str | None = None
    for f in sorted(DUMP.glob("*.json")):
        model = by_stem.get(f.stem)
        if model is None:
            continue
        try:
            lv = leaves(json.loads(f.read_text(encoding="utf-8")))
        except (OSError, json.JSONDecodeError):
            continue
        if (lv.get("总光口数") or "").strip().startswith("不支持"):
            no_support = model
            break

    cases: list[tuple[str, str, str]] = []
    if with_two:
        cases.append(("超总数（同口重复）", with_two[0], str(with_two[1] + 1)))
    if without_ten:
        cases.append(("欠总数（千兆缺数）", without_ten[0], "0"))
    if onu_model:
        cases.append(("ONU 改正数（不再整类豁免）", onu_model, "999"))
    if no_support:
        cases.append(("总数=不支持却给了口数", no_support, "1"))
    if len(cases) < 3:
        print(f"FIBER_CALIBER_SELFTEST_SKIP：候选不足（{len(cases)}/3）")
        return 0

    with tempfile.TemporaryDirectory(prefix="fiber-caliber-") as tmp:
        for name, model, val in cases:
            copy = Path(tmp) / "mut.db"
            shutil.copyfile(DB, copy)
            conn = sqlite3.connect(copy)
            with conn:
                conn.execute(
                    "update sku_param set norm_value=? where sku_model=? and slot_id='fiber_ports'",
                    (val, model),
                )
            conn.close()
            if _run(copy, DUMP) == 0:
                print(f"FIBER_CALIBER_SELFTEST_FAIL：{name} 没被判出来")
                return 1
            print(f"  ok  {name} → FAIL")
        if _run(DB, DUMP) != 0:
            print("FIBER_CALIBER_SELFTEST_FAIL：干净库被判 FAIL")
            return 1
    print(f"FIBER_CALIBER_SELFTEST_OK：{len(cases)} 条变异全红，干净库全绿")
    return 0


def _run(db: Path, dump: Path) -> int:
    return _check(db, dump)


def main() -> int:
    if "--self-test" in sys.argv[1:]:
        return _self_test()
    db, dump = _args()
    return _check(db, dump)


def _check(db: Path, dump: Path) -> int:
    if not db.exists() or not dump.exists():
        print("FIBER_CALIBER_OK：没有 .local 数据，跳过（干净 clone）")
        return 0

    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    rows: dict[str, dict[str, float]] = {}
    for model, slot, val in conn.execute(
        "select sku_model, slot_id, cast(norm_value as real) from sku_param "
        "where slot_id in (?,?,?)",
        SLOTS,
    ):
        rows.setdefault(model, {})[slot] = val
    conn.close()

    by_stem = {m.replace("/", "_"): m for m in rows}
    checked = 0
    pon_skipped = 0
    pending = 0                   # 总数写明「根据实际业务卡…」：端口由卡决定，判不了
    no_slot: list[str] = []       # 总数写「不支持」却有光口数：自相矛盾
    over: list[str] = []          # 合计 > 总数：物理上不可能，任何类都算错
    under: list[str] = []         # 合计 < 总数：有速率字段却对不上
    for f in sorted(dump.glob("*.json")):
        model = by_stem.get(f.stem, f.stem)
        has_row = model in rows
        try:
            lv = leaves(json.loads(f.read_text(encoding="utf-8")))
        except (OSError, json.JSONDecodeError):
            continue
        raw_total = (lv.get("总光口数") or "").strip()
        total = num(raw_total)
        if total is None:
            # round 436（P3-434-1）：总数不是数字的 37 行原来整批进黑洞。拆两类：
            #   · 「不支持」= 官网明说没有光口 ⇒ 三槽必须全 0，否则自相矛盾（强断言）
            #   · 「根据实际业务卡类型和数量确定个数」= 机框按卡算 ⇒ 判不了，只计数待核
            if raw_total.startswith("不支持"):
                have0 = sum(rows.get(model, {}).get(slot, 0.0) for slot in SLOTS)
                if have0 > 1e-6:
                    no_slot.append(
                        f"  {model}: 官网「总光口数=不支持」，库里三槽合计却是 {have0:.0f}"
                    )
            elif raw_total:
                pending += 1
            continue
        # round 434（P3-433-1）：不再按「类=onu」整类豁免。判据只看数：
        #   · 一个速率字段都没有、总数却 >0 → 那个总数是 PON 分光口，跳过（计数）
        #   · 合计 > 总数 → 同口重复登记，任何类都 FAIL
        #   · 合计 < 总数 → 有速率字段还少，FAIL
        if not has_row:
            # 没入库的型号没有可比的数据；不拿「库外」当口径错误（否则会把没导入的全判红）
            continue
        has_rate = any(k in lv for k in RATE_FIELDS)
        if not has_rate:
            pon_skipped += 1
            continue
        checked += 1
        have = sum(rows[model].get(slot, 0.0) for slot in SLOTS)
        if have - total > 1e-6:
            over.append(f"  {model}: 三槽合计 {have:.0f} > 官网总光口数 {total:.0f}（同口重复登记）")
        elif total - have > 1e-6:
            under.append(f"  {model}: 三槽合计 {have:.0f} < 官网总光口数 {total:.0f}")

    bad = no_slot + over + under
    if bad:
        print(
            f"FIBER_CALIBER_FAIL：{len(bad)} 行口径不一致"
            f"（检查 {checked} 行，无速率字段跳过 {pon_skipped} 台，按卡定端口待核 {pending} 台）"
        )
        print("\n".join(bad[:20]))
        if len(bad) > 20:
            print(f"  … 另 {len(bad) - 20} 行")
        return 1
    print(
        f"FIBER_CALIBER_OK：{checked} 行三槽合计 == 官网总光口数"
        f"（另无速率字段跳过 {pon_skipped} 台，按卡定端口待核 {pending} 台）"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
