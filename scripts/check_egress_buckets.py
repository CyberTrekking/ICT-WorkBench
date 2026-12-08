#!/usr/bin/env python3
"""出机白名单三桶互斥检查（T12 第 139 轮 Y2 / P3 七撇）。

`config/egress-allowlist.yaml` 里有三个桶：deny / sanitize_before_send / allow。
一个字段同时进两个桶 = 两份真相，实现时谁先判谁后判决定命运。要求：
  1. 三桶两两交集为空；
  2. `allow` 里的字段不得与 deny / sanitize 同名；
  3. 未识别的顶层键直接 FAIL（结构写错要早报，不能静默忽略）。
本地无 pyyaml，按缩进做最小解析。
"""
from __future__ import annotations

import sys
from pathlib import Path

PATH = Path("config/egress-allowlist.yaml")
BUCKETS = ("deny", "sanitize_before_send", "allow")
FLOW_VIOLATIONS: list[str] = []
KNOWN_TOP = {"status", "deny", "sanitize_before_send", "allow", "batch"}


def parse(text: str) -> dict[str, list[str]]:
    out: dict[str, list[str]] = {b: [] for b in BUCKETS}
    cur = None
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].rstrip()
        if not line.strip():
            continue
        if not line.startswith(" "):
            key, _, val = line.partition(":")
            key = key.strip()
            cur = key if key in BUCKETS else None
            if key in BUCKETS:
                flow = val.split("#", 1)[0].strip()
                if flow == "[]":
                    out[cur] = []
                elif flow.startswith("["):
                    # 第 140 轮 Z2：flow 风格（`allow: [a, b]`）不解析——**直接 FAIL**，
                    # 否则这道专防「两份真相」的检查会被一种写法整桶绕过。
                    FLOW_VIOLATIONS.append(f"{key}: {flow}")
            continue
        s = line.strip()
        if cur and s.startswith("- "):
            out[cur].append(s[2:].strip())
    return out


def top_keys(text: str) -> list[str]:
    keys = []
    for raw in text.splitlines():
        line = raw.split("#", 1)[0]
        if line and not line.startswith((" ", "\t")) and ":" in line:
            keys.append(line.split(":", 1)[0].strip())
    return keys


def main() -> int:
    if not PATH.exists():
        print("EGRESS-BUCKETS FAIL 文件不存在")
        return 1
    text = PATH.read_text(encoding="utf-8")
    buckets = parse(text)
    bad = False
    for i, a in enumerate(BUCKETS):
        for b in BUCKETS[i + 1:]:
            dup = sorted(set(buckets[a]) & set(buckets[b]))
            if dup:
                print(f"EGRESS-BUCKETS FAIL {a} 与 {b} 同时含：{', '.join(dup)}")
                bad = True
    if FLOW_VIOLATIONS:
        for v in FLOW_VIOLATIONS:
            print(f"EGRESS-BUCKETS FAIL 用了 flow 列表写法，本检查器不解析，请改 block 风格：{v}")
        bad = True
    unknown = [k for k in top_keys(text) if k not in KNOWN_TOP]
    if unknown:
        print(f"EGRESS-BUCKETS FAIL 未识别的顶层键：{', '.join(unknown)}")
        bad = True
    if bad:
        return 1
    print(
        "EGRESS-BUCKETS OK 三桶互斥（deny "
        f"{len(buckets['deny'])} / sanitize {len(buckets['sanitize_before_send'])} / allow {len(buckets['allow'])}）"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
