#!/usr/bin/env bash
# 把 MLX LoRA adapter 合入基座并导出 Q4_K_M GGUF（仅评测产物，不自动替换随包权重）。
#
# 用法:
#   scripts/export_semantic_flat_gguf.sh <adapter_dir> <out.gguf> [base_model_dir]
#
# 依赖（不在仓库内，放 临时/ 或外部路径，用环境变量指定）:
#   MLX_FUSE            mlx_lm.fuse（默认 临时/qwen-sft/venv/bin/mlx_lm.fuse）
#   MLX_PY              含 torch / gguf 转换依赖的 Python（默认 临时/qwen-sft/venv/bin/python）
#   LLAMA_SRC           llama.cpp b13547 源码（需把 conversion/qwen.py 的
#                       Qwen3_5TextModel._SHARED_INPUT_MERGES 设为 ()，与随包 GGUF 命名一致）
#   LLAMA_QUANTIZE      llama.cpp b13547 的 llama-quantize
#   LLAMA_GGUF_PY       llama.cpp 源码内 gguf-py 目录（默认 $LLAMA_SRC/gguf-py）
#
# 关键步骤（来自 .local/semantic-sft/README.md 旧导出记录）:
#   1. fuse --dequantize 得到可转换 HF 权重
#   2. convert_hf_to_gguf.py --outtype f16 --no-mtp
#   3. Qwen3.5 的 61 个 norm 张量减 1.0（GGUF zero-centered RMSNorm 约定）
#   4. llama-quantize Q4_K_M
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ADAPTER="${1:?usage: $0 <adapter_dir> <out.gguf> [base_model_dir]}"
OUT="${2:?usage: $0 <adapter_dir> <out.gguf> [base_model_dir]}"
BASE="${3:-$ROOT/临时/qwen-sft/base}"
MLX_FUSE="${MLX_FUSE:-$ROOT/临时/qwen-sft/venv/bin/mlx_lm.fuse}"
MLX_PY="${MLX_PY:-$ROOT/临时/qwen-sft/venv/bin/python}"
LLAMA_SRC="${LLAMA_SRC:?set LLAMA_SRC to llama.cpp b13547 source dir}"
LLAMA_QUANTIZE="${LLAMA_QUANTIZE:?set LLAMA_QUANTIZE to llama-quantize binary}"
LLAMA_GGUF_PY="${LLAMA_GGUF_PY:-$LLAMA_SRC/gguf-py}"

for f in "$BASE/config.json" "$MLX_FUSE" "$MLX_PY" "$LLAMA_SRC/convert_hf_to_gguf.py" "$LLAMA_QUANTIZE" "$LLAMA_GGUF_PY/gguf"; do
  [[ -e "$f" ]] || { echo "missing dependency: $f" >&2; exit 2; }
done
ADAPTER="$(cd "$(dirname "$ADAPTER")" && pwd)/$(basename "$ADAPTER")"
BASE="$(cd "$BASE" && pwd)"
OUT_DIR="$(cd "$(dirname "$OUT")" && pwd)"
OUT="$OUT_DIR/$(basename "$OUT")"
WORK="$(mktemp -d "$OUT_DIR/export-flat.XXXXXX")"
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT

echo "[1/4] fuse adapter -> HF"
"$MLX_FUSE" --model "$BASE" --adapter-path "$ADAPTER" --save-path "$WORK/fused" --dequantize >/dev/null

echo "[2/4] convert HF -> f16 GGUF"
"$MLX_PY" "$LLAMA_SRC/convert_hf_to_gguf.py" "$WORK/fused" \
  --outfile "$WORK/f16.gguf" --outtype f16 --no-mtp >/dev/null
rm -rf "$WORK/fused"

echo "[3/4] patch 61 Qwen3.5 norm tensors (-1.0)"
"$MLX_PY" - "$LLAMA_GGUF_PY" "$WORK/f16.gguf" <<'PY'
import sys
import numpy as np

sys.path.insert(0, sys.argv[1])
import gguf  # noqa: E402

path = sys.argv[2]
reader = gguf.GGUFReader(path)
suffixes = (
    "attn_norm.weight",
    "post_attention_norm.weight",
    "attn_q_norm.weight",
    "attn_k_norm.weight",
)
targets = [
    t for t in reader.tensors
    if t.name == "output_norm.weight" or any(t.name.endswith("." + s) for s in suffixes)
]
assert len(targets) == 61, f"expected 61 norm tensors, got {len(targets)}"
with open(path, "r+b") as f:
    for t in targets:
        assert t.tensor_type == 0, (t.name, t.tensor_type)
        arr = np.array(t.data, dtype=np.float32) - 1.0
        f.seek(t.data_offset)
        f.write(arr.astype("<f4").tobytes())
print("patched", len(targets), "norm tensors")
PY

echo "[4/4] quantize Q4_K_M"
"$LLAMA_QUANTIZE" "$WORK/f16.gguf" "$OUT" Q4_K_M >/dev/null
echo "OK $OUT"
echo "sha256 $(shasum -a 256 "$OUT" | awk '{print $1}')"
ls -lh "$OUT"