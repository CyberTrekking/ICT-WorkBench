#!/usr/bin/env python3
"""契约 `sku_param` 字段 ↔ DDL 列 逐字互校（T12 第 84 轮点检项）。

为什么要单独一项：
    契约 `contracts/sku-param-fields.yaml` 写了 13 个字段，DDL 少写一个 `fetched_at`
    时，**任何显式列名的 INSERT 都不会报错**——数据静默丢掉，直到某天要按抓取时间
    做过期重抓才发现「这一列一直是空的」。反过来 DDL 多一列、契约没登记，等于有块
    没人管的字段可以随便塞值。两边必须一字不差、且顺序一致（顺序影响 SELECT * 与
    人读，不作为正确性依赖，但错位通常意味着有人在草率改表）。

用法：
    python3 scripts/check_sku_param_fields_parity.py [--contract ...] [--ddl ...]
    python3 scripts/check_sku_param_fields_parity.py --self-test
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONTRACT = ROOT / "contracts" / "sku-param-fields.yaml"
DDL = ROOT / "core" / "schema" / "sql" / "sku_param.sql"

TABLE = "sku_param"
EXPECTED_COUNT = 13


def contract_fields(text: str, table: str = TABLE) -> list[str]:
    """从契约里取 `tables.<table>.fields[].name`，按出现顺序。

    只用缩进解析，不引 yaml 依赖（本机与 CI 都没有 PyYAML，而这条规则必须能在
    任何环境跑）。任何一步对不上就抛错——宁可不判，也不猜。
    """
    lines = text.splitlines()
    # 1) 定位 tables: 段
    start = None
    for i, ln in enumerate(lines):
        if re.fullmatch(r"tables:\s*", ln):
            start = i
            break
    if start is None:
        raise ValueError("契约里找不到 tables:")
    # 2) 定位  <两空格>table:
    tstart = None
    for i in range(start + 1, len(lines)):
        if re.fullmatch(rf"  {re.escape(table)}:\s*", lines[i]):
            tstart = i
            break
        # 遇到下一个一级键说明表不存在
        if lines[i] and not lines[i].startswith(" "):
            break
    if tstart is None:
        raise ValueError(f"契约 tables 下没有 {table}:")
    # 3) 定位 fields:，收集 - name: x
    fstart = None
    for i in range(tstart + 1, len(lines)):
        if re.fullmatch(r"    fields:\s*", lines[i]):
            fstart = i
            break
        if lines[i].startswith("  ") and not lines[i].startswith("   "):
            break
    if fstart is None:
        raise ValueError(f"契约 {table} 下没有 fields:")
    out: list[str] = []
    for i in range(fstart + 1, len(lines)):
        ln = lines[i]
        if ln.strip() and not ln.startswith("      "):
            break
        # 两种写法都要认：块式 `- name: x` 与流式 `- {name: x, type: ...}`
        m = re.match(r"^\s+- (?:name:\s*|\{name:\s*)([A-Za-z0-9_]+)", ln)
        if m:
            out.append(m.group(1))
    if not out:
        raise ValueError(f"契约 {table}.fields 解析为空")
    return out


def contract_nullability(text: str, table: str = TABLE) -> dict[str, bool]:
    """`fields[].nullable`（true = 允许 NULL）。只认 `nullable: true|false` 显式写法；
    缺写即抛错——默认值会让「忘了写」看起来像「允许为空」。"""
    lines = text.splitlines()
    start = next((i for i, ln in enumerate(lines) if re.fullmatch(r"tables:\s*", ln)), None)
    if start is None:
        raise ValueError("契约里找不到 tables:")
    tstart = None
    for i in range(start + 1, len(lines)):
        if re.fullmatch(rf"  {re.escape(table)}:\s*", lines[i]):
            tstart = i
            break
        if lines[i] and not lines[i].startswith(" "):
            break
    if tstart is None:
        raise ValueError(f"契约 tables 下没有 {table}:")
    fstart = None
    for i in range(tstart + 1, len(lines)):
        if re.fullmatch(r"    fields:\s*", lines[i]):
            fstart = i
            break
        if lines[i].startswith("  ") and not lines[i].startswith("   "):
            break
    if fstart is None:
        raise ValueError(f"契约 {table} 下没有 fields:")

    out: dict[str, bool] = {}
    buf = ""
    for i in range(fstart + 1, len(lines)):
        ln = lines[i]
        if ln.strip() and not ln.startswith("      "):
            break
        if ln.lstrip().startswith("- "):
            if buf:
                _absorb_nullable(buf, out)
            buf = ln
        elif buf:
            buf += " " + ln.strip()
    if buf:
        _absorb_nullable(buf, out)
    if not out:
        raise ValueError(f"契约 {table}.fields 无 nullable 解析结果")
    return out


def _absorb_nullable(entry: str, out: dict[str, bool]) -> None:
    m = re.search(r"\{?\s*name:\s*([A-Za-z0-9_]+)", entry)
    n = re.search(r"nullable:\s*(true|false)", entry)
    if not m:
        raise ValueError(f"契约字段条目认不出 name：{entry[:60]}")
    if not n:
        raise ValueError(f"契约字段 {m.group(1)} 没写 nullable")
    out[m.group(1)] = n.group(1) == "true"


def ddl_nullability(text: str, table: str = TABLE) -> dict[str, bool]:
    """DDL 列可空性：有 `NOT NULL` 即不可空。"""
    m = re.search(
        rf"CREATE TABLE IF NOT EXISTS {re.escape(table)} \((.*?)\n\);", text, re.S
    )
    if not m:
        raise ValueError(f"DDL 里找不到 CREATE TABLE {table}")
    out: dict[str, bool] = {}
    for ln in m.group(1).splitlines():
        cm = re.match(r"^    ([a-z_][a-z0-9_]*)\s+(TEXT|INTEGER|REAL|BLOB)\b", ln)
        if cm:
            out[cm.group(1)] = "NOT NULL" not in ln
    if not out:
        raise ValueError(f"DDL {table} 解析不出列")
    return out


def ddl_columns(text: str, table: str = TABLE) -> list[str]:
    """从 DDL 里取列名，按出现顺序。只认表体缩进 4 空格的 `列名 类型`。"""
    m = re.search(
        rf"CREATE TABLE IF NOT EXISTS {re.escape(table)} \((.*?)\n\);",
        text,
        re.S,
    )
    if not m:
        raise ValueError(f"DDL 里找不到 CREATE TABLE {table}")
    body = m.group(1)
    cols: list[str] = []
    for ln in body.splitlines():
        cm = re.match(r"^    ([a-z_][a-z0-9_]*)\s+(TEXT|INTEGER|REAL|BLOB)\b", ln)
        if cm:
            cols.append(cm.group(1))
    if not cols:
        raise ValueError(f"DDL {table} 解析不出列")
    return cols


def check(contract_text: str, ddl_text: str) -> list[str]:
    bad: list[str] = []
    c = contract_fields(contract_text)
    d = ddl_columns(ddl_text)
    if len(c) != EXPECTED_COUNT:
        bad.append(f"契约字段数 {len(c)} ≠ {EXPECTED_COUNT}")
    if len(d) != EXPECTED_COUNT:
        bad.append(f"DDL 列数 {len(d)} ≠ {EXPECTED_COUNT}")
    only_c = [x for x in c if x not in d]
    only_d = [x for x in d if x not in c]
    if only_c:
        bad.append(f"契约有、DDL 没有：{only_c}")
    if only_d:
        bad.append(f"DDL 有、契约没登记：{only_d}")
    if not only_c and not only_d and c != d:
        bad.append(f"字段顺序不一致：契约 {c} / DDL {d}")

    # N-84-4：名字对上但可空性反了，比缺列更隐蔽——契约说可空、DDL 却 NOT NULL，
    # 写入侧会以为能存 NULL，运行期被 SQLite 拒。
    try:
        cn = contract_nullability(contract_text)
        dn = ddl_nullability(ddl_text)
        for name in c:
            if name not in dn:
                continue
            if cn.get(name) != dn[name]:
                bad.append(
                    f"可空性不一致：{name} 契约 nullable={cn.get(name)} / DDL 允许 NULL={dn[name]}"
                )
    except ValueError as e:
        bad.append(f"可空性无法判定：{e}")
    return bad


def self_test() -> int:
    ok = 0
    fail = 0

    def case(name: str, cond: bool) -> None:
        nonlocal ok, fail
        if cond:
            ok += 1
            print(f"  [PASS] {name}")
        else:
            fail += 1
            print(f"  [FAIL] {name}")

    real_c = CONTRACT.read_text(encoding="utf-8")
    real_d = DDL.read_text(encoding="utf-8")
    case("真实契约↔DDL 一致", check(real_c, real_d) == [])

    # 少一列：契约有 fetched_at、DDL 删掉
    d_minus = real_d.replace("    fetched_at                 TEXT,\n", "")
    bad = check(real_c, d_minus)
    case("DDL 少一列 → 报", any("fetched_at" in x or "列数" in x for x in bad))

    # 多一列：DDL 加一个契约没有的
    d_plus = real_d.replace(
        "    source_domains             TEXT NOT NULL DEFAULT '[]',",
        "    source_domains             TEXT NOT NULL DEFAULT '[]',\n    mystery_col                TEXT,",
    )
    bad = check(real_c, d_plus)
    case("DDL 多一列 → 报", any("mystery_col" in x for x in bad))

    # 顺序错位
    swapped = real_d.replace(
        "    verified                   INTEGER NOT NULL DEFAULT 0 CHECK (verified IN (0, 1)),\n"
        "    manual_entry               INTEGER NOT NULL DEFAULT 0 CHECK (manual_entry IN (0, 1)),",
        "    manual_entry               INTEGER NOT NULL DEFAULT 0 CHECK (manual_entry IN (0, 1)),\n"
        "    verified                   INTEGER NOT NULL DEFAULT 0 CHECK (verified IN (0, 1)),",
    )
    bad = check(real_c, swapped)
    case("顺序错位 → 报", any("顺序" in x for x in bad))

    # 改名（同数量、一增一减）
    renamed = real_d.replace("    fetched_at                 TEXT,", "    fetch_time                 TEXT,")
    bad = check(real_c, renamed)
    case("字段改名 → 报", any("fetched_at" in x or "fetch_time" in x for x in bad))

    # 可空性反例：把 fetched_at 改成 NOT NULL（名字顺序都不变，只有可空性变了）
    notnull = real_d.replace(
        "    fetched_at                 TEXT,",
        "    fetched_at                 TEXT NOT NULL,",
    )
    bad = check(real_c, notnull)
    case("可空性反转 → 报", any("可空性" in x for x in bad))

    # 解析器对异常输入必须抛，不得返回空表硬判 PASS
    try:
        contract_fields("tables:\n  other:\n    fields: []\n")
        case("契约缺表 → 抛错", False)
    except ValueError:
        case("契约缺表 → 抛错", True)
    try:
        ddl_columns("CREATE TABLE IF NOT EXISTS nope (x TEXT);")
        case("DDL 缺表 → 抛错", False)
    except ValueError:
        case("DDL 缺表 → 抛错", True)

    print(f"SELF_TEST_{'PASS' if fail == 0 else 'FAIL'}: {ok}/{ok + fail}")
    return 0 if fail == 0 else 1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--contract", default=str(CONTRACT))
    ap.add_argument("--ddl", default=str(DDL))
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    bad = check(
        Path(a.contract).read_text(encoding="utf-8"),
        Path(a.ddl).read_text(encoding="utf-8"),
    )
    if bad:
        for x in bad:
            print(f"[FAIL] {x}")
        print("SKU_PARAM_FIELDS_FAIL")
        return 1
    print(f"SKU_PARAM_FIELDS_OK: {EXPECTED_COUNT} 字段逐字对齐（含 fetched_at）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
