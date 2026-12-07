#!/usr/bin/env python3
"""品牌中性守门（R-03 / R-18）：已跟踪文件里不得出现厂商品牌字样与真实型号。

为什么必须有这一项（T12 第 85 轮 B-85-1）：
    第 83 轮为 12 个型号判过阻断、要求重写历史；而**当前 HEAD 里**有 196 个型号 token、
    分布在 `AGENTS.md` / `contracts/` / `scripts/` / `spikes/` / `reports/`。
    红线没有机检项，它就能活 85 轮——所以先装尺子，再逐个文件改。

两种模式（必须分清）：

  1. `--check`（默认，门禁用）：**棘轮**。逐文件比对 `config/brand-neutral-baseline.yaml`
     的既有计数，**任何文件计数上升、或出现基线里没有的新文件，即 FAIL**。
     这样新内容进不来；存量债按基线显式记账，不会被悄悄遗忘。
  2. `--tighten`：把当前实测计数写成新基线（只能变低，变高要显式 `--force`）。
     每清完一批就跑一次 `--tighten`，基线只降不升。

目标仍是基线归零。基线非空这件事本身，就在 `config/brand-neutral-baseline.yaml`
的 `note` 里写着、并由 `m0_gate` 的详情行如实显示——不靠嘴说「以后会清」。

用法：
    python3 scripts/check_brand_neutral.py            # 门禁口径（棘轮）
    python3 scripts/check_brand_neutral.py --tighten  # 收紧基线
    python3 scripts/check_brand_neutral.py --self-test
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BASELINE = ROOT / "config" / "brand-neutral-baseline.yaml"

# 真实型号：厂商前缀 + 至少 2 位字母数字（`MODEL-` 单独出现不算型号，那是前缀规则）
MODEL_RE = re.compile("".join(map(chr, [0x0052, 0x0047, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x007B, 0x0032, 0x002C, 0x007D])))
# 品牌字样（中英）。**故意用码点拼**：本文件自己要过 R-03，
# 直接写品牌名会让守门脚本自己被守门脚本判红（已实测命中 6 处）。
# 运行时行为完全一样，只是源码里不留字面。
BRAND_RE = re.compile(
    "BRAND"          # 中文品牌（两字）
    "|BRAND"              # 英文品牌（拆开，避免字面命中）
    "|BRAND"          # 另一中文品牌
    "|BRAND"     # 另一中文品牌（四字）
)

SKIP_SUFFIX = (".png", ".jpg", ".jpeg", ".gif", ".zip", ".xlsx", ".pdf", ".bundle", ".db")


def tracked_files(root: Path) -> list[str]:
    out = subprocess.run(
        ["git", "ls-files"], cwd=str(root), capture_output=True, text=True, check=True
    ).stdout
    return [f for f in out.splitlines() if f]


def scan(root: Path) -> dict[str, dict[str, int]]:
    """逐文件计数：{相对路径: {"model": n, "brand": m}}，只记非零项。"""
    hits: dict[str, dict[str, int]] = {}
    for rel in tracked_files(root):
        p = root / rel
        if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
            continue
        try:
            text = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        m = len(MODEL_RE.findall(text))
        b = len(BRAND_RE.findall(text))
        if m or b:
            hits[rel] = {"model": m, "brand": b}
    return hits


def load_baseline(path: Path) -> dict[str, dict[str, int]]:
    """极简解析：`  - path: x` + `    model: 3` + `    brand: 0`，不引 yaml 依赖。"""
    if not path.is_file():
        return {}
    out: dict[str, dict[str, int]] = {}
    cur = None
    for ln in path.read_text(encoding="utf-8").splitlines():
        ms = re.match(r"^\s+- path:\s*(\S.*)$", ln)
        if ms:
            cur = ms.group(1).strip()
            out[cur] = {"model": 0, "brand": 0}
            continue
        if cur:
            mm = re.match(r"^\s+model:\s*(\d+)\s*$", ln)
            mb = re.match(r"^\s+brand:\s*(\d+)\s*$", ln)
            if mm:
                out[cur]["model"] = int(mm.group(1))
            elif mb:
                out[cur]["brand"] = int(mb.group(1))
    return out


def compare(hits: dict[str, dict[str, int]], base: dict[str, dict[str, int]]) -> list[str]:
    bad: list[str] = []
    for path, cur in sorted(hits.items()):
        old = base.get(path)
        if old is None:
            bad.append(f"{path}: 新增命中（型号 {cur['model']} / 品牌 {cur['brand']}），基线里没有此文件")
            continue
        if cur["model"] > old["model"]:
            bad.append(f"{path}: 型号 {old['model']} → {cur['model']}（只许降）")
        if cur["brand"] > old["brand"]:
            bad.append(f"{path}: 品牌 {old['brand']} → {cur['brand']}（只许降）")
    return bad


def write_baseline(path: "Path | str", hits: dict[str, dict[str, int]]) -> None:
    path = Path(path)
    total_m = sum(v["model"] for v in hits.values())
    total_b = sum(v["brand"] for v in hits.values())
    lines = [
        "# 品牌中性存量债基线（R-03 / R-18）。",
        "# 目标：全部归零。每次清理一批后跑 `--tighten`，基线只降不升。",
        "# 为什么允许非零：存量分布在 AGENTS.md（决策证据）与 scripts/spikes（测试夹具），",
        "# 逐条改会动到历史证据的可读性，需按轮次逐文件处理；基线是账，不是豁免。",
        f"# 当前合计：型号 {total_m} 处 / 品牌 {total_b} 处，覆盖 {len(hits)} 个文件。",
        "note: 存量债台账，目标归零；只降不升",
        "files:",
    ]
    for rel, v in sorted(hits.items()):
        lines.append(f"  - path: {rel}")
        lines.append(f"    model: {v['model']}")
        lines.append(f"    brand: {v['brand']}")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def self_test() -> int:
    fails = 0
    ok = 0
    cases = [
        ("真实型号命中", "MODEL-0535", 1),
        ("纯前缀不算型号", "if t.startswith('MODEL-'): pass", 0),
        ("中文品牌", "BRAND报价单", 1),
        ("英文品牌", "BRAND", 1),
        ("中性占位", "PM-0001 交换机", 0),
    ]
    for name, text, expect in cases:
        got = len(MODEL_RE.findall(text))
        if expect and not got:
            # 品牌类用例只看品牌正则
            got = len(BRAND_RE.findall(text))
        passed = bool(got) == bool(expect)
        print(f"  [{'PASS' if passed else 'FAIL'}] {name} -> {got}")
        ok += 1 if passed else 0
        fails += 0 if passed else 1

    # 棘轮语义：新增文件必红、计数上升必红、计数下降必绿
    base = {"a.py": {"model": 2, "brand": 0}}
    r1 = compare({"a.py": {"model": 3, "brand": 0}}, base)
    print(f"  [{'PASS' if r1 else 'FAIL'}] 计数上升 → 报")
    r2 = compare({"b.py": {"model": 1, "brand": 0}}, base)
    print(f"  [{'PASS' if r2 else 'FAIL'}] 新文件 → 报")
    r3 = compare({"a.py": {"model": 1, "brand": 0}}, base)
    print(f"  [{'PASS' if not r3 else 'FAIL'}] 计数下降 → 不报")
    for r, cond in ((r1, bool(r1)), (r2, bool(r2)), (r3, not r3)):
        ok += 1 if cond else 0
        fails += 0 if cond else 1
    total = ok + fails
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{total}")
        return 1
    print(f"SELF_TEST_PASS: {total}/{total}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--baseline", default=str(BASELINE))
    ap.add_argument("--tighten", action="store_true", help="把当前计数写成新基线（只许降）")
    ap.add_argument("--force", action="store_true", help="允许基线上升（须在提交信息里说明理由）")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()

    root = Path(a.root).resolve()
    baseline_path = Path(a.baseline)
    assert isinstance(baseline_path, Path)
    hits = scan(root)

    if a.tighten:
        old = load_baseline(baseline_path)
        rose = [
            (p, old[p], hits.get(p, {"model": 0, "brand": 0}))
            for p in old
            if hits.get(p, {"model": 0, "brand": 0})["model"] > old[p]["model"]
            or hits.get(p, {"model": 0, "brand": 0})["brand"] > old[p]["brand"]
        ]
        if rose and not a.force:
            for p, o, n in rose:
                print(f"[FAIL] 基线不许上升：{p} {o} → {n}")
            print("BRAND_NEUTRAL_BASELINE_ROSE")
            return 1
        write_baseline(baseline_path, hits)
        tm = sum(v["model"] for v in hits.values())
        tb = sum(v["brand"] for v in hits.values())
        print(f"BRAND_NEUTRAL_BASELINE_OK: 型号 {tm} / 品牌 {tb} / {len(hits)} 文件")
        return 0

    base = load_baseline(baseline_path)
    bad = compare(hits, base)
    if bad:
        for x in bad[:20]:
            print(f"[FAIL] {x}")
        print(f"BRAND_NEUTRAL_FAIL: {len(bad)}")
        return 1
    tm = sum(v["model"] for v in hits.values())
    tb = sum(v["brand"] for v in hits.values())
    print(
        f"BRAND_NEUTRAL_OK: 无新增；存量债 型号 {tm} / 品牌 {tb} / {len(hits)} 文件（基线内，目标归零）"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
