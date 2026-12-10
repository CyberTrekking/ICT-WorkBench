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
# 自测时用 `--self-test` + MOQ_BIN_DIRS 指向影子目录；不给这个开关就**不认环境变量**，
# 免得平时跑 CI 时被人用一句 export 把整个扫描面换掉（round 238）。
SELF_TEST = "--self-test" in sys.argv
_env = os.environ.get("MOQ_BIN_DIRS") if SELF_TEST else None
BIN_DIRS = [Path(p) for p in _env.split(":")] if _env else [ROOT / "target" / "debug", ROOT / "target" / "release"]

# 只查客户眼前可能出现的中文句子；`min_order_qty` 是库表字段名，编译进 SQL 是正常的
NEEDLES = ["最小提货量", "起订量", "起订数"]

# dealer 类产物（工具/导入）不得含「只有出方案才打印」的串——用来抓「把客户产物错登记成 dealer」。
# 今天只有 plan_network 含这些串（对照：`不可交付` 4 次、`连接：` 1 次，其余 7 个产物 0 次）。
DEALER_FORBIDDEN = ["不可交付"]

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


RESOURCE_SUFFIXES = (".strings", ".stringsdict", ".json", ".html", ".hbs", ".js", ".css", ".plist")


def bundle_resources() -> list[tuple[Path, str]]:
    """`.app` 包里送到客户眼前的资源文件（round 240）。

    只扫可执行是不够的：A 版 SwiftUI 的成品文案本来就落在 `.strings` / `.json` / `.html` 里。
    `include_str!("note.txt")` 这种源码层看不见的写法，只有「对最终产物按字节查」才兜得住，
    而「最终产物」= 可执行 + 资源。
    """
    out: list[tuple[Path, str]] = []
    for d in BIN_DIRS:
        if not d.is_dir():
            continue
        for p in sorted(d.rglob("*")):
            if not (p.is_file() and p.suffix in RESOURCE_SUFFIXES):
                continue
            rel = p.relative_to(d).as_posix()
            if ".app/Contents/" in rel:
                out.append((p, rel))
    return out


def executables() -> list[tuple[Path, str]]:
    """递归找可执行文件，返回 (路径, 相对 bin 目录的路径)。

    round 238：`iterdir()` 只看顶层，`.app` bundle（`bundle/macos/X.app/Contents/MacOS/X`）
    整片看不见；UI 出包正是这个形状。改成 rglob，并按**相对路径**登记。
    """
    out: list[tuple[Path, str]] = []
    for d in BIN_DIRS:
        if not d.is_dir():
            continue
        for p in sorted(d.rglob("*")):
            if not (p.is_file() and p.suffix != ".d" and p.suffix not in RESOURCE_SUFFIXES
                    and p.stat().st_mode & 0o111):
                # 资源文件不算可执行产物（内容由 bundle_resources() 单独扫）
                continue
            rel = p.relative_to(d).as_posix()
            # 顶层产物 + `.app` 包内的可执行；`build/`、`examples/`、`deps/` 是构建中间物，不是出货产物
            if "/" in rel and not rel.startswith("bundle/") and ".app/Contents/MacOS/" not in rel:
                continue
            out.append((p, rel))
    return out


def main() -> int:
    bins = executables()
    if not bins:
        print("MOQ_BIN_FAIL：target/{debug,release} 下没有可执行产物——先构建，别让这条静默跳过")
        return 1

    unknown = [rel for _, rel in bins if rel not in REGISTRY]
    if unknown:
        print("MOQ_BIN_FAIL：这些可执行产物没登记类别（客户可见与否必须显式说清，不能默认）")
        for n in unknown:
            print(f"  {n} —— 在 scripts/check_moq_in_binary.py 的 REGISTRY 里登记 customer/dealer")
        return 1

    bad = 0
    for b, rel in bins:
        kind = REGISTRY[rel]
        blob = b.read_bytes()
        if kind == "customer":
            for needle in NEEDLES:
                n = blob.count(needle.encode("utf-8"))
                if n:
                    bad += n
                    print(f"MOQ_BIN_FAIL：{b} 里出现「{needle}」× {n}——这句能到客户眼前")
        else:
            for needle in DEALER_FORBIDDEN:
                n = blob.count(needle.encode("utf-8"))
                if n:
                    bad += n
                    print(f"MOQ_BIN_FAIL：dealer 产物 {b} 里出现出方案专有串「{needle}」× {n}——是不是登记错了？")
    if bad:
        return 1

    for p, rel in bundle_resources():
        blob = p.read_bytes()
        for needle in NEEDLES:
            n = blob.count(needle.encode("utf-8"))
            if n:
                bad += n
                print(f"MOQ_BIN_FAIL：bundle 资源 {p} 里出现「{needle}」× {n}——客户装包就能看到")
    if bad:
        return 1

    checked = [rel for _, rel in bins if REGISTRY[rel] == "customer"]
    print(f"MOQ_BIN_OK：客户可见产物（{'、'.join(checked)}）里没有「最小提货量 / 起订量」字样")
    return 0


if __name__ == "__main__":
    sys.exit(main())
