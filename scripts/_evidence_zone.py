#!/usr/bin/env python3
"""证据区判定（共享模块）——`check_brand_neutral.py` 与 `redact_models.py` 都用这一份。

为什么必须抽出来（N-88-2，T12 第 88 轮）：
    两个脚本各自写了一套 `URL_RE` / `productModel=` / `.pdf` 的判定。规则一旦漂，
    「清理工具认为可以不动的」与「门禁认为算证据的」就会不一致，而且**没有任何机检会发现**
    ——账说证据 36 处、工具说跳过 20 处，谁对没人知道。

什么算证据区（保守定义，宁可多算）：
    1. URL 本体：`http(s)://` 到空白/引号/括号为止；
    2. 取证字段名之后到行尾：`source_url` / `evidence_url` / `productModel=` / `url:`；
    3. `.pdf` 附件名之后的同行余下部分。

用法：
    from _evidence_zone import spans, inside, count_inside
"""
from __future__ import annotations

import re

URL_RE = re.compile(r"https?://[^\s\"'<>)\]]+")
EVIDENCE_FIELD_RE = re.compile(r"(source_url|evidence_url|productModel\s*=|url\s*:|\.pdf\b)")


def spans(text: str) -> list[tuple[int, int]]:
    """返回文本里的证据区区间列表（可能重叠，调用方用 `inside` 判）。"""
    out = [m.span() for m in URL_RE.finditer(text)]
    out += [(m.start(), len(text)) for m in EVIDENCE_FIELD_RE.finditer(text)]
    return out


def spans_per_line(line: str) -> list[tuple[int, int]]:
    """按行取区间：字段名之后只到行尾，不跨行吞掉后文（清理工具需要这个粒度）。"""
    out = [m.span() for m in URL_RE.finditer(line)]
    out += [(m.start(), len(line)) for m in EVIDENCE_FIELD_RE.finditer(line)]
    return out


def inside(pos: int, zone: list[tuple[int, int]]) -> bool:
    return any(a <= pos < b for a, b in zone)


def count_inside(text: str, pattern: re.Pattern[str]) -> int:
    """数某个模式在证据区内的命中（整篇口径，供门禁记账）。"""
    zone = spans(text)
    return sum(1 for m in pattern.finditer(text) if inside(m.start(), zone))


if __name__ == "__main__":
    # 自检：三行 fixture，证据区命中数与人工数一致
    sample = (
        'a = "https://example.com/x?productModel=ABC-1"\n'
        'source_url: https://example.com/y\n'
        'b = "just text"\n'
    )
    n = count_inside(sample, re.compile(r"example\.com"))
    expected = 2
    print(f"evidence-zone fixture: {n} (expect {expected})")
    raise SystemExit(0 if n == expected else 1)
