#!/usr/bin/env python3
"""Top1 观测脚本：先过 adjudication_status 断言，再统计命中。

裁定状态来自 contracts/golden-baseline.yaml 的 D-106 要素登记；结论列非空
不等于完成裁定。未登记时输出 UNDER_SAMPLED，不给通过率结论。
型号与系列只从本地 xlsx 读取，不硬编码（R-03）。

用法：
  python3 scripts/eval_top1.py
  python3 scripts/eval_top1.py --json
  python3 scripts/eval_top1.py --self-test
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any, Dict, List, Tuple

from golden_common import (
    CONTRACT_PATH,
    UNREGISTERED,
    build_row_views,
    load_adjudication,
    load_golden,
    signature_fields,
)

def _sha256(path: Path) -> str:
    import hashlib

    return hashlib.sha256(path.read_bytes()).hexdigest()


UNDER_SAMPLED = "UNDER_SAMPLED"
NO_CRITERION = "NO_CRITERION"
ROOT = Path(__file__).resolve().parent.parent
EXPECTED_ROWS = 200
# 命中率门槛：用户 2026-12-03 拍板 ≥95%（190/200），对齐既有「正确率 ≥95%」口径。
# D-222：命中率门槛已移除。hit_rate 只作诊断观测，不参与任何放行判定。
# 不得重新引入门槛常量——引入即违反 D-222，且 check_gate_override 的 m2_property 会因此失去意义。


def evaluate(
    views: List[Dict[str, str]],
    model_to_series: Dict[str, str],
    equivalent_by_row: Dict[str, List[str]] | None = None,
) -> Dict[str, Any]:
    """返回裁定状态计数与仅含完成裁定行的观测命中数。"""
    status_counts: Dict[str, int] = {}
    excluded: List[str] = []
    included: List[Dict[str, str]] = []
    for view in views:
        status = view.get("adjudication_status", "UNREGISTERED") or "UNREGISTERED"
        status_counts[status] = status_counts.get(status, 0) + 1
        if status == "ADJUDICATED":
            included.append(view)
        else:
            excluded.append(view.get("row_id", view.get("excel_row", "")))

    hits: List[str] = []
    misses: List[str] = []
    equivalent_hits: List[str] = []
    for view in included:
        row_id = view.get("row_id", "")
        model = view.get("expected_top1", "")
        declared_series = view.get("series", "")
        candidates = [model] + list((equivalent_by_row or {}).get(row_id, []))
        matched = None
        for candidate in candidates:
            registered_series = model_to_series.get(candidate)
            if registered_series is None:
                continue
            if declared_series and registered_series != declared_series:
                continue
            matched = candidate
            break
        if matched is None:
            misses.append(row_id)
            continue
        if matched != model:
            equivalent_hits.append(row_id)
        hits.append(row_id)

    sample = len(included)
    failure_codes: List[str] = []
    if sample != len(views) or sample == 0:
        failure_codes.append(UNDER_SAMPLED)
    if any(view.get("criterion_ref", UNREGISTERED) == UNREGISTERED for view in views):
        failure_codes.append(NO_CRITERION)

    return {
        "rows_total": len(views),
        "sample_size": sample,
        "hit_count_observed": len(hits),
        "equivalent_hit_count": len(equivalent_hits),
        "miss_count": len(misses),
        "adjudication_status_counts": status_counts,
        "excluded_row_ids": excluded,
        "miss_row_ids": misses,
        "series_registry_size": len(model_to_series),
        "failure_codes": failure_codes,
        "verdict": "BLOCKED" if failure_codes else "OBSERVED",
    }


def render_text(report: Dict[str, Any]) -> str:
    """生成可读输出；样本未过裁定断言时不展示通过率。"""
    counts = report["adjudication_status_counts"]
    rendered = ", ".join(f"{key}={value}" for key, value in sorted(counts.items()))
    lines = [
        f"裁定状态计数: {rendered}",
        f"完成裁定样本: {report['sample_size']} / 总行数 {report['rows_total']}",
        f"完成裁定样本内观测命中: {report['hit_count_observed']}",
        f"型号系列登记表规模: {report['series_registry_size']}",
        f"契约状态: {report['contract_status']}",
    ]
    if report["failure_codes"]:
        lines.append(f"失败码: {', '.join(report['failure_codes'])}")
        lines.append("说明: 结论列非空不构成裁定；本指标不作为放行凭证。")
    else:
        lines.append("说明: 仅为裁定样本的观测统计，不构成放行凭证。")
    if report["miss_row_ids"]:
        lines.append(f"未命中行: {','.join(report['miss_row_ids'])}")
    if report["excluded_row_ids"]:
        lines.append(f"未裁定排除行: {','.join(report['excluded_row_ids'])}")
    lines.append(f"verdict: {report['verdict']}")
    return "\n".join(lines)


def self_test() -> int:
    """内存自测：覆盖未登记、缺字段、未命中、系列漂移四条路径。"""
    partial_fields = {
        "adjudicator_id": "user-self",
        "signed_at": "2026-12-03",
        "timestamp": "2026-12-03",
        "criterion_ref": UNREGISTERED,
        "post_value": UNREGISTERED,
        "rerun": UNREGISTERED,
        "nine_cases_relation": UNREGISTERED,
        "equivalent_set": UNREGISTERED,
    }
    full_fields = dict(
        partial_fields,
        criterion_ref="用户登记的判定函数与正确答案集合",
        post_value="确认",
        rerun="false",
    )
    raw_rows = [
        {
            "编号": "001",
            "conclusion": "确认",
            "expected_top1": "MODEL-A",
            "series_auto": "SERIES-1",
            "legality_auto": "✓合法",
        },
        {
            "编号": "002",
            "conclusion": "确认",
            "expected_top1": "MODEL-B",
            "series_auto": "SERIES-2",
            "legality_auto": "✓合法",
        },
    ]
    registry = {"MODEL-A": "SERIES-1", "MODEL-B": "SERIES-2"}
    checks: List[Tuple[str, bool]] = []

    unsigned = evaluate(build_row_views(raw_rows, partial_fields), registry)
    checks.append(
        (
            "未登记时样本为 0 且报失败码",
            unsigned["sample_size"] == 0
            and set(unsigned["failure_codes"]) == {UNDER_SAMPLED, NO_CRITERION},
        )
    )
    checks.append(
        (
            "结论非空不算完成裁定",
            unsigned["adjudication_status_counts"] == {"UNREGISTERED": 2},
        )
    )

    signed = evaluate(build_row_views(raw_rows, full_fields), registry)
    checks.append(
        (
            "登记齐全才计入样本",
            signed["sample_size"] == 2 and signed["hit_count_observed"] == 2,
        )
    )

    unknown_model = evaluate(
        build_row_views([raw_rows[0]], full_fields), {"MODEL-OTHER": "SERIES-1"}
    )
    checks.append(("型号未登记算未命中", unknown_model["miss_count"] == 1))

    wrong_series = evaluate(
        build_row_views([raw_rows[0]], full_fields), {"MODEL-A": "SERIES-OTHER"}
    )
    checks.append(("系列漂移算未命中", wrong_series["miss_count"] == 1))

    # 005：等价解并入命中集合；集合外仍算未命中。
    equivalent_hit = evaluate(
        build_row_views([raw_rows[0]], full_fields),
        {"MODEL-EQ": "SERIES-1"},
        {"001": ["MODEL-EQ"]},
    )
    checks.append(
        (
            "等价解命中计入 hit 且单独计数",
            equivalent_hit["hit_count_observed"] == 1
            and equivalent_hit["equivalent_hit_count"] == 1,
        )
    )

    outside = evaluate(
        build_row_views([raw_rows[0]], full_fields),
        {"MODEL-A": "SERIES-1"},
        {"001": ["MODEL-OUT"]},
    )
    checks.append(("等价集合外不命中且不影响原值命中", outside["hit_count_observed"] == 1))

    no_signature = dict(full_fields, adjudicator_id="")
    zero = evaluate(build_row_views(raw_rows, no_signature), registry)
    checks.append(("确认人缺失时样本为 0", zero["sample_size"] == 0))

    # D-217 裁定完成层：集合归属 + 缺预测不算完成。
    unit_form = {
        "001": {"model": "MODEL-A", "equivalent_allowed": ["MODEL-EQ"]},
        "002": {"model": "MODEL-B", "equivalent_allowed": []},
    }
    lite = evaluate_predictions(unit_form, {"001": "MODEL-EQ", "002": "MODEL-B"})
    checks.append(
        (
            "预测落在等价集合内算命中",
            lite["hit_count"] == 2 and lite["miss_count"] == 0,
        )
    )
    lite_miss = evaluate_predictions(unit_form, {"001": "MODEL-X", "002": "MODEL-B"})
    checks.append(
        (
            "集合外算未命中且给出 reason",
            lite_miss["miss_count"] == 1 and lite_miss["hit_plus_miss"] == 2,
        )
    )
    lite_gap = evaluate_predictions(unit_form, {"001": "MODEL-A"})
    checks.append(
        (
            "缺预测不算裁定完成（199/200 之类）",
            lite_gap["adjudication_complete"] is False and lite_gap["missing_prediction"] == 1,
        )
    )

    # D-222：命中率不再开门，报告必须不含任何门禁字段；手抄件（缺来源列）仍必须被拒。
    full_form = {
        f"{i:03d}": {"model": f"M{i}", "equivalent_allowed": []} for i in range(1, EXPECTED_ROWS + 1)
    }
    all_wrong = evaluate_predictions(
        full_form, {rid: "NOPE" for rid in full_form}, None, {"build_id": "b1"}
    )
    checks.append(
        (
            "200 行全错：complete=True 但报告不含 gate_open（D-222）",
            all_wrong["adjudication_complete"] is True
            and "gate_open" not in all_wrong
            and all_wrong["gate"] == "none"
            and all_wrong["hit_rate_diagnostic"] == 0.0,
        )
    )
    mostly_right = dict({rid: f"M{int(rid)}" for rid in full_form})
    mostly_right["200"] = "NOPE"
    borderline = evaluate_predictions(full_form, mostly_right, None, {"build_id": "b1"})
    checks.append(
        (
            "199/200 只改诊断值，不影响任何判定（hit_rate_diagnostic=0.995 且无 gate_open）",
            borderline["hit_rate_diagnostic"] == 0.995
            and "gate_open" not in borderline
            and "meets_threshold" not in borderline
            and borderline["difference_count"] == 1,
        )
    )
    import tempfile

    with tempfile.TemporaryDirectory() as temp_dir:
        bare = Path(temp_dir) / "bare.csv"
        bare.write_text("row_id,model\n001,M1\n", encoding="utf-8")
        try:
            load_predictions(bare)
            rejected = False
        except ValueError:
            rejected = True
    checks.append(("缺来源列的预测文件被拒", rejected))

    failures = [name for name, ok in checks if not ok]
    print(f"self-test: {len(checks) - len(failures)}/{len(checks)} passed")
    for name in failures:
        print(f"  FAIL: {name}")
    return 0 if not failures else 1


PROVENANCE_COLUMNS = ("build_id", "run_at", "weights_version")


def load_predictions(path: Path) -> Tuple[Dict[str, str], Dict[str, str]]:
    """读引擎预测 CSV，并校验来源痕迹。

    必需的列：row_id, model, build_id, run_at, weights_version。
    理由（T12 第 3 轮 M2）：只比「有没有预测」时，把裁定表答案手抄一份就能全绿。
    来源列不能证明引擎真的跑过，但能把「无 build、无时间戳、无权重版本」的手抄件挡在门外，
    并让每次观测可追溯到具体构建。所有行必须来自同一个 build_id。
    """
    import csv

    with path.open(encoding="utf-8-sig", newline="") as handle:
        reader = csv.DictReader(handle)
        fields = reader.fieldnames or []
        required = ("row_id", "model") + PROVENANCE_COLUMNS
        missing = [name for name in required if name not in fields]
        if missing:
            need_text = " / ".join(required)
            raise ValueError(f"预测文件缺列：{', '.join(missing)}（需要 {need_text}）")
        out: Dict[str, str] = {}
        meta: Dict[str, str] = {}
        for row in reader:
            row_id = (row.get("row_id") or "").strip()
            if not row_id:
                continue
            if row_id in out:
                raise ValueError(f"预测文件 row_id 重复：{row_id}")
            for name in PROVENANCE_COLUMNS:
                value = (row.get(name) or "").strip()
                if not value:
                    raise ValueError(f"预测文件 {row_id} 行缺 {name}，不接受无来源的预测")
                if name in meta and meta[name] != value:
                    raise ValueError(f"预测文件 {name} 不一致：{meta[name]} vs {value}")
                meta[name] = value
            out[row_id] = (row.get("model") or "").strip()
    return out, meta


def hit_plus_miss_ok(rows_total: int, hits: List[str], misses: List[Dict[str, str]]) -> bool:
    return len(hits) + len(misses) == rows_total


def evaluate_predictions(
    form: Dict[str, Dict[str, Any]],
    predictions: Dict[str, str],
    miss_queue: Path | None = None,
    provenance: Dict[str, str] | None = None,
) -> Dict[str, Any]:
    """裁定完成层：以引擎预测为输入，做集合归属比对。

    与 evaluate() 的区别：evaluate() 比的是「xlsx 两张表的系列是否自洽」，
    本函数比的是「引擎预测型号是否落在该行允许集合内」，才对应 D-217。
    """
    hits: List[str] = []
    misses: List[Dict[str, str]] = []
    for row_id in sorted(form):
        entry = form[row_id]
        allowed = [entry["model"]] + list(entry.get("equivalent_allowed", []))
        predicted = predictions.get(row_id, "")
        if not predicted:
            misses.append({"row_id": row_id, "predicted": "", "reason": "MISSING_PREDICTION"})
            continue
        if predicted in allowed:
            hits.append(row_id)
        else:
            misses.append({"row_id": row_id, "predicted": predicted, "reason": "NOT_IN_ALLOWED_SET"})
    if miss_queue is not None and misses:
        import csv as _csv

        miss_queue.parent.mkdir(parents=True, exist_ok=True)
        with miss_queue.open("w", encoding="utf-8", newline="") as handle:
            writer = _csv.DictWriter(handle, fieldnames=["row_id", "predicted", "reason"])
            writer.writeheader()
            writer.writerows(misses)
    rows_total = len(form)
    missing_pred = sum(1 for m in misses if m["reason"] == "MISSING_PREDICTION")
    # 「比对完成」只说明每行都有引擎预测且都比过，不说明答对（T12 M2）。
    complete = rows_total == EXPECTED_ROWS and hit_plus_miss_ok(rows_total, hits, misses) and missing_pred == 0
    hit_rate = (len(hits) / rows_total) if rows_total else 0.0
    verdict = "OBSERVED" if rows_total == EXPECTED_ROWS else UNDER_SAMPLED
    return {
        "verdict": verdict,
        "rows_total": rows_total,
        "hit_count": len(hits),
        "miss_count": len(misses),
        "hit_plus_miss": len(hits) + len(misses),
        "miss_queue": str(miss_queue) if miss_queue else "",
        "missing_prediction": missing_pred,
        "adjudication_complete": complete,
        # 诊断观测值：可读、可比较、可画趋势，但不得据此开门（D-222）。
        "hit_rate_diagnostic": round(hit_rate, 4),
        "difference_count": len(misses),
        "gate": "none",
        "gate_removed_by": "D-222",
        "provenance": provenance or {},
    }


def main(argv: List[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--form",
        type=Path,
        default=None,
        help="裁定填空表 CSV；给出时把等价解并入命中集合",
    )
    parser.add_argument(
        "--criterion",
        type=str,
        default="",
        help="判据标识；给出时覆盖逐行 criterion_ref（不改变合同状态）",
    )
    parser.add_argument(
        "--predictions",
        type=Path,
        default=None,
        help="引擎预测 CSV（row_id,model）；给出时执行 D-217 集合归属比对（裁定完成层）",
    )
    parser.add_argument(
        "--miss-queue",
        type=Path,
        default=None,
        help="未命中清单输出路径；不给则不落盘",
    )
    parser.add_argument("--json", action="store_true", help="输出 JSON 而非文本")
    parser.add_argument("--self-test", action="store_true", help="只跑内存自测并退出")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if args.predictions is not None:
        if args.form is None:
            print("ERROR: --predictions 必须与 --form 同时给出", file=sys.stderr)
            return 3
        try:
            from golden_common import load_form

            form = load_form(args.form)
            predictions, provenance = load_predictions(args.predictions)
            report = evaluate_predictions(
                form,
                predictions,
                args.miss_queue or (ROOT / ".local" / "miss-queue.csv"),
                provenance,
            )
            report["predictions_sha256"] = _sha256(args.predictions)
        except (OSError, ValueError, KeyError) as exc:
            print(f"ERROR: {exc}", file=sys.stderr)
            return 3
        if args.json:
            print(json.dumps(report, ensure_ascii=False, indent=2))
        else:
            print(f"漂移诊断：rows_total={report['rows_total']} hit={report['hit_count']} "
                  f"miss={report['miss_count']} hit_rate_diagnostic={report['hit_rate_diagnostic']:.4f} "
                  f"verdict={report['verdict']}")
            print(f"adjudication_complete: {str(report['adjudication_complete']).lower()}"
                  "（只表每行都比过，不等于答对）")
            print(f"difference_count: {report['difference_count']}"
                  f"（差异清单：{report['miss_queue'] or '<未落盘>'}）")
            print(f"gate: {report['gate']}（命中率门槛已由 {report['gate_removed_by']} 移除）")
            print(f"provenance: {json.dumps(report['provenance'], ensure_ascii=False)}")
            print(f"predictions_sha256: {report['predictions_sha256']}")
            print("说明：本脚本只产出版本漂移诊断，不构成放行判定；放行由 D-223 四项性质检查承担。")
        return 0
    try:
        contract = load_adjudication(CONTRACT_PATH)
        fields = signature_fields(contract["adjudication"])
        rows, model_to_series, _ = load_golden()
        views = build_row_views(rows, fields)
        equivalent_by_row: Dict[str, List[str]] = {}
        if args.form is not None:
            from golden_common import load_form

            form = load_form(args.form)
            equivalent_by_row = {
                row_id: entry["equivalent_allowed"] for row_id, entry in form.items()
            }
        if args.criterion:
            for view in views:
                view["criterion_ref"] = args.criterion
        report = evaluate(views, model_to_series, equivalent_by_row)
        report["contract_status"] = contract["status"]
        report["gate_status"] = contract["gate_status"]
        report["gate_note"] = "SUSPENDED；本报告不产生放行结论"
    except (OSError, ValueError, KeyError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 3
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(render_text(report))
    return 0 if report["verdict"] != "BLOCKED" else 1


if __name__ == "__main__":
    raise SystemExit(main())
