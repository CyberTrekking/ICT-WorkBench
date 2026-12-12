#!/usr/bin/env python3
"""用例属性守卫（round 417）。

为什么要这道闸：`#[test]` 属性掉了，函数照样编译、`cargo test` 也不会报错——它只是
**不跑**。全量数字只少 1，没人看得出来。round 402 的 `multi_unit_port_basis_is_spelled_out`
就这么静默躺了 15 轮，round 414 的主备用例在 416 插入新用例时又掉了一次。

判据（可机检、不看注释）：测试目录里**函数体含 assert 的 `fn name()`**，其上方 3 行内
必须有 `#[test]`（或 `#[tokio::test]` / `#[rstest]`）。辅助函数通常不带 assert，不会被误报；
如果某个辅助函数真带 assert，就显式加 `#[allow(dead_code)]` 并按本脚本提示标注。
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ATTRS = ("#[test]", "#[tokio::test", "#[rstest")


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


def main() -> int:
    files = list(ROOT.glob("core/**/tests/*.rs")) + list(ROOT.glob("core/**/src/**/*.rs"))
    bad: list[str] = []
    for f in files:
        s = f.read_text(encoding="utf-8", errors="replace")
        for m in re.finditer(r"(?m)^(?:pub )?fn (\w+)\(\)[^{]*\{", s):
            body = fn_body(s, m.end())
            if "assert" not in body:
                continue
            head = s[max(0, m.start() - 80): m.start()]
            if any(a in head for a in ATTRS):
                continue
            line = s[: m.start()].count("\n") + 1
            bad.append(f"{f.relative_to(ROOT)}:{line} {m.group(1)}")
    if bad:
        print(f"TEST_ATTR_FAIL：{len(bad)} 个含断言的用例没有 #[test]（不会跑，但也不会报错）")
        for b in bad:
            print(f"  {b}")
        return 1
    print(f"TEST_ATTR_OK：{len(files)} 个文件，没有「含断言但没有 #[test]」的函数")
    return 0


if __name__ == "__main__":
    sys.exit(main())
