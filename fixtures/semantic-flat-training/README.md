# semantic-flat-training-v1

生产扁平契约（`fixtures/semantic-runtime/contract.json`：4 类 intent + 7 个顶层字段）的窄域 LoRA 训练与开发集。

- 生成脚本：`scripts/build_semantic_flat_dataset.py`
- 提示词：所有 `messages[0].content` 均由 `fixtures/semantic-runtime/prompt.txt` 经 `{{TEXT}}` 替换生成，与 `core/ingest/src/semantic.rs` / `llama-cli` 生产运行时同一模板。
- 标签：`messages[1].content` 是紧凑 JSON（恰好 7 键，数字为整数或 null，`hq_display` 为布尔）。
- 防泄漏：train 768 条、dev 208 条、blind 204 条三套数据使用互不重叠的手写句式族；builder 与 `scripts/check_semantic_contract.py` 双重机检全文重叠 0、归一化骨架重叠 0、与旧 `semantic-training` train/val 重叠 0。
- 旧 v8–v14 / `lm_understand` 实验线与旧 400 条 val 不参与本数据集生成、调参或验收（D-889）。

## 训练配置

MLX LoRA（冻结 `临时/qwen-sft/base`，`mlx-community/Qwen3.5-0.8B-4bit`）：

- `num_layers: 8`、`rank: 16`、`dropout: 0.05`、`scale: 20.0`
- `batch_size: 1`、`grad_accumulation_steps: 4`、`learning_rate: 3e-5`、`iters: 240`、`val_batches: 32`（1e-4 实测后期发散，已弃用）
- `max_seq_length: 576`：真实 tokenizer 实测 train/dev/blind 含 7 字段输出的总长度 489–516；512 会截断 4 条盲测输出。
- `mask_prompt: true`、`seed: 20261221`；adapter 输出 `临时/qwen-sft/adapter-flat-v1b`（同文件：`fixtures/semantic-flat-training/train_config.yaml`）

运行方式（在仓库根目录，MLX venv 在 `临时/qwen-sft/venv`）：

```bash
python3 scripts/build_semantic_flat_dataset.py
mkdir -p 临时/qwen-sft/flat-data
ln -sf "$PWD/fixtures/semantic-flat-training/train_sft.jsonl" 临时/qwen-sft/flat-data/train.jsonl
ln -sf "$PWD/fixtures/semantic-flat-training/dev_sft.jsonl" 临时/qwen-sft/flat-data/valid.jsonl
cd 临时/qwen-sft && ./venv/bin/mlx_lm.lora -c train_flat_v2.yaml
```

导出 Q4_K_M GGUF（只产出候选产物，不自动覆盖随包权重）：

```bash
MLX_FUSE="$PWD/临时/qwen-sft/venv/bin/mlx_lm.fuse" \
MLX_PY="$PWD/临时/qwen-sft/venv/bin/python" \
LLAMA_SRC="$PWD/临时/llama.cpp-b13547" \
LLAMA_QUANTIZE="$PWD/临时/llama-bin-b13547/llama-b13547/llama-quantize" \
scripts/export_semantic_flat_gguf.sh \
  临时/qwen-sft/adapter-flat-v1b 临时/qwen-sft/flat-v1b-q4_k_m.gguf
```

脚本内部：`mlx_lm.fuse --dequantize` → `convert_hf_to_gguf.py --outtype f16 --no-mtp` → 61 个 Qwen3.5 norm 张量减 1.0 → `llama-quantize Q4_K_M`，并自动清理 1.4GB 级中间文件。依赖的 `llama.cpp-b13547` 源码需把 `conversion/qwen.py` 的 `Qwen3_5TextModel._SHARED_INPUT_MERGES` 设为 `()`，保持张量命名与随包 GGUF 一致（若 Q4_K_M 量化掉增量，需先拍板再改 Q5/包体）。

开发集逐 checkpoint 评测：

```bash
临时/qwen-sft/venv/bin/python scripts/eval_semantic_lora.py \
  --model 临时/qwen-sft/base \
  --adapter 临时/qwen-sft/adapter-flat-v1b/0000240_adapters.safetensors \
  --val fixtures/semantic-flat-training/dev_sft.jsonl \
  --out reports/semantic-dev-flat-v1b-0240.json
```

## 接入门槛（只在生产 llama.cpp + GGUF Q4_K_M 上验收）

用 `scripts/run_semantic_baseline.py` 在 `fixtures/semantic-blind-v1/test.jsonl`（204 条）跑完整生产链路：

`规则 → 内置改写 → 合并后的 GGUF + 随包同版本 llama-cli + 同一提示词 + enable_thinking=false → 原句核对`

门槛（写入 `manifest.json::acceptance_gate_blind_v1`）：

- 错单（错误接受并出方案）= 0
- `accept_multi` ≥ 57/60
- `accept_cross` ≥ 44/48
- `clarify` ≥ 46/48
- `fallback` = 42/42
- `rule_success` = 6/6
- 只有全链路在 Q4_K_M 上达标才谈接入；不静默替换生产权重；若 Q4_K_M 量化掉适配增量需改包体/量化档位，交用户拍板。

## 2026-12-22 实际验收与接入（D-890）

- 生产 204 条盲测（`--workers 2`）：accept_multi 58/60、accept_cross 48/48、clarify 48/48、fallback 42/42、rule_success 6/6、wrong_accept 0；报告 `reports/semantic-lora-v1b-q4-blind-w2.md`。
- 候选权重 sha256 `65b5d1af9e003375e7babefebf309fcee5f4f3188b1e79652c1de7765841d157`（529,303,168 B）在 D-890 曾临时接入，随后 R-30 独立复核最终判 FAIL 并按 D-891 回退到旧生产权重；补齐 workers=1 完整复跑（全部门槛通过、无 invalid_output/timeout）与血缘记录后，R-30 二次复核 PASS，用户 2026-12-22 重新拍板接入（D-893）。
