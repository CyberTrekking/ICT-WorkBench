#!/usr/bin/env python3
"""Golden 案例集检查脚本共用的只读工具（R-03：无品牌字面、无硬编码型号）。

业务数据路径一律由 SPEC_* 环境变量或 .env.local（已 gitignore）提供；
缺省值只指向本地数据文件，不出现在发布物中。所有函数均为纯只读，
不写 xlsx / 契约 / 总档。
"""

from __future__ import annotations

import os
from pathlib import Path
from typing import Any, Dict, List, Tuple

try:
    import openpyxl
except ImportError as exc:  # pragma: no cover - 环境依赖缺失时给出明确报错
    raise SystemExit("缺少 openpyxl，请先安装：python3 -m pip install openpyxl") from exc

ROOT = Path(__file__).resolve().parent.parent
ENV_PATH = ROOT / ".env.local"
def _find_handover_dir() -> Path | None:
    """从仓库根往上找 `Desktop/交接`，再退回用户主目录。

    round 553（T28 P3-550-3）：原来写死 `ROOT.parent.parent / "Desktop" / "交接"`，
    只在「仓库恰好位于 `~/X/Y`」时成立。审查方一律在**仓外**开 worktree
    （`~/t28w550`、`~/Coding/t28w550`），前者推出来是 `~/Desktop` 的上一级，直接找不到，
    golden_drift 就报 REFERENCE/BLOCKED——审查方拿到的是一条假红。
    """
    seen: set[Path] = set()
    for base in [ROOT, *ROOT.parents][:8]:
        cand = base / "Desktop" / "交接"
        if cand in seen:
            continue
        seen.add(cand)
        if (cand / "golden案例集.xlsx").is_file():
            return cand
    home = Path.home() / "Desktop" / "交接"
    if (home / "golden案例集.xlsx").is_file():
        return home
    return None


_HANDOVER = _find_handover_dir()
# 找不到就保留旧推导结果：报错信息里要能看见一个具体路径，而不是 "None"。
DEFAULT_XLSX = (
    _HANDOVER if _HANDOVER is not None else ROOT.parent.parent / "Desktop" / "交接"
) / "golden案例集.xlsx"
CONTRACT_PATH = ROOT / "contracts" / "golden-baseline.yaml"

# 「空白案例集」A~L 列，按 D-E1 实测表头逐字登记（中性表头，无品牌字样）。
HEADERS = (
    "编号",
    "场景",
    "需求原文",
    "expected_top1",
    "series_auto",
    "controlled_field",
    "comparator",
    "value_raw",
    "spec_value_auto",
    "legality_auto",
    "conclusion",
    "remark",
)

# 实测表头剥掉 ★ 后的逐字形态（用于 fail-fast 校验，不改内部中性键名）。
OBSERVED_HEADERS = (
    "编号",
    "场景",
    "需求原文",
    "expected Top1",
    "产品系列（自动）",
    "受控字段",
    "比较符",
    "取值（官网原值）",
    "规格原值（自动）",
    "合法性校验（自动）",
    "结论",
    "备注",
)

UNREGISTERED = "<未登记>"
TO_BE_EXTRACTED = "<待抽>"


def load_env_local(root: Path = ROOT) -> Dict[str, str]:
    """读取 .env.local 中的 KEY=VALUE；已有环境变量优先，不覆盖。"""
    values: Dict[str, str] = {}
    path = Path(root) / ".env.local"
    if not path.is_file():
        return values
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        key = key.strip()
        value = value.strip().strip('"').strip("'")
        if key:
            values[key] = value
    return values


def config(key: str, default: str = "") -> str:
    """返回 SPEC_* 配置值：进程环境变量 > .env.local > 缺省值。"""
    env = load_env_local()
    return os.environ.get(key, env.get(key, default))


def parse_simple_yaml(path: Path) -> Dict[str, Any]:
    """解析本项目扁平 YAML（顶层标量 + 一层映射），避免引入 PyYAML 依赖。

    仅支持 `key: value` 与 `section:` 下的二级 `key: value`，
    这正好覆盖 contracts/*.yaml 的签字字段；不解析多行块 / 列表。
    """
    data: Dict[str, Any] = {}
    section: str | None = None
    for raw in Path(path).read_text(encoding="utf-8").splitlines():
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        if indent == 0 and stripped.endswith(":"):
            section = stripped[:-1].strip()
            data[section] = {}
            continue
        if ":" not in stripped:
            continue
        key, value = stripped.split(":", 1)
        key = key.strip()
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
            value = value[1:-1]
        if indent == 0:
            section = None
            data[key] = value
        elif section is not None:
            data[section][key] = value
    return data


