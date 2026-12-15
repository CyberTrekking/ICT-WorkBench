#!/usr/bin/env python3
"""`config/weights.json` 的 `formula` 字段不许把售价项写回来（D-542 / D-758）。

背景：D-542 把售价整项退出打分（`Score` 去掉 `−10·price_norm`，`Config.weights.price_norm`
字段删除），但 `config/weights.json` 的 `formula` 描述串里残留 `− w_price·price_norm`，
一放就是一年。它不是注释，是实现者的「照这个复原」依据——T28 round4 把它点成老鼠夹：
谁按 `formula` 复原，售价项就回来了，而且没有任何机检会红。

判据（三条，全部可机检）：
  1. `formula` 串里不许出现 price / 售 字样（大小写无关）；
  2. `weights` 里不许出现 price 项（D-542 是整项删除，不是置 0）；
  3. `formula` 里的每一项权重名必须与 `weights` 的键**双向一致**——少一个键说明公式漏项，
     多一个键说明公式引用了不存在的系数，两种都不许。
  4. **每项的符号方向**必须与 D-103 的口径一致（round 608，T28 r12 挂账 3）：
     base / coverage / evidence / weak_match 取正，over_penalty / alt_cost 取负。
     以前只查「项在不在」，把 `− w_alt·alt_cost` 改成 `+` 照样判绿——一个加号就能让
     「替代成本越低分越高」翻成「越高分越高」，而且没有任何门禁会红。

`--self-test`：把 D-542 之前那版 formula（带 `− w_price·price_norm`）喂进判据，必须判红；
把现行版喂进去，必须判绿。判据本身不可信时，这条检查就是装饰。

退出码：0 = 通过；1 = 违反。
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CFG = ROOT / "config" / "weights.json"
TERM_RE = re.compile(r"w_[a-z_]+")
# formula 里的简写 → weights 里的键名（公式写 w_cov，载体里叫 coverage）
ALIAS = {
    "cov": "coverage",
    "over": "over_penalty",
    "alt": "alt_cost",
    "ev": "evidence",
    "weak": "weak_match",
}

# D-103 的符号口径：这几项方向是决策本身，不是排版。改方向等于改决策，必须先走决策编号。
EXPECT_SIGN = {
    "base": 1,
    "coverage": 1,
    "over_penalty": -1,
    "alt_cost": -1,
    "evidence": 1,
    "weak_match": 1,
}


def _terms(formula: str) -> list[tuple[int, str]]:
    """把 `Score = a + b − c` 切成 [(+1, 'a'), (-1, 'c')]，`−`/`–` 都按减号算。"""
    body = formula.split("=", 1)[1] if "=" in formula else formula
    body = body.replace("−", "-").replace("–", "-").replace("−", "-")
    out: list[tuple[int, str]] = []
    sign = 1
    buf = ""
    for ch in body:
        if ch in "+-":
            if buf.strip():
                out.append((sign, buf.strip()))
            sign = 1 if ch == "+" else -1
            buf = ""
        else:
            buf += ch
    if buf.strip():
        out.append((sign, buf.strip()))
    return out


def _term_weight(term: str, weights: dict) -> str | None:
    """这一项说的是哪个权重：直接写键名（base），或写 w_<简写>（w_cov）。"""
    for k in weights:
        if re.search(r"\b" + re.escape(k) + r"\b", term):
            return k
    for t in TERM_RE.findall(term):
        short = t[len("w_"):]
        if short in ALIAS:
            return ALIAS[short]
    return None


def check(cfg: dict) -> list[str]:
    errs: list[str] = []
    formula = cfg.get("formula", "")
    weights = cfg.get("weights", {})
    if not isinstance(formula, str) or not formula:
        return ["formula 字段缺失或不是字符串"]
    if not isinstance(weights, dict) or not weights:
        return ["weights 字段缺失或不是对象"]

    low = formula.lower()
    if "price" in low or "售" in formula:
        errs.append(f"formula 里还有售价项：{formula}（D-542 是整项删除，不是置 0）")
    for k in weights:
        if "price" in k.lower():
            errs.append(f"weights 里还有售价系数 {k}（D-542 要求整项删除）")

    raw = {m[len("w_"):] for m in TERM_RE.findall(formula)}
    # 一项权重算「进了公式」有两条路：formula 里直接写键名（base），或写 w_<简写>（w_cov）
    present = {k for k in weights if re.search(r"\b" + re.escape(k) + r"\b", formula)}
    present |= {ALIAS[t] for t in raw if t in ALIAS}
    unknown_alias = sorted(t for t in raw if t not in ALIAS)
    if unknown_alias:
        errs.append(f"formula 里的简写没有对应权重：{' '.join('w_' + t for t in unknown_alias)}")
    if present - set(weights):
        errs.append(f"formula 引用了 weights 里不存在的系数：{' '.join(sorted(present - set(weights)))}")
    if set(weights) - present:
        errs.append(f"weights 有系数没进 formula：{' '.join(sorted(set(weights) - present))}")

    # 第 4 条：符号方向（round 608）
    seen: dict[str, int] = {}
    for sign, term in _terms(formula):
        k = _term_weight(term, weights)
        if k is None:
            continue
        seen[k] = seen.get(k, 0) + 1
        want = EXPECT_SIGN.get(k)
        if want is None:
            errs.append(f"权重 {k} 没有登记符号口径（EXPECT_SIGN）——新增项要先定方向")
        elif sign != want:
            errs.append(
                f"符号方向翻转：{k} 应当是「{'加' if want > 0 else '减'}」，"
                f"formula 里写成了「{'加' if sign > 0 else '减'}」——{term}"
            )
    for k, n in sorted(seen.items()):
        if n > 1:
            errs.append(f"{k} 在 formula 里出现 {n} 次（同一项只许出现一次）")
    return errs


def self_test() -> bool:
    good = {
        "formula": "Score = base + w_cov·coverage − w_over·over_penalty − w_alt·alt_cost + w_ev·evidence + w_weak·weak_match",
        "weights": {k: 1.0 for k in ("base", "coverage", "over_penalty", "alt_cost", "evidence", "weak_match")},
    }
    bad = {
        "formula": "Score = base + w_cov·coverage − w_over·over_penalty − w_alt·alt_cost − w_price·price_norm + w_ev·evidence + w_weak·weak_match",
        "weights": {k: 1.0 for k in ("base", "coverage", "over_penalty", "alt_cost", "evidence", "weak_match")},
    }
    missing = {"formula": good["formula"].replace(" + w_weak·weak_match", ""), "weights": good["weights"]}
    # 符号翻转：把「− w_alt·alt_cost」改成「+ w_alt·alt_cost」，方向反了必须判红
    flipped = {
        "formula": good["formula"].replace("− w_alt·alt_cost", "+ w_alt·alt_cost"),
        "weights": good["weights"],
    }
    ok = (
        not check(good)
        and bool(check(bad))
        and bool(check(missing))
        and bool(check(flipped))
    )
    print(
        "self-test：现行版判绿 / 带售价项判红 / 公式漏项判红 / 符号翻转判红 —— "
        + ("PASS" if ok else "FAIL")
    )
    return ok


def main() -> int:
    if "--self-test" in sys.argv:
        return 0 if self_test() else 1
    try:
        cfg = json.loads(CFG.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        print(f"WEIGHTS_FORMULA_FAIL：读不了 {CFG}（{exc}）")
        return 1
    errs = check(cfg)
    if errs:
        print("WEIGHTS_FORMULA_FAIL：")
        for e in errs:
            print("  " + e)
        return 1
    print(f"WEIGHTS_FORMULA_OK：{len(cfg['weights'])} 项权重与 formula 双向一致、符号方向符合 D-103，无售价项")
    return 0


if __name__ == "__main__":
    sys.exit(main())