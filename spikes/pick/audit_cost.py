#!/usr/bin/env python3
"""价格口径体检：确认选型/比价一律用成本价，售价只出现在对外报价展示（D-343 / R-32）。

用户 2026-12-06 第三次重申「出方案、内部比价都要用成本价，严厉禁止用售价」。
这条规则靠人记不住，改成机检：
  ① 任何 `key=lambda ...` 排序键里出现 price 而不含 cost → 违规；
  ② 任何 min(...) / max(...) 收口行里出现 price 而不含 cost → 违规；
  ③ 组合件总价、报价单展示允许用 price，但必须写成 `_tot` / `tot` / 展示类变量名。

退出码 1 表示有违规，可直接串进 CI。
"""
import re
import sys
from pathlib import Path

SRC = Path(__file__).resolve().parent / "pick_any.py"
# 允许出现 price 的上下文：对外报价展示、组合件总价核算
ALLOW = ("报价", "展示", "tot", "display", "quote", "price_total")

def main() -> int:
    lines = SRC.read_text().split("\n")
    bad = []
    for i, ln in enumerate(lines, 1):
        if "price" not in ln:
            continue
        low = ln.lower()
        if any(k in ln or k in low for k in ALLOW):
            continue
        # 排序键（比价）必须用 cost；只有 cost 缺失时才允许 `cost or price` 兜底
        is_key = "key=" in ln
        is_agg = re.search(r"\b(min|max|sorted)\s*\(", ln) is not None
        if is_key or is_agg:
            has_cost = "cost" in ln.lower()
            if not has_cost:
                bad.append((i, ln.strip()))
        # `x.price or 0` 单独出现（既不是兜底也不是展示）要人工看一眼
        elif re.search(r"\.price\s+or\s+", ln) and "cost" not in low:
            bad.append((i, ln.strip()))

    if bad:
        print(f"[FAIL] 发现 {len(bad)} 处可能按售价比价：")
        for i, ln in bad:
            print(f"  L{i}: {ln}")
        print("\n口径：选型/方案/内部比价一律 cost；price 只用于对外报价单展示（D-343 / R-32）。")
        return 1
    print("[OK] 未发现按售价比价的路径（排序键与 min/max 收口均为成本价）。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
