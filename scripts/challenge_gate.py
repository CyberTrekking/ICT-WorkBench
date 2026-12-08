#!/usr/bin/env python3
"""反爬门禁 —— fail-closed 口径（用户 2026-12-08 拍板 A-002；第 143 轮改成消费实现输出）。

**本脚本不再自己判定任何一份应答**（第 143 轮 N-142-1）。它调用取证工具
`core/fetch/tests/verdict_dump.rs`（`--ignored`），逐行读 `VERDICT\t路径\tstatus\t分组\tverdict`，
只做统计与门槛。判定顺序只有一份：`ictwb_fetch::step2_verdict()`。

判据（全过才 PASS）：
  1. 不漏放：分组 blocked / api_error 的样本，verdict 无一为 `fetched`；
  2. 不误判：分组 page 的样本，verdict 必须全是 `fetched`；
  3. 不空转：blocked+api_error 至少 1 份，page 至少 100 份（分母塌了不许报零误判）；
  4. 取证可用：cargo 跑不起来 / 没有 VERDICT 行 → FAIL（「没法验证」不等于「没问题」）。

退出码：0 = PASS；1 = FAIL。
"""
from __future__ import annotations

import subprocess
import sys

MIN_PAGES = 100
CMD = [
    "cargo",
    "test",
    "-p",
    "ictwb-fetch",
    "--offline",
    "--",
    "--ignored",
    "verdict_dump",
    "--nocapture",
]


def run_dump() -> list[tuple[str, str, str, str]]:
    try:
        cp = subprocess.run(CMD, capture_output=True, text=True, timeout=600)
    except (OSError, subprocess.TimeoutExpired) as e:
        print(f"CHALLENGE-GATE FAIL 取证工具跑不起来：{type(e).__name__}")
        return []
    rows = []
    for line in cp.stdout.splitlines():
        if not line.startswith("VERDICT\t"):
            continue
        cols = line.split("\t")
        if len(cols) < 5:
            continue
        rows.append((cols[1], cols[2], cols[3], cols[4]))
    if not rows:
        print("CHALLENGE-GATE FAIL 取证工具没有输出 VERDICT 行（cargo 编译失败？）")
    return rows


def main() -> int:
    rows = run_dump()
    if not rows:
        return 1

    stats: dict[str, dict[str, int]] = {}
    for _, _, group, verdict in rows:
        stats.setdefault(group, {}).setdefault(verdict, 0)
        stats[group][verdict] += 1

    blocked_n = sum(v for g in ("blocked", "api_error") for v in stats.get(g, {}).values())
    leaked = [p for p, _, g, v in rows if g in ("blocked", "api_error") and v == "fetched"]
    pages = [(p, v) for p, _, g, v in rows if g == "page"]
    misjudged = [p for p, v in pages if v != "fetched"]
    step1_n = sum(stats.get("step1", {}).values())

    print(
        "CHALLENGE-GATE 样本 "
        f"blocked {sum(stats.get('blocked', {}).values())} 份、"
        f"api_error {sum(stats.get('api_error', {}).values())} 份、"
        f"page {len(pages)} 份、step1 {step1_n} 份（另计不混入）"
    )
    print(
        f"  不漏放：{blocked_n - len(leaked)}/{blocked_n} 未落入 fetched"
        + (f"；漏放 {', '.join(leaked[:5])}" if leaked else "")
    )
    print(
        f"  不误判：{len(pages) - len(misjudged)}/{len(pages)} 正常页判成 fetched"
        + (f"；误判 {', '.join(misjudged[:5])}" if misjudged else "")
    )
    if step1_n:
        dist = ", ".join(f"{k}×{v}" for k, v in sorted(stats["step1"].items()))
        print(f"  step1 通道（型号列表应答）：{dist}")

    if blocked_n < 1:
        print("CHALLENGE-GATE FAIL 没有任何非参数表样本，谓词为空")
        return 1
    if len(pages) < MIN_PAGES:
        print(f"CHALLENGE-GATE FAIL 正常页分母只有 {len(pages)} 份（<{MIN_PAGES}），不足以支持「零误判」")
        return 1
    if leaked:
        print("CHALLENGE-GATE FAIL 有非参数表应答被当成成功抓取——漏放即不安全")
        return 1
    if misjudged:
        print("CHALLENGE-GATE FAIL 有正常参数页没被判成 fetched——误判即丢数据")
        return 1
    print("CHALLENGE-GATE PASS（fail-closed，判定来自实现自身：不漏放、不误判、分母充足）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
