#!/usr/bin/env python3
"""D-223 四项性质检查的运行器。

**本文件当前不含任何实现**——四项检查的判定逻辑必须写在 Rust core，脚本只负责
调用并如实汇报。现状是每一项都返回「未实现」，退出码 2。

为什么要有这个文件：`check_gate_override.py --gate m2_property` 需要一个可执行
对象来判 PASS/FAIL，否则「四项待建」就只是文档里的一句话。

用法：
  python3 scripts/property_selftest.py --list             # 列出四项及其应验内容
  python3 scripts/property_selftest.py --check <id>       # 跑一项

退出码（约定，不得自创）：
  0 = 该项全部断言通过
  1 = 该项有断言失败（已实现但结论错）
  2 = 未实现（含本文件的现状）——**2 永远不等于通过**
  3 = 参数错误

四项的判定对象与最小断言集（供将来实现时照抄，不得缩减）：

1. property_hard_filter
   输入一组「已知答案」的需求 + 产品库，断言：任何一档的输出都满足全部硬约束；
   且把任一硬约束改严后，原方案必须被判失败（防止「永远返回空方案」也算通过）。

2. property_self_consistent
   断言：任一档输出过完自洽校验器（槽位 / 电源 / 端口 / 引擎 / 引用完整性）后
   零失败码；并至少有一条**故意不自洽**的用例（空机箱、超槽位、电源不适配、
   一号槽空）必须被拦下——正反例都要，只有正例等于没测。

3. property_role_zero
   断言：候选集与交付行中 `role ∈ {subassembly, accessory, license, bundle}`
   的独立行数为 0；且组合型配置的子件在展开视图里可见（D-112）。

4. property_no_expansion
   断言：`exact_match` 意图的输出不出现需求未要求的设备角色；同一需求改成
   `full_network` 时才允许整网展开——两个意图的差分必须可观测。
"""

from __future__ import annotations

import argparse
import sys

CHECKS: dict[str, str] = {
    "property_hard_filter": "任一档输出满足全部硬约束；改严约束后原方案必须失败",
    "property_self_consistent": "自洽校验零失败码，且四类故意不自洽用例必须被拦",
    "property_role_zero": "子件/授权/套包/配件零整机行；组合子件展开可见",
    "property_no_expansion": "exact_match 零整网展开；与 full_network 的差分可观测",
}


def run_one(check_id: str) -> int:
    if check_id not in CHECKS:
        print(f"ERROR: 未知检查项 {check_id}", file=sys.stderr)
        return 3
    # 实现前：一律 2。不得改成 0 来「让门禁先绿」。
    print(f"NOT_IMPLEMENTED: {check_id}")
    print(f"  应验内容：{CHECKS[check_id]}")
    print("  判定逻辑必须落在 Rust core，脚本只调用（D-101 / R-01 / R-02）")
    return 2


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--check", default="")
    args = parser.parse_args(argv)
    if args.list:
        for cid, desc in CHECKS.items():
            print(f"{cid}\t{desc}")
        return 0
    if not args.check:
        parser.print_usage(sys.stderr)
        return 3
    return run_one(args.check)


if __name__ == "__main__":
    sys.exit(main())
