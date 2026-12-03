#!/usr/bin/env python3
"""核验 golden 案例的裁定登记状态（D-106 / D-E1 / D.5 第 6 行）。

治理口径：用户本轮只登记「确认人 + 时间戳」两项；判据 / 确认后值 /
是否重跑 / 案例交叉 / 等价解集合仍未登记。**结论列非空不构成裁定。**

脚本输出：
  - 逐行 adjudicator_id / criterion_ref / post_value / rerun / 裁定状态；
  - 明确失败码 NO_CRITERION / MISSING_FIELDS / UNDER_SAMPLED /
    NO_CASE_MAPPING / HASH_MISMATCH；
  - --cross-check N 只接受调用方显式传入的案例清单（来源路径 + 文件哈希 +
    golden 行号→案例映射依据），脚本不自行挑选案例、不自行建立映射，
    也不输出任何形式的通过计数。

verdict 只有在全部失败码清空时才变为 READY_FOR_REVIEW（机检就绪）；
READY_FOR_REVIEW 不等于放行——放行仍须 1.8 第三方审查留痕 + 1.3 落档 +
标取代关系。当前契约登记状态下 verdict 为 BLOCKED。

R-03：无厂商字样 / 域名 / 具体型号字面；型号只来自本地 xlsx。
用法：
  python3 scripts/check_golden_adjudication.py --require adjudicator_id \
      --require criterion_ref --cross-check 9
  python3 scripts/check_golden_adjudication.py --json \
      --case-manifest /path/to/explicit-manifest.json
  python3 scripts/check_golden_adjudication.py --self-test
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import tempfile
from pathlib import Path
from typing import Any, Dict, List, Tuple

from golden_common import (
    load_form,
    CONTRACT_PATH,
    UNREGISTERED,
    build_row_views,
    config,
    is_missing,
    load_adjudication,
    load_golden,
    signature_fields,
)

REQUIRE_CHOICES = (
    "adjudicator_id",
    "criterion_ref",
    "post_value",
    "rerun",
    "adjudication_status",
)
DEFAULT_REQUIRES = ("adjudicator_id", "criterion_ref", "post_value", "rerun")
EXPECTED_ROWS = 200
NO_CRITERION = "NO_CRITERION"
MISSING_FIELDS = "MISSING_FIELDS"
UNDER_SAMPLED = "UNDER_SAMPLED"
NO_CASE_MAPPING = "NO_CASE_MAPPING"
HASH_MISMATCH = "HASH_MISMATCH"
ROW_MISMATCH = "ROW_MISMATCH"


def _sha256_file(path: Path) -> str:
    """计算显式声明的案例文件哈希，逐块读取避免大文件占用内存。"""
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def evaluate_rows(
    views: List[Dict[str, str]], requires: Tuple[str, ...], expected_rows: int
) -> Dict[str, Any]:
    """逐行输出裁定要素，返回登记计数；绝不以结论列非空冒充裁定。"""
    effective = tuple(dict.fromkeys(DEFAULT_REQUIRES + tuple(requires)))
    registered: Dict[str, int] = {field: 0 for field in effective}
    status_counts: Dict[str, int] = {}
    for view in views:
        for field in effective:
            if not is_missing(view.get(field, "")):
                registered[field] += 1
        status = view.get("adjudication_status", "UNREGISTERED") or "UNREGISTERED"
        status_counts[status] = status_counts.get(status, 0) + 1

    total = len(views)
    adjudicated = status_counts.get("ADJUDICATED", 0)
    conclusion_nonempty = sum(
        1 for view in views if not is_missing(view.get("conclusion", ""))
    )
    failure_codes: List[str] = []
    if total != expected_rows or adjudicated != expected_rows:
        failure_codes.append(UNDER_SAMPLED)
    if any(is_missing(view.get("criterion_ref", "")) for view in views):
        failure_codes.append(NO_CRITERION)
    if any(
        is_missing(view.get(field, ""))
        for view in views
        for field in ("adjudicator_id", "post_value", "rerun")
    ):
        failure_codes.append(MISSING_FIELDS)
    failure_codes = list(dict.fromkeys(failure_codes))

    return {
        "rows_total": total,
        "expected_rows": expected_rows,
        "conclusion_nonempty_rows": conclusion_nonempty,
        "adjudicated_rows": adjudicated,
        "adjudication_status_counts": status_counts,
        "registered_per_field": registered,
        "failure_codes": failure_codes,
        "rows": [
            {
                "row_id": view.get("row_id", ""),
                "excel_row": view.get("excel_row", ""),
                "adjudicator_id": view.get("adjudicator_id", ""),
                "criterion_ref": view.get("criterion_ref", ""),
                "post_value": view.get("post_value", ""),
                "rerun": view.get("rerun", ""),
                "adjudication_status": view.get("adjudication_status", "UNREGISTERED"),
            }
            for view in views
        ],
    }



def evaluate_form(
    form: Dict[str, Dict[str, Any]],
    golden_by_id: Dict[str, Dict[str, str]],
    criterion_ref: str,
) -> Dict[str, Any]:
    """按填空表逐行判定；空等价列表 = 只认原值，不是「全放行」。"""
    failure_codes: List[str] = []
    if not criterion_ref or is_missing(criterion_ref):
        failure_codes.append(NO_CRITERION)

    rows: List[Dict[str, Any]] = []
    adjudicated = 0
    empty_equivalent = 0
    for row_id in sorted(form):
        entry = form[row_id]
        golden = golden_by_id.get(row_id)
        model = entry.get("model", "")
        if golden is None or golden.get("expected_top1", "") != model:
            failure_codes.append(ROW_MISMATCH)
            status = "ROW_MISMATCH"
        elif not entry.get("existing_conclusion"):
            status = "UNREGISTERED"
        else:
            status = "ADJUDICATED"
        if status == "ADJUDICATED":
            adjudicated += 1
        if not entry.get("equivalent_allowed"):
            empty_equivalent += 1
        rows.append(
            {
                "row_id": row_id,
                "model": model,
                "confirmed_value": entry.get("existing_conclusion", ""),
                "equivalent_count": len(entry.get("equivalent_allowed", [])),
                "adjudication_status": status,
            }
        )

    if len(form) != EXPECTED_ROWS or adjudicated != EXPECTED_ROWS:
        failure_codes.append(UNDER_SAMPLED)

    failure_codes = list(dict.fromkeys(failure_codes))
    return {
        "form_mode": True,
        "rows_total": len(form),
        "expected_rows": EXPECTED_ROWS,
        "adjudicated_rows": adjudicated,
        "rows_with_empty_equivalent": empty_equivalent,
        "conclusion_nonempty_rows": adjudicated,
        "adjudication_status_counts": {
            "ADJUDICATED": adjudicated,
            "UNREGISTERED": len(form) - adjudicated,
        },
        "registered_per_field": {},
        "failure_codes": failure_codes,
        "rows": rows,
    }

def evaluate_cross_check(
    expected_cases: int,
    manifest_path: Path | None,
    golden_by_id: Dict[str, Dict[str, str]],
    fields: Dict[str, str] | None = None,
) -> Dict[str, Any]:
    """只接受显式案例清单；缺失来源 / 哈希 / 映射依据即 NO_CASE_MAPPING。"""
    path = manifest_path
    if path is None:
        configured = config("SPEC_CASE_MANIFEST", "")
        path = Path(configured) if configured else None
    if path is None or not path.is_file():
        return {
            "status": "UNREGISTERED",
            "manifest": str(path) if path else "",
            "cases": [],
            "failure_codes": [NO_CASE_MAPPING],
            "message": f"{expected_cases} 案例交叉=未登记/待人工（缺显式来源清单）",
        }

    try:
        payload = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return {
            "status": "UNREGISTERED",
            "manifest": str(path),
            "cases": [],
            "failure_codes": [NO_CASE_MAPPING],
            "message": f"{expected_cases} 案例交叉=未登记/待人工（清单不可解析）",
        }

    raw_cases = payload.get("cases") if isinstance(payload, dict) else None
    if not isinstance(raw_cases, list) or len(raw_cases) != expected_cases:
        return {
            "status": "UNREGISTERED",
            "manifest": str(path),
            "cases": [],
            "failure_codes": [NO_CASE_MAPPING],
            "message": f"{expected_cases} 案例交叉=未登记/待人工（清单条目数不符）",
        }

    cases: List[Dict[str, Any]] = []
    failure_codes: List[str] = []
    required_keys = (
        "case_id",
        "source_path",
        "sha256",
        "golden_row_ids",
        "mapping_basis",
        "expected_top1_in_case",
    )
    for entry in raw_cases:
        if not isinstance(entry, dict) or any(
            is_missing(entry.get(key, "")) for key in required_keys
        ):
            failure_codes.append(NO_CASE_MAPPING)
            continue
        source = Path(str(entry["source_path"]))
        if not source.is_file():
            failure_codes.append(NO_CASE_MAPPING)
            continue
        actual_hash = _sha256_file(source)
        declared_hash = str(entry["sha256"]).strip()
        if actual_hash != declared_hash:
            failure_codes.append(HASH_MISMATCH)
            continue
        row_ids = [str(item).strip() for item in entry["golden_row_ids"]]
        top1_values = {
            golden_by_id[row_id]["expected_top1"]
            for row_id in row_ids
            if row_id in golden_by_id
        }
        if len(top1_values) != len(row_ids):
            failure_codes.append(NO_CASE_MAPPING)
            continue
        declared_top1 = str(entry["expected_top1_in_case"]).strip()
        cases.append(
            {
                "case_id": str(entry["case_id"]),
                "source_path": str(source),
                "sha256": actual_hash,
                "golden_row_ids": row_ids,
                "mapping_basis": str(entry["mapping_basis"]),
                "top1_observed_match": declared_top1 in top1_values,
            }
        )

    # 只有判据（判定函数 / 等价解集合）未登记时才报 NO_CRITERION；
    # 判据已登记且来源齐全时不再追加该失败码（READY_FOR_REVIEW 可达）。
    criterion_missing = fields is None or (
        is_missing(fields.get("criterion_ref", ""))
        or is_missing(fields.get("equivalent_set", ""))
    )
    if criterion_missing and NO_CRITERION not in failure_codes:
        failure_codes.append(NO_CRITERION)
    failure_codes = list(dict.fromkeys(failure_codes))
    return {
        "status": "UNREGISTERED",
        "manifest": str(path),
        "declaration": str(payload.get("declaration", "")),
        "cases": cases,
        "failure_codes": failure_codes,
        "message": f"{expected_cases} 案例交叉=未登记/待人工（判据与映射由调用方登记，待人工确认）",
    }


def build_report(
    requires: Tuple[str, ...],
    cross_check_cases: int,
    manifest_path: Path | None = None,
    form_path: Path | None = None,
    criterion: str = "",
    cross_mode: str = "",
) -> Dict[str, Any]:
    """组装完整核验报告（文本与 JSON 共用同一份数据）。"""
    contract = load_adjudication(CONTRACT_PATH)
    fields = signature_fields(contract["adjudication"])
    rows, _, _ = load_golden()
    views = build_row_views(rows, fields)
    if form_path is not None:
        row_result = evaluate_form(
            load_form(form_path),
            {view["row_id"]: view for view in views},
            criterion,
        )
    else:
        row_result = evaluate_rows(views, requires, EXPECTED_ROWS)
    relation = str(fields.get("nine_cases_relation", "")).strip().lower()
    # D-218：合同登记 nine_cases_relation=independent 时，NO_CASE_MAPPING 只表示
    # 「未做交叉」，不再是阻断项；显式 --cross-check independent 同义。
    declared_independent = cross_mode == "independent" or relation == "independent"
    if declared_independent:
        cross = {
            "status": "RESOLVED",
            "manifest": "",
            "cases": [],
            "failure_codes": [],
            "message": (
                "9 案例与 200 条按 D-218 解析为两套独立（独立验证整网自洽，不参与单点 Top1）"
                + ("；来源=命令行 --cross-check" if cross_mode == "independent" else "；来源=合同 nine_cases_relation")
            ),
        }
    else:
        cross = evaluate_cross_check(
            cross_check_cases,
            manifest_path,
            {view["row_id"]: view for view in views},
            fields,
        )
    failure_codes = list(
        dict.fromkeys(row_result["failure_codes"] + cross["failure_codes"])
    )
    # READY_FOR_REVIEW 只表示机检就绪；放行仍须 1.8 第三方审查留痕 +
    # 1.3 落档 + 标取代关系，脚本不产生放行结论。
    verdict = "BLOCKED" if failure_codes else "READY_FOR_REVIEW"
    return {
        "verdict": verdict,
        "form_mode": bool(row_result.get("form_mode")),
        "failure_codes": failure_codes,
        "contract_status": contract["status"],
        "gate_status": contract["gate_status"],
        "adjudication": {
            "adjudicator_id": fields["adjudicator_id"],
            "timestamp": fields["timestamp"],
            "criterion_ref": fields["criterion_ref"],
            "post_value": fields["post_value"],
            "rerun": fields["rerun"],
            "nine_cases_relation": fields["nine_cases_relation"],
            "equivalent_set": fields["equivalent_set"],
            "source": "contracts/golden-baseline.yaml::adjudication",
        },
        "rows": row_result,
        "cross_check": cross,
        "gate_note": (
            "SUSPENDED；READY_FOR_REVIEW 仅表机检就绪，不等于放行；"
            "放行仍须 1.8 第三方审查留痕 + 1.3 落档 + 标取代关系"
        ),
    }


def render_text(report: Dict[str, Any]) -> str:
    """生成逐行可读输出；不输出任何通过计数。"""
    adj = report["adjudication"]
    rows = report["rows"]
    cross = report["cross_check"]
    lines = [
        "裁定登记检查（结论列非空不等于完成裁定）",
        f"契约状态: {report['contract_status']} / gate={report['gate_status']}",
        f"登记来源: {adj['source']}",
        "逐行裁定字段: 行号 | adjudicator_id | criterion_ref | post_value | rerun | 状态"
        if not report.get("form_mode")
        else "逐行裁定字段: 行号 | 型号 | 确认值 | 等价数 | 状态",
    ]
    for row in rows["rows"]:
        if report.get("form_mode"):
            lines.append(
                " | ".join(
                    (
                        row["row_id"],
                        row["model"],
                        row["confirmed_value"] or UNREGISTERED,
                        str(row["equivalent_count"]),
                        row["adjudication_status"],
                    )
                )
            )
        else:
            lines.append(
                " | ".join(
                    (
                        row["row_id"],
                        row["adjudicator_id"] or UNREGISTERED,
                        row["criterion_ref"] or UNREGISTERED,
                        row["post_value"] or UNREGISTERED,
                        row["rerun"] or UNREGISTERED,
                        row["adjudication_status"],
                    )
                )
            )
    lines.extend(
        [
            f"结论列非空行数（仅观测，不构成裁定）: {rows['conclusion_nonempty_rows']}",
            f"完成裁定样本: {rows['adjudicated_rows']} / 期望 {rows['expected_rows']}"
            + (
                f"；等价列为空的行数: {rows['rows_with_empty_equivalent']}"
                if report.get("form_mode")
                else ""
            ),
            f"裁定状态计数: {json.dumps(rows['adjudication_status_counts'], ensure_ascii=False)}",
            f"交叉来源: {cross['manifest'] or '未提供显式案例清单'}",
            cross["message"],
        ]
    )
    for case in cross["cases"]:
        lines.append(
            f"  案例 {case['case_id']} | 来源={case['source_path']} | "
            f"sha256={case['sha256']} | 映射依据={case['mapping_basis']} | "
            f"逐条比对={case['top1_observed_match']}"
        )
    # 机读字段：READY_FOR_REVIEW 只代表「表填全 + 格式对」，不代表裁定完成（D-217 两层）。
    lines.append("adjudication_complete: false（本层只检表，未接入引擎预测；裁定完成层见 eval_top1 --predictions）")
    if report.get("form_mode") and rows["rows_with_empty_equivalent"] == rows["rows_total"]:
        lines.append("提醒: 等价列全空 → 仅认原值；若你并未逐行确认，请勿把本结果视为已裁定。")
    lines.append(f"失败码: {', '.join(report['failure_codes'])}")
    lines.append(f"verdict: {report['verdict']}")
    lines.append(report["gate_note"])
    return "\n".join(lines)


def self_test() -> int:
    """内存自测：覆盖未登记、字段缺失、样本不足、缺案例映射四类失败路径。"""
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
    raw_rows = [
        {
            "编号": "001",
            "conclusion": "确认",
            "expected_top1": "MODEL-A",
            "legality_auto": "✓合法",
        },
        {
            "编号": "002",
            "conclusion": "确认",
            "expected_top1": "MODEL-B",
            "legality_auto": "✓合法",
        },
    ]
    views = build_row_views(raw_rows, partial_fields)
    checks: List[Tuple[str, bool]] = []

    partial = evaluate_rows(views, (), EXPECTED_ROWS)
    checks.append(
        (
            "结论非空不算裁定",
            partial["conclusion_nonempty_rows"] == 2 and partial["adjudicated_rows"] == 0,
        )
    )
    checks.append(
        (
            "缺字段输出失败码",
            set(partial["failure_codes"])
            == {NO_CRITERION, MISSING_FIELDS, UNDER_SAMPLED},
        )
    )
    checks.append(
        (
            "逐行字段可见",
            all(
                key in partial["rows"][0]
                for key in (
                    "adjudicator_id",
                    "criterion_ref",
                    "post_value",
                    "rerun",
                    "adjudication_status",
                )
            ),
        )
    )

    no_manifest = evaluate_cross_check(9, None, {})
    checks.append(
        (
            "缺显式案例清单报 NO_CASE_MAPPING",
            no_manifest["failure_codes"] == [NO_CASE_MAPPING],
        )
    )

    full_fields = dict(
        partial_fields,
        criterion_ref="用户登记的判定函数与正确答案集合",
        post_value="确认",
        rerun="false",
        equivalent_set="用户登记的等价解集合",
    )
    signed_views = build_row_views(raw_rows, full_fields)
    signed = evaluate_rows(signed_views, (), 2)
    checks.append(
        (
            "登记齐全时状态为 ADJUDICATED",
            signed["adjudicated_rows"] == 2 and signed["failure_codes"] == [],
        )
    )
    checks.append(
        (
            "登记齐全也输出 UNDER_SAMPLED（样本不等于200）",
            UNDER_SAMPLED in evaluate_rows(signed_views, (), EXPECTED_ROWS)["failure_codes"],
        )
    )

    # P1-2 反例：判据登记状态决定 NO_CRITERION 是否追加，而非无条件追加。
    with tempfile.TemporaryDirectory() as temp_dir:
        source = Path(temp_dir) / "case-source.txt"
        source.write_text("neutral synthetic case material\n", encoding="utf-8")
        manifest = Path(temp_dir) / "manifest.json"
        manifest.write_text(
            json.dumps(
                {
                    "declaration": "unit-test",
                    "cases": [
                        {
                            "case_id": "C1",
                            "source_path": str(source),
                            "sha256": _sha256_file(source),
                            "golden_row_ids": ["001"],
                            "mapping_basis": "unit-test mapping basis",
                            "expected_top1_in_case": "MODEL-A",
                        }
                    ],
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        golden_by_id = {"001": {"expected_top1": "MODEL-A"}}
        registered_cross = evaluate_cross_check(1, manifest, golden_by_id, full_fields)
        unregistered_cross = evaluate_cross_check(
            1, manifest, golden_by_id, partial_fields
        )
    checks.append(
        (
            "判据已登记时不追加 NO_CRITERION",
            registered_cross["failure_codes"] == [],
        )
    )
    # D-218：合同登记 independent 时，NO_CASE_MAPPING 不再是阻断项。
    original_load_adjudication2 = globals()["load_adjudication"]
    original_load_golden2 = globals()["load_golden"]
    try:
        globals()["load_adjudication"] = lambda *_a, **_k: {
            "adjudication": {
                "adjudicator": "user-self@2026-12-03",
                "timestamp": "2026-12-03",
                "criterion": "equivalent-set-v1",
                "rerun": "false",
                "nine_cases_relation": "independent",
                "confirmed_value": "确认",
                "equivalent_set": "per-row",
            },
            "status": "SUSPENDED",
            "gate_status": "SUSPENDED",
        }
        globals()["load_golden"] = lambda *_a, **_k: (
            [
                {
                    "编号": f"{index:03d}",
                    "conclusion": "确认",
                    "expected_top1": "MODEL-A",
                    "series_auto": "SERIES-1",
                    "legality_auto": "✓合法",
                }
                for index in range(1, EXPECTED_ROWS + 1)
            ],
            {},
            [],
        )
        independent_report = build_report((), 9, None)
    finally:
        globals()["load_adjudication"] = original_load_adjudication2
        globals()["load_golden"] = original_load_golden2
    checks.append(
        (
            "合同 nine_cases_relation=independent → 不追加 NO_CASE_MAPPING",
            independent_report["failure_codes"] == [],
        )
    )

    checks.append(
        (
            "判据未登记时追加 NO_CRITERION",
            NO_CRITERION in unregistered_cross["failure_codes"],
        )
    )

    # P1-1 反例：七要素全登记且零失败码时 verdict 必须可达 READY_FOR_REVIEW。
    original_load_adjudication = globals()["load_adjudication"]
    original_load_golden = globals()["load_golden"]
    original_evaluate_cross_check = globals()["evaluate_cross_check"]
    try:
        globals()["load_adjudication"] = lambda *_args, **_kwargs: {
            "adjudication": {
                "adjudicator": "user-self@2026-12-03",
                "timestamp": "2026-12-03",
                "criterion": "用户登记的判定函数与正确答案集合",
                "rerun": "false",
                "nine_cases_relation": "用户登记的映射依据",
                "confirmed_value": "确认",
                "equivalent_set": "用户登记的等价解集合",
            },
            "status": "SUSPENDED",
            "gate_status": "SUSPENDED",
        }
        globals()["load_golden"] = lambda *_args, **_kwargs: (
            [
                {
                    "编号": f"{index:03d}",
                    "conclusion": "确认",
                    "expected_top1": "MODEL-A",
                    "series_auto": "SERIES-1",
                    "legality_auto": "✓合法",
                }
                for index in range(1, EXPECTED_ROWS + 1)
            ],
            {},
            [],
        )
        globals()["evaluate_cross_check"] = lambda *_args, **_kwargs: {
            "status": "UNREGISTERED",
            "manifest": "unit-test",
            "cases": [],
            "failure_codes": [],
            "message": "unit-test",
        }
        ready = build_report((), 9, None)
    finally:
        globals()["load_adjudication"] = original_load_adjudication
        globals()["load_golden"] = original_load_golden
        globals()["evaluate_cross_check"] = original_evaluate_cross_check
    checks.append(
        (
            "零失败码时 verdict=READY_FOR_REVIEW",
            ready["verdict"] == "READY_FOR_REVIEW" and ready["failure_codes"] == [],
        )
    )

    # 005 新增：填空表路径的四条判据（全部内存构造，不读真实文件）。
    form_rows = {
        f"{index:03d}": {
            "model": "MODEL-A",
            "series": "SERIES-1",
            "existing_conclusion": "确认",
            "equivalent_allowed": [],
            "note": "",
        }
        for index in range(1, EXPECTED_ROWS + 1)
    }
    golden_by_id = {row_id: {"expected_top1": "MODEL-A"} for row_id in form_rows}

    ready_form = evaluate_form(form_rows, golden_by_id, "equivalent-set-v1")
    checks.append(
        (
            "填空表 200 行 + 判据 → 零失败码（空等价=只认原值）",
            ready_form["failure_codes"] == [] and ready_form["adjudicated_rows"] == EXPECTED_ROWS,
        )
    )

    under = dict(list(form_rows.items())[:199])
    checks.append(
        (
            "199 行 → UNDER_SAMPLED",
            UNDER_SAMPLED in evaluate_form(under, golden_by_id, "equivalent-set-v1")["failure_codes"],
        )
    )

    mismatch_rows = {key: dict(value) for key, value in form_rows.items()}
    mismatch_rows["001"]["model"] = "MODEL-X"
    checks.append(
        (
            "表格型号与源数据不一致 → ROW_MISMATCH",
            ROW_MISMATCH in evaluate_form(mismatch_rows, golden_by_id, "equivalent-set-v1")["failure_codes"],
        )
    )

    no_criterion = evaluate_form(form_rows, golden_by_id, "")
    checks.append(
        (
            "未给判据 → NO_CRITERION",
            NO_CRITERION in no_criterion["failure_codes"],
        )
    )

    equivalent_rows = {key: dict(value) for key, value in form_rows.items()}
    equivalent_rows["001"]["equivalent_allowed"] = ["MODEL-B", "MODEL-C"]
    equivalent_result = evaluate_form(equivalent_rows, golden_by_id, "equivalent-set-v1")
    checks.append(
        (
            "等价列表计数正确且不改变裁定数",
            equivalent_result["rows"][0]["equivalent_count"] == 2
            and equivalent_result["rows_with_empty_equivalent"] == EXPECTED_ROWS - 1,
        )
    )

    report = {
        "contract_status": "SUSPENDED",
        "gate_status": "SUSPENDED",
        "adjudication": {
            "source": "unit-test",
            "adjudicator_id": "user-self",
            "timestamp": "2026-12-03",
            "criterion_ref": UNREGISTERED,
            "post_value": UNREGISTERED,
            "rerun": UNREGISTERED,
            "nine_cases_relation": UNREGISTERED,
            "equivalent_set": UNREGISTERED,
        },
        "rows": partial,
        "cross_check": no_manifest,
        "failure_codes": partial["failure_codes"] + no_manifest["failure_codes"],
        "verdict": "BLOCKED",
        "gate_note": "unit-test",
    }
    text = render_text(report)
    forbidden = ("9" + "/9", "200" + "/200 已通过")
    checks.append(("输出无通过计数", all(phrase not in text for phrase in forbidden)))

    failures = [name for name, ok in checks if not ok]
    print(f"self-test: {len(checks) - len(failures)}/{len(checks)} passed")
    for name in failures:
        print(f"  FAIL: {name}")
    return 0 if not failures else 1


def main(argv: List[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--require",
        action="append",
        default=[],
        choices=REQUIRE_CHOICES,
        help="额外逐行必填要素，可重复；默认检查确认人/判据/确认后值/是否重跑",
    )
    parser.add_argument(
        "--cross-check",
        type=str,
        default="9",
        metavar="N|independent",
        help="交叉案例组数（默认 9）或 independent（9 案例与 200 条两套独立）",
    )
    parser.add_argument(
        "--form",
        type=Path,
        default=None,
        help="裁定填空表 CSV；给出时按逐行等价解判定",
    )
    parser.add_argument(
        "--criterion",
        type=str,
        default="",
        help="判据标识（如 equivalent-set-v1）；不给则输出 NO_CRITERION",
    )
    parser.add_argument(
        "--case-manifest",
        type=Path,
        default=None,
        help="显式案例清单 JSON；缺来源/哈希/映射依据时输出 NO_CASE_MAPPING",
    )
    parser.add_argument("--json", action="store_true", help="输出 JSON 而非文本")
    parser.add_argument("--self-test", action="store_true", help="只跑内存自测并退出")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    try:
        cross_raw = str(args.cross_check).strip()
        if cross_raw == "independent":
            cross_cases, cross_mode = 0, "independent"
        else:
            cross_cases, cross_mode = int(cross_raw), ""
        report = build_report(
            tuple(args.require),
            cross_cases,
            args.case_manifest,
            args.form,
            args.criterion,
            cross_mode,
        )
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
