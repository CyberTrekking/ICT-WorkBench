#!/usr/bin/env bash
# 导出盲审用的干净树。round 186 的教训：只 git archive 会漏掉 .local/ 下**跑用例必需**的数据，
# 审查方拿到 ch1 这类需求会因为缺 chassis-no-engine.tsv 跑出 53,430 / 18,523，跟基线对不上，
# 然后被迫怀疑代码。所以把「必须随树走」的文件清单固化在这里，缺一个就报错退出。
set -euo pipefail

DEST="${1:-/tmp/wb-review-tree}"
ROOT="$(git rev-parse --show-toplevel)"

rm -rf "$DEST"
mkdir -p "$DEST"
git -C "$ROOT" archive HEAD | tar -x -C "$DEST"

REQUIRED=(
  ".local/ictwb.db"              # SKU 主数据，跑任何用例都要
  ".local/device-class.tsv"      # 机型分类
  ".local/chassis-no-engine.tsv" # 免主控机箱清单，ch1 少了它会算出另一套价
  ".local/009-review.md"         # 审查留痕，append-only
)

mkdir -p "$DEST/.local"
missing=0
for f in "${REQUIRED[@]}"; do
  if [[ -f "$ROOT/$f" ]]; then
    cp "$ROOT/$f" "$DEST/$f"
  else
    echo "缺必需数据文件：$f" >&2
    missing=1
  fi
done
[[ $missing -eq 0 ]] || exit 1

echo "导出完成：${DEST}（HEAD $(git -C "$ROOT" rev-parse --short HEAD)）"
echo "随树数据：${REQUIRED[*]}"
