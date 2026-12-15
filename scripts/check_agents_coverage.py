#!/usr/bin/env python3
"""AGENTS.md 压缩不许丢编号（T28 REVIEW-TRACE audit=agents-md-compress / D-752）。

背景：2026-12-15 把 AGENTS.md 从 5463 行压到 ~330 行，第一版把「无头参数表必须能解析」
（D-629）压成了「无表头拒答」，方向反了；随后独立审查又抓出 13 条金额级口径缺失。
压缩本身可以删叙述，但**现行决策编号一个都不许凭空消失**——消失即无法追溯是哪条口径。

判据（可复现）：
  旧档 = `git show <OLD_REF>:AGENTS.md`（默认 386e8dc，压缩前最后一版）
  现行集合 = 旧档里所有「| D-xxx | … | 来源 | 状态 |」且状态不含「取代」的行
  允许消失的口子只有一个：`scripts/agents-coverage-whitelist.tsv`
  每条白名单必须写「去向」「说明」「severity」；去向为空即 FAIL。
  severity 只许取「记录 / 契约」——金额 / 选型 / 可施工 / 门禁 / 口径一律 FAIL：
  口径级必须进正文，白名单只是「我看得到它、知道它在 decision-log」的索引。
  `--audit-records`（默认随主检查一起跑）：severity=记录 的行若旧档原句里「金额 / 拍板 / 硬口径」
  命中 ≥2 次（金额 / 拍板 / 硬口径 / 成本 / 报价 / 元）、而该编号在新档 AGENTS 里 0 出现，则第 5 列必须写「已承接：§x.y / R-xx」且锚点可解析
  ——否则 FAIL。这条把「记录」从自称改成机检，避免每轮都靠人工抽样。
  「契约」行的去向必须是真实存在的锚点：R-xx / B-xx 在 AGENTS 里是行首条目、§x.y 有该标题、
  contracts/<文件> 真实存在——写个 R-99 或 §9.9 照样 FAIL。
  新档 AGENTS.md 里必须出现其余全部编号（正文或索引都算）。

退出码：0 = 通过；1 = 有编号凭空消失 / 白名单格式非法；3 = 取不到旧档（浅克隆等）。
"""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OLD_REF = "386e8dc"
ID_RE = re.compile(r"^D-\d{3}")
ANY_RE = re.compile(r"D-\d{3}")


def old_numbers(text: str) -> set[str]:
    ids: set[str] = set()
    for ln in text.splitlines():
        if not ln.startswith("| D-"):
            continue
        cells = [c.strip() for c in ln.strip().strip("|").split("|")]
        if len(cells) < 4:
            continue
        if "取代" in cells[-1]:
            continue
        m = ID_RE.match(cells[0])
        if m:
            ids.add(m.group(0))
    return ids


def load_whitelist(path: Path) -> tuple[dict[str, tuple[str, str]], list[str]]:
    table: dict[str, tuple[str, str]] = {}
    errs: list[str] = []
    if not path.is_file():
        return table, errs
    for i, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        ln = raw.strip()
        if not ln or ln.startswith("#"):
            continue
        parts = [p.strip() for p in raw.split("\t")]
        if len(parts) < 4:
            errs.append(f"{path.name}:{i} 需要 4 列（D 号 / 去向 / 说明 / severity），实际 {len(parts)} 列")
            continue
        did, where, why, sev = parts[0], parts[1], parts[2], parts[3]
        if not ID_RE.match(did):
            errs.append(f"{path.name}:{i} 编号不合法：{did}")
            continue
        if not where or not why:
            errs.append(f"{path.name}:{i} 去向或说明为空（白名单不许当垃圾桶）")
            continue
        if sev in SEV_BANNED:
            errs.append(f"{path.name}:{i} {did} severity={sev}：口径级必须进正文，不许藏在白名单")
            continue
        if sev not in SEV_OK:
            errs.append(f"{path.name}:{i} {did} severity={sev} 非法（只许 记录 / 契约）")
            continue
        if did in table:
            errs.append(f"{path.name}:{i} 重复条目：{did}")
            continue
        endorse = parts[4] if len(parts) > 4 else ""
        table[did] = (where, why, sev, endorse)
    return table, errs


