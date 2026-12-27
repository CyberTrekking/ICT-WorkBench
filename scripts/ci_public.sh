#!/usr/bin/env bash
# 公开仓 CI：只跑公开树里可离线复现的检查（不依赖 .local 私有数据、离线 crates 缓存、macOS swift）。
# 本地用法：bash scripts/ci_public.sh
# 公开工作流：.github/workflows/contracts.yml 调用本脚本。
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT" || exit 2

FAIL=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1"; FAIL=1; }
skip() { printf 'SKIP  %s\n' "$1"; }

run_check() {
  local label="$1"; shift
  if "$@"; then pass "$label"; else fail "$label"; fi
}

# 1. 契约 YAML 可解析（缺 pyyaml 记 SKIP，不假装通过）
python3 - <<'PY'
import glob
import sys
try:
    import yaml
except ImportError:
    sys.exit(3)
for path in sorted(glob.glob("contracts/*.yaml")):
    with open(path, encoding="utf-8") as handle:
        data = yaml.safe_load(handle)
    assert isinstance(data, dict) and data.get("contract_id"), f"{path} 缺 contract_id"
print(f"parsed {len(glob.glob('contracts/*.yaml'))} contracts")
PY
case $? in
  0) pass "contracts parse" ;;
  3) skip "contracts parse（pyyaml 未安装）" ;;
  *) fail "contracts parse" ;;
esac

# 2. 公开树完整性：PNG 不损坏、Python 可编译、JSON 可解析、JS 语法
run_check "_export_validate.py（HEAD 树 PNG/Python/JSON/JS）" python3 scripts/_export_validate.py "$ROOT"
run_check "_export_validate.py --all-history（全历史唯一 PNG/Python）" python3 scripts/_export_validate.py --all-history "$ROOT"
run_check "_export_scrub.py --self-test" python3 scripts/_export_scrub.py --self-test

# 3. 公开可复现的静态门禁（纯标准库）
run_check "check_legacy_writing.py" python3 scripts/check_legacy_writing.py
run_check "check_m5_shells.py --static" python3 scripts/check_m5_shells.py --static
run_check "check_no_hosted_ocr.py" python3 scripts/check_no_hosted_ocr.py
run_check "check_icon.py" python3 scripts/check_icon.py
run_check "check_brand_neutral.py" python3 scripts/check_brand_neutral.py

# 4. 前端类型/单元/构建（需要 node；CI 工作流用 actions/setup-node 安装）
if command -v node >/dev/null 2>&1 && [ -f ui-tauri/package.json ]; then
  if (cd ui-tauri && npm ci --no-audit --no-fund && npm test && npm run build) >/tmp/ictwb_ci_public_frontend.log 2>&1; then
    pass "ui-tauri npm ci / test / build"
  else
    tail -60 /tmp/ictwb_ci_public_frontend.log
    fail "ui-tauri npm ci / test / build"
  fi
else
  skip "ui-tauri npm（未安装 node 或缺少 package.json）"
fi

# 5. Rust 核心 workspace 编译检查（不跑需要 .local 私有数据的测试；公开 CI 提供网络拉 crates）
if command -v cargo >/dev/null 2>&1; then
  if cargo check --workspace --locked >/tmp/ictwb_ci_public_cargo.log 2>&1; then
    pass "cargo check --workspace --locked"
  else
    tail -60 /tmp/ictwb_ci_public_cargo.log
    fail "cargo check --workspace --locked"
  fi
else
  skip "cargo check（未安装 cargo）"
fi

if [ "$FAIL" -eq 0 ]; then
  echo "CI_PUBLIC_OK"
  exit 0
fi
echo "CI_PUBLIC_FAIL"
exit 1