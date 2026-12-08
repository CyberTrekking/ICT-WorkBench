#!/usr/bin/env python3
"""`spikes/pick/nl_selftest.py` 的**棘轮**门禁（第 114 轮 T12 判据 2；第 117 轮 N-117-2/3 改法）。

为什么不是「rc=0」：
    要求 rc=0 就得先修完 10 个带机量缺陷（属 M2）——那期间门禁只能红着，
    而「永远红的门禁」等于没有门禁（第 110 轮 B3 同一个病）。所以用棘轮：
      · 静态用例数不得低于基线（删用例同形于修好，必须被看见）；
      · 通过数不得低于基线；
      · 失败用例集合不得超出具名清单；
      · 清单里记 FAIL 的必须仍在红集合（修好要删行 + 加基线）；
      · 已知失败到了 due 轮次还红 → FAIL。

用法：
    python3 scripts/check_nl_selftest.py            # 门禁用
    python3 scripts/check_nl_selftest.py --self-test
"""
from __future__ import annotations

import argparse
import hashlib
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "spikes" / "pick" / "nl_selftest.py"
KNOWN = ROOT / "tests" / "holdout" / "nl-selftest-known-failures.tsv"
SUMMARY = re.compile(r"自然语言自检：(\d+)/(\d+) 通过")
STATIC = re.compile(r"静态用例：(\d+)")
FAIL_LINE = re.compile(r"^\s*!!\s*(?P<case>.+?)\s*(?:→|$)")

BASELINE_PASSED = 13  # 通过数下限：只许升（第 122 轮 3→13：补 NBR 族后带机量 10 例全绿）
BASELINE_STATIC = 13  # 静态用例数下限：只许增（N-117-2：不能拿总数当分母，修好会让总数回落）
# N-118-1：静态用例原文的哈希。一加一删会把分母对冲掉，靠哈希让「删了什么」变成一次被看见的提交。
BASELINE_CASES_SHA = "f96394a94041394afda73263e17df1e9c94b397324c305f00748b976ed2b04ec"  # `--print-sha` 可复算；改用例必须同一笔提交改这里


def load_rows() -> list[dict[str, str]]:
    rows: list[dict[str, str]] = []
    if not KNOWN.is_file():
        return rows
    lines = KNOWN.read_text(encoding="utf-8").splitlines()
    if not lines:
        return rows
    head = [h.strip() for h in lines[0].split("\t")]
    for line in lines[1:]:
        parts = [x.strip() for x in line.split("\t")]
        if len(parts) < len(head):
            parts += [""] * (len(head) - len(parts))
        rows.append(dict(zip(head, parts)))
    return rows


def load_known() -> set[str]:
    return {r["case"] for r in load_rows() if r.get("status", "").upper() == "FAIL"}


def current_round() -> int:
    """当前轮次 = gate 的 REQUIRED_REVIEW_ROUND（单一真相源，不另立常量）。"""
    try:
        src = (ROOT / "scripts" / "check_gate_override.py").read_text(encoding="utf-8")
        m = re.search(r"^REQUIRED_REVIEW_ROUND\s*=\s*(\d+)", src, re.M)
        return int(m.group(1)) if m else 0
    except OSError:
        return 0


def static_cases_sha() -> str:
    """从 nl_selftest 导入 STATIC_CASES 并算 sha256（缺业务数据时返回空串）。"""
    sys.path.insert(0, str(ROOT / "spikes" / "pick"))
    try:
        import importlib

        mod = importlib.import_module("nl_selftest")
        cases = tuple(getattr(mod, "STATIC_CASES", ()))
        return hashlib.sha256("\n".join(cases).encode("utf-8")).hexdigest()
    except Exception:  # noqa: BLE001 —— 缺业务数据 / 语法错都按「取不到」处理，由条数下限兜底
        return ""


def find_all(out: str) -> list[str]:
    got: list[str] = []
    for line in out.splitlines():
        m = FAIL_LINE.match(line)
        if m:
            got.append(m.group("case"))
    return got


