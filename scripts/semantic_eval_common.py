#!/usr/bin/env python3
"""Shared contract/prompt/parser helpers for the flat local-semantic model.

Source of truth:
  - fixtures/semantic-runtime/prompt.txt
  - fixtures/semantic-runtime/contract.json

Production (core/ingest/src/semantic.rs) includes the exact same prompt template at
compile time; MLX / llama.cpp evaluation scripts read the same files. Do not fork
the prompt or schema in evaluation code.
"""
from __future__ import annotations

import json
from functools import lru_cache
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUNTIME_DIR = ROOT / "fixtures" / "semantic-runtime"
PROMPT_PATH = RUNTIME_DIR / "prompt.txt"
CONTRACT_PATH = RUNTIME_DIR / "contract.json"


@lru_cache(maxsize=1)
def load_contract() -> dict:
    return json.loads(CONTRACT_PATH.read_text(encoding="utf-8"))


@lru_cache(maxsize=1)
def load_prompt_template() -> str:
    return PROMPT_PATH.read_text(encoding="utf-8")


def build_prompt(text: str) -> str:
    contract = load_contract()
    placeholder = contract["text_placeholder"]
    template = load_prompt_template()
    if template.count(placeholder) != 1:
        raise ValueError(f"prompt template must contain exactly one {placeholder}")
    return template.replace(placeholder, text.strip())


def extract_json_object(raw: str):
    """Mirror semantic.rs: pick the last JSON object containing an intent key."""
    decoder = json.JSONDecoder()
    last_err = "no JSON object found"
    for start in range(len(raw) - 1, -1, -1):
        if raw[start] != "{":
            continue
        try:
            obj, _ = decoder.raw_decode(raw[start:])
        except Exception as exc:  # noqa: BLE001 - report parse failure verbatim
            last_err = str(exc)
            continue
        if isinstance(obj, dict) and "intent" in obj:
            return obj
    raise ValueError(last_err)


def validate_schema(obj) -> tuple[bool, str]:
    contract = load_contract()
    if not isinstance(obj, dict):
        return False, "output is not a JSON object"
    keys = list(obj.keys())
    expected = list(contract["schema_keys"])
    missing = [k for k in expected if k not in obj]
    extra = [k for k in keys if k not in expected]
    if missing:
        return False, f"missing keys: {missing}"
    if contract.get("require_exact_keys", True) and extra:
        return False, f"extra keys: {extra}"
    intent = obj.get("intent")
    if not isinstance(intent, str) or intent not in contract["intent_values"]:
        return False, f"invalid intent: {intent!r}"
    for k in contract["numeric_keys"]:
        v = obj[k]
        if v is None:
            continue
        if isinstance(v, bool) or not isinstance(v, int) or v < 0:
            return False, f"{k} must be a non-negative integer or null, got {v!r}"
    for k in contract["bool_keys"]:
        if not isinstance(obj[k], bool):
            return False, f"{k} must be boolean, got {obj[k]!r}"
    return True, ""


def compare_flat(pred, gold: dict) -> dict:
    result = {
        "schema_ok": False,
        "intent_ok": False,
        "fields_ok": False,
        "exact_ok": False,
        "extra_keys": [],
        "missing_keys": [],
        "wrong_fields": [],
        "schema_error": "",
    }
    if not isinstance(pred, dict):
        result["schema_error"] = "not a JSON object"
        return result
    expected_keys = load_contract()["schema_keys"]
    result["missing_keys"] = [k for k in expected_keys if k not in pred]
    result["extra_keys"] = [k for k in pred if k not in expected_keys]
    schema_ok, err = validate_schema(pred)
    result["schema_ok"] = schema_ok
    result["schema_error"] = err
    if not schema_ok:
        return result
    result["intent_ok"] = pred["intent"] == gold.get("intent")
    field_keys = [k for k in expected_keys if k != "intent"]
    wrong = [k for k in field_keys if pred.get(k) != gold.get(k)]
    result["wrong_fields"] = wrong
    result["fields_ok"] = not wrong
    result["exact_ok"] = result["intent_ok"] and result["fields_ok"]
    return result