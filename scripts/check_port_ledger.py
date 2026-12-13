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
SLOTS = (
    "copper_ports", "fiber_ports", "fiber_10g_ports", "fiber_40g_ports",
    "combo_ports", "combo_10g_ports", "copper_10g_ports",
)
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
    """只留字母数字与汉字（round 444，P2-443-1）。

    443 版把汉字整个抹掉，"6003" 与 "6003套包二" 落到同一个键——
    结果「取最长当代表」把 13,371 的真机换成了 17 万的套包。汉字必须参与比较。
    """
    return re.sub(r"[^0-9a-z\u4e00-\u9fff]", "", (x or "").lower())


def _tokens(x: str) -> list[str]:
    """按分隔符（`-` `_` 空格 `/`）切词，每段只留字母数字并转小写。"""
    return [t for t in (_canon(seg) for seg in re.split(r"[-_\s/]+", x or "")) if t]


def _prefixes(models: list[str]) -> set[str]:
    """从库里的型号名自己统计「高频厂商前缀」，代码里不写死任何品牌字样（R-03）。

    规则：名字里第一段是纯字母且不超过 3 个字母，出现 ≥5 次才算前缀。
    换厂商、换报价单，前缀自动跟着变。
    """
    from collections import Counter

    lists = [_tokens(m) for m in models]
    cnt: Counter[str] = Counter()
    for toks in lists:
        if len(toks) > 1 and toks[0].isascii() and toks[0].isalpha() and len(toks[0]) <= 3:
            cnt[toks[0]] += 1
    # round 445（P3-444-1）：光「出现 ≥5 次」不够——`ge` / `nis` / `os` / `sfp` 这些是**系列名**，
    # 报价单再多两台就会越线，把 `MODEL-0240` 和 `MODEL-0114` 并成一台。
    # 真正的厂商前缀必须**成对出现**：既有 `前缀-余下`，也有单独写「余下」的。没有成对写法就不剥。
    whole = {tuple(t) for t in lists}
    prefixes: set[str] = set()
    for q, n in cnt.items():
        if n < 5:
            continue
        tails = {tuple(t[1:]) for t in lists if t and t[0] == q and len(t) > 1}
        if tails & whole:
            prefixes.add(q)
    return prefixes


def _canon2(x: str, prefixes: set[str] | None = None) -> str:
    """规范化对齐（round 443，P3-442-2）：按词切、去掉**统计出来的**高频前缀、再拼回。

    实测：dump 文件名把分隔符换成 `_` 且常省掉厂商前缀，库内写 `前缀-编号`——只差一个前缀，
    按字符全等永远对不上。这里只做规范化对齐、不做模糊匹配：对不上就分类报数。
    按词比较而不是按字符，才能既对齐 `前缀-编号` 与 `编号`，又不把相邻编号（6002 / 6003）并成一个。
    """
    toks = _tokens(x)
    if len(toks) > 1 and toks[0] in (prefixes or ()):
        toks = toks[1:]
    return "|".join(toks)


