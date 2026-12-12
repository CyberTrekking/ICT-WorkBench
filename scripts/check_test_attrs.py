#!/usr/bin/env python3
"""用例属性守卫（round 417 建；round 420 按 P3-417-1 重写判据）。

为什么要这道闸：`#[test]` 掉了，函数照样编译、`cargo test` 也不报错——它只是**不跑**。
全量只少 1，看不出来。round 402 与 414 的两条用例就这么静默躺过。

判据（P3-417-1 之后）：
1. 只看**测试上下文**：`core/**/tests/*.rs`，以及源码里 `#[cfg(test)]` 起的模块块
   （不扫业务代码里满地的 `debug_assert`，那是另一件事）。
2. 函数扫描**带参不带参都算**（原来只认 `fn name()`，带参用例整类在盲区）。
3. **只在文件里只出现一次的函数**（即没人调用它）才当用例；被别处调用的当辅助函数，
   不做属性要求——辅助函数带 assert 很常见，不能误报。
4. 属性必须**紧贴**函数（中间只允许空行/注释），且整块连续属性里出现 test 类属性；
   遇到 `}` 或代码行就停，不许借上一条用例的 `#[test]`。
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEST_ATTR = re.compile(r"^#\[(test|tokio::test|rstest|async_std::test)\b")
FN = re.compile(r"(?m)^(?:pub )?(?:async )?fn (\w+)\s*\(")


def fn_body(s: str, start: int) -> str:
    depth = 1
    i = start
    while i < len(s) and depth:
        if s[i] == "{":
            depth += 1
        elif s[i] == "}":
            depth -= 1
        i += 1
    return s[start:i]


def has_test_attr(lines: list[str], idx: int) -> bool:
    j = idx - 1
    while j >= 0:
        t = lines[j].strip()
        if not t or t.startswith("//"):
            j -= 1
            continue
        if t.startswith("#["):
            block = []
            k = j
            while k >= 0 and lines[k].strip().startswith("#["):
                block.append(lines[k].strip())
                k -= 1
            return any(TEST_ATTR.match(x) for x in block)
        return False
    return False


def cfg_test_regions(s: str) -> str:
    """把源码里的 `#[cfg(test)]` 模块块摘出来（只守测试代码，不碰业务函数）。"""
    out = []
    for m in re.finditer(r"#\[cfg\(test\)\]", s):
        start = s.find("{", m.end())
        if start < 0:
            continue
        depth, i = 1, start + 1
        while i < len(s) and depth:
            if s[i] == "{":
                depth += 1
            elif s[i] == "}":
                depth -= 1
            i += 1
        out.append(s[m.start():i])
    return "\n".join(out)


def check(files: list[Path]) -> list[str]:
    bad = []
    for f in files:
        raw = f.read_text(encoding="utf-8", errors="replace")
        s = raw if "/tests/" in str(f) else cfg_test_regions(raw)
        if not s.strip():
            continue
        lines = s.split("\n")
        for m in FN.finditer(s):
            name = m.group(1)
            body = fn_body(s, m.end())
            if "assert" not in body:
                continue
            # 只出现一次 = 没人调用 = 它本来就该是用例；被调用的当辅助函数
            if len(re.findall(rf"\b{re.escape(name)}\s*\(", s)) > 1:
                continue
            line_no = s[: m.start()].count("\n")
            if has_test_attr(lines, line_no):
                continue
            try:
                shown = f.relative_to(ROOT)
            except ValueError:
                shown = f.name  # 自证用的是临时目录，不在仓库下
            bad.append(f"{shown}:{line_no + 1} {name}")
    return bad


SELFTEST = """fn param_case(x: u8) {
    assert_eq!(x, 1);
}

#[test]
fn keeper() {}

fn thief() {
    assert!(true);
}

fn helper_used() -> u8 {
    assert!(true);
    1
}

#[test]
fn uses_helper() {
    assert_eq!(helper_used(), 1);
}
"""


def selftest() -> list[str]:
    """自证：这道闸必须能抓住「带参用例」与「偷上一条属性」，且不能误报辅助函数。

    判词 P3-417-1 的四例就在这里跑——闸改坏了，CI 会在这一项红，而不是等哪天又掉一条用例。
    """
    import tempfile

    problems: list[str] = []
    with tempfile.TemporaryDirectory() as d:
        f = Path(d) / "core" / "x" / "tests" / "t.rs"
        f.parent.mkdir(parents=True)
        f.write_text(SELFTEST, encoding="utf-8")
        bad = check([f])
        names = sorted(b.split()[-1] for b in bad)
        if names != ["param_case", "thief"]:
            problems.append(f"探针应只抓 param_case/thief，实际 {names}")
    return problems


def main() -> int:
    problems = selftest()
    if problems:
        print("TEST_ATTR_SELFTEST_FAIL：" + "；".join(problems))
        return 1
    files = list(ROOT.glob("core/**/tests/*.rs")) + list(ROOT.glob("core/**/src/**/*.rs"))
    bad = check(files)
    if bad:
        print(f"TEST_ATTR_FAIL：{len(bad)} 个含断言的用例没有 #[test]（不会跑，也不会报错）")
        for b in bad:
            print(f"  {b}")
        return 1
    print(f"TEST_ATTR_OK：{len(files)} 个文件，没有「含断言但没有 #[test]」的函数")
    return 0


if __name__ == "__main__":
    sys.exit(main())
