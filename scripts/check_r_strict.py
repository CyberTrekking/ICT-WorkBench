#!/usr/bin/env python3
"""补录行不计入正式 R 的断言器（M1 · 10.3 M1 验收命令）。

背景（第 77 轮 B-77-2 / 第 81 轮 ALLOW）：
    10.3 M1 验收命令点名本脚本，但它此前不存在；`scripts/measure_r.py` 已实现
    「补录行只进双轨统计、永不进正式 R」的口径。本脚本**不另写算法**，直接复用
    `measure_r.measure()`，断言「排除补录」这件事真的发生，而不是靠报告自述。

断言三条：
    1. 正式 R 的分母/分子只含 manual_entry=false 的行；
    2. 存在补录行时，含补录的对照 R（r_reference_include_manual_percent）必须 ≥ 正式 R，
       且当补录行能改变结果时必须严格更大——否则排除没生效；
    3. 补录行数 >0 时，正式 R 的合格型号集合里不得出现「仅靠补录行合格」的型号。

用法：
    python3 scripts/check_r_strict.py            # 用 .env.local 的路径
    python3 scripts/check_r_strict.py --self-test
退出码：0 = 断言全过；1 = 断言失败；2 = 缺数据（未就绪，不是通过）。
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import measure_r  # noqa: E402


def run_once(args: argparse.Namespace):
    repo_root = Path(__file__).resolve().parent.parent
    coverage_raw = measure_r.resolve_from_env("SPEC_COVERAGE_XLSX", args.coverage)
    if not coverage_raw:
        print("ERROR: 未指定覆盖表（--coverage 或 .env.local 的 SPEC_COVERAGE_XLSX）", file=sys.stderr)
        return None
    coverage_path = Path(coverage_raw).expanduser()
    if not coverage_path.exists():
        print(f"ERROR: 覆盖表不存在: {coverage_path}", file=sys.stderr)
        return None
    evidence_raw = measure_r.resolve_from_env("SPEC_EVIDENCE_JSONL", args.evidence)
    evidence_path = Path(evidence_raw).expanduser() if evidence_raw else None
    roles_path = Path(args.roles).expanduser() if args.roles else repo_root / "contracts" / "sku-roles.yaml"

    try:
        sheet = args.coverage_sheet or "型号覆盖核对"
        coverage, _sheet = measure_r.load_coverage(coverage_path, sheet)
        roles = measure_r.load_roles(roles_path)
        evidence = measure_r.load_evidence(evidence_path)
    except (ValueError, OSError) as exc:
        print(f"ERROR: 输入读取失败: {exc}", file=sys.stderr)
        return None

    common = dict(strict_url=True, verified_only=True, role="finished")
    strict = measure_r.measure(coverage, roles, evidence, include_manual=False, **common)
    # B-82-2：第二条独立路径——先把补录行**物理删掉**再跑，与逻辑剔除比对。
    # 若逻辑剔除泄漏（把 manual 行算进 qualified），两条路径的合格集合会不一致。
    filtered = [e for e in evidence if not measure_r.as_bool(e.get("manual_entry"))]
    dropped = measure_r.measure(coverage, roles, filtered, include_manual=False, **common)
    strict.qualified_detail_physical = dropped.qualified_detail
    # 含补录的对照口径（D-105 禁用，仅作交叉验证，不作正式 R）
    loose = measure_r.measure(coverage, roles, evidence, include_manual=True, **common)
    strict.r_reference_include_manual_percent = loose.r_reference_include_manual_percent
    return strict


def check(result) -> list[str]:
    """返回失败原因列表；空表示全过。"""
    fails: list[str] = []

    # 0. 物理剔除 vs 逻辑剔除：合格集合必须完全一致（B-82-2）
    physical = getattr(result, "qualified_detail_physical", None)
    if physical is not None:
        a = sorted(result.qualified_detail)
        b = sorted(physical)
        if a != b:
            only_logic = [m for m in a if m not in set(b)]
            only_phys = [m for m in b if m not in set(a)]
            fails.append(
                f"逻辑剔除与物理剔除不一致：仅逻辑={only_logic[:5]} 仅物理={only_phys[:5]}"
            )

    # 1. 正式 R 必须是「排除补录」的口径
    if result.evidence_manual_rows > 0 and result.r_reference_include_manual_percent is None:
        fails.append("存在补录行，但没有产出含补录的对照 R——无法证明排除生效")

    # 2. 对照 R 与正式 R 的差**必须正好等于**「只靠补录才合格」的那几个型号占比。
    #
    # 原来这里写 `loose >= strict`，是恒真式：loose 由 include_manual=True 重算，
    # 它的合格集合必然是 strict 的超集，所以这条断言永远不会红（T12 第 83/84 轮两次点名）。
    # 换成等式才有信息量：差大了说明补录在撑 R，差为 0 说明补录一条都没起作用。
    strict_r = result.r_percent
    loose_r = result.r_reference_include_manual_percent
    denom = result.denominator_finished
    if strict_r is not None and loose_r is not None:
        if denom <= 0:
            fails.append("分母为 0 却算出了 R：口径错")
        else:
            strict_set = set(result.qualified_detail)
            # 只靠补录才合格的型号（B-86-2，T12 第 86 轮）：
            # 右端必须用 `manual_qualified_detail`（补录**达标**、真撑起对照 R 的那些），
            # 不能用 `manual_track_detail`（只是「有补录行」）。
            # 举例：C 有补录且达标、D 有补录但没 URL——union 只多 C 一个，
            # 用 track 却会算成两个，差值等式立刻假报。
            manual_q = getattr(result, "manual_qualified_detail", None)
            if manual_q is None:
                # N-87-1：缺字段时**不许**退回 track（那是已知错的来源，会复现旧误报）。
                # 正确做法是跳过等式并留一个 flag——「算不出」要能被看见，
                # 而不是拿一个错的数冒充算得出。
                fails.append(
                    "MANUAL_QUALIFIED_UNKNOWN：结果对象缺 manual_qualified_detail，"
                    "无法验证「对照 R − 正式 R」等式（跳过，不计为通过）"
                )
                manual_q = []
            manual_only_n = len(set(manual_q) - strict_set)
            expected_delta = manual_only_n / denom * 100.0
            delta = loose_r - strict_r
            if abs(delta - expected_delta) > 1e-6:
                fails.append(
                    "对照 R 与正式 R 的差 "
                    f"{delta:.6f} ≠ 仅靠补录合格的 {manual_only_n} 个型号应贡献的 "
                    f"{expected_delta:.6f}（分母 {denom}）"
                )

    # 3. 补录行不得单独撑起合格型号
    manual_only = [m for m in result.qualified_detail if m in set(result.manual_track_detail)]
    qualified = set(result.qualified_detail)
    track = set(result.manual_track_detail)
    if qualified & track:
        # 合格型号同时出现在补录轨道：不能直接判失败（同一型号可能既有官网值又有补录），
        # 但若两者完全等价（合格集合 ⊆ 补录轨道），说明正式 R 被补录撑起
        if qualified and qualified.issubset(track):
            fails.append("正式 R 的合格型号全部来自补录轨道，排除未生效")
    if manual_only and result.evidence_manual_rows == 0:
        fails.append("补录轨道非空但 evidence_manual_rows=0，计数不一致")

    return fails


def self_test() -> int:
    """自检 check() 本身：正例必过、各类负例必被抓。

    C-85-3（T12 第 85 轮）：正例的期望值**手算**，不许用被测公式反推。
    原来是 `one_manual = 100.0/266` 再写 `loose = strict + one_manual`，
    等于把被测等式抄一遍当期望——等式写错时，夹具跟着一起错，自检永远绿。
    现在改成可手算的三元组：分母 4、严格 50%、只靠补录合格 1 个 → 75%。
    这个数用笔就能验：1/4 = 25 个百分点，50 + 25 = 75。
    """
    from types import SimpleNamespace

    def stub(strict, loose, manual_rows, qualified, track, physical=None, denominator=4, manual_q=None):
        return SimpleNamespace(
            r_percent=strict,
            r_reference_include_manual_percent=loose,
            evidence_manual_rows=manual_rows,
            qualified_models=len(qualified),
            qualified_detail=qualified,
            qualified_detail_physical=physical,
            manual_track_detail=track,
            # 默认与 track 相同（旧夹具兼容）；B-86-2 的负例显式传入不同的集合
            manual_qualified_detail=track if manual_q is None else manual_q,
            denominator_finished=denominator,
        )

    cases = [
        # 分母 4、严格 2/4=50%、只靠补录多 1 个 → 3/4=75%。手算，不调任何函数。
        ("排除生效（对照更高）", stub(50.0, 75.0, 15, ["A", "B"], ["C"]), True),
        ("排除未生效（对照缺失）", stub(50.0, None, 15, ["A"], ["C"]), False),
        ("口径倒挂（对照更低）", stub(50.0, 40.0, 15, ["A"], ["C"]), False),
        ("合格集全落在补录轨道", stub(50.0, 75.0, 3, ["A"], ["A"]), False),
        ("无补录行", stub(50.0, None, 0, ["A"], []), True),
        ("逻辑剔除泄漏（与物理剔除不一致）", stub(50.0, 70.0, 2, ["A", "LEAK"], ["C"], ["A"]), False),
        ("两条路径一致", stub(50.0, 75.0, 2, ["A", "B"], ["C"], ["A", "B"]), True),
        # 差值为 0 但仍有补录：说明补录一个也没撑起 R，等式应判失败（信息量为 0 的绿灯）
        ("差值为 0 而补录存在", stub(50.0, 50.0, 2, ["A", "B"], ["C"]), False),
        # B-86-2 回归：C 补录达标、D 有补录行但未达标（无 URL）。
        # 正确算法只看 C（1/4=25pp，50+25=75 ✓）；若误用 track（2 个）会算成 50pp 而假报。
        (
            "补录未达标的型号不参与差值（B-86-2）",
            stub(50.0, 75.0, 2, ["A", "B"], ["C", "D"], None, 4, ["C"]),
            True,
        ),
    ]
    # N-87-1 回归：缺 manual_qualified_detail 时必须跳过等式并报 flag，不得静默通过
    legacy = stub(50.0, 75.0, 2, ["A", "B"], ["C", "D"])
    del legacy.manual_qualified_detail
    cases.append(("缺达标字段 → 跳过并报 flag（N-87-1）", legacy, False))

    failures = []
    for name, res, should_pass in cases:
        got_pass = not check(res)
        if got_pass != should_pass:
            failures.append(name)
        print(f"  [{'PASS' if got_pass == should_pass else 'FAIL'}] {name}")
    if failures:
        print(f"SELF_TEST_FAIL: {len(failures)}/{len(cases)}")
        return 1
    print(f"SELF_TEST_PASS: {len(cases)}/{len(cases)}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="补录行不计入正式 R 的断言器")
    parser.add_argument("--coverage", help="覆盖表 xlsx；默认读 .env.local")
    parser.add_argument("--coverage-sheet", default=None)
    parser.add_argument("--evidence", help="证据清单；默认读 .env.local")
    parser.add_argument("--roles", default=None)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    result = run_once(args)
    if result is None:
        # 缺数据 = 未就绪，不是通过（与门禁 rc=2 语义一致）
        return 2

    fails = check(result)
    print(
        f"R_strict={result.r_percent}% manual_rows_excluded={result.evidence_manual_rows} "
        f"qualified={result.qualified_models}/{result.denominator_finished}"
    )
    if fails:
        for f in fails:
            print(f"[FAIL] {f}")
        return 1
    print("[PASS] 补录行不计入正式 R")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
