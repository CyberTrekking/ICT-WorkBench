#!/usr/bin/env bash
# 探针集指纹（review 303 P3③）：`临时/` 被 .gitignore 忽略，两台机器上的探针目录天然可以不同，
# 于是「117/192 张探针」这种数**换个人就复现不了**。以后报任何「N/M 张」都带上这个指纹，
# 或者直接贴本脚本打印的文件清单。
# 用法：
#   bash scripts/probe_set_fingerprint.sh            # 打印「个数 + 指纹」
#   bash scripts/probe_set_fingerprint.sh --list     # 连清单一起打印
set -uo pipefail
DIR="${TMP_PROBES:-临时/probes}"
if [ ! -d "$DIR" ]; then
  printf '找不到探针目录：%s\n' "$DIR" >&2
  exit 2
fi
N=$(ls "$DIR"/*.json 2>/dev/null | wc -l | tr -d ' ')
FP=$(ls "$DIR"/*.json 2>/dev/null | xargs -n1 basename | LC_ALL=C sort | shasum -a 256 | cut -c1-16)
printf '%s 个探针 / 指纹 %s\n' "$N" "$FP"
if [ "${1:-}" = "--list" ]; then
  ls "$DIR"/*.json | xargs -n1 basename | LC_ALL=C sort
fi
