#!/usr/bin/env bash
# 只读 CI 校验（本地与 GitHub Actions 共用同一份逻辑）。
# 用法：bash scripts/ci_local.sh
# 退出码：全部 PASS / 允许的 SKIP → 0；任一 FAIL → 1。
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT" || exit 2
. scripts/env.sh

FAIL=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1"; FAIL=1; }
skip() { printf 'SKIP  %s\n' "$1"; }

# 1. 契约可解析（真解析器）。缺 pyyaml 记 SKIP，绝不记 PASS。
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
  3) skip "contracts parse (pyyaml 未安装，本地跳过；CI 必装)" ;;
  *) fail "contracts parse" ;;
esac

# 2. 技术基线禁用项（forbidden 声明行本身除外）
if [ -z "$(grep -niE 'alpha|beta|preview' contracts/tech-baseline.yaml | grep -vE '^[0-9]+:forbidden:')" ]; then
  pass "tech-baseline forbidden scan"
else
  fail "tech-baseline forbidden scan"
fi

# 3. 原型完整性（R-19）
if command -v shasum >/dev/null 2>&1; then
  HASH_CMD="shasum -a 256"
else
  HASH_CMD="sha256sum"
fi
EXPECTED=$(grep -E '^  sha256:' contracts/prototype-integrity.yaml | awk '{print $2}')
ACTUAL=$($HASH_CMD prototype/index.html | awk '{print $1}')
if [ -n "$EXPECTED" ] && [ "$EXPECTED" = "$ACTUAL" ]; then
  pass "prototype sha256"
else
  fail "prototype sha256 expected=$EXPECTED actual=$ACTUAL"
fi

# 4. 业务数据未入库（R-18）
if [ -z "$(git ls-files | grep -E '^(\.local/|\.env)')" ]; then
  pass "no business data tracked"
else
  fail "no business data tracked"
fi

# 5. Rust 测试（本地离线；CI 有网时由 workflow 决定是否联网）
if cargo test --workspace --offline >/tmp/ci-cargo.log 2>&1; then
  pass "cargo test --workspace"
else
  fail "cargo test --workspace"
  tail -30 /tmp/ci-cargo.log
fi

# 6. Python 自测
for s in measure_r check_golden_adjudication eval_top1 check_nl_selftest; do
  if python3 "scripts/${s}.py" --self-test >/tmp/ci-"$s".log 2>&1; then
    pass "$s self-test"
  else
    fail "$s self-test"
    tail -10 /tmp/ci-"$s".log
  fi
done

if [ -f scripts/check_gate_override.py ]; then
  if python3 scripts/check_gate_override.py --self-test >/tmp/ci-gate.log 2>&1; then
    pass "gate_override self-test"
  else
    fail "gate_override self-test"
    tail -10 /tmp/ci-gate.log
  fi
else
  skip "gate_override not built yet (plan 002)"
fi

exit "$FAIL"