SEV_BANNED = {"金额", "选型", "可施工", "门禁", "口径"}
SEV_OK = {"记录", "契约"}
TOKEN_RE = re.compile(r"R-\d{2}|B-\d{2}|§\d+(?:\.\d+)*|contracts/[\w.-]+")


def token_ok(tok: str, agents: str) -> bool:
    if tok.startswith(("R-", "B-")):
        return re.search(r"^\|\s*" + re.escape(tok) + r"\s*\|", agents, re.M) is not None
    if tok.startswith("§"):
        num = re.escape(tok[1:])
        return re.search(r"^(?:\*\*|#+\s+)" + num + r"\s", agents, re.M) is not None
    if tok.startswith("contracts/"):
        return (ROOT / tok).is_file()
    return False


def main() -> int:
    try:
        old = subprocess.run(
            ["git", "show", f"{OLD_REF}:AGENTS.md"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        ).stdout
    except (subprocess.CalledProcessError, FileNotFoundError):
        print(f"AGENTS_COVERAGE_SKIP：取不到 {OLD_REF}:AGENTS.md（非完整克隆？）")
        return 3

    cur = old_numbers(old)
    new_text = (ROOT / "AGENTS.md").read_text(encoding="utf-8")
    new = set(ANY_RE.findall(new_text))
    wl, errs = load_whitelist(ROOT / "scripts" / "agents-coverage-whitelist.tsv")

    for did, (where, _why, sev, _end) in wl.items():
        if sev != "契约":
            continue
        toks = TOKEN_RE.findall(where)
        if not toks:
            errs.append(f"白名单 {did}：severity=契约 但去向里没有 R-/B-/§/contracts 锚点（{where}）")
            continue
        for tok in toks:
            if not token_ok(tok, new_text):
                errs.append(f"白名单 {did}：去向锚点 {tok} 在 AGENTS.md / contracts 里不存在")

    # 记录类审计：金额 / 拍板 / 硬口径 命中 ≥2 的，不许只写「记录」了事
    old_rows = {}
    for ln in old.splitlines():
        m = re.match(r"^\|\s*(D-\d{3})\s*\|", ln)
        if m:
            old_rows.setdefault(m.group(1), ln)
    audit_bad, audit_hit = [], 0
    for did, (where, why, sev, endorse) in wl.items():
        if sev != "记录":
            continue
        line = old_rows.get(did, "")
        if sum(line.count(k) for k in ("金额", "拍板", "硬口径", "成本", "报价", "元")) < 2:
            continue
        audit_hit += 1
        if did in new:
            continue
        toks = TOKEN_RE.findall(endorse.replace("已承接：", ""))
        if not endorse.startswith("已承接：") or not toks:
            audit_bad.append(f"{did}（{why}）缺第 5 列「已承接：§x.y / R-xx」")
            continue
        for tok in toks:
            if not token_ok(tok, new_text):
                audit_bad.append(f"{did} 的承接锚点 {tok} 不存在")

    missing = sorted(cur - new - set(wl))
    stale = sorted(set(wl) - cur)

    print(f"旧档现行编号 {len(cur)} 个；新档出现 {len(cur & new)} 个；白名单 {len(wl)} 条")
    if stale:
        print(f"白名单里 {len(stale)} 条在旧档已不是现行（可清理，不判红）：{' '.join(stale[:12])}")
    if errs:
        for e in errs:
            print("  " + e)
        print("AGENTS_COVERAGE_FAIL：白名单格式非法")
        return 1
    if audit_bad:
        print(f"AGENTS_COVERAGE_FAIL：{len(audit_bad)} 条「记录」其实是金额/拍板/硬口径级且正文没有")
        for b in audit_bad:
            print("  " + b)
    if missing:
        print(f"AGENTS_COVERAGE_FAIL：{len(missing)} 个现行编号在新档 AGENTS.md 里凭空消失")
        print("  " + " ".join(missing))
        print("  处置：写进 §4 现行口径 / §5.3 索引，或在白名单登记「并入哪一条」。")
    if missing or audit_bad:
        return 1
    print(f"记录类审计：命中 金额/拍板/硬口径 ≥2 的 {audit_hit} 条，全部已进正文或有可解析承接锚点")
    print("AGENTS_COVERAGE_OK：旧档现行编号全部可追溯（正文 / 索引 / 白名单）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