def dump_combo(
    models: list[str],
) -> tuple[dict[str, tuple[int, str]], dict[str, tuple[int, str]], dict[str, object]]:
    """官网侧：(sku_id -> (复用口数, 依据), 统计信息)。

    判不出来就不进字典（不猜），但**必须回传**——被静默跳过的机型要打出来，
    否则「12 台全过」会被读成「全库都查过了」。
    """
    if not DUMP.exists():
        return {}, {}, {}
    uniq = list(dict.fromkeys(models))  # 去重：data 与 sku 表有重叠，重复会把「唯一命中」判成撞名
    # 前缀要在**库内名 ∪ dump 名**上统计：库内全写全称、dump 常省前缀，
    # 只看库内名就永远凑不出「成对写法」，于是什么前缀都剥不掉（445 实测正是这样，退回 7 台）。
    files: list[tuple[Path, dict[str, str]]] = []
    for f in sorted(DUMP.glob("*.json")):
        try:
            files.append((f, _leaves(json.load(open(f, encoding="utf-8")), {})))
        except (OSError, json.JSONDecodeError):
            continue
    dump_names = [(lv.get("型号") or lv.get("产品型号") or f.stem) for f, lv in files]
    prefixes = _prefixes(uniq + [n for n in dump_names if n])
    by_canon: dict[str, list[str]] = {}
    for m in uniq:
        by_canon.setdefault(_canon2(m, prefixes), []).append(m)
    out: dict[str, tuple[int, str]] = {}
    ten_out: dict[str, tuple[int, str]] = {}
    card_decided: list[str] = []
    stats: dict[str, object] = {
        "card_dumps": 0,       # 官网写「按卡定」的 dump 份数
        "card_hit": 0,         # 其中名字能对上库内唯一型号的份数
        "card_models": set(),  # 对上多少台型号（同一型号常有多份 dump）
        "dump_total": 0,       # 全部 dump 份数
        "port_dumps": 0,       # 带端口字段的份数（口径：含「总光口数」或「千兆SFP光口」字段）
        "multi_write": 0,      # 同一台有多写法（全称 / 省略前缀），去掉前缀后同串，取其一
        "ambiguous": [],       # 同键命中多台不同名字，报歧义、不猜
        "ten_quoted": 0,       # 官网给了万兆复用口数的台数（独立槽 combo_10g_ports）
        "not_quoted": [],      # 库内查无此型号（不在报价单）——已按有无端口字段分栏
        "not_quoted_port": 0,  # 其中带端口字段的（真缺口）
        "not_quoted_other": 0, # 其中不带端口字段的（光模块/电源等配件，不是缺口）
    }
    for f, lv in files:
        stats["dump_total"] += 1
        # round 444（P3-443-1）：口径写死——「带端口字段」= 含 `总光口数` 或 `千兆SFP光口` 字段。
        # 442/443 报的 186 就是这个口径；换成「任一光/电口字段」会变成 292，两个数都真、但含义不同。
        if "总光口数" in lv or "千兆SFP光口" in lv:
            stats["port_dumps"] += 1
        by_card = "根据实际业务卡" in (lv.get("总光口数", "") or lv.get("千兆SFP光口", ""))
        if by_card:
            stats["card_dumps"] += 1  # 先数全部 dump，再看能不能对上库内型号——对不上的也得报出来
        name = lv.get("型号") or lv.get("产品型号") or f.stem
        hit = by_canon.get(_canon2(name, prefixes), [])
        if not hit:
            # round 446（P3-445-1）：查无要分栏。带端口字段的才是「该有却缺」，
            # 光模块 / 电源这类配件本来就没有端口字段，混在一起会把 5 台查无读成 5 个缺口。
            stats["not_quoted"].append(name)
            # 分栏口径**故意比 186 那份宽**：这里问的是「这台是不是一台带网口的设备」，
            # 所以任一带「电口 / 光口」的字段都算（网桥写「百兆电口」，按 186 的口径会被判成配件）。
            # 两个数含义不同，各自带口径印出来，不许并排摆着让人以为漏了。
            if any(("电口" in k or "光口" in k) for k in lv):
                stats["not_quoted_port"] += 1
            else:
                stats["not_quoted_other"] += 1
            continue
        # 同一键下命中多台就报歧义、**不取代表**（round 444，P2-443-1）：
        # 443 取最长写法当代表，把「真机」换成了等长套包里的一条，且等于列表序、不稳定。
        # 命中的写法只有「全称 / 省前缀」之别时（去掉前缀后完全同串）才算同一台。
        if len(hit) > 1:
            variants = {_canon2(x, prefixes) for x in hit}
            if len(variants) > 1:
                stats["ambiguous"].append(f"{name}->{sorted(set(hit))[:3]}")
                continue
            stats["multi_write"] += 1
        hit = [max(hit, key=len)]
        if by_card:
            stats["card_hit"] += 1
            stats["card_models"].add(hit[0])
        gig, ten = lv.get("千兆光电复用口", ""), lv.get("万兆光电复用口", "")
        # round 446（收 P3-444-2）：万兆复用口单独立槽，**不进** `combo_ports`、也不从千兆账里减。
        # 445 是「遇到就 FAIL、等人拆槽」，那等于把一个已知问题挂在门禁上；
        # 现在槽位已登记（`combo_10g_ports`，rule_only），有值就落库、缺行就报，不再靠红灯笼记事。
        mt = re.match(r"\s*(\d+)", ten or "")
        if mt and int(mt.group(1)) > 0:
            ten_out[hit[0]] = (int(mt.group(1)), f"万兆光电复用口={ten}")
            stats["ten_quoted"] += 1
        got: tuple[int, str] | None = None
        m = re.match(r"\s*(\d+)", gig or "")
        if m and int(m.group(1)) > 0:
            got = (int(m.group(1)), f"千兆光电复用口={gig}")
        # 两侧都写「不支持」才算官否认复用（26 口那台就是这种：26 = 24 千兆 + 2 万兆）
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
    stats["card_decided"] = sorted(set(card_decided))
    return out, ten_out, stats
