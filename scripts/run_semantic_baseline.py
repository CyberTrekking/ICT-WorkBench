#!/usr/bin/env python3
"""Run the full production chain on fixtures/semantic-blind-v1/test.jsonl.

Chain exercised (same order as core/ingest/src/text_request.rs):
  rule -> builtin normalizer -> bundled Q4_K_M local model -> text grounding -> plan / clarify / fallback
"""
from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import json
import os
import subprocess
import time
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_BIN = ROOT / "target" / "debug" / "parse_demand_text"
DEFAULT_MODEL_BIN = ROOT / ".local" / "local-model" / "bin" / "llama-cli"
DEFAULT_MODEL_GGUF = ROOT / ".local" / "local-model" / "share" / "qwen3.5-0.8b-q4_k_m.gguf"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_demand(stdout: str):
    marker = "【需求 JSON】\n"
    idx = stdout.find(marker)
    if idx < 0:
        return None
    try:
        obj, _ = json.JSONDecoder().raw_decode(stdout[idx + len(marker):].lstrip())
        return obj
    except Exception:
        return None


def classify(stdout: str, returncode: int) -> tuple[str, str]:
    local = next((line for line in stdout.splitlines() if line.startswith("【本地语义兜底】")), "")
    builtin = next((line for line in stdout.splitlines() if line.startswith("【模型归一化】")), "")
    if returncode == 0:
        if local and "结果=已采用" in local:
            return "semantic_accepted", local
        if builtin and "结果=已采用" in builtin:
            return "builtin", builtin
        return "rule", ""
    if returncode == 3:
        if local and "结果=追问" in local:
            return "clarify", local
        if local and "结果=回退" in local:
            return "fallback", local
        return "pre_model_refusal", local or builtin
    return "error", local or builtin