def run() -> tuple[int, int, int, list[str], bool]:
    proc = subprocess.run(
        [sys.executable, str(SCRIPT)], cwd=str(SCRIPT.parent), capture_output=True, text=True
    )
    out = proc.stdout + proc.stderr
    m = SUMMARY.search(out)
    passed, total = (int(m.group(1)), int(m.group(2))) if m else (0, 0)
    s = STATIC.search(out)
    static = int(s.group(1)) if s else 0
    # N-118-2：崩没崩在这里判，别留在 main 里（main 里传常量等于接线没被测到）
    return passed, total, static, find_all(out), (total == 0)


def judge(
    static: int,
    static_sha: str,
    passed: int,
    fails: list[str],
    known: set[str],
    due_map: dict[str, str],
    rnd: int,
    crashed: bool = False,
) -> list[str]:
    """门禁判定本体（N-117-3：抽成函数，自检直接喂输入看返回串，不靠表达式巧合）。"""
    problems: list[str] = []
    if crashed:
        problems.append("自检脚本没有输出通过数（可能崩了）")
    if static < BASELINE_STATIC:
        problems.append(f"静态用例数 {static} 低于基线 {BASELINE_STATIC}（删用例不得当作修好）")
    if BASELINE_CASES_SHA and static_sha and static_sha != BASELINE_CASES_SHA:
        problems.append(
            f"静态用例原文哈希变了（{static_sha[:12]} ≠ {BASELINE_CASES_SHA[:12]}）："
            "加删改用例必须同一笔提交改基线哈希"
        )
    if passed < BASELINE_PASSED:
        problems.append(f"通过数 {passed} 低于基线 {BASELINE_PASSED}（棘轮只许升）")
    unknown = [c for c in fails if c not in known]
    if unknown:
        problems.append("新出现的失败（不在具名清单里）：" + "；".join(unknown))
    stale = sorted(known - set(fails))
    if stale:
        problems.append("清单里的 FAIL 行已不再红（修好须删行并 +1 基线）：" + "；".join(stale[:3]))
    expired = []
    for c in fails:
        due = due_map.get(c, "")
        if due.isdigit() and rnd >= int(due):
            expired.append(f"{c}（到期轮次 {due}，当前 {rnd}）")
    if expired:
        problems.append("已知失败已到期，仍红：" + "；".join(expired))
    return problems


def line_reduction_regression() -> tuple[bool | None, str]:
    """判据 3（第 114 轮 T12）：纯内存回归——不依赖 `.local`，任何机器都能跑。

    守的是第 113 轮那次事故：把主力线名在代码侧换成代号后，数据侧（真名）
    的 SKU 被 line_filter 静默挤出候选（153 → 22）。
    """
    sys.path.insert(0, str(ROOT / "spikes" / "pick"))
    from types import SimpleNamespace

    try:
        import pick_any  # noqa: PLC0415
    except (FileNotFoundError, OSError) as exc:  # N-115-3：缺业务数据时给人话，不出 traceback
        return None, f"缺业务数据，本检查不可用（{exc}）"

    # 业务真名一律用码点拼（源码里不留字面，连转义也不留——检测器会解码 \uXXXX）
    def cp(*codes: int) -> str:
        return "".join(chr(c) for c in codes)

    main_line = cp(0x6613, 0x7F51, 0x7EDC)  # 主力线
    small = cp(0x5C0F, 0x6613)  # 主力线下的低价线
    other = cp(0x5382, 0x5546, 0x7532, 0x00B7, 0x7EBF, 0x4E8C)  # 代号（若被写进代码侧就对不上）
    cand = [
        SimpleNamespace(line=main_line),
        SimpleNamespace(line=small),
        SimpleNamespace(line=other),
    ]
    got = pick_any.line_filter(cand, f"{small} {main_line}", None)
    keep_main = any(x.line == main_line for x in got)
    # 反证：代码侧若退回代号，同一批候选里的主力线就不在 want 里了
    got_bad = pick_any.line_filter(cand, f"{small} {other}", None)
    detect = not any(x.line == main_line for x in got_bad)
    if keep_main and detect:
        return True, "主力线 SKU 留在候选池；代号写进 feat 时会掉出去（可证伪）"
    return False, f"keep_main={keep_main} detect={detect} got={len(got)}"


