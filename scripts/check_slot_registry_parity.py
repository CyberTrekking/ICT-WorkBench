#!/usr/bin/env python3
"""槽位注册表一致性（D-106 / 第 82 轮 T12 裁定）。

契约 `contracts/slot-registry.yaml` 与权威实现 `core/registry/slot-registry.yaml`
必须逐项一致：id 集合相同、同 id 的 version 相同、consumer 相同（rule_only = 在册但不发判定权）；
partial 必须写明 partial_rule。

为什么要这道闸：两份 YAML 是同一事实的两个面，改一边忘另一边，判级侧（读权威实现）
与契约侧（门禁读）就会各说各话——这正是 7.8「双栈写两遍必然 drift」的同类。
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONTRACT = ROOT / "contracts" / "slot-registry.yaml"
AUTHORITY = ROOT / "core" / "registry" / "slot-registry.yaml"


def load_yaml(path: Path) -> dict:
    out = subprocess.run(
        ["ruby", "-ryaml", "-rjson", "-e",
         f"puts JSON.generate(YAML.load_file({json.dumps(str(path))}))"],
        capture_output=True, text=True, check=False)
    if out.returncode != 0:
        raise RuntimeError(f"YAML 解析失败 {path}: {out.stderr.strip()}")
    return json.loads(out.stdout)


def compare(contract: dict, authority: dict) -> list[str]:
    fails: list[str] = []
    cs = {s["id"]: int(s["version"]) for s in (contract.get("slots") or [])}
    as_ = {s["id"]: int(s["version"]) for s in (authority.get("slots") or [])}
    if not as_:
        fails.append("权威实现里 0 个槽位：等于注册表为空，所有参数都会判 E3")
    only_c = sorted(set(cs) - set(as_))
    only_a = sorted(set(as_) - set(cs))
    if only_c:
        fails.append(f"只在契约里：{only_c}")
    if only_a:
        fails.append(f"只在权威实现里：{only_a}")
    diff = [(k, cs[k], as_[k]) for k in sorted(set(cs) & set(as_)) if cs[k] != as_[k]]
    if diff:
        fails.append(f"版本不一致（id, 契约, 实现）：{diff}")
    # consumer 也要比：`rule_only` = 在册但**不发判定权**（只供规则 / 上下文）。
    # 只比 id 与 version 抓不到这个语义差——契约里看着有判定权、实现里其实不给，
    # 读契约的人会按错的口径做决定（review 348 P3-1）。
    cc = {s["id"]: (s.get("consumer") or "") for s in (contract.get("slots") or [])}
    ac = {s["id"]: (s.get("consumer") or "") for s in (authority.get("slots") or [])}
    cdiff = [(k, cc[k], ac[k]) for k in sorted(set(cc) & set(ac)) if cc[k] != ac[k]]
    if cdiff:
        fails.append(f"consumer 不一致（id, 契约, 实现）：{cdiff}")
    if (contract.get("coverage") or "") != (authority.get("coverage") or ""):
        fails.append(f"coverage 不一致：契约={contract.get('coverage')} 实现={authority.get('coverage')}")
    if authority.get("coverage") == "partial":
        if not contract.get("partial_rule"):
            fails.append("partial 但契约未写 partial_rule（T12：partial 下产出不得作放行依据）")
        planned = int(authority.get("planned_total") or 0)
        if planned <= len(as_):
            fails.append(f"planned_total={planned} 不大于已落 {len(as_)}，「partial」名不副实")
    for key in ("required_meta_contract", "missing_policy"):
        if not contract.get(key):
            fails.append(f"契约缺 {key}")
    if (contract.get("missing_policy") or "") != "E3":
        fails.append(f"missing_policy 必须是 E3，实际 {contract.get('missing_policy')}")
    return fails


def self_test() -> int:
    auth = {"coverage": "partial", "planned_total": 14,
            "slots": [{"id": "a", "version": 1}, {"id": "b", "version": 1}]}
    base = {"coverage": "partial", "partial_rule": "x", "missing_policy": "E3",
            "required_meta_contract": ["slot_id"], "slots": list(auth["slots"])}
    cases = [
        ("完全一致", base, [], True),
        ("契约多一个", {**base, "slots": base["slots"] + [{"id": "c", "version": 1}]}, None, False),
        ("版本漂移", {**base, "slots": [{"id": "a", "version": 2}]}, None, False),
        ("partial 缺规则", {**base, "partial_rule": ""}, None, False),
        ("只入库标了 rule_only、契约没标",
         {**base, "slots": [{"id": "a", "version": 1}, {"id": "b", "version": 1, "consumer": "rule_only"}]},
         {"coverage": "partial", "planned_total": 14, "slots": [{"id": "a", "version": 1},
                                                                {"id": "b", "version": 1}]},
         False),
    ]
    fails = 0
    for name, contract, _, expect_ok in cases:
        got = compare(contract, auth)
        ok = (not got) if expect_ok else bool(got)
        print(f"  [{'PASS' if ok else 'FAIL'}] {name} -> {got[:1]}")
        fails += 0 if ok else 1
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{len(cases)}")
        return 1
    print(f"SELF_TEST_PASS: {len(cases)}/{len(cases)}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args(argv)
    if args.self_test:
        return self_test()
    try:
        contract = load_yaml(CONTRACT)
        authority = load_yaml(AUTHORITY)
    except RuntimeError as e:
        print(f"SLOT_REGISTRY_FAIL: {e}")
        return 1
    fails = compare(contract, authority)
    if fails:
        for f in fails:
            print(f"[FAIL] {f}")
        print(f"SLOT_REGISTRY_FAIL: {len(fails)}")
        return 1
    n = len(authority.get("slots") or [])
    print(f"SLOT_REGISTRY_OK: {n} 槽位，coverage={authority.get('coverage')}，契约与实现逐项一致")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
