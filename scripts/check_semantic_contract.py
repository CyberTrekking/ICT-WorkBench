#!/usr/bin/env python3
"""Machine-check D-889 semantic contract / freezes without third-party deps."""
from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
from semantic_eval_common import build_prompt, load_contract, load_prompt_template, validate_schema  # noqa: E402

EXPECTED_KEYS = ["intent", "stores", "cameras_per_store", "cameras_total", "cameras", "wan_mbps", "hq_display"]
EXPECTED_INTENTS = ["multi_site_cctv", "cross_site_cctv", "other", "unclear"]
EXPECTED_OUTCOMES = {"accept_multi", "accept_cross", "clarify", "fallback", "rule_success"}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def check(errors: list[str], cond: bool, msg: str):
    if not cond:
        errors.append(msg)


def main() -> int:
    errors: list[str] = []
    contract = load_contract()
    prompt = load_prompt_template()
    prompt_path = ROOT / "fixtures/semantic-runtime/prompt.txt"
    check(errors, contract.get("version") == "semantic-flat-v1", "contract.version != semantic-flat-v1")
    check(errors, contract.get("schema_keys") == EXPECTED_KEYS, "contract schema_keys drifted")
    check(errors, contract.get("intent_values") == EXPECTED_INTENTS, "contract intent_values drifted")
    check(errors, contract.get("enable_thinking") is False, "contract enable_thinking must be false")
    check(errors, contract.get("require_exact_keys") is True, "contract require_exact_keys must be true")
    check(errors, prompt.count("{{TEXT}}") == 1, "prompt must contain exactly one {{TEXT}}")
    check(errors, len(prompt) <= 1100, f"prompt too long in chars: {len(prompt)}")

    semantic = (ROOT / "core/ingest/src/semantic.rs").read_text(encoding="utf-8")
    check(errors, 'include_str!("../../../fixtures/semantic-runtime/prompt.txt")' in semantic,
          "semantic.rs must compile-include the canonical prompt")
    check(errors, 'arg("{\\"enable_thinking\\":false}")' in semantic or '{"enable_thinking":false}' in semantic,
          "semantic.rs must pass enable_thinking=false to llama-cli")
    check(errors, '"multi_site_cctv" | "cross_site_cctv" | "other" | "unclear"' in semantic,
          "semantic.rs intent whitelist drifted")
    check(errors, "SCHEMA_KEYS" in semantic and "extra" in semantic and "missing" in semantic,
          "semantic.rs must enforce exact 7 keys (missing/extra)")

    eval_src = (ROOT / "scripts/eval_semantic_lora.py").read_text(encoding="utf-8")
    common_src = (ROOT / "scripts/semantic_eval_common.py").read_text(encoding="utf-8")
    check(errors, "from semantic_eval_common import" in eval_src and "build_prompt" in eval_src,
          "eval_semantic_lora.py must use canonical prompt helper")
    check(errors, 'enable_thinking=bool(contract["enable_thinking"])' in eval_src,
          "eval_semantic_lora.py must pass enable_thinking from contract")
    check(errors, "compare_flat" in eval_src and "validate_schema" in common_src,
          "evaluation must use strict flat comparison")
    legacy_eval = ROOT / "临时/qwen-sft/eval_mlx.py"
    if legacy_eval.exists():
        legacy_src = legacy_eval.read_text(encoding="utf-8")
        check(errors, "from eval_semantic_lora import main" in legacy_src,
              "legacy eval_mlx.py must delegate to canonical evaluator")
        check(errors, 'r["messages"][:-1]' not in legacy_src,
              "legacy eval_mlx.py still builds old training prompt")

    manifest = (ROOT / "models/local-semantic-manifest.yaml").read_text(encoding="utf-8")
    vendor = (ROOT / "scripts/vendor_local_model.py").read_text(encoding="utf-8")
    contract_yaml = (ROOT / "contracts/model-contract.yaml").read_text(encoding="utf-8")
    dlog = (ROOT / "decision-log.md").read_text(encoding="utf-8")
    agents = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
    expected_sha = "4f1ef60bb186bb177b06a50191c4108d6cda6fb53d9f1d5eb57d31f7fe10bb93"
    expected_bytes = 529303168
    check(errors, f"sha256: {expected_sha}" in manifest, "manifest production weight sha256 drifted")
    check(errors, f'MODEL_SHA256 = "{expected_sha}"' in vendor, "vendor MODEL_SHA256 drifted")
    check(errors, f"MODEL_BYTES = {expected_bytes}" in vendor, "vendor MODEL_BYTES drifted")
    check(errors, f"bytes: {expected_bytes}" in manifest, "manifest production weight bytes drifted")
    check(errors, "prompt_template: fixtures/semantic-runtime/prompt.txt" in manifest,
          "manifest lacks canonical prompt_template")
    check(errors, "frozen_not_for_acceptance" in manifest and "D-889" in manifest,
          "manifest lacks frozen old-experiment constraint")
    check(errors, "training_eval_contract:" in contract_yaml and "frozen_old_experiments:" in contract_yaml,
          "model-contract.yaml lacks training_eval_contract/frozen_old_experiments")
    check(errors, "D-889" in dlog and "旧语义 SFT 实验线冻结" in dlog, "decision-log lacks D-889 freeze entry")
    check(errors, "D-889" in agents and "旧语义 SFT 实验线冻结" in agents, "AGENTS lacks D-889 freeze entry")
    check(errors, "adapter-v" not in vendor and "q5_k_m" not in vendor,
          "vendor script must not reference frozen old adapters / Q5 weights")

    # B 版（Tauri）随包本地模型接线：准备脚本 + bundle.resources + setup 注入缺一不可。
    tauri_prepare = ROOT / "scripts/prepare_tauri_local_model.py"
    tauri_prepare_mjs = ROOT / "scripts/prepare_tauri_local_model.mjs"
    tauri_conf = ROOT / "ui-tauri/src-tauri/tauri.conf.json"
    tauri_pkg = ROOT / "ui-tauri/package.json"
    tauri_lib = ROOT / "ui-tauri/src-tauri/src/lib.rs"
    check(errors, tauri_prepare.is_file() and tauri_prepare_mjs.is_file(),
          "B 版本地模型准备脚本缺失")
    if tauri_prepare.is_file():
        prep_src = tauri_prepare.read_text(encoding="utf-8")
        check(errors, "from vendor_local_model import" in prep_src and "verify_dir" in prep_src,
              "B 版准备脚本未复用 vendor 锁点校验")
    if tauri_conf.is_file():
        conf_src = tauri_conf.read_text(encoding="utf-8")
        check(errors, '"resources/local-model/": "local-model/"' in conf_src,
              "tauri.conf.json 未映射随包 local-model 资源")
        check(errors, "prepare-local-model" in conf_src,
              "tauri.conf.json beforeBuildCommand 未准备本地模型")
    if tauri_pkg.is_file():
        check(errors, '"prepare-local-model"' in tauri_pkg.read_text(encoding="utf-8"),
              "ui-tauri/package.json 缺少 prepare-local-model")
    if tauri_lib.is_file():
        check(errors, 'configure_local_model_dir(dir.join("local-model"))' in tauri_lib.read_text(encoding="utf-8"),
              "Tauri setup 未注入 resource_dir()/local-model")
    check(errors, "CONFIGURED_LOCAL_MODEL_DIR" in semantic and "configure_local_model_dir" in semantic,
          "semantic.rs 缺少壳层模型目录注入入口")

    blind_dir = ROOT / "fixtures/semantic-blind-v1"
    blind_manifest = json.loads((blind_dir / "manifest.json").read_text(encoding="utf-8"))
    blind_path = blind_dir / "test.jsonl"
    check(errors, blind_manifest["files"]["test.jsonl"]["sha256"] == sha256_file(blind_path),
          "blind test.jsonl sha256 mismatch")
    rows = [json.loads(x) for x in blind_path.read_text(encoding="utf-8").splitlines() if x.strip()]
    check(errors, len(rows) == 204, f"blind rows != 204: {len(rows)}")
    check(errors, len({r["id"] for r in rows}) == len(rows), "duplicate blind ids")
    check(errors, len({r["text"] for r in rows}) == len(rows), "duplicate blind texts")
    for r in rows:
        ok, err = validate_schema(r.get("gold"))
        if not ok:
            errors.append(f"blind {r.get('id')} gold invalid: {err}")
        if r.get("expected_outcome") not in EXPECTED_OUTCOMES:
            errors.append(f"blind {r.get('id')} unexpected outcome: {r.get('expected_outcome')}")

    # Old contaminated SFT texts must never enter the blind set.
    old_texts = set()
    for rel in ("fixtures/semantic-training/train_sft.jsonl", "fixtures/semantic-training/val_sft.jsonl"):
        p = ROOT / rel
        if p.exists():
            for line in p.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                obj = json.loads(line)
                for m in obj.get("messages") or []:
                    if m.get("role") == "user":
                        old_texts.add(m.get("content", ""))
    overlap = {r["text"] for r in rows} & old_texts
    check(errors, not overlap, f"blind set overlaps old SFT: {sorted(overlap)[:3]}")

    # Flat-contract SFT data: correct schema, canonical prompt messages, zero overlap with dev/blind/old sets.
    flat_dir = ROOT / "fixtures/semantic-flat-training"
    flat_manifest_path = flat_dir / "manifest.json"
    train_path = flat_dir / "train_sft.jsonl"
    dev_path = flat_dir / "dev_sft.jsonl"
    check(errors, flat_manifest_path.exists() and train_path.exists() and dev_path.exists(),
          "flat-contract SFT dataset files missing")
    if flat_manifest_path.exists() and train_path.exists() and dev_path.exists():
        flat_manifest = json.loads(flat_manifest_path.read_text(encoding="utf-8"))
        train_rows = [json.loads(x) for x in train_path.read_text(encoding="utf-8").splitlines() if x.strip()]
        dev_rows = [json.loads(x) for x in dev_path.read_text(encoding="utf-8").splitlines() if x.strip()]
        check(errors, len(train_rows) == 768, f"flat train rows != 768: {len(train_rows)}")
        check(errors, len(dev_rows) == 208, f"flat dev rows != 208: {len(dev_rows)}")
        check(errors, flat_manifest["files"]["train_sft.jsonl"]["sha256"] == sha256_file(train_path),
              "flat train sha256 mismatch")
        check(errors, flat_manifest["files"]["dev_sft.jsonl"]["sha256"] == sha256_file(dev_path),
              "flat dev sha256 mismatch")
        for name, dataset in (("train", train_rows), ("dev", dev_rows)):
            check(errors, len({r["id"] for r in dataset}) == len(dataset), f"duplicate {name} ids")
            check(errors, len({r["text"] for r in dataset}) == len(dataset), f"duplicate {name} texts")
            for r in dataset:
                ok, err = validate_schema(r.get("gold"))
                if not ok:
                    errors.append(f"flat {name} {r.get('id')} gold invalid: {err}")
                msgs = r.get("messages") or []
                if len(msgs) != 2 or msgs[0].get("role") != "user" or msgs[1].get("role") != "assistant":
                    errors.append(f"flat {name} {r.get('id')} messages malformed")
                    continue
                if msgs[0]["content"] != build_prompt(r["text"]):
                    errors.append(f"flat {name} {r.get('id')} user message is not canonical prompt")
                expected_assistant = json.dumps(r["gold"], ensure_ascii=False, separators=(",", ":"))
                if msgs[1]["content"] != expected_assistant:
                    errors.append(f"flat {name} {r.get('id')} assistant message != compact gold")
        flat_train = {r["text"] for r in train_rows}
        flat_dev = {r["text"] for r in dev_rows}
        flat_blind = {r["text"] for r in rows}
        check(errors, not (flat_train & flat_dev), "flat train/dev text overlap")
        check(errors, not (flat_train & flat_blind), "flat train/blind text overlap")
        check(errors, not (flat_dev & flat_blind), "flat dev/blind text overlap")
        check(errors, not (flat_train & old_texts), "flat train overlaps old SFT")
        check(errors, not (flat_dev & old_texts), "flat dev overlaps old SFT")
        for key, value in flat_manifest.get("leakage_checks", {}).items():
            check(errors, value == 0, f"flat manifest leakage check {key} != 0")

    # Flat-contract v2 dataset (broadened wording, keeps v1 dev for comparability).
    v2_dir = ROOT / "fixtures/semantic-flat-training-v2"
    v2_manifest_path = v2_dir / "manifest.json"
    v2_blind_dir = ROOT / "fixtures/semantic-blind-v2"
    v2_blind_path = v2_blind_dir / "test.jsonl"
    if (v2_manifest_path.exists() and (v2_dir / "train_sft.jsonl").exists()
            and (v2_dir / "dev_sft.jsonl").exists() and v2_blind_path.exists()):
        v2_manifest = json.loads(v2_manifest_path.read_text(encoding="utf-8"))
        v2_train_rows = [json.loads(x) for x in (v2_dir / "train_sft.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
        v2_dev_rows = [json.loads(x) for x in (v2_dir / "dev_sft.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
        v2_blind_rows = [json.loads(x) for x in v2_blind_path.read_text(encoding="utf-8").splitlines() if x.strip()]
        check(errors, len(v2_train_rows) == 1080, f"flat v2 train rows != 1080: {len(v2_train_rows)}")
        check(errors, len(v2_dev_rows) == 208, f"flat v2 dev rows != 208: {len(v2_dev_rows)}")
        check(errors, len(v2_blind_rows) == 204, f"blind v2 rows != 204: {len(v2_blind_rows)}")
        check(errors, v2_manifest["files"]["train_sft.jsonl"]["sha256"] == sha256_file(v2_dir / "train_sft.jsonl"),
              "flat v2 train sha256 mismatch")
        check(errors, v2_manifest["files"]["dev_sft.jsonl"]["sha256"] == sha256_file(v2_dir / "dev_sft.jsonl"),
              "flat v2 dev sha256 mismatch")
        check(errors, sum(1 for r in v2_blind_rows if r["expected_outcome"] == "accept_multi") == 60,
              "blind v2 accept_multi != 60")
        check(errors, sum(1 for r in v2_blind_rows if r["expected_outcome"] == "accept_cross") == 48,
              "blind v2 accept_cross != 48")
        check(errors, sum(1 for r in v2_blind_rows if r["expected_outcome"] == "clarify") == 48,
              "blind v2 clarify != 48")
        check(errors, sum(1 for r in v2_blind_rows if r["expected_outcome"] == "fallback") == 42,
              "blind v2 fallback != 42")
        check(errors, sum(1 for r in v2_blind_rows if r["expected_outcome"] == "rule_success") == 6,
              "blind v2 rule_success != 6")
        for name, dataset in (("v2 train", v2_train_rows), ("v2 dev", v2_dev_rows)):
            check(errors, len({r["id"] for r in dataset}) == len(dataset), f"duplicate {name} ids")
            check(errors, len({r["text"] for r in dataset}) == len(dataset), f"duplicate {name} texts")
            for r in dataset:
                ok, err = validate_schema(r.get("gold"))
                if not ok:
                    errors.append(f"{name} {r.get('id')} gold invalid: {err}")
                msgs = r.get("messages") or []
                if len(msgs) != 2 or msgs[0].get("role") != "user" or msgs[1].get("role") != "assistant":
                    errors.append(f"{name} {r.get('id')} messages malformed")
                    continue
                if msgs[0]["content"] != build_prompt(r["text"]):
                    errors.append(f"{name} {r.get('id')} user message is not canonical prompt")
                if msgs[1]["content"] != json.dumps(r["gold"], ensure_ascii=False, separators=(",", ":")):
                    errors.append(f"{name} {r.get('id')} assistant message != compact gold")
        v2_train = {r["text"] for r in v2_train_rows}
        v2_dev = {r["text"] for r in v2_dev_rows}
        v2_blind = {r["text"] for r in v2_blind_rows}
        check(errors, not (v2_train & v2_dev), "v2 train/dev text overlap")
        check(errors, not (v2_train & v2_blind), "v2 train/blind text overlap")
        check(errors, not (v2_dev & v2_blind), "v2 dev/blind text overlap")
        for v2_r in v2_blind_rows:
            ok, err = validate_schema(v2_r.get("gold"))
            if not ok:
                errors.append(f"blind v2 {v2_r.get('id')} gold invalid: {err}")
        for key, value in v2_manifest.get("leakage_checks", {}).items():
            check(errors, value == 0, f"flat v2 manifest leakage check {key} != 0")

    # Flat-contract v3 balanced dataset + independent blind-v3 (new locations/phrasings).
    v3_dir = ROOT / "fixtures/semantic-flat-training-v3"
    v3_manifest_path = v3_dir / "manifest.json"
    v3_blind_dir = ROOT / "fixtures/semantic-blind-v3"
    v3_blind_path = v3_blind_dir / "test.jsonl"
    if (v3_manifest_path.exists() and (v3_dir / "train_sft.jsonl").exists()
            and (v3_dir / "dev_sft.jsonl").exists() and v3_blind_path.exists()):
        v3_manifest = json.loads(v3_manifest_path.read_text(encoding="utf-8"))
        v3_train_rows = [json.loads(x) for x in (v3_dir / "train_sft.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
        v3_dev_rows = [json.loads(x) for x in (v3_dir / "dev_sft.jsonl").read_text(encoding="utf-8").splitlines() if x.strip()]
        v3_blind_rows = [json.loads(x) for x in v3_blind_path.read_text(encoding="utf-8").splitlines() if x.strip()]
        check(errors, len(v3_train_rows) == 1160, f"flat v3 train rows != 1160: {len(v3_train_rows)}")
        check(errors, len(v3_dev_rows) == 208, f"flat v3 dev rows != 208: {len(v3_dev_rows)}")
        check(errors, len(v3_blind_rows) == 204, f"blind v3 rows != 204: {len(v3_blind_rows)}")
        check(errors, v3_manifest["files"]["train_sft.jsonl"]["sha256"] == sha256_file(v3_dir / "train_sft.jsonl"),
              "flat v3 train sha256 mismatch")
        check(errors, v3_manifest["files"]["dev_sft.jsonl"]["sha256"] == sha256_file(v3_dir / "dev_sft.jsonl"),
              "flat v3 dev sha256 mismatch")
        check(errors, sum(1 for r in v3_blind_rows if r["expected_outcome"] == "accept_multi") == 60,
              "blind v3 accept_multi != 60")
        check(errors, sum(1 for r in v3_blind_rows if r["expected_outcome"] == "accept_cross") == 48,
              "blind v3 accept_cross != 48")
        check(errors, sum(1 for r in v3_blind_rows if r["expected_outcome"] == "clarify") == 48,
              "blind v3 clarify != 48")
        check(errors, sum(1 for r in v3_blind_rows if r["expected_outcome"] == "fallback") == 42,
              "blind v3 fallback != 42")
        check(errors, sum(1 for r in v3_blind_rows if r["expected_outcome"] == "rule_success") == 6,
              "blind v3 rule_success != 6")
        for name, dataset in (("v3 train", v3_train_rows), ("v3 dev", v3_dev_rows)):
            check(errors, len({r["id"] for r in dataset}) == len(dataset), f"duplicate {name} ids")
            check(errors, len({r["text"] for r in dataset}) == len(dataset), f"duplicate {name} texts")
            for r in dataset:
                ok, err = validate_schema(r.get("gold"))
                if not ok:
                    errors.append(f"{name} {r.get('id')} gold invalid: {err}")
                msgs = r.get("messages") or []
                if len(msgs) != 2 or msgs[0].get("role") != "user" or msgs[1].get("role") != "assistant":
                    errors.append(f"{name} {r.get('id')} messages malformed")
                    continue
                if msgs[0]["content"] != build_prompt(r["text"]):
                    errors.append(f"{name} {r.get('id')} user message is not canonical prompt")
                if msgs[1]["content"] != json.dumps(r["gold"], ensure_ascii=False, separators=(",", ":")):
                    errors.append(f"{name} {r.get('id')} assistant message != compact gold")
        v3_train = {r["text"] for r in v3_train_rows}
        v3_dev = {r["text"] for r in v3_dev_rows}
        v3_blind = {r["text"] for r in v3_blind_rows}
        check(errors, len({r["id"] for r in v3_blind_rows}) == len(v3_blind_rows), "duplicate blind v3 ids")
        check(errors, not (v3_train & v3_dev), "v3 train/dev text overlap")
        check(errors, not (v3_train & v3_blind), "v3 train/blind v3 text overlap")
        check(errors, not (v3_dev & v3_blind), "v3 dev/blind v3 text overlap")
        for v3_r in v3_blind_rows:
            ok, err = validate_schema(v3_r.get("gold"))
            if not ok:
                errors.append(f"blind v3 {v3_r.get('id')} gold invalid: {err}")
        for key, value in v3_manifest.get("leakage_checks", {}).items():
            check(errors, value == 0, f"flat v3 manifest leakage check {key} != 0")

    # Blind-v4 (post-R-30 fresh set, includes multi-store local-only negatives).
    v4_blind_path = ROOT / "fixtures/semantic-blind-v4/test.jsonl"
    v4_manifest_path = ROOT / "fixtures/semantic-blind-v4/manifest.json"
    if v4_blind_path.exists() and v4_manifest_path.exists():
        v4_manifest = json.loads(v4_manifest_path.read_text(encoding="utf-8"))
        v4_rows = [json.loads(x) for x in v4_blind_path.read_text(encoding="utf-8").splitlines() if x.strip()]
        check(errors, len(v4_rows) == 204, f"blind v4 rows != 204: {len(v4_rows)}")
        check(errors, len({r["id"] for r in v4_rows}) == len(v4_rows), "duplicate blind v4 ids")
        for outcome, want in (("accept_multi", 60), ("accept_cross", 48), ("clarify", 48), ("fallback", 42), ("rule_success", 6)):
            got = sum(1 for r in v4_rows if r["expected_outcome"] == outcome)
            check(errors, got == want, f"blind v4 {outcome} != {want}: {got}")
        local_neg = sum(1 for r in v4_rows if r.get("negative_kind") == "local_only_multi_store")
        check(errors, local_neg >= 15, f"blind v4 local-only multi-store negatives < 15: {local_neg}")
        check(errors, v4_manifest["files"]["test.jsonl"]["sha256"] == sha256_file(v4_blind_path),
              "blind v4 sha256 mismatch")
        for r in v4_rows:
            ok, err = validate_schema(r.get("gold"))
            if not ok:
                errors.append(f"blind v4 {r.get('id')} gold invalid: {err}")
        prev_paths = [
            ROOT / "fixtures/semantic-flat-training/train_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training/dev_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v2/train_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v2/dev_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v3/train_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v3/dev_sft.jsonl",
            ROOT / "fixtures/semantic-blind-v1/test.jsonl",
            ROOT / "fixtures/semantic-blind-v2/test.jsonl",
            ROOT / "fixtures/semantic-blind-v3/test.jsonl",
        ]
        prev_texts: set[str] = set()
        for p in prev_paths:
            if not p.exists():
                continue
            for line in p.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                row = json.loads(line)
                if isinstance(row.get("text"), str):
                    prev_texts.add(row["text"].strip())
                else:
                    u = next((m["content"] for m in row.get("messages", []) if m.get("role") == "user"), None)
                    if u:
                        prev_texts.add(u.strip())
        v4_texts = {r["text"].strip() for r in v4_rows}
        check(errors, len(v4_texts) == len(v4_rows), "duplicate blind v4 texts")
        overlap = sorted(v4_texts & prev_texts)
        check(errors, not overlap, f"blind v4 exact overlap: {overlap[:3]}")

    # Blind-v5 (after second R-30 review: variant local-only negatives + mixed positives).
    v5_blind_path = ROOT / "fixtures/semantic-blind-v5/test.jsonl"
    v5_manifest_path = ROOT / "fixtures/semantic-blind-v5/manifest.json"
    if v5_blind_path.exists() and v5_manifest_path.exists():
        v5_manifest = json.loads(v5_manifest_path.read_text(encoding="utf-8"))
        v5_rows = [json.loads(x) for x in v5_blind_path.read_text(encoding="utf-8").splitlines() if x.strip()]
        check(errors, len(v5_rows) == 204, f"blind v5 rows != 204: {len(v5_rows)}")
        check(errors, len({r["id"] for r in v5_rows}) == len(v5_rows), "duplicate blind v5 ids")
        for outcome, want in (("accept_multi", 60), ("accept_cross", 48), ("clarify", 48), ("fallback", 42), ("rule_success", 6)):
            got = sum(1 for r in v5_rows if r["expected_outcome"] == outcome)
            check(errors, got == want, f"blind v5 {outcome} != {want}: {got}")
        local_neg = sum(1 for r in v5_rows if r.get("negative_kind") == "local_only_multi_store")
        check(errors, local_neg >= 15, f"blind v5 local-only multi-store negatives < 15: {local_neg}")
        mixed_pos = sum(1 for r in v5_rows if "mixed" in r.get("family", ""))
        check(errors, mixed_pos >= 12, f"blind v5 mixed local+upload positives < 12: {mixed_pos}")
        check(errors, v5_manifest["files"]["test.jsonl"]["sha256"] == sha256_file(v5_blind_path),
              "blind v5 sha256 mismatch")
        for r in v5_rows:
            ok, err = validate_schema(r.get("gold"))
            if not ok:
                errors.append(f"blind v5 {r.get('id')} gold invalid: {err}")
        prev_paths = [
            ROOT / "fixtures/semantic-flat-training/train_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training/dev_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v2/train_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v2/dev_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v3/train_sft.jsonl",
            ROOT / "fixtures/semantic-flat-training-v3/dev_sft.jsonl",
            ROOT / "fixtures/semantic-blind-v1/test.jsonl",
            ROOT / "fixtures/semantic-blind-v2/test.jsonl",
            ROOT / "fixtures/semantic-blind-v3/test.jsonl",
            ROOT / "fixtures/semantic-blind-v4/test.jsonl",
        ]
        prev_texts: set[str] = set()
        for p in prev_paths:
            if not p.exists():
                continue
            for line in p.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                row = json.loads(line)
                if isinstance(row.get("text"), str):
                    prev_texts.add(row["text"].strip())
                else:
                    u = next((m["content"] for m in row.get("messages", []) if m.get("role") == "user"), None)
                    if u:
                        prev_texts.add(u.strip())
        v5_texts = {r["text"].strip() for r in v5_rows}
        check(errors, len(v5_texts) == len(v5_rows), "duplicate blind v5 texts")
        overlap = sorted(v5_texts & prev_texts)
        check(errors, not overlap, f"blind v5 exact overlap: {overlap[:3]}")

    check(errors, contract.get("max_seq_tokens") == 576,
          "contract max_seq_tokens must be 576 (512 truncates 4 blind outputs)")

    # Keep the prompt path/hash visible for the report.
    print(f"prompt_sha256={sha256_file(prompt_path)} prompt_chars={len(prompt)} blind_sha256={sha256_file(blind_path)}")
    if errors:
        for e in errors:
            print(f"FAIL  {e}")
        return 1
    print("SEMANTIC_CONTRACT_CHECK_OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())