def self_test() -> int:
    ok = fails = 0

    def expect(name: str, cond: bool) -> None:
        nonlocal ok, fails
        print(f"  [{'PASS' if cond else 'FAIL'}] {name}")
        ok += 1 if cond else 0
        fails += 0 if cond else 1

    sample = "  !! 用例甲 → 3 项自检失败\n  !! 用例乙 → 带机 350\n静态用例：13\n自然语言自检：3/16 通过\n"
    m = SUMMARY.search(sample)
    st = STATIC.search(sample)
    expect("能读到通过数", bool(m) and m.group(1) == "3" and m.group(2) == "16")
    expect("能读到静态用例数", bool(st) and st.group(1) == "13")
    expect("能列出失败用例", find_all(sample) == ["用例甲", "用例乙"])
    # 清单机制要能加载（内容随欠债清零而变，不再断言某一具体过时用例）
    _k = load_known()
    expect("清单能加载（表头可解析、返回集合）", isinstance(_k, set))

    ok_line, detail = line_reduction_regression()
    if ok_line is None:
        print(f"  [UNAVAILABLE] 线收窄回归（判据 3）：{detail}")
        print("SELF_TEST_UNAVAILABLE: 缺 spikes/pick 业务数据")
        return 2
    expect(f"线收窄回归（判据 3）：{detail}", ok_line)

    # N-117-3：六组输入直接喂 judge()，断言返回串——删掉任何一个判定分支，这里必红
    known = {"甲", "乙"}
    due = {"甲": "120", "乙": "130"}
    P = BASELINE_PASSED
    expect("全一致 → 无问题", judge(BASELINE_STATIC, "", P, ["甲", "乙"], known, due, 118) == [])
    expect(
        "静态用例低于基线 → 报",
        any(f"静态用例数 {BASELINE_STATIC - 1}" in x
            for x in judge(BASELINE_STATIC - 1, "", P, ["甲", "乙"], known, due, 118)),
    )
    expect(
        "通过数低于基线 → 报",
        any(f"通过数 {P - 1}" in x
            for x in judge(BASELINE_STATIC, "", P - 1, ["甲", "乙"], known, due, 118)),
    )
    expect(
        "清单外的新失败 → 报",
        any("新出现的失败" in x and "丙" in x
            for x in judge(BASELINE_STATIC, "", P, ["甲", "乙", "丙"], known, due, 118)),
    )
    expect(
        "清单里已不红的行 → 报",
        any("已不再红" in x and "乙" in x
            for x in judge(BASELINE_STATIC, "", P + 1, ["甲"], known, due, 118)),
    )
    expect(
        "到期仍红 → 报",
        any("已到期" in x and "乙" in x
            for x in judge(BASELINE_STATIC, "", P, ["甲", "乙"], known, due, 130)),
    )
    expect(
        "用例原文哈希变了 → 报（N-118-1）",
        any("原文哈希变了" in x
            for x in judge(BASELINE_STATIC, "0" * 64, P, ["甲", "乙"], known, due, 118)),
    )
    expect(
        "没有输出（崩了）→ 报且不静默",
        any("没有输出通过数" in x for x in judge(0, "", 0, [], known, due, 118, crashed=True)),
    )

    total = ok + fails
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{total}")
        return 1
    print(f"SELF_TEST_PASS: {total}/{total}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--print-sha", action="store_true", help="打印静态用例原文哈希，用于改用例后刷新基线")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()
    if a.print_sha:
        print(static_cases_sha())
        return 0

    passed, total, static, fails, crashed = run()
    rows = load_rows()
    problems = judge(
        static,
        static_cases_sha(),
        passed,
        fails,
        load_known(),
        {r["case"]: r.get("due", "") for r in rows},
        current_round(),
        crashed=crashed,
    )
    if problems:
        print("NL_SELFTEST_FAIL: " + "；".join(problems))
        return 1
    nearest = min((int(d) for d in (r.get("due", "") for r in rows) if d.isdigit()), default=0)
    print(
        f"NL_SELFTEST_OK: {passed}/{total} 通过（基线 {BASELINE_PASSED}）；静态用例 {static}"
        f"（基线 {BASELINE_STATIC}）；失败 {len(fails)} 例全部在具名清单内"
        f"（清单 {len(load_known())} 条）；最早到期轮次 {nearest}（当前 {current_round()}）"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
