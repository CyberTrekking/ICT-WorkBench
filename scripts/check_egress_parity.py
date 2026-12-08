#!/usr/bin/env python3
"""出机白名单两边对账：config/egress-allowlist.yaml ↔ core/egress/src/lib.rs 的 builtin()。

Rust 侧不能用 yaml（仓库无 yaml 依赖，R-14），所以规则硬编码在 builtin()，
必须与 yaml 契约保持一字不差。本脚本把两边的字段名集合比一遍。

退出码：0 = 一致；1 = 漂移。漂移是 P0 级：白名单多一条就漏出去，少一条就误拦。
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
YAML = ROOT / "config" / "egress-allowlist.yaml"
RS = ROOT / "core" / "egress" / "src" / "lib.rs"

BUCKETS = ("deny", "sanitize_before_send", "allow")


def parse_yaml(path: Path) -> dict[str, set[str]]:
    """极简解析：只认顶层 `桶:` 下的 `  - field  # 注释`。yaml 结构由契约测试守着。"""
    out: dict[str, set[str]] = {b: set() for b in BUCKETS}
    cur = None
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.rstrip()
        if not line or line.lstrip().startswith("#"):
            continue
        m = re.match(r"^([a-z_]+):\s*(\[\])?\s*$", line)
        if m and m.group(1) in BUCKETS:
            cur = m.group(1)
            continue
        if re.match(r"^\S", line):
            cur = None  # 其它顶层键（status 等）
            continue
        if cur:
            m = re.match(r"^\s+-\s+([A-Za-z_][A-Za-z0-9_]*)\s*(#.*)?$", line)
            if m:
                out[cur].add(m.group(1))
    return out


def parse_rust(path: Path) -> dict[str, set[str]]:
    src = path.read_text(encoding="utf-8")
    out: dict[str, set[str]] = {}
    for b in BUCKETS:
        # 取 `pub fn builtin()` 里 `b: [ "a", "b", ].into_iter()` 这一段
        m = re.search(
            r"pub fn builtin\(\)[\s\S]*?\n    \}\n",
            src,
        )
        body = m.group(0) if m else ""
        seg = re.search(rf"{b}:\s*\[([\s\S]*?)\]\s*\.into_iter\(\)", body)
        if not seg:
            out[b] = set()
            continue
        out[b] = set(re.findall(r'"([A-Za-z_][A-Za-z0-9_]*)"', seg.group(1)))
    return out


def main() -> int:
    y = parse_yaml(YAML)
    r = parse_rust(RS)
    bad = False
    for b in BUCKETS:
        if y[b] != r[b]:
            bad = True
            print(f"FAIL {b}: yaml-only={sorted(y[b] - r[b])} rust-only={sorted(r[b] - y[b])}")
        else:
            print(f"OK   {b}: {len(y[b])} 条一致")
    print("EGRESS_PARITY_OK" if not bad else "EGRESS_PARITY_DRIFT")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
