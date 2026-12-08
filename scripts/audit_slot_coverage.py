#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""槽位字段映射覆盖率探针（只读，D-420）。

读 config/slot-field-map.json，遍历 .local/spec-dump/*.json，回答三个问题：
  1. 每个槽位能覆盖多少型号（有值）；
  2. 每个槽位实际命中了哪些官网标题（Top N），值长什么样；
  3. 同一个标题被多个槽位同时命中（配置重叠，会导致同值被重复计入）。

用法：
  python3 scripts/audit_slot_coverage.py [--dump .local/spec-dump] [--out .local/slot-coverage.json]
"""
import argparse
import collections
import glob
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_DUMP = os.path.join(ROOT, ".local", "spec-dump")
DEFAULT_MAP = os.path.join(ROOT, "config", "slot-field-map.json")
DEFAULT_OUT = os.path.join(ROOT, ".local", "slot-coverage.json")


def load_map(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def hit(rule, title):
    inc = rule.get("include") or []
    exc = rule.get("exclude") or []
    if not any(k in title for k in inc):
        return False
    return not any(k in title for k in exc)


def iter_specs(dump_dir):
    """产出 (model, title, val)。只读顶层 json，跳过 api-error / blocked 子目录。"""
    for path in sorted(glob.glob(os.path.join(dump_dir, "*.json"))):
        try:
            with open(path, encoding="utf-8") as f:
                data = json.load(f)
        except Exception as e:  # noqa: BLE001
            print(f"WARN 解析失败 {os.path.basename(path)}: {e}", file=sys.stderr)
            continue
        # 两种落盘结构都要吃：裸 list，或 {"code":0,"data":{"specItems":[...]}}
        if isinstance(data, dict):
            inner = data.get("data")
            items = inner.get("specItems") if isinstance(inner, dict) else None
            data = items if isinstance(items, list) else []
        if not isinstance(data, list):
            continue
        for it in data:
            if not isinstance(it, dict):
                continue
            t = it.get("title") or ""
            v = it.get("val")
            m = it.get("productModel") or ""
            if t and v not in (None, ""):
                yield m, t, str(v)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dump", default=DEFAULT_DUMP)
    ap.add_argument("--map", default=DEFAULT_MAP)
    ap.add_argument("--out", default=DEFAULT_OUT)
    args = ap.parse_args()

    cfg = load_map(args.map)
    slots = cfg["slots"]

    models = set()
    per_slot = {s: {} for s in slots}          # slot -> model -> [(title, val)]
    title_hits = {s: collections.Counter() for s in slots}
    title_owner = collections.defaultdict(set)  # title -> {slots}
    total_specs = 0

    for model, title, val in iter_specs(args.dump):
        total_specs += 1
        models.add(model)
        for s, rule in slots.items():
            if hit(rule, title):
                per_slot[s].setdefault(model, []).append((title, val))
                title_hits[s][title] += 1
                title_owner[title].add(s)

    report = {"models": len(models), "specs": total_specs, "slots": {}}
    print(f"型号 {len(models)} 个 / 参数条目 {total_specs} 条\n")
    print(f"{'槽位':<16}{'覆盖型号':>8}  {'命中标题数':>8}")
    print("-" * 46)
    for s, rule in slots.items():
        cov = len(per_slot[s])
        report["slots"][s] = {
            "coverage_models": cov,
            "coverage_ratio": round(cov / len(models), 4) if models else 0,
            "top_titles": title_hits[s].most_common(8),
        }
        print(f"{s:<16}{cov:>8}  {len(title_hits[s]):>8}")

    overlap = {t: sorted(v) for t, v in title_owner.items() if len(v) > 1}
    report["overlap_titles"] = overlap
    print(f"\n跨槽位重叠标题 {len(overlap)} 个" + ("（需人工确认是否允许）" if overlap else ""))
    for t, owners in list(overlap.items())[:15]:
        print(f"  {t}  ->  {owners}")

    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(report, f, ensure_ascii=False, indent=2)
    print(f"\n明细已写入 {os.path.relpath(args.out, ROOT)}")


if __name__ == "__main__":
    main()
