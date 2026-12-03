#!/usr/bin/env python3
"""型号匹配的唯一口径实现 —— V9-5（前半）.

问题：`.local/analyze_power.py` / `.local/build_catalog.py` 用
`key in 适配产品.replace("MODEL-","")` 判板卡是否适配某机箱。子串包含会把
`MODEL-0616` 认成 `MODEL-0615`、把 `MODEL-0254` 认成 `MODEL-0252`——新 SKU 一进表就
静默多算板卡，方案跟着错，而错的地方看不出错。

口径（本条即唯一口径，调用方不得自己写匹配）：
  1. 适配产品字段是**型号清单**，分隔符实测为 `、` / 换行 / 逗号 / 空白；
  2. 每个 token 去掉可选 `MODEL-` 前缀后与目标型号**整串相等**才算命中；
  3. 不做子串包含、不做前缀通配、不做大小写模糊；
  4. `不支持` / 空值 / 纯说明文字 → 零命中（不得回退成「加起来看」）。

用 D-103 的话说：这是**硬约束级别的结构事实**，宁可漏做（缺边会被
edge_integrity 抓到）也不能错做（多出的边没有东西能抓）。
"""

from __future__ import annotations

import re

# 型号 token：字母数字开头，允许中途 `-`。用于从自由文本里切型号。
_TOKEN_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9\-]*")

_SEPARATORS = re.compile(r"[、,，;；\n\r\t]+")

_NEGATIVE = {"不支持", "无", "空", "-", "—", "不涉及"}


def _strip_prefix(token: str) -> str:
    """去掉厂商前缀只做一次，且不吞掉型号自身的字母。"""
    t = token.strip().strip("。.；;，,、 ")
    # 注意 "MODEL-" 是 3 个字符：写 t[2:] 会留下 "-MODEL-0226"，全部命中失效
    return t[3:] if t.upper().startswith("MODEL-") else t


def parse_adapt_products(raw: str | None) -> set[str]:
    """把「适配产品」字段解析成归一化型号集合（已去 MODEL- 前缀）。"""
    if raw is None:
        return set()
    text = str(raw).strip()
    if not text or text in _NEGATIVE:
        return set()
    # 优先按显式分隔符切；再把每段里的型号 token 全取出来，
    # so「MODEL-0533（主控槽位不占用）」这类带说明的也能取到型号。
    out: set[str] = set()
    for seg in _SEPARATORS.split(text):
        seg = seg.strip()
        if not seg or seg in _NEGATIVE:
            continue
        for tok in _TOKEN_RE.findall(seg):
            t = _strip_prefix(tok)
            if t and t not in _NEGATIVE:
                out.add(t)
    return out


def adapts_to(adapt_raw: str | None, model: str) -> bool:
    """该板卡是否适配 model（整串相等，不猜）。"""
    target = _strip_prefix(str(model))
    return bool(target) and target in parse_adapt_products(adapt_raw)


def same_model(a: str, b: str) -> bool:
    """两个型号是否同一台（同样整串相等，用于机箱 / 电源比对）。"""
    x, y = _strip_prefix(str(a)), _strip_prefix(str(b))
    return bool(x) and x == y
