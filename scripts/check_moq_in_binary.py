#!/usr/bin/env python3
"""客户可见成品里不许出现「最小提货量 / 起订量」——按**编译产物字节**判，不按源码文本。

为什么要有这一步（round 234 审查）：
源码里 `concat!("最小提货", "量")`、`"\\u{6700}\\u{5c0f}…"`、两段 const 拼起来，
按行 grep 一个都看不见；但编译器会把它拼成客户眼前那句话。文本扫描这条路的天花板就在这，
所以再加一道「二进制里按字节数」的兜底——这段文本能不能到客户眼前，源码答不了，编译器答得了。

用法：`python3 scripts/check_moq_in_binary.py`（二进制不存在时报 FAIL，不静默跳过）
"""
from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BINARIES = [
    ROOT / "target" / "debug" / "plan_network",
]
# 只查客户眼前可能出现的中文句子；`min_order_qty` 是库表字段名，编译进 SQL 是正常的
NEEDLES = ["最小提货量", "起订量", "起订数"]


def main() -> int:
    missing = [b for b in BINARIES if not b.exists()]
    if missing:
        print("MOQ_BIN_FAIL：找不到编译产物 " + "、".join(str(m.relative_to(ROOT)) for m in missing))
        print("  先 `cargo build -p ictwb-ingest --bin plan_network --offline`，别让这条静默跳过")
        return 1

    total = 0
    for b in BINARIES:
        blob = b.read_bytes()
        for needle in NEEDLES:
            n = blob.count(needle.encode("utf-8"))
            if n:
                total += n
                print(f"MOQ_BIN_FAIL：{b.relative_to(ROOT)} 里出现「{needle}」× {n}——这句话能到客户眼前")
    if total:
        return 1
    print("MOQ_BIN_OK：编译产物里没有「最小提货量 / 起订量」字样")
    return 0


if __name__ == "__main__":
    sys.exit(main())
