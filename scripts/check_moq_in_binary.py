#!/usr/bin/env python3
"""客户可见的编译产物里不许出现「最小提货量 / 起订量」——按**字节**判，不按源码文本。

为什么要有这一步（round 234 / 236 审查）：
源码里 `concat!("最小提货", "量")`、`"\\u{…}"` 转义、两段 const 拼起来，按行 grep 一个都看不见；
但编译器会把它拼成客户眼前那句话。文本扫描这条路的天花板就在这，所以再加一道字节兜底——
这段文本能不能到客户眼前，源码答不了，编译器答得了。

覆盖面按**判据**来，不按人记（round 236）：
`target/debug` 与 `target/release` 下的**每个可执行文件都必须登记**在 `REGISTRY` 里，
登记成 `customer`（要按字节查）或 `dealer`（代理商 / 工具侧，不查）。
出现未登记的可执行 → FAIL。将来 UI 出包那天不登记就红，不用等人想起来。
"""
from __future__ import annotations

import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# 自测时用 MOQ_BIN_DIRS 指向影子目录（冒号分隔），不靠改脚本
_env = os.environ.get("MOQ_BIN_DIRS")
BIN_DIRS = [Path(p) for p in _env.split(":")] if _env else [ROOT / "target" / "debug", ROOT / "target" / "release"]

# 只查客户眼前可能出现的中文句子；`min_order_qty` 是库表字段名，编译进 SQL 是正常的
NEEDLES = ["最小提货量", "起订量", "起订数"]

# 产物 → 类别。新增任何可执行文件都必须在这里登记，否则本脚本直接 FAIL（不静默跳过）。
REGISTRY: dict[str, str] = {
    "plan_network": "customer",      # 出方案 CLI：客户看的方案与连接段都从这里出
    "plan_demo": "dealer",           # D-436 删源码后留在 target/ 的遗留产物，仅内部演示
    "apply_roles": "dealer",         # 角色分类工具
    "apply_substitution": "dealer",  # 替代关系工具
    "import_cases": "dealer",        # 案例导入
    "import_spec_dump": "dealer",    # 官网参数导入（导入层，代理商口径）
    "load_rule": "dealer",           # 规则导入
    "parse_demand_text": "dealer",   # 需求文本解析工具
}


def executables() -> list[Path]:
    out: list[Path] = []
    for d in BIN_DIRS:
        if not d.is_dir():
            continue
        for p in sorted(d.iterdir()):
            if p.is_file() and p.suffix != ".d" and p.stat().st_mode & 0o111:
                out.append(p)
    return out


def main() -> int:
    bins = executables()
    if not bins:
        print("MOQ_BIN_FAIL：target/{debug,release} 下没有可执行产物——先构建，别让这条静默跳过")
        return 1

    unknown = [b.name for b in bins if b.name not in REGISTRY]
    if unknown:
        print("MOQ_BIN_FAIL：这些可执行产物没登记类别（客户可见与否必须显式说清，不能默认）")
        for n in unknown:
            print(f"  {n} —— 在 scripts/check_moq_in_binary.py 的 REGISTRY 里登记 customer/dealer")
        return 1

    bad = 0
    for b in bins:
        if REGISTRY[b.name] != "customer":
            continue
        blob = b.read_bytes()
        for needle in NEEDLES:
            n = blob.count(needle.encode("utf-8"))
            if n:
                bad += n
                print(f"MOQ_BIN_FAIL：{b} 里出现「{needle}」× {n}——这句能到客户眼前")
    if bad:
        return 1

    checked = [b.name for b in bins if REGISTRY[b.name] == "customer"]
    print(f"MOQ_BIN_OK：客户可见产物（{'、'.join(checked)}）里没有「最小提货量 / 起订量」字样")
    return 0


if __name__ == "__main__":
    sys.exit(main())
