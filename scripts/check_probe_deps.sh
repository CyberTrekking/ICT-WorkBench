#!/bin/bash
# round 344（收 review 343 建议）：仓外 worktree 复跑基线前的**前置断言**。
#
# 引擎除了 db 和品类表，还会静默读 4 张 `.local` 顶层名单（缺了不报错，只是判据悄悄变），
# 于是「只复制 db + 品类表」的 worktree 会跑出一批假差异——round 343 实测 114 行。
# 写进条款靠记性，写成断言才靠得住：缺文件直接非零退出，别让假差异混进结论。
#
# 用法：scripts/check_probe_deps.sh [根目录]    默认当前仓库根
set -u
root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
need="ictwb.db device-class.tsv chassis-no-engine.tsv chassis-shared-engine.tsv chassis-known-gap.tsv home-router.tsv"
missing=()
for f in $need; do
  [ -f "$root/.local/$f" ] || missing+=(".local/$f")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "PROBE_DEPS_MISSING ${root}：${missing[*]}"
  echo "整份复制顶层：find <仓库>/.local -maxdepth 1 -type f -exec cp -p {} $root/.local/ \\;"
  exit 1
fi
echo "PROBE_DEPS_OK ${root}（$need 全在）"
