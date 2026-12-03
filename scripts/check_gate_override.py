#!/usr/bin/env python3
"""门禁机检：判断某个门禁是否真的可以判 ACTIVE，以及 M0 六项 DoD 的现状。

设计原则（AGENTS.md 1.8 第 4 步 / 附录 I.3）：
- 每个判据只有 PASS / FAIL / SKIP 三态；SKIP 永远不等于 PASS。
- 读不到数据一律 FAIL 或 SKIP，绝不默认 PASS。
- 本脚本只读，不写契约、不写总档、不改任何业务数据。

用法：
  python3 scripts/check_gate_override.py --gate m2_accuracy --expect ACTIVE
  python3 scripts/check_gate_override.py --gate m2_accuracy --expect SUSPENDED
  python3 scripts/check_gate_override.py --gate m0 [--json] [--ci] [--strict]
  python3 scripts/check_gate_override.py --self-test

退出码：
  --expect ACTIVE   且 verdict=READY_FOR_REVIEW → 0；否则 1
  --expect SUSPENDED 且 verdict=BLOCKED         → 0；否则 1
  --gate m0：全 PASS → 0；含 FAIL → 1；含 SKIP 且 --strict（默认）→ 1
  参数错误 → 2
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import pathlib
from pathlib import Path
from typing import Any, Dict, List

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from golden_common import is_missing, load_adjudication  # noqa: E402

PASS = "PASS"
FAIL = "FAIL"
SKIP = "SKIP"
# 参考项：必须实际跑、必须打印，但不参与 verdict 汇总，也不影响退出码。
# 用于 r-gate 这类「用户已拍板仅作参考」的指标（D-220）。SKIP 仍不等于通过。
REFERENCE = "REFERENCE"

REQUIRED_ADJ = (
    "adjudicator",
    "timestamp",
    "criterion",
    "rerun",
    "nine_cases_relation",
    "confirmed_value",
)

EXPECT_READY = "READY_FOR_REVIEW"
EXPECT_BLOCKED = "BLOCKED"


def _check(name: str, status: str, detail: str) -> Dict[str, str]:
    return {"name": name, "status": status, "detail": detail}


def evaluate_m2(
    adjudication: Dict[str, Any],
    status: str,
    gate_status: str,
    eval_source: str,
) -> Dict[str, Any]:
    """m2_accuracy 判据：四项全 PASS 才算 READY_FOR_REVIEW。"""
    checks: List[Dict[str, str]] = []

    missing = [k for k in REQUIRED_ADJ if is_missing(adjudication.get(k, ""))]
    if missing:
        detail = ", ".join(f"{k}={adjudication.get(k, '') or '<空>'}" for k in missing)
        checks.append(_check("adjudication_fields", FAIL, f"missing: {detail}"))
    else:
        checks.append(_check("adjudication_fields", PASS, "六项均已登记"))

    if str(status).strip().upper() == "ACTIVE" and str(gate_status).strip().upper() == "ACTIVE":
        checks.append(_check("contract_status", PASS, f"status={status}, gate_status={gate_status}"))
    else:
        checks.append(
            _check("contract_status", FAIL, f"status={status or '<空>'}, gate_status={gate_status or '<空>'}")
        )

    if "adjudication_status" in eval_source:
        checks.append(_check("eval_assertion", PASS, "eval_top1.py 含 adjudication_status 断言"))
    else:
        checks.append(_check("eval_assertion", FAIL, "eval_top1.py 未找到 adjudication_status 断言"))

    relation = str(adjudication.get("nine_cases_relation", "")).strip()
    if is_missing(relation) or relation.lower() in {"false", "none", "n/a", "no"}:
        checks.append(_check("nine_cases_relation", FAIL, f"nine_cases_relation={relation or '<空>'}"))
    else:
        checks.append(_check("nine_cases_relation", PASS, relation))

    return _verdict("m2_accuracy", checks)


def _verdict(gate: str, checks: List[Dict[str, str]]) -> Dict[str, Any]:
    passed = sum(1 for c in checks if c["status"] == PASS)
    failed = sum(1 for c in checks if c["status"] == FAIL)
    skipped = sum(1 for c in checks if c["status"] == SKIP)
    referenced = sum(1 for c in checks if c["status"] == REFERENCE)
    # REFERENCE 不计入判定；但一个门禁若没有任何 PASS，只剩参考项，仍判 BLOCKED，
    # 防止「全参考项」的门禁被读成就绪。
    verdict = (
        EXPECT_READY
        if failed == 0 and skipped == 0 and passed > 0
        else EXPECT_BLOCKED
    )
    return {
        "gate": gate,
        "status": "ACTIVE" if verdict == EXPECT_READY else "SUSPENDED",
        "verdict": verdict,
        "checks": checks,
        "summary": {
            "pass": passed,
            "fail": failed,
            "skip": skipped,
            "reference": referenced,
        },
    }


# ---------------------------------------------------------------- m0 六项 DoD


def _check_r(root: Path, script: Path | None = None) -> Dict[str, str]:
    """R 是按 D-220 的参考项：**数值**不参与判定。

    但本项仍有三态副作用，必须如实说明，不能笼统写「不计入退出码」：
    - 能解析出 R → REFERENCE（不计入 verdict / 退出码）
    - measure_r.py 缺失 → SKIP（strict 下影响退出码）
    - 已执行但输出不可解析 → FAIL（影响退出码）
    script 参数仅用于自测注入桩，生产路径不传。
    """
    script = script or (root / "scripts" / "measure_r.py")
    if not script.is_file():
        return _check("R_gate", SKIP, "measure_r.py 缺失")
    proc = subprocess.run(
        [sys.executable, str(script), "--strict-url", "--verified-only", "--role=finished"],
        cwd=str(root),
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        reason = (proc.stderr or proc.stdout).strip().splitlines()
        tail = reason[-1] if reason else "unknown"
        return _check("R_gate", SKIP, f"本地数据不齐备：{tail}")
    match = re.search(r"R（正式口径）\s*:\s*([0-9]+(?:\.[0-9]+)?)\s*%", proc.stdout)
    if not match:
        match = re.search(r"(?:^|\s)R\s*=\s*([0-9]+(?:\.[0-9]+)?)\s*%", proc.stdout)
    if not match:
        return _check("R_gate", FAIL, "无法从 measure_r 输出解析 R")
    r_value = float(match.group(1))
    detail = (
        f"R={r_value:.2f}%（REFERENCE：r-gate 仍 SUSPENDED，R 数值不计入 verdict / 退出码；"
        "measure_r 缺失记 SKIP、输出不可解析记 FAIL，仍按 strict 影响退出码；不构成放行）"
    )
    return _check("R_gate", REFERENCE, detail)


def _check_roles(root: Path) -> Dict[str, str]:
    path = root / "contracts" / "sku-roles.yaml"
    if not path.is_file():
        return _check("sku_roles", FAIL, "contracts/sku-roles.yaml 缺失")
    text = path.read_text(encoding="utf-8")
    models = re.findall(r"^  - model:\s*(\S.*)$", text, re.M)
    roles = re.findall(r"^    role:\s*(\S+)\s*$", text, re.M)
    if not models:
        return _check("sku_roles", FAIL, "未解析到 rows[].model")
    if len(models) != len(roles):
        return _check("sku_roles", FAIL, f"model={len(models)} 与 role={len(roles)} 数量不等")
    unknown = sum(1 for r in roles if r == "unknown")
    detail = f"覆盖 {len(models)}/{len(models)}；unknown={unknown}（{unknown} 单列人工队列）"
    return _check("sku_roles", PASS, detail)


def _check_ui_freeze(root: Path) -> Dict[str, str]:
    path = root / "contracts" / "ui-contract.yaml"
    if not path.is_file():
        return _check("ui_freeze", FAIL, "contracts/ui-contract.yaml 缺失")
    text = path.read_text(encoding="utf-8")
    frozen = re.search(r"^freeze:\s*$.*?^  frozen:\s*true\s*$", text, re.M | re.S)
    integrity = root / "contracts" / "prototype-integrity.yaml"
    hash_note = ""
    if integrity.is_file():
        m = re.search(r"sha256:\s*([0-9a-f]{64})", integrity.read_text(encoding="utf-8"))
        hash_note = f"；原型基线 {m.group(1)[:12]}…" if m else "；原型基线缺失哈希"
    if frozen:
        return _check("ui_freeze", PASS, f"freeze.frozen=true{hash_note}")
    return _check("ui_freeze", FAIL, f"freeze.frozen 不为 true{hash_note}")


def _check_tech(root: Path) -> Dict[str, str]:
    path = root / "contracts" / "tech-baseline.yaml"
    if not path.is_file():
        return _check("tech_baseline", FAIL, "contracts/tech-baseline.yaml 缺失")
    text = path.read_text(encoding="utf-8")
    locked = re.search(r"^status:\s*locked\s*$", text, re.M) is not None
    leaks = []
    for line in text.splitlines():
        if line.strip().startswith("forbidden:"):
            continue
        low = line.lower()
        for word in ("alpha", "beta", "preview"):
            if word in low and "forbidden" not in low:
                leaks.append(f"{word}@{line.strip()[:40]}")
    if not locked:
        return _check("tech_baseline", FAIL, "status 不为 locked")
    if leaks:
        return _check("tech_baseline", FAIL, "forbidden 行外出现禁用词：" + "; ".join(leaks[:3]))
    return _check("tech_baseline", PASS, "status=locked；forbidden 行外无 alpha/beta/preview")


def _check_spikes(root: Path) -> Dict[str, str]:
    base = root / "spikes"
    if not base.is_dir():
        return _check("spike", FAIL, "spikes/ 不存在")
    reports = sorted(p for p in base.glob("*/REPORT.md") if p.is_file())
    if len(reports) < 2:
        return _check("spike", FAIL, f"REPORT.md 仅 {len(reports)} 份，需 ≥2")
    problems = []
    for report in reports:
        text = report.read_text(encoding="utf-8", errors="ignore")
        if "PASS" not in text:
            problems.append(f"{report.parent.name}: 无 PASS 字样")
            continue
        sizes = [int(m) for m in re.findall(r"(\d{3,7})\s*(?:B|bytes|字节)", text)]
        sizes += [int(m) * 1024 for m in re.findall(r"(\d{1,3})\s*KB", text)]
        if not sizes or max(sizes) < 100 * 1024:
            problems.append(f"{report.parent.name}: 未见 ≥100 KB 往返实测")
    if problems:
        return _check("spike", FAIL, "; ".join(problems))
    return _check("spike", PASS, f"{len(reports)} 份报告，均含 ≥100 KB 往返")


def _check_contracts_parse(root: Path) -> Dict[str, str]:
    from golden_common import parse_simple_yaml

    bad = []
    files = sorted((root / "contracts").glob("*.yaml"))
    if not files:
        return _check("contracts_parse", FAIL, "contracts/*.yaml 为空")
    for path in files:
        try:
            data = parse_simple_yaml(path)
        except Exception as exc:  # noqa: BLE001 - 任何解析异常都是 FAIL
            bad.append(f"{path.name}: {exc}")
            continue
        if not data.get("contract_id"):
            bad.append(f"{path.name}: 缺 contract_id")
    if bad:
        return _check("contracts_parse", FAIL, "; ".join(bad[:3]))
    return _check("contracts_parse", PASS, f"{len(files)} 份契约可解析")



def _check_golden_adjudication(root: Path) -> Dict[str, str]:
    """D.5#6 200 条裁定：AGENTS.md 附录 I.2 六项清理项之一，不是 DoD①~⑥。
    不纳入会导致「六项全绿 → READY」的假绿，故单列一行。
    """
    script = root / "scripts" / "check_golden_adjudication.py"
    if not script.is_file():
        return _check("golden_adjudication", FAIL, "check_golden_adjudication.py 缺失")
    proc = subprocess.run(
        [sys.executable, str(script)],
        cwd=str(root),
        capture_output=True,
        text=True,
    )
    output = (proc.stdout or "") + (proc.stderr or "")
    form = root / ".local" / "golden-adjudication-form.csv"
    predictions = root / ".local" / "predictions.csv"
    ready = "verdict: READY_FOR_REVIEW" in output
    if ready and form.is_file() and predictions.is_file():
        proc2 = subprocess.run(
            [
                sys.executable,
                str(root / "scripts" / "eval_top1.py"),
                "--form",
                str(form),
                "--predictions",
                str(predictions),
                "--miss-queue",
                str(root / ".local" / "miss-queue.csv"),
            ],
            cwd=str(root),
            capture_output=True,
            text=True,
        )
        if "gate_open: true" in proc2.stdout:
            return _check("golden_adjudication", PASS, "机检就绪 + 引擎预测达门槛（非放行）")
        rate = re.search(r"hit_rate=([0-9.]+)", proc2.stdout)
        return _check(
            "golden_adjudication",
            FAIL,
            f"engine gate closed；hit_rate={rate.group(1) if rate else 'NA'}",
        )
    if ready:
        # D-217：READY_FOR_REVIEW 只代表表填全，裁定完成层尚无引擎预测 → 不得记 PASS。
        missing = []
        if not form.is_file():
            missing.append("缺 .local/golden-adjudication-form.csv")
        if not predictions.is_file():
            missing.append("缺 .local/predictions.csv（引擎尚未产出预测）")
        return _check(
            "golden_adjudication",
            FAIL,
            "机检就绪但裁定完成层未完成：" + "；".join(missing),
        )
    codes = ""
    match = re.search(r"失败码:\s*(.+)", output)
    if match:
        codes = match.group(1).strip()
    return _check(
        "golden_adjudication",
        FAIL,
        f"verdict=BLOCKED；失败码: {codes or '未解析'}",
    )

def evaluate_m0(root: Path) -> Dict[str, Any]:
    checks = [
        _check_r(root),
        _check_roles(root),
        _check_ui_freeze(root),
        _check_tech(root),
        _check_spikes(root),
        _check_contracts_parse(root),
        _check_golden_adjudication(root),
    ]
    return _verdict("m0", checks)


# ---------------------------------------------------------------- 输出


def render_text(result: Dict[str, Any]) -> str:
    lines = [f"{'GATE':<24}{'STATUS':<9}DETAIL"]
    for check in result["checks"]:
        lines.append(f"{check['name']:<24}{check['status']:<9}{check['detail']}")
    s = result["summary"]
    lines.append(
        f"汇总：PASS={s['pass']} FAIL={s['fail']} SKIP={s['skip']} "
        f"REFERENCE={s.get('reference', 0)}，verdict={result['verdict']}"
    )
    return "\n".join(lines)


def _exit_code(result: Dict[str, Any], expect: str | None, strict: bool) -> int:
    verdict = result["verdict"]
    if expect == "ACTIVE":
        return 0 if verdict == EXPECT_READY else 1
    if expect == "SUSPENDED":
        return 0 if verdict == EXPECT_BLOCKED else 1
    if result["summary"]["fail"]:
        return 1
    if strict and result["summary"]["skip"]:
        return 1
    return 0


# ---------------------------------------------------------------- self-test


def _self_test() -> int:
    cases: List[tuple[str, bool]] = []
    ref_only = _verdict(
        "unit",
        [
            _check("a", PASS, "x"),
            _check("b", REFERENCE, "y"),
        ],
    )
    cases.append(
        (
            "REFERENCE 不阻止 verdict=READY（有 PASS 时）",
            ref_only["verdict"] == EXPECT_READY and ref_only["summary"]["reference"] == 1,
        )
    )
    # D-220 可机检断言：注入 R 值不影响 REFERENCE 语义（桩件写到临时目录，不碰真实数据）。
    import tempfile

    with tempfile.TemporaryDirectory() as temp_dir:
        holder = pathlib.Path(temp_dir)
        stub_low = holder / "measure_r_low.py"
        stub_low.write_text('print("R（正式口径）: 50.00%")', encoding="utf-8")
        stub_bad = holder / "measure_r_bad.py"
        stub_bad.write_text('print("no number here")', encoding="utf-8")
        low_r = _check_r(holder, script=stub_low)
        bad_r = _check_r(holder, script=stub_bad)
        missing_r = _check_r(holder, script=holder / "nope.py")
    cases.append(("桩 R=50.00% 仍判 REFERENCE（数值不参与判定）", low_r["status"] == REFERENCE))
    cases.append(("输出不可解析判 FAIL（不是 REFERENCE）", bad_r["status"] == FAIL))
    cases.append(("measure_r 缺失判 SKIP（不是 REFERENCE）", missing_r["status"] == SKIP))

    only_ref = _verdict("unit", [_check("a", REFERENCE, "x")])
    cases.append(
        (
            "只有 REFERENCE 时仍 BLOCKED",
            only_ref["verdict"] == EXPECT_BLOCKED,
        )
    )

    full = {k: "x" for k in REQUIRED_ADJ}
    full["nine_cases_relation"] = "independent-set"

    r1 = evaluate_m2(full, "SUSPENDED", "SUSPENDED", "adjudication_status")
    cases.append(("六项齐全但 status=SUSPENDED → BLOCKED", r1["verdict"] == EXPECT_BLOCKED))

    r2 = evaluate_m2(full, "ACTIVE", "ACTIVE", "assert adjudication_status")
    cases.append(("六项齐全 + ACTIVE + 断言存在 → READY", r2["verdict"] == EXPECT_READY))

    cases.append(("--expect ACTIVE 遇 BLOCKED → exit 1", _exit_code(r1, "ACTIVE", True) == 1))
    cases.append(("--expect SUSPENDED 遇 BLOCKED → exit 0", _exit_code(r1, "SUSPENDED", True) == 0))
    cases.append(("--expect ACTIVE 遇 READY → exit 0", _exit_code(r2, "ACTIVE", True) == 0))

    rel_false = dict(full)
    rel_false["nine_cases_relation"] = "false"
    r3 = evaluate_m2(rel_false, "ACTIVE", "ACTIVE", "adjudication_status")
    cases.append(("nine_cases_relation=false → BLOCKED", r3["verdict"] == EXPECT_BLOCKED))

    missing = dict(full)
    missing["criterion"] = "<未登记>"
    r4 = evaluate_m2(missing, "ACTIVE", "ACTIVE", "adjudication_status")
    detail = " ".join(c["detail"] for c in r4["checks"])
    cases.append(
        ("缺 criterion → BLOCKED 且 detail 指出 criterion",
         r4["verdict"] == EXPECT_BLOCKED and "criterion" in detail)
    )

    no_assert = evaluate_m2(full, "ACTIVE", "ACTIVE", "print('no assertion')")
    cases.append(("eval_top1 缺断言 → BLOCKED", no_assert["verdict"] == EXPECT_BLOCKED))

    skip_result = {
        "gate": "x",
        "verdict": EXPECT_READY,
        "checks": [],
        "summary": {"pass": 5, "fail": 0, "skip": 1},
    }
    cases.append(("SKIP 在 --strict 下 → exit 1", _exit_code(skip_result, None, True) == 1))
    cases.append(("SKIP 在非 strict 下 → exit 0", _exit_code(skip_result, None, False) == 0))

    failed = 0
    for name, ok in cases:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
        failed += 0 if ok else 1
    total = len(cases)
    print(f"self-test: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


# ---------------------------------------------------------------- main


def main(argv: List[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="门禁机检（只读）")
    parser.add_argument("--gate", choices=("m2_accuracy", "m0"))
    parser.add_argument("--expect", choices=("ACTIVE", "SUSPENDED"))
    parser.add_argument("--contract", type=Path, default=None, help="测试用：替换 golden-baseline 路径")
    parser.add_argument("--root", type=Path, default=ROOT, help="测试用：仓库根")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--ci", action="store_true", help="本地数据缺失记 SKIP 且不参与退出码")
    parser.add_argument("--strict", dest="strict", action="store_true", default=True)
    parser.add_argument("--no-strict", dest="strict", action="store_false")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)

    if args.self_test:
        return _self_test()
    if not args.gate:
        parser.print_usage(sys.stderr)
        return 2
    if args.gate == "m2_accuracy" and not args.expect:
        print("--gate m2_accuracy 需要 --expect ACTIVE|SUSPENDED", file=sys.stderr)
        return 2

    root = args.root.resolve()
    if args.gate == "m2_accuracy":
        contract = args.contract or (root / "contracts" / "golden-baseline.yaml")
        try:
            data = load_adjudication(contract)
        except Exception as exc:  # noqa: BLE001
            print(f"无法解析契约 {contract}: {exc}", file=sys.stderr)
            return 2
        eval_path = root / "scripts" / "eval_top1.py"
        eval_source = eval_path.read_text(encoding="utf-8") if eval_path.is_file() else ""
        result = evaluate_m2(
            data["adjudication"],
            str(data["status"]),
            str(data["gate_status"]),
            eval_source,
        )
    else:
        result = evaluate_m0(root)

    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(render_text(result))

    strict = args.strict and not args.ci
    return _exit_code(result, args.expect, strict)


if __name__ == "__main__":
    sys.exit(main())