def violations(data: dict[str, dict[str, float]]) -> list[str]:
    """千兆账与万兆账**分开算**（round 446）。

    千兆：combo_ports ≤ min(电口, 千兆光口)，且 ≤ 千兆光口。
    万兆：combo_10g_ports ≤ 万兆光口（有值才判）。**万兆绝不进千兆的减法**——
    445 之前两段合在一槽，一台「8 电 + 24 千兆光 + 4 万兆复用」会被算成物理口 28（真实 32）。
    """
    bad: list[str] = []
    for model, m in sorted(data.items()):
        combo = m.get("combo_ports")
        cu, fi = m.get("copper_ports"), m.get("fiber_ports")
        if combo is not None:
            if combo < 0:
                bad.append(f"{model}: combo_ports={combo:.0f} 为负")
            if cu is None or fi is None:
                bad.append(
                    f"{model}: 有 combo_ports={combo:.0f}，但缺 {'copper_ports' if cu is None else 'fiber_ports'} 行（复用的是什么说不清）"
                )
            else:
                if combo - min(cu, fi) > 1e-9:
                    bad.append(
                        f"{model}: combo_ports={combo:.0f} > min(电口 {cu:.0f}, 千兆光口 {fi:.0f})——复用口不可能比两边都多"
                    )
                if combo - fi > 1e-9:
                    bad.append(f"{model}: combo_ports={combo:.0f} > 千兆光口 {fi:.0f}——复用口也是光口，不能多于光口")
        ten = m.get("combo_10g_ports")
        if ten is None:
            continue
        if ten < 0:
            bad.append(f"{model}: combo_10g_ports={ten:.0f} 为负")
        f10 = m.get("fiber_10g_ports")
        if f10 is not None and ten - f10 > 1e-9:
            bad.append(f"{model}: combo_10g_ports={ten:.0f} > 万兆光口 {f10:.0f}——万兆复用口也是万兆光口")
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


