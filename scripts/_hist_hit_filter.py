#!/usr/bin/env python3
"""过滤历史扫描的候选命中：JSON 的 integrity 是 base64 哈希，不参与型号/品牌判定。

与 check_brand_neutral._mask_integrity 保持同一口径。git grep -l 先找出候选
commit:path；这里只对 JSON 候选读回原文、遮蔽 integrity 值后重新匹配，避免
`sha512-...MODEL-0182...` 这类哈希偶然片段造成假命中；读不到内容时保留命中（fail-closed）。

用法：git grep -l ... 的输出经 stdin 传入；
      python3 scripts/_hist_hit_filter.py <repo> <pattern> <-i|空>
"""
from __future__ import annotations

import re
import subprocess
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from check_brand_neutral import _mask_integrity  # noqa: E402


def main() -> int:
    if len(sys.argv) < 4:
        print("用法：_hist_hit_filter.py <repo> <pattern> <-i|空>", file=sys.stderr)
        return 2
    repo, pattern, iflag = sys.argv[1], sys.argv[2], sys.argv[3]
    flags = re.IGNORECASE if iflag == "-i" else 0
    try:
        rx = re.compile(pattern, flags)
    except re.error as exc:
        print(f"正则无法编译：{exc}", file=sys.stderr)
        return 2
    cache: dict[tuple[str, str], bool] = {}
    for raw in sys.stdin:
        line = raw.rstrip("\n")
        if not line:
            continue
        if ":" not in line:
            continue
        commit, path = line.split(":", 1)
        # integrity 字段只出现在 JSON；其它文件直接按 git grep 命中保留。
        if not path.lower().endswith(".json"):
            print(line)
            continue
        key = (commit, path)
        if key not in cache:
            proc = subprocess.run(
                ["git", "-C", repo, "show", f"{commit}:{path}"],
                capture_output=True,
            )
            if proc.returncode != 0:
                # fail-closed：读不到就保留命中，绝不放行。
                cache[key] = True
            else:
                text = proc.stdout.decode("utf-8", "replace")
                cache[key] = bool(rx.search(_mask_integrity(text)))
        if cache[key]:
            print(line)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())