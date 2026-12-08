#!/usr/bin/env python3
"""反爬（challenge）识别覆盖率门禁 —— **占位版**（T12 第 132 轮裁定 / 第 138 轮 X1）。

正式门槛（两条，均可机检）：
  1. 337 份 dump 里被判「被挡」的页面，命中 6 个标记的比例 ≥ 90%；
  2. 正常参数页被误判为 challenge 的比例 = 0。

现状：`6 个标记` 尚未用真实被挡语料回归，规则未定，所以本脚本**只输出 SKIP**。
要求（第 138 轮 X1）：SKIP 必须在汇总里显式列出，不允许静默通过。
批量开关（并发 / 全量抓取）打开前，本脚本必须转 PASS，否则不得开。
"""

from __future__ import annotations

import sys
from pathlib import Path

MARKERS = ["captcha", "验证码", "安全验证", "just a moment", "cf-challenge", "access denied"]
DUMP_DIR = Path(".local/spec-dump")


def main() -> int:
    pages = 0
    if DUMP_DIR.exists():
        pages = sum(1 for _ in DUMP_DIR.rglob("*") if _.is_file())
    print(
        "CHALLENGE-GATE SKIP 规则未定（6 个标记未经被挡语料回归；"
        f"当前可见 dump {pages} 份，含 step1 / step2 / probe，未做被挡页标注）"
    )
    print("  → 批量开关打开前必须转 PASS：被挡页命中 ≥90% 且正常页误判 =0")
    return 0


if __name__ == "__main__":
    sys.exit(main())
