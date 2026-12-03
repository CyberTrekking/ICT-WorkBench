#!/usr/bin/env python3
"""给 evidence.jsonl 回填官网原字段名（source_title / source_group / match_mode）。

背景：evidence.jsonl 原来只存归一化**请求名** `param` 与原值 `param_value_raw`，
没有官网字段名。审计时「电源 = 固化电源供电」无法一步对位——那台机的值实际
写在「受电类型」下（substring 命中），页面上根本没有叫「电源」的字段。
用户 2026-12-03 选 D 口径：先补原字段名，才认 R = 97.37%（D-010 要求
原值与原字段名同时留痕）。

策略（省请求 + 幂等）：
1. 已有非空 source_title 的行直接跳过，可重复执行。
2. 优先从 .local/spec-dump/<型号>.json 本地匹配，不发请求。
3. 本地无该型号 dump、或本地 dump 无该 data 时才请求官网 API。
4. 整表先写 .tmp 再原子 replace，中断不会留下半张表。
5. 补不到的仍留空并计入 stats，不猜、不填占位符。
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import spec_probe  # noqa: E402  复用同一套匹配规则，避免「补字段」与「抽值」口径分叉

DEFAULT_EVIDENCE = ROOT / ".local" / "evidence.jsonl"
DEFAULT_DUMP = ROOT / ".local" / "spec-dump"


def load_dump_items(dump_dir: Path, model: str) -> list[dict] | None:
    """从本地 dump 取 specItems；文件名按不带前缀的型号命名，两种写法都试。"""
    bare = model[3:] if model.startswith("MODEL-") else model
    for name in (f"{bare}.json", f"MODEL-{bare}.json", f"{model}.json"):
        path = dump_dir / name
        if not path.exists():
            continue
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            continue
        items = ((payload.get("data") or {}).get("specItems")) or []
        if items:
            return items
    return None


def resolve(items: list[dict], param: str) -> dict:
    """按 spec_probe 同一规则定位命中条目，返回 source_title / source_group / match_mode。"""
    matched = spec_probe.match_items(items, param)
    hit = next((it for it in matched if str(it.get("val", "")).strip()), None)
    if hit is None:
        return {"source_title": "", "source_group": "", "match_mode": ""}
    title = str(hit.get("title") or "").strip()
    group = " / ".join(
        str(hit.get(k) or "").strip() for k in ("spec1", "spec2", "spec3", "spec4")
        if str(hit.get(k) or "").strip()
    )
    return {
        "source_title": title,
        "source_group": group,
        # 请求名与字段名不同 = 靠子串命中，审计时必须能看出这一步
        "match_mode": "exact" if title == param else "substring",
    }


def main() -> int:
    ap = argparse.ArgumentParser(description="回填 evidence.jsonl 的官网原字段名")
    ap.add_argument("--evidence", type=Path, default=DEFAULT_EVIDENCE)
    ap.add_argument("--dump", type=Path, default=DEFAULT_DUMP)
    ap.add_argument("--timeout", type=int, default=20)
    ap.add_argument("--delay", type=float, default=0.15)
    ap.add_argument("--offline", action="store_true", help="只用本地 dump，不发请求")
    ap.add_argument("--limit", type=int, default=0, help="只处理前 N 条待补行（调试用）")
    args = ap.parse_args()

    if not args.evidence.exists():
        raise SystemExit(f"证据清单不存在: {args.evidence}")
    rows = [json.loads(ln) for ln in args.evidence.read_text(encoding="utf-8").splitlines() if ln.strip()]

    base = None if args.offline else spec_probe.resolve_base_url(None)
    stats = {"skip": 0, "dump": 0, "api": 0, "miss": 0}
    pending = 0
    for row in rows:
        if str(row.get("source_title") or "").strip():
            stats["skip"] += 1
            continue
        if args.limit and pending >= args.limit:
            continue
        pending += 1

        model = str(row.get("probe_model") or row.get("model") or "").strip()
        param = str(row.get("param") or "").strip()
        if not model or not param:
            stats["miss"] += 1
            continue

        items = load_dump_items(args.dump, model)
        got: dict = {"source_title": "", "source_group": "", "match_mode": ""}
        if items:
            got = resolve(items, param)
            if got["source_title"]:
                stats["dump"] += 1

        if not got["source_title"] and base and not args.offline:
            try:
                software, _, _, _ = spec_probe.resolve_software(base, model, args.timeout, args.delay)
                payload, _, _, _ = spec_probe.fetch_table(base, model, software, args.timeout, args.delay)
                items = ((payload.get("data") or {}).get("specItems")) or []
                if items:
                    got = resolve(items, param)
                    if got["source_title"]:
                        stats["api"] += 1
                if args.delay:
                    time.sleep(args.delay)
            except Exception as exc:  # 单条失败不中断整表，如实计入 miss
                print(f"  ! {model} {param}: {type(exc).__name__} {exc}", file=sys.stderr)

        if not got["source_title"]:
            stats["miss"] += 1
        row.update(got)

    tmp = args.evidence.with_suffix(args.evidence.suffix + ".tmp")
    tmp.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), encoding="utf-8")
    os.replace(tmp, args.evidence)

    filled = sum(1 for r in rows if str(r.get("source_title") or "").strip())
    print(
        f"总行 {len(rows)}｜已补 {filled}｜本次 dump {stats['dump']} / api {stats['api']} / "
        f"跳过 {stats['skip']} / 补不到 {stats['miss']}"
    )
    by_mode: dict[str, int] = {}
    for r in rows:
        mode = str(r.get("match_mode") or "未补")
        by_mode[mode] = by_mode.get(mode, 0) + 1
    print("命中方式分布：" + "，".join(f"{k} {v}" for k, v in sorted(by_mode.items(), key=lambda x: -x[1])))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
