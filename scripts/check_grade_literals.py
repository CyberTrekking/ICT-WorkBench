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

# 扫描面（三档口径，第 83 轮 C-83-2 对齐 docstring 与实现）：
#   ① 全扫：`core/**`、`contracts/**` 的 .sql/.yaml/.yml —— 这些是数据面/契约面，等级即落库值；
#   ② 窄扫：`scripts/**/*.py` —— **只抓「把等级写成落库值」的位置**
#      行尾可写 `# grade-literal-ok` 显式豁免（只用于断言非法值被拒的负例夹具；可 grep 审计）
#      （`"evidence_grade": "E1s"` / `evidence_grade = "E1s"` / `evidence_grade='E1s'`），
#      不抓比较与合法别名读取（`audit_e1s_source.py` 里 `== "E1s"` 是比对历史数据，不是写值）；
#   ③ 不扫 `.rs`：`Grade::E1s` 是标识符，其唯一转换点由 `Grade::as_str` + round-trip 单测守护。
SCAN_DIRS = ["core", "contracts"]
SCAN_SUFFIX = {".sql", ".yaml", ".yml"}
SCRIPT_DIR = "scripts"
# 赋值位置：键名或变量名必须与 evidence_grade 相关，值必须是字符串字面量
ASSIGN = re.compile(
    r"""["']?evidence_grade["']?\s*[:=]\s*["'](?P<lit>E[0-9](?:-?s)?)["']"""
)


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


def iter_scripts(root: Path):
    base = root / SCRIPT_DIR
    if base.exists():
        for p in base.rglob("*.py"):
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
    for p in iter_scripts(root):
        if p.name == Path(__file__).name:
            continue  # 本文件里写的是「规则示例」，不是落库值
        try:
            text = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        for lineno, line in enumerate(text.splitlines(), start=1):
            code = line.split("#", 1)[0]
            if "grade-literal-ok" in line:
                continue  # 显式豁免：只允许用于「断言非法值被拒」的负例夹具
            for m in ASSIGN.finditer(code):
                lit = m.group("lit")
                if lit not in ALLOWED:
                    bad.append((p, f"{lit}（第 {lineno} 行赋值位）"))
    return bad


def self_test() -> int:
    cases = [
        ("等级五枚举", "E0 E1 E1-s E2 E3", {"E0", "E1", "E1-s", "E2", "E3"}),
        ("错拼 E1s", "evidence_grade='E1s'", {"E1s"}),
        ("表外 E4", "grade IN ('E4')", {"E4"}),
        ("E2E 不算等级", "断网 E2E 完成一次配单", set()),
    ]
    assign_cases = [
        ('写值 E1s 必抓', '{"evidence_grade": "E1s",}', True),
        ("等号写值 E1s 必抓", "evidence_grade = 'E1s'", True),
        ("比较不算写值", 'if g == "E1s": pass', False),
        ("合法写值不抓", '{"evidence_grade": "E1-s"}', False),
    ]
    fails = 0
    for name, text, expect in cases:
        got = scan_text(text)
        ok = got == expect
        print(f"  [{'PASS' if ok else 'FAIL'}] {name} -> {sorted(got)}")
        fails += 0 if ok else 1
    for name, text, must_hit in assign_cases:
        hit = [m.group("lit") for m in ASSIGN.finditer(text) if m.group("lit") not in ALLOWED]
        ok = bool(hit) == must_hit
        print(f"  [{'PASS' if ok else 'FAIL'}] {name} -> {hit}")
        fails += 0 if ok else 1
    # C-84-2：豁免口 `# grade-literal-ok` 只允许出现在「断言非法值被拒」的负例夹具里。
    # 数字写死在这里：**多一个就红**，逼下一个人来解释，而不是悄悄给自己开个口子。
    EXPECTED_EXEMPTIONS = 5
    here = Path(__file__).resolve().parent
    got_ex: list[tuple[str, int]] = []
    for py in sorted(here.glob("*.py")):
        if py.name == Path(__file__).name:
            continue
        for i, line in enumerate(py.read_text(encoding="utf-8").splitlines(), 1):
            if "grade-literal-ok" in line:
                got_ex.append((py.name, i))
    ok_ex = len(got_ex) == EXPECTED_EXEMPTIONS
    if not ok_ex:
        print(f"  [FAIL] 豁免口计数 == {EXPECTED_EXEMPTIONS} -> 实际 {len(got_ex)}：{got_ex}")
    else:
        print(f"  [PASS] 豁免口计数 == {EXPECTED_EXEMPTIONS}（{got_ex}）")
    fails += 0 if ok_ex else 1

    total = len(cases) + len(assign_cases) + 1
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{total}")
        return 1
    print(f"SELF_TEST_PASS: {total}/{total}")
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
