#!/usr/bin/env python3
"""把提交信息里的品牌词替换成 BRAND1 / BRAND2……（D-573 ②）。

为什么不在这里写第二份品牌名单（round 247 Q3 的教训）：
    名单抄两份，迟早一份新一份旧。这里**直接从检测器 import `BRAND_RE`**，
    检测器改了几个词，这里自动跟着改。

为什么不是统一换成 `BRAND`：
    「BRAND 251 行 / BRAND 540 行」是两份不同报价文件，压成同一个词就读不出原意了。
    按**首次出现顺序**编号（BRAND1、BRAND2…），同一个词在不同提交里恒定。
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from check_brand_neutral import BRAND_RE  # noqa: E402  唯一来源，不抄第二份


def main() -> int:
    text = sys.stdin.read()
    seen: dict[str, str] = {}

    def sub(m) -> str:
        word = m.group(0)
        key = word.lower()
        if key not in seen:
            seen[key] = f"BRAND{len(seen) + 1}"
        return seen[key]

    sys.stdout.write(BRAND_RE.sub(sub, text))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
