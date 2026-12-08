#!/usr/bin/env bash
# 安装推送前置钩子（R-31：三条前置没同时满足不许 push）。
# 钩子只在本机生效，不入库；换机器后重跑一次即可。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOOK="$ROOT/.git/hooks/pre-push"
mkdir -p "$ROOT/.git/hooks"
cat > "$HOOK" <<'HOOKEOF'
#!/usr/bin/env bash
# 由 scripts/install_hooks.sh 生成：push 前跑两条机检，任一不过就拦。
set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1
fail=0
if ! python3 scripts/check_brand_history.py; then fail=1; fi
if ! python3 scripts/check_review_ledger.py; then fail=1; fi
if [ "$fail" -ne 0 ]; then
  echo "推送被拦：先让上面两项转绿（品牌历史清理 / 留痕修正）"
  exit 1
fi
HOOKEOF
chmod +x "$HOOK"
echo "已安装 $HOOK"