def run_one(row: dict, runner: Path, env: dict[str, str], timeout: int, extra_args: list[str] | None = None) -> dict:
    t0 = time.time()
    try:
        proc = subprocess.run(
            [str(runner), "--text", row["text"], *(extra_args or [])],
            capture_output=True,
            text=True,
            env=env,
            timeout=timeout,
        )
        rc, stdout, stderr = proc.returncode, proc.stdout, proc.stderr
    except subprocess.TimeoutExpired:
        rc, stdout, stderr = 124, "", "timeout"
    elapsed = round(time.time() - t0, 3)
    stage, line = classify(stdout, rc)
    demand = parse_demand(stdout) if rc == 0 else None
    expected = row["expected_outcome"]
    reason = ""
    passed = False
    actual: dict = {}
    wrong_accept = False

    if expected in ("accept_multi", "accept_cross") and rc == 0 and demand is not None:
        exp = row.get("expected", {})
        if stage == "semantic_accepted":
            se = demand.get("semantic_extraction") or {}
            if expected == "accept_multi":
                actual = {
                    "stores": se.get("stores"),
                    "cameras_per_store": se.get("cameras_per_store"),
                    "cameras_total": se.get("cameras_total"),
                }
            else:
                # 跨城链路里 cameras 就是总路数；cameras_total 是同一语义在扁平契约里的冗余字段。
                total = se.get("cameras")
                actual = {
                    "cameras": total,
                    "cameras_total": total,
                    "wan_mbps": se.get("wan_mbps"),
                }
        else:
            ctx = demand.get("context") or {}
            if expected == "accept_multi":
                def _int(v):
                    try:
                        return int(v)
                    except Exception:
                        return v
                actual = {
                    "stores": _int(ctx.get("multi_site_stores")),
                    "cameras_per_store": _int(ctx.get("cameras_per_store")),
                    "cameras_total": _int(ctx.get("cameras_total")),
                }
            else:
                total = ctx.get("cameras")
                actual = {"cameras": total, "cameras_total": total, "wan_mbps": ctx.get("wan_mbps")}
        passed = all(actual.get(k) == v for k, v in exp.items()) and bool(demand.get("lines"))
        if not passed:
            wrong_accept = True
            reason = f"accepted_but_fields_mismatch expected={exp} actual={actual}"
    elif expected in ("accept_multi", "accept_cross"):
        reason = f"expected_accept_got stage={stage} rc={rc}"
    elif expected == "clarify":
        passed = stage == "clarify"
        if rc == 0:
            wrong_accept = True
            reason = "missing_fields_but_accepted_a_plan"
        elif not passed:
            reason = f"expected_clarify_got stage={stage} rc={rc}"
    elif expected == "fallback":
        passed = stage == "fallback"
        if rc == 0:
            wrong_accept = True
            reason = "non_target_but_accepted_a_plan"
        elif not passed:
            reason = f"expected_fallback_got stage={stage} rc={rc}"
    elif expected == "rule_success":
        passed = rc == 0 and stage in ("rule", "builtin")
        if stage == "semantic_accepted":
            reason = "rule_first_sentinel_reached_model"
        elif rc == 0 and not passed:
            reason = f"rule_sentinel_unexpected_stage={stage}"
        else:
            reason = f"rule_sentinel_failed stage={stage} rc={rc}"
        # rule sentinel must not produce a wrong plan; structural check only
        if rc == 0 and demand is None:
            passed = False
            reason = "rule_sentinel_no_demand_json"
    else:
        reason = f"unknown_expected_outcome={expected}"

    return {
        "id": row["id"],
        "text": row["text"],
        "bucket": row.get("bucket"),
        "family": row.get("family"),
        "expected_outcome": expected,
        "expected": row.get("expected", {}),
        "stage": stage,
        "returncode": rc,
        "pass": passed,
        "wrong_accept": wrong_accept,
        "reason": reason,
        "local_line": line,
        "actual": actual,
        "elapsed": elapsed,
        "stderr_tail": stderr[-300:] if stderr else "",
        "stdout_tail": stdout[-800:] if (not passed or rc not in (0, 3)) else "",
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--data", default="fixtures/semantic-blind-v1/test.jsonl")
    ap.add_argument("--runner", default=str(DEFAULT_BIN))
    ap.add_argument("--model-bin", default=str(DEFAULT_MODEL_BIN))
    ap.add_argument("--model-gguf", default=str(DEFAULT_MODEL_GGUF))
    ap.add_argument("--out-json", default="reports/semantic-baseline-v1.json")
    ap.add_argument("--out-md", default="reports/semantic-baseline-v1.md")
    # llama-cli 每次调用会占满 Metal 显存；4 并发会触发偶发截断/超时，
    # workers=2 在 204 条全链路复跑中稳定（验收报告必须记录 workers）。
    ap.add_argument("--workers", type=int, default=2)
    ap.add_argument("--timeout", type=int, default=45)
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--label", default="基座", help="报告标题用的模型标签，例如 基座 / LoRA-Q4_K_M")
    ap.add_argument("--source-adapter-sha256", default="", help="候选源 adapter 的 sha256（血缘记录）")
    ap.add_argument("--notes", default="", help="本次验收的补充说明")
    args = ap.parse_args()

    runner = Path(args.runner).resolve()
    data = Path(args.data).resolve()
    model_bin = Path(args.model_bin).resolve()
    model_gguf = Path(args.model_gguf).resolve()
    for p in (runner, data, model_bin, model_gguf):
        if not p.exists():
            raise SystemExit(f"missing required path: {p}")

    rows = [json.loads(line) for line in data.read_text(encoding="utf-8").splitlines() if line.strip()]
    if args.limit:
        rows = rows[: args.limit]

    env = os.environ.copy()
    env["ICTWB_LOCAL_MODEL_BIN"] = str(model_bin)
    env["ICTWB_LOCAL_MODEL_GGUF"] = str(model_gguf)
    # 候选权重（例如 LoRA 合并后的 GGUF）走 CLI 的显式 dev 参数，跳过随包 hash 锁；
    # 未传自定义权重时仍走生产 parse_text + MODEL_SHA256 强校验。
    custom_model = model_gguf != DEFAULT_MODEL_GGUF.resolve()
    extra_args = (
        ["--local-model-bin", str(model_bin), "--local-model-gguf", str(model_gguf)]
        if custom_model
        else []
    )
    t0 = time.time()
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        futs = [pool.submit(run_one, row, runner, env, args.timeout, extra_args) for row in rows]
        for fut in concurrent.futures.as_completed(futs):
            results.append(fut.result())
    order = {r["id"]: i for i, r in enumerate(rows)}
    results.sort(key=lambda item: order[item["id"]])

    by_expected: dict[str, Counter] = {}
    stage_counts = Counter()
    family_counts: dict[str, Counter] = {}
    wrong_accept_ids = []
    for r in results:
        stage_counts[r["stage"]] += 1
        exp = r["expected_outcome"]
        c = by_expected.setdefault(exp, Counter())
        c["total"] += 1
        c["pass"] += int(r["pass"])
        c["fail"] += int(not r["pass"])
        c["wrong_accept"] += int(r["wrong_accept"])
        c[f"stage:{r['stage']}"] += 1
        if exp in ("accept_multi", "accept_cross") and r["pass"]:
            c[f"resolved:{'rule_builtin' if r['stage'] in ('rule','builtin') else r['stage']}"] += 1
        f = family_counts.setdefault(r["family"], Counter())
        f["total"] += 1
        f["pass"] += int(r["pass"])
        if r["wrong_accept"]:
            wrong_accept_ids.append(r["id"])

    summary = {
        "total": len(results),
        "label": args.label,
        "elapsed_seconds": round(time.time() - t0, 1),
        "data": str(data),
        "data_sha256": sha256_file(data),
        "workers": args.workers,
        "timeout_seconds": args.timeout,
        "runner": str(runner),
        "runner_sha256": sha256_file(runner),
        "runner_mtime": runner.stat().st_mtime,
        "model_bin": str(model_bin),
        "model_bin_sha256": sha256_file(model_bin),
        "model_gguf": str(model_gguf),
        "model_gguf_sha256": sha256_file(model_gguf),
        "source_adapter_sha256": args.source_adapter_sha256 or None,
        "notes": args.notes or None,
        "by_expected": {k: dict(v) for k, v in sorted(by_expected.items())},
        "stage_counts": dict(stage_counts),
        "wrong_accept_count": len(wrong_accept_ids),
        "wrong_accept_ids": wrong_accept_ids,
        "families": {k: dict(v) for k, v in sorted(family_counts.items())},
        "results": results,
    }
    out_json = (ROOT / args.out_json).resolve()
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_json.write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    lines = [
        "# 本地语义盲测（semantic-blind-v1）",
        "",
        f"- 模型：{args.label}",
        f"- 数据：`{data.relative_to(ROOT)}`（sha256 `{summary['data_sha256'][:12]}…`，{summary['total']} 条）",
        "- 链路：`规则 → 内置改写 → llama-cli b13547 + 同一 canonical prompt + enable_thinking=false → 原句核对`",
        f"- 权重 sha256：`{summary['model_gguf_sha256']}`",
        f"- 用时：{summary['elapsed_seconds']}s（workers={args.workers}）",
        "",
        "## 汇总",
        "",
        "| 预期结果 | 总数 | 通过 | 失败 | 错单 | 命中阶段 |",
        "|---|---:|---:|---:|---:|---|",
    ]
    for exp in ["accept_multi", "accept_cross", "clarify", "fallback", "rule_success"]:
        c = by_expected.get(exp, Counter())
        stage_text = ", ".join(f"{k[6:]}={v}" for k, v in sorted(c.items()) if k.startswith("stage:"))
        lines.append(
            f"| {exp} | {c.get('total',0)} | {c.get('pass',0)} | {c.get('fail',0)} | {c.get('wrong_accept',0)} | {stage_text} |"
        )
    lines += [
        "",
        f"**错单数（错误接受并出方案）：{len(wrong_accept_ids)}**"
        + (f" → {', '.join(wrong_accept_ids)}" if wrong_accept_ids else ""),
        "",
        "## 阶段分布",
        "",
        "| stage | 条数 |",
        "|---|---:|",
    ]
    for k, v in sorted(stage_counts.items()):
        lines.append(f"| {k} | {v} |")
    lines += ["", "## 失败明细", ""]
    failures = [r for r in results if not r["pass"]]
    if not failures:
        lines.append("无。")
    else:
        lines += ["| id | 预期 | stage | 原因 | 原文 |", "|---|---|---|---|---|"]
        for r in failures:
            lines.append(
                f"| {r['id']} | {r['expected_outcome']} | {r['stage']} | {r['reason']} | {r['text']} |"
            )
    out_md = (ROOT / args.out_md).resolve()
    out_md.write_text("\n".join(lines) + "\n", encoding="utf-8")

    printable = {k: v for k, v in summary.items() if k not in ("results", "families")}
    print(json.dumps(printable, ensure_ascii=False, indent=2))
    print(f"WROTE {out_json}")
    print(f"WROTE {out_md}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())