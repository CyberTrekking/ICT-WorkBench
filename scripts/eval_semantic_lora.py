#!/usr/bin/env python3
"""Evaluate an MLX LoRA adapter on the canonical FLAT semantic contract.

Key fixes over the old 临时/qwen-sft/eval_mlx.py:
  - always builds the prompt from fixtures/semantic-runtime/prompt.txt (same as production);
  - always calls apply_chat_template(..., enable_thinking=False) (same as production);
  - requires exactly the 7 flat keys, forbids extra/missing keys and coerced strings;
  - reports parse failures / schema failures separately from semantic errors.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
import time
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
from semantic_eval_common import (  # noqa: E402
    PROMPT_PATH,
    build_prompt,
    compare_flat,
    extract_json_object,
    load_contract,
)


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _load_rows(path: Path) -> list[dict]:
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    out = []
    for r in rows:
        if "text" in r and "gold" in r:
            out.append({"id": r.get("id"), "text": r["text"], "gold": r["gold"], "meta": r})
            continue
        msgs = r.get("messages") or []
        user = next((m["content"] for m in msgs if m.get("role") == "user"), None)
        assistant = next((m["content"] for m in reversed(msgs) if m.get("role") == "assistant"), None)
        if user is None or assistant is None:
            raise ValueError(f"row {r.get('id')} lacks text/gold or messages")
        out.append({"id": r.get("id"), "text": user, "gold": json.loads(assistant), "meta": r})
    return out


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--model", default="临时/qwen-sft/base")
    parser.add_argument("--adapter", default=None)
    parser.add_argument("--val", default="fixtures/semantic-blind-v1/test.jsonl")
    parser.add_argument("--out", required=True)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--max-new-tokens", type=int, default=None)
    parser.add_argument("--quiet", action="store_true")
    args = parser.parse_args(argv)

    from mlx_lm import generate, load
    from mlx_lm.sample_utils import make_sampler

    contract = load_contract()
    max_tokens = args.max_new_tokens or contract["max_new_tokens"]
    val_path = (ROOT / args.val).resolve() if not Path(args.val).is_absolute() else Path(args.val)
    rows = _load_rows(val_path)
    if args.limit:
        rows = rows[: args.limit]
    model_path = str((ROOT / args.model).resolve()) if not Path(args.model).is_absolute() else args.model
    adapter_path = None
    if args.adapter:
        adapter_path = str((ROOT / args.adapter).resolve()) if not Path(args.adapter).is_absolute() else args.adapter
    model, tokenizer = load(model_path, adapter_path=adapter_path)
    sampler = make_sampler(temp=0.0)
    t0 = time.time()
    stats = Counter()
    per_intent: dict[str, Counter] = {}
    results = []
    for idx, row in enumerate(rows):
        prompt = tokenizer.apply_chat_template(
            [{"role": "user", "content": build_prompt(row["text"])}],
            tokenize=False,
            add_generation_prompt=True,
            enable_thinking=bool(contract["enable_thinking"]),
        )
        raw = generate(model, tokenizer, prompt=prompt, max_tokens=max_tokens, sampler=sampler)
        pred = None
        parse_error = ""
        try:
            pred = extract_json_object(raw)
        except Exception as exc:  # noqa: BLE001
            parse_error = str(exc)
        cmp = compare_flat(pred, row["gold"])
        if parse_error:
            cmp["schema_error"] = f"parse_error: {parse_error}"
        stats["total"] += 1
        stats["json_ok"] += int(pred is not None)
        for key in ("schema_ok", "intent_ok", "fields_ok", "exact_ok"):
            stats[key] += int(bool(cmp[key]))
        stats["extra_key_rows"] += int(bool(cmp["extra_keys"]))
        stats["missing_key_rows"] += int(bool(cmp["missing_keys"]))
        gold_intent = row["gold"].get("intent", "?")
        pi = per_intent.setdefault(gold_intent, Counter())
        pi["total"] += 1
        for key in ("schema_ok", "intent_ok", "fields_ok", "exact_ok"):
            pi[key] += int(bool(cmp[key]))
        results.append(
            {
                "id": row["id"],
                "text": row["text"],
                "gold": row["gold"],
                "pred": pred,
                "raw": raw,
                **cmp,
            }
        )
        if not args.quiet and (idx + 1) % 25 == 0:
            print(f"{idx + 1}/{len(rows)} elapsed={time.time() - t0:.1f}s", flush=True)

    summary = {
        "total": len(rows),
        "contract_version": contract["version"],
        "prompt_sha256": _sha256_file(PROMPT_PATH),
        "enable_thinking": bool(contract["enable_thinking"]),
        "max_new_tokens": max_tokens,
        "data": str(val_path),
        "data_sha256": _sha256_file(val_path),
        "model": model_path,
        "adapter": adapter_path,
        "elapsed_seconds": round(time.time() - t0, 1),
        "metrics": {
            "json_ok": stats["json_ok"],
            "schema_ok": stats["schema_ok"],
            "intent_ok": stats["intent_ok"],
            "fields_ok": stats["fields_ok"],
            "exact_ok": stats["exact_ok"],
            "extra_key_rows": stats["extra_key_rows"],
            "missing_key_rows": stats["missing_key_rows"],
        },
        "per_intent": {k: dict(v) for k, v in sorted(per_intent.items())},
        "results": results,
    }
    out_path = (ROOT / args.out).resolve() if not Path(args.out).is_absolute() else Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    printable = {k: v for k, v in summary.items() if k not in ("results", "per_intent")}
    print(json.dumps(printable, ensure_ascii=False, indent=2))
    for intent, values in summary["per_intent"].items():
        print(intent, values)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())