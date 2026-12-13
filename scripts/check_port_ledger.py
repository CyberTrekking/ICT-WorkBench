#!/usr/bin/env python3
"""round 440/441：端口账——光电复用口（`combo_ports`）的不变量守卫 + 官网反向核对。

背景：`combo_ports` 是同一个物理口（插电口是电口、插光模块是千兆光口）。440 只做了
「已经登记的行彼此不矛盾」——审查方 440 指出这是顺风局：官网写着「总光口数 28（含 8 个光电复用口）」
的两台，库里 `combo_ports` 一行都没有，断言照样全绿。441 补上反向。

正向（库里已有的行，A/B/C）：
  A. `combo_ports ≤ min(copper_ports, fiber_ports)`——复用口不可能比任何一边还多。
  B. 有 `combo_ports` 就必须同时有 `copper_ports` 与 `fiber_ports` 行。
  C. `combo_ports ≥ 0` 且 `≤ fiber_ports`（复用口也是千兆光口）。

反向（官网 → 库，D）：
  D. 官网给了复用口数（`千兆/万兆光电复用口` 是数字，或总光口数括注「含 N 个光电复用口」）
     ⇒ 库里必须有 `combo_ports` 行；缺行即 FAIL（不许靠「没登记就不检查」蒙过去）。

没有 `.local/ictwb.db` / `.local/spec-dump` 时直接判 OK（干净 clone 不拦人）。
`--self-test`：注入一行违例 + 一条「官网有、库里无」的假型号，两者都必须被抓；干净库必须全绿。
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
SLOTS = ("copper_ports", "fiber_ports", "fiber_10g_ports", "fiber_40g_ports", "combo_ports")
PAREN = re.compile(r"含\s*(\d+)\s*个(?:千兆)?光电复用口")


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


def _leaves(obj, out: dict[str, str]) -> dict[str, str]:
    if isinstance(obj, dict):
        t, v = obj.get("title"), obj.get("val")
        if isinstance(t, str) and isinstance(v, str):
            out.setdefault(t, v.strip())
        for x in obj.values():
            _leaves(x, out)
    elif isinstance(obj, list):
        for x in obj:
            _leaves(x, out)
    return out


def _canon(x: str) -> str:
    return re.sub(r"[^0-9a-z]", "", (x or "").lower())


def dump_combo(models: list[str]) -> tuple[dict[str, tuple[int, str]], list[str], int]:
    """官网侧：(sku_id -> (复用口数, 依据), 有 dump 但判不出的型号)。

    判不出来就不进字典（不猜），但**必须回传**——被静默跳过的机型要打出来，
    否则「12 台全过」会被读成「全库都查过了」。
    """
    if not DUMP.exists():
        return {}, [], 0
    by_canon: dict[str, list[str]] = {}
    for m in dict.fromkeys(models):  # 去重：data 与 sku 表有重叠，重复会让「唯一命中」判成撞名
        by_canon.setdefault(_canon(m), []).append(m)
    out: dict[str, tuple[int, str]] = {}
    card_decided: list[str] = []
    card_all = 0
    for f in sorted(DUMP.glob("*.json")):
        try:
            lv = _leaves(json.load(open(f, encoding="utf-8")), {})
        except (OSError, json.JSONDecodeError):
            continue
        by_card = "根据实际业务卡" in (lv.get("总光口数", "") or lv.get("千兆SFP光口", ""))
        if by_card:
            card_all += 1  # 先数全部 dump，再看能不能对上库内型号——对不上的也得报出来
        hit = by_canon.get(_canon(lv.get("型号") or lv.get("产品型号") or f.stem), [])
        if len(hit) != 1:
            continue
        gig, ten = lv.get("千兆光电复用口", ""), lv.get("万兆光电复用口", "")
        got: tuple[int, str] | None = None
        for field, val in (("千兆光电复用口", gig), ("万兆光电复用口", ten)):
            m = re.match(r"\s*(\d+)", val or "")
            if m and int(m.group(1)) > 0:
                got = (int(m.group(1)), f"{field}={val}")
                break
        # 两侧都写「不支持」才算官否认复用（MODEL-0115 就是这种：总数 26 只是 24 千兆 + 2 万兆）
        if got is None and not (gig.strip() == "不支持" and ten.strip() == "不支持"):
            total = lv.get("总光口数", "") or lv.get("千兆SFP光口", "")
            m = PAREN.search(total)
            if m:
                got = (int(m.group(1)), f"官网括注「{total}」")
        if got:
            out[hit[0]] = got
        elif by_card:
            # 官网把口数交给「插什么卡」决定——这不是「没写」，是「按卡定」，必须点名。
            card_decided.append(hit[0])
    return out, sorted(card_decided), card_all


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


def reverse_missing(data: dict[str, dict[str, float]], dumps: dict[str, tuple[int, str]]) -> list[str]:
    bad: list[str] = []
    for model, (n, why) in sorted(dumps.items()):
        got = data.get(model, {}).get("combo_ports")
        if got is None:
            bad.append(f"{model}: 官网给了复用口 {n}（{why}），库里没有 combo_ports 行")
        elif got + 1e-9 < n:
            bad.append(f"{model}: 官网复用口 {n}（{why}），库里只有 {got:.0f}")
    return bad


def db_path() -> tuple[Path, bool]:
    """返回（库路径, 是否显式给了 --db）。

    round 442（P2-441-1）：原来 `DB` 写死、`--db` 被静默忽略——`--db /tmp/nope.db` 照样报 OK，
    任何「我拿旧库验过」的结论都不成立。现在显式给了就用它，且文件不存在必须 FAIL。
    """
    args = sys.argv[1:]
    for i, a in enumerate(args):
        if a == "--db" and i + 1 < len(args):
            return Path(args[i + 1]).expanduser(), True
        if a.startswith("--db="):
            return Path(a.split("=", 1)[1]).expanduser(), True
    return DB, False


def main() -> int:
    self_test = "--self-test" in sys.argv
    db, explicit = db_path()
    if not db.exists():
        if explicit:
            print(f"PORT_LEDGER_FAIL：指定的库不存在：{db}")
            return 1
        print("PORT_LEDGER_OK：没有 .local/ictwb.db，跳过（干净 clone 不拦人）")
        return 0
    conn = sqlite3.connect(str(db))
    data = load(conn)
    dumps, skipped_models, card_all = dump_combo(
        sorted(data) + sorted(r[0] for r in conn.execute("select sku_id from sku"))
    )
    if self_test:
        data.setdefault("__SELFTEST__", {"combo_ports": 9.0, "copper_ports": 8.0, "fiber_ports": 8.0})
        dumps["__SELFTEST_DUMP__"] = (8, "自测注入")
    bad = violations(data) + reverse_missing(data, dumps)
    if self_test:
        hit_a = any("__SELFTEST__" in b for b in bad)
        hit_d = any("__SELFTEST_DUMP__" in b for b in bad)
        if not (hit_a and hit_d):
            print(f"PORT_LEDGER_FAIL：自测没抓住注入项（正向 {'ok' if hit_a else '漏'} / 反向 {'ok' if hit_d else '漏'}）")
            return 1
        bad = [b for b in bad if "__SELFTEST" not in b]
        if bad:
            print("PORT_LEDGER_FAIL：自测时干净库也有违例：")
            for b in bad:
                print(f"  {b}")
            return 1
        print("PORT_LEDGER_SELFTEST_OK：正向违例与「官网有、库里无」都被抓住，干净库全绿")
        return 0
    combos = sum(1 for m in data.values() if "combo_ports" in m)
    if bad:
        print(f"PORT_LEDGER_FAIL：{len(bad)} 处违例（combo 行 {combos} 台，官网给了复用口数的 {len(dumps)} 台）")
        for b in bad:
            print(f"  {b}")
        return 1
    # round 442（P3-441-3）：跳过的要打出来，别只报「12 台全过」——机框按卡定、官网没给数，
    # 都是「没查」而不是「查过没问题」。沉默的跳过和 440 那个毛病同源。
    skipped = sorted(skipped_models)
    print(
        f"PORT_LEDGER_OK：combo 行 {combos} 台，官网给了复用口数的 {len(dumps)} 台——"
        "三条正向不变量 + 反向「官网有 ⇒ 库里必须有」全过"
    )
    # 只点名「官网按卡定」的（口数取决于插什么卡，反向核对判不了）；
    # 官网压根没写复用口的机型不在此列——那是「没这项」，不算跳过。
    if skipped or card_all:
        tail = f"；{card_all - len(skipped)} 份 dump 因型号名与库内对不上，未参与" if card_all > len(skipped) else ""
        print(f"  按卡定 {len(skipped)} 台未参与反向核对（口数取决于插什么业务卡）："
              + f"{' / '.join(skipped[:5])}" + (" …" if len(skipped) > 5 else "") + tail)
    return 0


if __name__ == "__main__":
    sys.exit(main())
