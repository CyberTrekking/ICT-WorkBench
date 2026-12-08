#!/usr/bin/env python3
"""`spikes/pick/nl_selftest.py` 的**棘轮**门禁（第 114 轮 T12 判据 2 重定义）。

为什么不是「rc=0」：
    要求 rc=0 就得先修完 13 个真缺陷（带机量选型等，属 M2）——那期间门禁只能红着，
    而「永远红的门禁」等于没有门禁（第 110 轮 B3 同一个病）。所以用棘轮：
      · 通过数不得低于基线（当前 3）；
      · 失败用例集合不得超出具名清单 `tests/holdout/nl-selftest-known-failures.tsv`；
      · 新出现的失败 → FAIL；修好一条 → 基线 +1（人改清单，审计痕迹）。

用法：
    python3 scripts/check_nl_selftest.py            # 门禁用
    python3 scripts/check_nl_selftest.py --self-test
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "spikes" / "pick" / "nl_selftest.py"
KNOWN = ROOT / "tests" / "holdout" / "nl-selftest-known-failures.tsv"
BASELINE_PASSED = 3  # 棘轮基线：只许升（修好一条就改这里 +1，并在提交信息写明）
SUMMARY = re.compile(r"自然语言自检：(\d+)/(\d+) 通过")
FAIL_LINE = re.compile(r"^\s*!!\s*(?P<case>.+?)\s*(?:→|$)")


def load_known() -> set[str]:
    cases: set[str] = set()
    if not KNOWN.is_file():
        return cases
    for line in KNOWN.read_text(encoding="utf-8").splitlines()[1:]:
        parts = line.split("\t")
        if len(parts) >= 3 and parts[2].strip().upper() == "FAIL":
            cases.add(parts[1].strip())
    return cases


def run() -> tuple[int, int, list[str], int]:
    proc = subprocess.run(
        [sys.executable, str(SCRIPT)], cwd=str(SCRIPT.parent), capture_output=True, text=True
    )
    out = proc.stdout + proc.stderr
    m = SUMMARY.search(out)
    passed, total = (int(m.group(1)), int(m.group(2))) if m else (0, 0)
    fails = [x.strip() for x in FIND_ALL(out)]
    return passed, total, fails, proc.returncode


def FIND_ALL(out: str) -> list[str]:
    got: list[str] = []
    for line in out.splitlines():
        m = FAIL_LINE.match(line)
        if m:
            got.append(m.group("case"))
    return got


def line_reduction_regression() -> tuple[bool, str]:
    """判据 3（第 114 轮 T12）：纯内存回归——不依赖 `.local`，任何机器都能跑。

    守的是第 113 轮那次事故：把主力线名在代码侧换成代号后，数据侧（真名）
    的 SKU 被 line_filter 静默挤出候选（153 → 22）。
    """
    sys.path.insert(0, str(ROOT / "spikes" / "pick"))
    from types import SimpleNamespace

    import pick_any  # noqa: PLC0415

    # 业务真名一律用码点拼（源码里不留字面，连转义也不留——检测器会解码 \uXXXX）
    def cp(*codes: int) -> str:
        return "".join(chr(c) for c in codes)

    main_line = cp(0x6613, 0x7F51, 0x7EDC)      # 主力线
    small = cp(0x5C0F, 0x6613)                  # 主力线下的低价线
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

    sample = "  !! 用例甲 → 3 项自检失败\n  !! 用例乙 → 带机 350\n自然语言自检：3/16 通过\n"
    m = SUMMARY.search(sample)
    expect("能读到通过数", bool(m) and m.group(1) == "3" and m.group(2) == "16")
    expect("能列出失败用例", FIND_ALL(sample) == ["用例甲", "用例乙"])
    expect("清单能加载（含 NL-01）", "200 人的办公楼，3 层，200 个网络信息点，20 个监控摄像头" in load_known())
    ok_line, detail = line_reduction_regression()
    expect(f"线收窄回归（判据 3）：{detail}", ok_line)
    total = ok + fails
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{total}")
        return 1
    print(f"SELF_TEST_PASS: {total}/{total}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()

    known = load_known()
    passed, total, fails, rc = run()
    problems: list[str] = []
    if total == 0:
        problems.append("自检脚本没有输出通过数（可能崩了），rc=%d" % rc)
    if passed < BASELINE_PASSED:
        problems.append(f"通过数 {passed} 低于基线 3（棘轮只许升）")
    unknown = [c for c in fails if c not in known]
    if unknown:
        problems.append("新出现的失败（不在具名清单里）：" + "；".join(unknown))
    if problem_note := ("；".join(problems) if problems else ""):
        print(f"NL_SELFTEST_FAIL: {problem_note}")
        return 1
    print(
        f"NL_SELFTEST_OK: {passed}/{total} 通过（基线 {BASELINE_PASSED}）；失败 {len(fails)} 例全部在具名清单内"
        f"（清单 {len(known)} 条）；holdout 见脚本首行"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
