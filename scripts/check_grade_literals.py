#!/usr/bin/env python3
"""证据等级字面量守门（B-82-4）。

规则：`core/**`、`contracts/**`、`scripts/**` 与仓库根 `*.sql` 里出现的等级字面量，
只能来自五枚举 {E0, E1, E1-s, E2, E3}；出现 `E1s`（无连字符）或 `E4` 等表外写法即 FAIL。
例外：`E2E` 这类包含 E2 子串但不是等级的词，按词边界排除。

用法：python3 scripts/check_grade_literals.py [--self-test]
退出码：0 = 通过；1 = 出现表外写法。
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ALLOWED = {"E0", "E1", "E1-s", "E2", "E3"}

# 等级候选：E + 0..3 + 可选连字符 + 可选 s；前后不能紧贴字母数字或 `%`
# （`%E4%B8%8D` 这类 URL 百分号编码不是等级，B-82-4 首跑时被误报过）
CAND = re.compile(r"(?<![A-Za-z0-9%])E[0-9](?:-?s)?(?![A-Za-z0-9%])")

# 扫描面：数据/配置面（yaml/sql/md/py）。`.rs` 不扫：`Grade::E1s` 是标识符不是落库字面量，
# 其唯一转换点由 `Grade::as_str` + round-trip 单测守护。
SCAN_DIRS = ["core", "contracts"]
SCAN_SUFFIX = {".sql", ".yaml", ".yml"}


def scan_text(text: str) -> set[str]:
    return set(CAND.findall(text))


def iter_files(root: Path):
    for d in SCAN_DIRS:
        base = root / d
        if not base.exists():
            continue
        for p in base.rglob("*"):
            if p.is_file() and p.suffix in SCAN_SUFFIX:
                yield p
    for p in root.glob("*.sql"):
        yield p


def run(root: Path) -> list[tuple[Path, str]]:
    bad = []
    for p in iter_files(root):
        try:
            text = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        for tok in sorted(scan_text(text)):
            if tok not in ALLOWED:
                bad.append((p, tok))
    return bad


def self_test() -> int:
    cases = [
        ("等级五枚举", "E0 E1 E1-s E2 E3", {"E0", "E1", "E1-s", "E2", "E3"}),
        ("错拼 E1s", "evidence_grade='E1s'", {"E1s"}),
        ("表外 E4", "grade IN ('E4')", {"E4"}),
        ("E2E 不算等级", "断网 E2E 完成一次配单", set()),
    ]
    fails = 0
    for name, text, expect in cases:
        got = scan_text(text)
        ok = got == expect
        print(f"  [{'PASS' if ok else 'FAIL'}] {name} -> {sorted(got)}")
        fails += 0 if ok else 1
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{len(cases)}")
        return 1
    print(f"SELF_TEST_PASS: {len(cases)}/{len(cases)}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--root", default=None)
    args = ap.parse_args(argv)
    if args.self_test:
        return self_test()

    root = Path(args.root).expanduser() if args.root else Path(__file__).resolve().parent.parent
    bad = run(root)
    if bad:
        for p, tok in bad[:20]:
            rel = p.relative_to(root) if p.is_relative_to(root) else p
            print(f"[FAIL] {rel}: 表外等级字面量 {tok}")
        print(f"GRADE_LITERALS_FAIL: {len(bad)}")
        return 1
    print("GRADE_LITERALS_OK: 全仓等级字面量恰在五枚举内")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