def is_missing(value: Any) -> bool:
    """判断契约字段是否仍是占位符 / 空值。"""
    text = str(value if value is not None else "").strip()
    return (not text) or text in {UNREGISTERED, TO_BE_EXTRACTED, "None", "-"}


def load_adjudication(path: Path = CONTRACT_PATH) -> Dict[str, Any]:
    """读取 golden-baseline.yaml 的 adjudication 签字块与顶层字段。"""
    data = parse_simple_yaml(path)
    adjudication = data.get("adjudication", {})
    if not isinstance(adjudication, dict):
        raise ValueError(f"契约 {path} 的 adjudication 不是映射")
    return {
        "adjudication": adjudication,
        "status": data.get("status", ""),
        "gate_status": data.get("gate_status", ""),
        "expected_top1_baseline": data.get("expected_top1_baseline", ""),
        "rows_total": data.get("rows_total", ""),
    }


def signature_fields(adjudication: Dict[str, Any]) -> Dict[str, str]:
    """把签字块展开成逐行可引用的中性字段。

    只登记实际存在的字段；`<未登记>` 原样带出，由检查脚本输出失败码。
    xlsx 表头没有裁定人列 / 判据列 / 确认后值列 / 重跑列，不得从
    「结论列非空」推断这些要素。
    """
    raw_id = str(adjudication.get("adjudicator", "")).strip()
    if "@" in raw_id:
        adjudicator_id, signed_at = raw_id.rsplit("@", 1)
    else:
        adjudicator_id, signed_at = raw_id, ""
    return {
        "adjudicator_id": adjudicator_id,
        "signed_at": signed_at,
        "timestamp": str(adjudication.get("timestamp", "")).strip(),
        "criterion_ref": str(adjudication.get("criterion", "")).strip(),
        # 契约字段名为 confirmed_value；post_value 只作旧契约兼容回退。
        "post_value": str(
            adjudication.get(
                "confirmed_value", adjudication.get("post_value", "")
            )
        ).strip(),
        "rerun": str(adjudication.get("rerun", "")).strip(),
        "nine_cases_relation": str(
            adjudication.get("nine_cases_relation", "")
        ).strip(),
        "equivalent_set": str(adjudication.get("equivalent_set", "")).strip(),
    }


ADJUDICATION_ELEMENTS = (
    "adjudicator_id",
    "timestamp",
    "criterion_ref",
    "post_value",
    "rerun",
)


def contract_complete(fields: Dict[str, str]) -> bool:
    """D-106 五要素是否全部有真实登记（占位符不算）。"""
    return all(not is_missing(fields.get(key, "")) for key in ADJUDICATION_ELEMENTS)


def load_golden(
    path: str | Path | None = None,
) -> Tuple[List[Dict[str, str]], Dict[str, str], List[Dict[str, str]]]:
    """只读加载 xlsx，返回（案例行视图, 型号→系列字典, 原始案例行字典）。

    型号 / 系列值全部来自本地数据，不在代码里硬编码（R-03）。
    """
    target = Path(path) if path else Path(config("SPEC_GOLDEN_XLSX", str(DEFAULT_XLSX)))
    if not target.is_file():
        raise FileNotFoundError(f"golden 案例集不存在：{target}（可用 SPEC_GOLDEN_XLSX 指定）")
    workbook = openpyxl.load_workbook(target, read_only=True, data_only=True)
    try:
        sheet = workbook["空白案例集"]
        header_row = next(sheet.iter_rows(min_row=1, max_row=1, values_only=True))
        # 表头中的 ★ 只是「必填」标记，比较前剥掉；值本身保持逐字不改。
        observed = tuple(str(cell or "").strip().lstrip("★") for cell in header_row)
        if observed[:11] != OBSERVED_HEADERS[:11]:
            raise ValueError(f"表头前 11 列与登记不一致：{observed[:11]}")

        rows: List[Dict[str, str]] = []
        for excel_row, values in enumerate(sheet.iter_rows(min_row=2, values_only=True), start=2):
            if values[0] is None and values[3] is None:
                continue
            record = {
                key: str(value or "").strip()
                for key, value in zip(HEADERS, values)
            }
            record["excel_row"] = str(excel_row)
            rows.append(record)

        series_sheet = workbook["型号系列"]
        model_to_series: Dict[str, str] = {}
        series_rows: List[Dict[str, str]] = []
        for values in series_sheet.iter_rows(min_row=2, values_only=True):
            model = str(values[0] or "").strip()
            if not model:
                continue
            series = str(values[1] or "").strip()
            model_to_series[model] = series
            series_rows.append({"model": model, "series": series})
        return rows, model_to_series, series_rows
    finally:
        workbook.close()