def reverse_missing_ten(
    data: dict[str, dict[str, float]], tens: dict[str, tuple[int, str]]
) -> list[str]:
    """官网给了万兆复用口 ⇒ 库里必须有 `combo_10g_ports` 行（与千兆侧同一条反向规则）。"""
    bad: list[str] = []
    for model, (n, why) in sorted(tens.items()):
        got = data.get(model, {}).get("combo_10g_ports")
        if got is None:
            bad.append(f"{model}: 官网给了万兆复用口 {n}（{why}），库里没有 combo_10g_ports 行")
        elif got + 1e-9 < n:
            bad.append(f"{model}: 官网万兆复用口 {n}（{why}），库里只有 {got:.0f}")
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
    dumps, tens, stats = dump_combo(
        sorted(data) + sorted(r[0] for r in conn.execute("select sku_id from sku"))
    )
    if self_test:
        data.setdefault("__SELFTEST__", {"combo_ports": 9.0, "copper_ports": 8.0, "fiber_ports": 8.0})
        dumps["__SELFTEST_DUMP__"] = (8, "自测注入")
        # 万兆侧：库里只有 1 个，官网 5 个 → 反向必须报；另有一台 combo_10g > 万兆光口 → 正向必须报
        data.setdefault("__SELFTEST10__", {"combo_10g_ports": 1.0, "fiber_10g_ports": 4.0})
        tens["__SELFTEST10_DUMP__"] = (5, "自测注入")
        data.setdefault("__SELFTEST10_BAD__", {"combo_10g_ports": 6.0, "fiber_10g_ports": 4.0})
    bad = violations(data) + reverse_missing(data, dumps) + reverse_missing_ten(data, tens)
    if self_test:
        hit_a = any("__SELFTEST__" in b for b in bad)
        hit_d = any("__SELFTEST_DUMP__" in b for b in bad)
        hit_10 = any("__SELFTEST10_DUMP__" in b for b in bad)
        hit_10a = any("__SELFTEST10_BAD__" in b for b in bad)
        if not (hit_a and hit_d and hit_10 and hit_10a):
            print(
                "PORT_LEDGER_FAIL：自测没抓住注入项"
                f"（千兆正向 {'ok' if hit_a else '漏'} / 千兆反向 {'ok' if hit_d else '漏'}"
                f" / 万兆反向 {'ok' if hit_10 else '漏'} / 万兆正向 {'ok' if hit_10a else '漏'}）"
            )
            return 1
        # 边界断言（P3-445-3）：万兆复用在**一行里分段**显示，但账必须分开算。
        # 验法：千兆侧本来合规的参数，塞一个很大的 combo_10g_ports 进来，不许冒出任何千兆违例；
        # 反过来万兆侧自己超了万兆光口，必须报。
        quiet = violations({"X": {"copper_ports": 8.0, "fiber_ports": 8.0, "combo_ports": 2.0, "combo_10g_ports": 99.0}})
        assert not quiet, f"万兆复用不许算进千兆账：{quiet}"
        loud = violations({"X": {"combo_10g_ports": 6.0, "fiber_10g_ports": 4.0}})
        assert any("combo_10g_ports" in b for b in loud), loud
        bad = [b for b in bad if "__SELFTEST" not in b]
        if bad:
            print("PORT_LEDGER_FAIL：自测时干净库也有违例：")
            for b in bad:
                print(f"  {b}")
            return 1
        # round 443（P3-442-2）：前缀/分隔符/大小写归一到同一个键，但相邻编号绝不许归一。
        # 造「有前缀 + 无前缀」成对写法：只有成对出现才认前缀（P3-444-1）
        fake = [f"PFX-60{n:02d}" for n in range(10)] + [f"60{n:02d}" for n in range(10)]
        pfx = _prefixes(fake)
        assert pfx == {"pfx"}, pfx
        # 反例：系列名光出现、没有成对写法 → 不许当厂商前缀（否则 MODEL-0241 与 GE-X 会被并成一台）
        series = [f"PFX-GE-SFP-{n}" for n in range(10)] + [f"PFX-GE-{n}" for n in range(10)]
        assert "ge" not in _prefixes(series), _prefixes(series)
        # 中文首段不许当前缀（`包-…` 这类）
        assert "包" not in _prefixes([f"包-ZJHK-{n:03d}" for n in range(10)]), _prefixes([f"包-ZJHK-{n:03d}" for n in range(10)])
        assert _canon2("PFX-6002", pfx) == _canon2("6002", pfx) == _canon2("pfx 6002", pfx)
        assert _canon2("PFX-6002", pfx) != _canon2("PFX-6003", pfx)
        assert _canon2("PFX-310 V2", pfx) == _canon2("310_V2", pfx), "分隔符与大小写也要统一"
        assert _canon2("PFX-310 V2", pfx) != _canon2("PFX-310 V3", pfx), "型号后缀不许被吃掉"
        print("PORT_LEDGER_SELFTEST_OK：正向违例、反向缺行、前缀归一都验过，干净库全绿")
        return 0
    combos = sum(1 for m in data.values() if "combo_ports" in m)
    combos10 = sum(1 for m in data.values() if "combo_10g_ports" in m)
    if bad:
        print(
            f"PORT_LEDGER_FAIL：{len(bad)} 处违例"
            f"（千兆 combo 行 {combos} 台 / 官网给了 {len(dumps)} 台；"
            f"万兆 combo 行 {combos10} 台 / 官网给了 {len(tens)} 台）"
        )
        for b in bad:
            print(f"  {b}")
        return 1
    # round 442（P3-441-3）：跳过的要打出来，别只报「12 台全过」——机框按卡定、官网没给数，
    # 都是「没查」而不是「查过没问题」。沉默的跳过和 440 那个毛病同源。
    print(
        f"PORT_LEDGER_OK：千兆 combo 行 {combos} 台（官网给了 {len(dumps)} 台）、"
        f"万兆 combo 行 {combos10} 台（官网给了 {len(tens)} 台）——"
        "三条千兆不变量 + 万兆不越万兆光口 + 两侧反向「官网有 ⇒ 库里必须有」全过"
    )
    # round 443（P3-442-2）：跳过要分类报数，别把三种性质不同的事合成一个「对不上」。
    card_decided = stats.get("card_decided") or []
    card_dumps = int(stats.get("card_dumps") or 0)
    card_hit = int(stats.get("card_hit") or 0)
    card_models = len(stats.get("card_models") or ())
    ambiguous = stats.get("ambiguous") or []
    not_quoted = stats.get("not_quoted") or []
    print(
        f"  dump 共 {stats['dump_total']} 份，带端口字段 {stats['port_dumps']} 份"
        "（口径：含「总光口数」或「千兆SFP光口」字段；换成任一光/电口字段会是另一个数）"
    )
    if card_dumps:
        print(
            f"  官网按卡定 {card_dumps} 份 dump：名字对上库内型号 {card_hit} 份（{card_models} 个型号，同型号常有多份 dump）；"
            f"{card_dumps - card_hit} 份未参与反向核对"
        )
    if card_decided:
        print(f"    · 其中 {len(card_decided)} 个型号「口数取决于插什么业务卡」判不了：" + " / ".join(card_decided[:5]) + (" …" if len(card_decided) > 5 else ""))
    if ambiguous:
        print(f"    · 名字归一后撞上多台（宁缺勿猜）{len(ambiguous)} 份：" + " / ".join(sorted(set(ambiguous))[:5]))
    if not_quoted:
        # round 446（P3-445-1）：分两栏。带端口字段的是「该有却缺」，其余是配件（本来没有端口）。
        print(
            f"    · 库内查无此型号（不在报价单，不进补参队列）{len(not_quoted)} 份："
            f"带网口字段 {int(stats.get('not_quoted_port') or 0)} 份（真缺口，口径：任一「电口/光口」字段，"
            "比上面 186 的宽）/ "
            f"不带 {int(stats.get('not_quoted_other') or 0)} 份（光模块/电源等配件，本来没有网口）"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
