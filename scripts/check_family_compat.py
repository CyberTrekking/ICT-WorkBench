#!/usr/bin/env python3
"""族兼容契约 ↔ 引擎常量一致性门禁（D-545）。

为什么要这个脚本：项目里「契约写了、代码没接」和「代码改了、契约没跟」这两种漂移
已经各发生过（round 190 统计：23 份契约里 0 份能同时答出「哪些型号属哪族 /
跨族允许还是禁止 / 默认值与例外怎么登记」三问，而 `device-admission.yaml` 那 16 条规则
在配单运行时一条都不读）。所以族契约不能只写文件，必须有会红的检查：

  1. `contracts/family-compat.yaml` 的 `series_keywords` / `demand_keywords`
     必须与 `core/ingest/src/plan.rs` 的 `OPTICAL_SERIES_KEYWORDS` /
     `OPTICAL_DEMAND_KEYWORDS` **逐字且同序**一致。
  2. 契约声明的落点函数必须在源码里真实存在。
  3. 引擎里出现「易光 / PON」字面量但没走常量（散落硬编码）即失败。

退出码 0 = 通过；非 0 = 失败，CI 应拦。
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONTRACT = ROOT / "contracts" / "family-compat.yaml"
PLAN_RS = ROOT / "core" / "ingest" / "src" / "plan.rs"
NLQ_RS = ROOT / "core" / "ingest" / "src" / "nlq.rs"

failures: list[str] = []


def load_contract() -> dict:
    text = CONTRACT.read_text(encoding="utf-8")
    # 不引入 yaml 依赖：本文件只需要两个列表 + 几个落点名字，按行取即可
    out = {}
    for key in ("series_keywords", "demand_keywords"):
        m = re.search(rf"^\s*{key}:\s*(\[[^\]]*\])", text, re.M)
        if not m:
            failures.append(f"契约里找不到 {key}")
            continue
        out[key] = re.findall(r'"([^"]+)"', m.group(1))
    out["enforcement"] = re.findall(r'where:\s*"([^"]+)"', text)
    return out


def rust_const(path: Path, name: str) -> list[str] | None:
    src = path.read_text(encoding="utf-8")
    m = re.search(rf"pub const {name}: &\[&str\] = &\[([^\]]*)\];", src)
    if not m:
        return None
    return re.findall(r'"([^"]+)"', m.group(1))


def check_keywords(contract: dict) -> None:
    pairs = [
        ("series_keywords", PLAN_RS, "OPTICAL_SERIES_KEYWORDS"),
        ("demand_keywords", PLAN_RS, "OPTICAL_DEMAND_KEYWORDS"),
    ]
    for ckey, path, rname in pairs:
        want = contract.get(ckey)
        got = rust_const(path, rname)
        if want is None:
            continue
        if got is None:
            failures.append(f"{path.name} 里找不到 `{rname}`（契约 {ckey} 无承接常量）")
            continue
        if want != got:
            failures.append(
                f"{ckey} 与 {rname} 不一致：契约={want} 代码={got}（单边改动必须两边同时改）"
            )


def check_enforcement(contract: dict) -> None:
    for where in contract.get("enforcement", []):
        # 形如 "core/ingest/src/plan.rs::load_candidates"
        if "::" not in where:
            continue
        # 形如 `core/ingest/src/plan.rs::load_candidates` 或 `...::Cand::is_optical`：
        # 文件名一定在第 2 段，符号取最后一段
        parts = where.split("::")
        path_part, symbol = parts[0], parts[-1]
        target = ROOT / path_part
        if not target.exists():
            failures.append(f"落点文件不存在：{spot(path_part)}")
            continue
        src = target.read_text(encoding="utf-8")
        base = symbol.split("(")[0].strip()
        if base not in src:
            failures.append(f"落点符号不存在：{spot(path_part)}::{base}")


def spot(s: str) -> str:
    return s


def check_no_scattered_literals() -> None:
    """引擎里不许散落「易光 / PON」字面量（除常量定义与注释）。"""
    for path in (PLAN_RS, NLQ_RS):
        for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            stripped = line.strip()
            if stripped.startswith("//") or stripped.startswith("///"):
                continue
            if "OPTICAL_SERIES_KEYWORDS" in line or "OPTICAL_DEMAND_KEYWORDS" in line:
                continue
            # GPON/EPON 那两行是既有的「PON 协议识别」（把 GPON 层标成 pon 品类），
            # 不是族判据，豁免；族判据只认 `易光 / 全光 / 分光` 这类产品线词。
            if "GPON" in line or "EPON" in line:
                continue
            if re.search(r'"(易光|全光|分光)"', line):
                # 常量定义那两行是唯一合法出处
                if "pub const" in line:
                    continue
                failures.append(
                    f"{path.relative_to(ROOT)}:{lineno} 散落族字面量，应改用常量：" + stripped[:80]
                )


def main() -> int:
    if not CONTRACT.exists():
        print("FAMILY_COMPAT_FAIL: 契约 contracts/family-compat.yaml 不存在")
        return 1
    contract = load_contract()
    check_keywords(contract)
    check_enforcement(contract)
    check_no_scattered_literals()

    if failures:
        print("FAMILY_COMPAT_FAIL:")
        for f in failures:
            print("  -", f)
        return 1

    print(
        "FAMILY_COMPAT_OK: 契约关键词与引擎常量一致（series "
        f"{len(contract.get('series_keywords', []))} / demand "
        f"{len(contract.get('demand_keywords', []))}），落点符号齐，无散落字面量"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