def build_row_views(
    rows: List[Dict[str, str]], fields: Dict[str, str]
) -> List[Dict[str, str]]:
    """为每个案例行附加合同级签字字段，形成逐行裁定视图。

    裁定状态只有在 D-106 五要素全部登记、且该行「结论」等于确认后值时
    才为 ADJUDICATED；「结论列非空」本身不构成裁定。
    """
    signed = contract_complete(fields)
    views: List[Dict[str, str]] = []
    for record in rows:
        conclusion = record.get("conclusion", "").strip()
        row_ok = all(
            (
                signed,
                conclusion,
                conclusion == fields.get("post_value", ""),
                record.get("expected_top1", ""),
                record.get("legality_auto", ""),
            )
        )
        views.append(
            {
                "row_id": record.get("编号", ""),
                "excel_row": record.get("excel_row", ""),
                "conclusion": conclusion,
                "expected_top1": record.get("expected_top1", ""),
                "legality": record.get("legality_auto", ""),
                "series": record.get("series_auto", ""),
                "adjudicator_id": fields.get("adjudicator_id", ""),
                "criterion_ref": fields.get("criterion_ref", ""),
                "post_value": fields.get("post_value", ""),
                "rerun": fields.get("rerun", ""),
                "adjudication_status": "ADJUDICATED" if row_ok else "UNREGISTERED",
            }
        )
    return views


def load_form(path: "Path") -> Dict[str, Dict[str, Any]]:
    """读取裁定填空表（`make_adjudication_form.py` 产出）。

    `equivalent_allowed` 为空 → `[]`（只认原值），不是 `None`。
    缺列 / 行数不符 / 中文逗号等非法分隔 → `ValueError`，绝不静默兜底。
    """
    import csv

    path = Path(path)
    if not path.is_file():
        raise ValueError(f"裁定表不存在: {path}")

    required = (
        "row_id",
        "model",
        "series",
        "existing_conclusion",
        "equivalent_allowed",
        "note",
    )
    with path.open(encoding="utf-8-sig", newline="") as handle:
        reader = csv.DictReader(handle)
        header = tuple(reader.fieldnames or ())
        missing = [name for name in required if name not in header]
        if missing:
            raise ValueError(f"裁定表缺列: {missing}")
        rows = list(reader)

    if len(rows) != 200:
        raise ValueError(f"裁定表行数 {len(rows)}，期望 200")

    result: Dict[str, Dict[str, Any]] = {}
    for index, row in enumerate(rows, start=2):
        row_id = (row.get("row_id") or "").strip()
        if not row_id:
            raise ValueError(f"第 {index} 行 row_id 为空")
        if row_id in result:
            raise ValueError(f"row_id 重复: {row_id}")
        raw = (row.get("equivalent_allowed") or "").strip()
        if "，" in raw or "、" in raw or ";" in raw:
            raise ValueError(f"row_id {row_id} 的 equivalent_allowed 含非法分隔符（只接受英文逗号）")
        allowed = [item.strip() for item in raw.split(",") if item.strip()]
        result[row_id] = {
            "model": (row.get("model") or "").strip(),
            "series": (row.get("series") or "").strip(),
            "existing_conclusion": (row.get("existing_conclusion") or "").strip(),
            "equivalent_allowed": allowed,
            "note": (row.get("note") or "").strip(),
        }
    return result
