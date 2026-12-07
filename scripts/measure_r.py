#!/usr/bin/env python3
"""D-213 R 口径实测脚本（零第三方依赖）。

口径（AGENTS.md D-213 / R-13 / D-105）：
    R = 有 source_url 且 verified=true 且 manual_entry=false 的官网参数
        覆盖的成品设备数 / 成品设备总数
    成品设备 = role=finished（角色来自 contracts/sku-roles.yaml，未标注则不判 finished）
    补录行（manual_entry=true）只进双轨统计，永不进正式 R。

设计约束：
    1. 只读源文件，不写业务数据；不解码任何凭据。
    2. 按表头名称映射列，禁止按列序号硬编码（R-05）。
    3. 代码中不出现任何厂商品牌字样或硬编码官网域名（R-03）。
       数据路径由本地未跟踪的 .env.local 提供。
    4. 0 合格行时输出 NO_QUALIFIED_ROWS + 分母 + 口径版本 + 分项计数，
       正常退出（如实报数不等于执行失败）。
    5. --self-test 内置正反例，可独立证伪口径实现。

用法：
    python3 scripts/measure_r.py --strict-url --verified-only --role=finished
    python3 scripts/measure_r.py --self-test
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import json
import os
import re
import sys
import zipfile
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Iterable
from xml.etree import ElementTree as ET

CRITERION_VERSION = "D-213@2026-12-03"
ROLE_FINISHED = "finished"
URL_RE = re.compile(r"(?:https?://|www\.)", re.IGNORECASE)
NS_MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
NS = {"m": NS_MAIN}

# 表头别名：只按名称命中，0 命中即明确报错，不做模糊回退（R-05 / 7.17）
HEADER_ALIASES: dict[str, tuple[str, ...]] = {
    "model": ("产品型号", "型号", "model"),
    "status": ("官网参数状态", "参数状态", "采集状态"),
    "note": ("备注", "说明", "note"),
    "param_count": ("参数名数", "参数个数"),
    "category": ("类别", "产品线"),
}

ROLE_BY_NOTE: tuple[tuple[str, str], ...] = (
    ("授权/许可类", "license"),
    ("配件/组合包/线缆", "accessory"),
)


# --------------------------------------------------------------------------
# 零依赖 xlsx 读取
# --------------------------------------------------------------------------
class XlsxReader:
    """仅读取 xlsx 的字符串单元格；不写回、不执行宏、不解析外部链接。"""

    def __init__(self, path: Path) -> None:
        self.path = path
        self._zip = zipfile.ZipFile(path)
        self._shared = self._read_shared_strings()
        self._sheet_paths = self._read_sheet_index()

    def close(self) -> None:
        self._zip.close()

    def _read_shared_strings(self) -> list[str]:
        name = "xl/sharedStrings.xml"
        if name not in self._zip.namelist():
            return []
        root = ET.fromstring(self._zip.read(name))
        out: list[str] = []
        for si in root.findall("m:si", NS):
            # 富文本可能拆成多个 <r><t>，按文档顺序拼接
            texts = [t.text or "" for t in si.iter(f"{{{NS_MAIN}}}t")]
            out.append("".join(texts))
        return out

    def _read_sheet_index(self) -> dict[str, str]:
        wb = ET.fromstring(self._zip.read("xl/workbook.xml"))
        rels = ET.fromstring(self._zip.read("xl/_rels/workbook.xml.rels"))
        rel_map: dict[str, str] = {}
        for rel in rels:
            rid = rel.attrib.get("Id", "")
            target = rel.attrib.get("Target", "")
            if target.startswith("/"):
                target = target.lstrip("/")
            elif not target.startswith("xl/"):
                target = "xl/" + target
            rel_map[rid] = target
        out: dict[str, str] = {}
        for sheet in wb.findall("m:sheets/m:sheet", NS):
            rid = sheet.attrib.get(f"{{{NS_MAIN}}}id") or sheet.attrib.get(
                "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id", ""
            )
            if rid in rel_map:
                out[sheet.attrib.get("name", "")] = rel_map[rid]
        return out

    @property
    def sheet_names(self) -> list[str]:
        return list(self._sheet_paths)

    def read_sheet(self, name: str) -> list[list[str]]:
        if name not in self._sheet_paths:
            raise ValueError(f"sheet 不存在: {name!r}；可用: {self.sheet_names}")
        root = ET.fromstring(self._zip.read(self._sheet_paths[name]))
        rows: list[list[str]] = []
        for row in root.findall("m:sheetData/m:row", NS):
            values: list[str] = []
            for cell in row.findall("m:c", NS):
                # 按单元格 r 属性定位列（F4）：稀疏 xlsx 中空单元格会被省略，
                # 直接 append 会让 status/note 整体左移一位，造成列错位。
                col = self._column_index(cell.attrib.get("r", ""))
                if col < 0:
                    col = len(values)
                while len(values) < col:
                    values.append("")
                if len(values) == col:
                    values.append(self._cell_value(cell))
                else:
                    values[col] = self._cell_value(cell)
            rows.append(values)
        return rows

    @staticmethod
    def _column_index(ref: str) -> int:
        m = re.match(r"([A-Z]+)", ref)
        if not m:
            return -1
        n = 0
        for char in m.group(1):
            n = n * 26 + (ord(char) - 64)
        return n - 1

    def _cell_value(self, cell: ET.Element) -> str:
        ctype = cell.attrib.get("t", "")
        if ctype == "inlineStr":
            node = cell.find("m:is", NS)
            if node is None:
                return ""
            return "".join(t.text or "" for t in node.iter(f"{{{NS_MAIN}}}t"))
        vnode = cell.find("m:v", NS)
        raw = "" if vnode is None else (vnode.text or "")
        if ctype == "s":
            try:
                return self._shared[int(raw)]
            except (ValueError, IndexError):
                return ""
        if ctype == "b":
            return "true" if raw == "1" else "false"
        return raw


# --------------------------------------------------------------------------
# 输入加载
# --------------------------------------------------------------------------
def read_env_file(path: Path) -> dict[str, str]:
    result: dict[str, str] = {}
    if not path.exists():
        return result
    for line in path.read_text(encoding="utf-8").splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#") or "=" not in stripped:
            continue
        key, value = stripped.split("=", 1)
        result[key.strip()] = value.strip().strip('"').strip("'")
    return result


def locate_env(start: Path) -> Path | None:
    for base in (start, *start.parents):
        candidate = base / ".env.local"
        if candidate.exists():
            return candidate
    return None


def resolve_from_env(key: str, cli_value: str | None, default: str = "") -> str:
    if cli_value:
        return cli_value
    env_path = locate_env(Path(__file__).resolve().parent)
    values = read_env_file(env_path) if env_path else {}
    return os.environ.get(key) or values.get(key) or default


def header_index(headers: Iterable[str], required: tuple[str, ...]) -> dict[str, int]:
    lookup: dict[str, int] = {}
    for key, aliases in HEADER_ALIASES.items():
        for idx, name in enumerate(headers):
            if name.strip() in aliases:
                lookup[key] = idx
                break
    missing = [key for key in required if key not in lookup]
    if missing:
        raise ValueError(f"表头映射失败（R-05，禁止按列序号回退）: {missing}；实际表头={list(headers)!r}")
    return lookup


def load_coverage(path: Path, sheet_name: str) -> tuple[list[dict[str, Any]], str]:
    reader = XlsxReader(path)
    try:
        if sheet_name not in reader.sheet_names:
            raise ValueError(
                f"sheet {sheet_name!r} 不存在；可用: {reader.sheet_names}"
            )
        rows = reader.read_sheet(sheet_name)
    finally:
        reader.close()
    if not rows:
        raise ValueError(f"sheet {sheet_name!r} 为空")
    idx = header_index(rows[0], ("model", "status", "note"))
    records: list[dict[str, Any]] = []
    for lineno, row in enumerate(rows[1:], start=2):
        def cell(key: str) -> str:
            pos = idx.get(key)
            return "" if pos is None or pos >= len(row) else str(row[pos]).strip()

        model = cell("model")
        if not model:
            continue
        records.append(
            {
                "line": lineno,
                "model": model,
                "status": cell("status"),
                "note": cell("note"),
                "param_count": cell("param_count"),
                "category": cell("category"),
                "row": list(row),
            }
        )
    return records, sheet_name


def _parse_role_rows(text: str) -> dict[str, str]:
    roles: dict[str, str] = {}
    current: str | None = None
    in_rows = False
    for raw in text.splitlines():
        if re.match(r"^rows:\s*(?:\[\])?\s*$", raw):
            in_rows = True
            continue
        if not in_rows:
            continue
        if raw and not raw[0].isspace() and not raw.lstrip().startswith("-"):
            break
        stripped = raw.strip()
        m_model = re.match(r"^-?\s*model:\s*[\"']?([^\"']+?)[\"']?\s*$", stripped)
        m_role = re.match(r"^-?\s*role:\s*[\"']?([^\"']+?)[\"']?\s*$", stripped)
        if m_model:
            current = m_model.group(1).strip()
            roles[current] = "unknown"
        elif m_role and current:
            roles[current] = m_role.group(1).strip()
    return {k: v for k, v in roles.items() if k}


def load_roles(path: Path) -> dict[str, str]:
    """读取角色契约的 rows；未标注返回空字典。

    契约只留规则，型号级角色属业务数据（R-18 不入库），放在 `rows_file`。
    只解析 `rows:` 段落下的 `- model: X` / `model: X` / `role: Y` 三种简单行；
    不引入 YAML 依赖，遇到复杂结构不猜测。
    """
    if not path.exists():
        return {}
    text = path.read_text(encoding="utf-8")
    roles = _parse_role_rows(text)
    if roles:
        return roles
    m = re.search(r"^rows_file:\s*(\S+)\s*$", text, re.M)
    if m:
        alt = (path.parent.parent / m.group(1)).resolve()
        if alt.is_file():
            return _parse_role_rows(alt.read_text(encoding="utf-8"))
    return {}


def load_evidence(path: Path | None) -> list[dict[str, Any]]:
    """读取可选证据清单（JSONL 或 CSV）；缺文件即空清单，如实报数。"""
    if path is None or not path.exists():
        return []
    text = path.read_text(encoding="utf-8")
    if path.suffix.lower() in (".csv", ".tsv"):
        delimiter = "\t" if path.suffix.lower() == ".tsv" else ","
        return [
            {k.strip(): (v or "").strip() for k, v in row.items()}
            for row in csv.DictReader(text.splitlines(), delimiter=delimiter)
        ]
    out: list[dict[str, Any]] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if not line.strip():
            continue
        try:
            item = json.loads(line)
        except json.JSONDecodeError as exc:
            raise ValueError(f"证据清单 {path} 第 {lineno} 行不是合法 JSON: {exc}") from exc
        if not isinstance(item, dict):
            raise ValueError(f"证据清单 {path} 第 {lineno} 行不是 JSON 对象")
        out.append(item)
    return out


def as_bool(value: Any) -> bool:
    if isinstance(value, bool):
        return value
    return str(value).strip().lower() in ("true", "1", "yes", "y")


def has_url(value: Any) -> bool:
    return isinstance(value, str) and bool(URL_RE.search(value.strip()))


# --------------------------------------------------------------------------
# 测量
# --------------------------------------------------------------------------
@dataclass
class MeasureResult:
    criterion_version: str = CRITERION_VERSION
    coverage_path: str = ""
    coverage_sha256: str = ""
    coverage_sheet: str = ""
    coverage_total: int = 0
    status_counts: dict[str, int] = field(default_factory=dict)
    note_counts: dict[str, int] = field(default_factory=dict)
    url_literal_cells: int = 0
    role_annotated: int = 0
    role_counts: dict[str, int] = field(default_factory=dict)
    note_role_projection: dict[str, int] = field(default_factory=dict)
    evidence_path: str = ""
    evidence_rows: int = 0
    evidence_verified_rows: int = 0
    evidence_url_rows: int = 0
    evidence_manual_rows: int = 0
    denominator_finished: int = 0
    qualified_models: int = 0
    qualified_detail: list[str] = field(default_factory=list)
    r_percent: float | None = None
    r_reference_percent: float | None = None
    r_reference_include_manual_percent: float | None = None
    # 两个「补录」口径必须分清（B-86-2，T12 第 86 轮）：
    #   manual_track_detail    = 有补录行的型号（不管有没有 URL / verified）
    #   manual_qualified_detail= 补录行**达标**、真把对照 R 撑起来的型号
    # 对照 R 只加后者（`qualified | manual_qualified`），所以任何「差多少」的等式
    # 右端只能用后者。两者只在「补录了但没 URL / 未 verified」时不等——
    # 而那恰恰是人工补录最常见的形态，用错就会报一条不存在的矛盾。
    manual_track_models: int = 0
    manual_track_detail: list[str] = field(default_factory=list)
    manual_qualified_models: int = 0
    manual_qualified_detail: list[str] = field(default_factory=list)
    flags: list[str] = field(default_factory=list)
    status_code: str = ""

    def to_dict(self) -> dict[str, Any]:
        d = dict(self.__dict__)
        d["r_percent"] = None if self.r_percent is None else round(self.r_percent, 4)
        d["r_reference_percent"] = (
            None
            if self.r_reference_percent is None
            else round(self.r_reference_percent, 4)
        )
        d["r_reference_include_manual_percent"] = (
            None
            if self.r_reference_include_manual_percent is None
            else round(self.r_reference_include_manual_percent, 4)
        )
        return d


def measure(
    coverage: list[dict[str, Any]],
    roles: dict[str, str],
    evidence: list[dict[str, Any]],
    *,
    strict_url: bool,
    verified_only: bool,
    role: str,
    include_manual: bool = False,
) -> MeasureResult:
    result = MeasureResult()
    result.coverage_total = len(coverage)
    result.status_counts = dict(Counter(r["status"] for r in coverage))
    result.note_counts = dict(Counter(r["note"] for r in coverage))
    result.url_literal_cells = sum(
        1 for r in coverage for v in r["row"] if has_url(v)
    )
    result.role_counts = dict(Counter(roles.values()))
    result.role_annotated = len(roles)

    projection: Counter[str] = Counter()
    for rec in coverage:
        projected = "unknown"
        for needle, mapped in ROLE_BY_NOTE:
            if needle in rec["note"]:
                projected = mapped
                break
        projection[projected] += 1
    result.note_role_projection = dict(projection)

    result.evidence_rows = len(evidence)
    result.evidence_verified_rows = sum(1 for e in evidence if as_bool(e.get("verified")))
    result.evidence_url_rows = sum(1 for e in evidence if has_url(e.get("source_url")))
    result.evidence_manual_rows = sum(
        1 for e in evidence if as_bool(e.get("manual_entry"))
    )

    if role == "all":
        eligible = set(roles.keys())
        result.flags.append("ROLE_FILTER=all（非 D-213 正式口径，仅供对照）")
    else:
        eligible = {m for m, r in roles.items() if r == role}
    result.denominator_finished = len(eligible)
    if role != "all" and not eligible:
        result.flags.append("ROLE_NOT_ANNOTATED（角色契约 rows 为空，不推断 finished）")

    qualified: set[str] = set()
    manual_track: set[str] = set()
    manual_qualified: set[str] = set()
    for e in evidence:
        model = str(e.get("model") or "").strip()
        if not model or model not in eligible:
            continue
        # D-105 / R-13 红线：补录行走独立双轨，永不进入正式 qualified。
        # include_manual 只影响对照字段，不得让 manual 行污染正式 R（F1）。
        if as_bool(e.get("manual_entry")):
            manual_track.add(model)
            url_ok = (
                has_url(e.get("source_url"))
                if strict_url
                else bool(str(e.get("source_url") or "").strip())
            )
            if (not verified_only or as_bool(e.get("verified"))) and url_ok:
                manual_qualified.add(model)
            continue
        if verified_only and not as_bool(e.get("verified")):
            continue
        if strict_url and not has_url(e.get("source_url")):
            continue
        if not strict_url and not str(e.get("source_url") or "").strip():
            continue
        qualified.add(model)

    result.qualified_models = len(qualified)
    result.qualified_detail = sorted(qualified)
    result.manual_track_models = len(manual_track)
    result.manual_track_detail = sorted(manual_track)
    result.manual_qualified_models = len(manual_qualified)
    result.manual_qualified_detail = sorted(manual_qualified)
    if include_manual:
        result.flags.append(
            "NON_OFFICIAL_INCLUDE_MANUAL（含补录对照，D-105 禁用，不是正式 R）"
        )
        if result.denominator_finished:
            result.r_reference_include_manual_percent = (
                100.0
                * len(qualified | manual_qualified)
                / result.denominator_finished
            )

    if result.denominator_finished:
        result.r_percent = 100.0 * result.qualified_models / result.denominator_finished
    elif result.qualified_models == 0:
        # 0 合格行时上界必为 0%：如实报数，与 D-213 现行登记「严格口径 R=0%」一致。
        # 分母未标注只影响「是否已测得真实分母」，不改变 0% 这一保守结论。
        result.r_percent = 0.0
        result.flags.append("R_CONSERVATIVE_ZERO（0 合格行，分母未标注；按 0% 保守报数）")
    else:
        result.r_percent = None
    if result.coverage_total:
        result.r_reference_percent = (
            100.0 * result.qualified_models / result.coverage_total
        )

    if include_manual:
        # 含补录对照时禁止标记为 MEASURED，避免被 CI 当作正式门禁结论（F1）
        result.status_code = "NON_OFFICIAL_INCLUDE_MANUAL"
    elif result.qualified_models == 0:
        result.status_code = "NO_QUALIFIED_ROWS"
        if result.evidence_rows == 0:
            result.flags.append(
                "NO_EVIDENCE_INPUT（未提供证据清单；R=0 表示无证据输入，不代表覆盖表实测为零，F2）"
            )
    elif result.r_percent is None:
        result.status_code = "MISSING_DENOMINATOR"
    else:
        result.status_code = "MEASURED"
    return result


# --------------------------------------------------------------------------
# 输出
# --------------------------------------------------------------------------
def fmt_percent(value: float | None) -> str:
    return "N/A" if value is None else f"{value:.2f}%"


def render_text(result: MeasureResult, *, role: str) -> str:
    lines = [
        "=== D-213 R 口径实测 ===",
        f"口径版本      : {result.criterion_version}",
        f"数据源        : {result.coverage_path}  [{result.coverage_sheet}]",
        f"数据源 sha256 : {result.coverage_sha256}",
        f"证据清单      : {result.evidence_path or '(未提供，按空清单处理)'}",
        "",
        f"分母(role={role}) : {result.denominator_finished}",
        f"合格成品型号数   : {result.qualified_models}",
        f"R（正式口径）    : {fmt_percent(result.r_percent)}",
        f"R（对全部型号对照，非门禁口径）: {fmt_percent(result.r_reference_percent)}"
        f"  = {result.qualified_models}/{result.coverage_total}",
        f"判定             : {result.status_code}",
        "",
        "分项计数（覆盖表静态统计）:",
        f"  型号总数                  : {result.coverage_total}",
        f"  含 URL 字面单元格         : {result.url_literal_cells}",
        f"  官网参数状态              : {result.status_counts or '{}'}",
        f"  备注分布                  : {result.note_counts or '{}'}",
        f"  角色标注                  : {result.role_annotated}/{result.coverage_total}"
        f"  {result.role_counts or '{}'}",
        f"  备注投影角色（仅供人工核对，不参与 R）: {result.note_role_projection or '{}'}",
        f"  证据行数                  : {result.evidence_rows}",
        f"  其中 verified=true        : {result.evidence_verified_rows}",
        f"  其中含 source_url         : {result.evidence_url_rows}",
        f"  其中 manual_entry=true    : {result.evidence_manual_rows}",
        "",
        "双轨统计（D-105，仅参考，永不进 R）:",
        f"  补录成品型号数（有补录行）: {result.manual_track_models}",
        f"  补录达标型号数（撑起对照）: {result.manual_qualified_models}",
        f"  {result.manual_track_detail[:10]}",
    ]
    if result.r_reference_include_manual_percent is not None:
        lines.append(
            "  R（含补录对照，非正式口径/D-105 禁用）: "
            f"{fmt_percent(result.r_reference_include_manual_percent)}"
        )
    if result.qualified_detail:
        lines.append(f"  合格型号样例              : {result.qualified_detail[:10]}")
    if result.flags:
        lines.extend(["", "提示:"] + [f"  - {f}" for f in result.flags])
    if result.status_code == "NO_QUALIFIED_ROWS":
        lines.extend(
            [
                "",
                "NO_QUALIFIED_ROWS: 当前无「有来源 URL + verified=true + 非补录 + role=finished」",
                "的型号。按用户 2026-12-03 拍板，如实报数；R≥80% 仍是硬门槛，M0 不放行。",
            ]
        )
    return "\n".join(lines)


# --------------------------------------------------------------------------
# 自测：内置正反例，证伪口径实现
# --------------------------------------------------------------------------
def self_test() -> int:
    coverage = [
        {"model": "A", "status": "已采集", "note": "", "row": ["A"]},
        {"model": "B", "status": "已采集", "note": "无来源URL/未验证", "row": ["B"]},
    ]
    roles = {"A": "finished", "B": "finished", "C": "accessory"}
    evidence = [
        {"model": "A", "source_url": "https://example.invalid/a", "verified": True, "manual_entry": False},
        {"model": "B", "source_url": "", "verified": True, "manual_entry": False},
        {"model": "C", "source_url": "https://example.invalid/c", "verified": True, "manual_entry": False},
        {"model": "A", "source_url": "https://example.invalid/manual", "verified": True, "manual_entry": True},
    ]
    cases: list[tuple[str, MeasureResult, Any]] = [
        (
            "strict+verified+finished 只算 A",
            measure(coverage, roles, evidence, strict_url=True, verified_only=True, role="finished"),
            lambda r: r.qualified_models == 1 and r.qualified_detail == ["A"] and r.r_percent == 50.0,
        ),
        (
            "关掉 strict-url 时 B 仍因无 URL 不合格",
            measure(coverage, roles, evidence, strict_url=False, verified_only=True, role="finished"),
            lambda r: r.qualified_models == 1,
        ),
        (
            "manual_entry 双轨计数=1 且不进 R",
            measure(coverage, roles, evidence, strict_url=True, verified_only=True, role="finished"),
            lambda r: r.manual_track_models == 1 and r.manual_track_detail == ["A"],
        ),
        (
            "manual-only 型号 E 永不进正式 R（include_manual 只作对照，F1）",
            measure(
                coverage + [{"model": "E", "status": "已采集", "note": "有来源URL", "row": ["E"]}],
                {**roles, "E": "finished"},
                evidence + [{"model": "E", "source_url": "https://example.invalid/e", "verified": True, "manual_entry": True}],
                strict_url=True, verified_only=True, role="finished", include_manual=True,
            ),
            lambda r: (
                "E" not in r.qualified_detail
                and "E" in r.manual_track_detail
                and r.qualified_models == 1
                and r.status_code == "NON_OFFICIAL_INCLUDE_MANUAL"
                and any("NON_OFFICIAL_INCLUDE_MANUAL" in f for f in r.flags)
                and "R（含补录对照" in render_text(r, role="finished")
            ),
        ),
        (
            "F3a: status=已采集 + note=有来源URL 但证据无 URL → qualified=0",
            measure(
                [{"model": "X", "status": "已采集", "note": "有来源URL", "row": ["X"]}],
                {"X": "finished"},
                [{"model": "X", "source_url": "", "verified": True, "manual_entry": False}],
                strict_url=True, verified_only=True, role="finished",
            ),
            lambda r: r.qualified_models == 0,
        ),
        (
            "F3b: 同一行配 verified+URL 证据 → qualified=1（判定只来自证据）",
            measure(
                [{"model": "X", "status": "已采集", "note": "无来源URL/未验证", "row": ["X"]}],
                {"X": "finished"},
                [{"model": "X", "source_url": "https://example.invalid/x", "verified": True, "manual_entry": False}],
                strict_url=True, verified_only=True, role="finished",
            ),
            lambda r: r.qualified_models == 1,
        ),
        (
            "F4: 稀疏 xlsx 单元格按 r 属性定位列",
            None,
            lambda _: XlsxReader._column_index("C3") == 2 and XlsxReader._column_index("AA1") == 26,
        ),
        (
            "role=accessory 不计入成品分母",
            measure(coverage, roles, evidence, strict_url=True, verified_only=True, role="finished"),
            lambda r: "C" not in r.qualified_detail,
        ),
        (
            "0 合格行输出 NO_QUALIFIED_ROWS",
            measure(coverage, {}, [], strict_url=True, verified_only=True, role="finished"),
            lambda r: r.status_code == "NO_QUALIFIED_ROWS" and r.denominator_finished == 0,
        ),
        (
            "verified=false 不合格",
            measure(coverage, {"A": "finished"}, [{"model": "A", "source_url": "https://example.invalid/a", "verified": False, "manual_entry": False}], strict_url=True, verified_only=True, role="finished"),
            lambda r: r.qualified_models == 0,
        ),
        (
            "表头按名称映射，0 命中即报错",
            None,
            lambda _: _header_alias_raises(),
        ),
    ]
    failures: list[str] = []
    for name, result, check in cases:
        try:
            ok = check(result)
        except Exception as exc:  # noqa: BLE001 - 自测需捕获全部异常并报告
            ok = False
            name += f" (异常: {exc})"
        print(f"  [{'PASS' if ok else 'FAIL'}] {name}")
        if not ok:
            failures.append(name)
    if failures:
        print(f"SELF_TEST_FAIL: {len(failures)}/{len(cases)}")
        return 3
    print(f"SELF_TEST_PASS: {len(cases)}/{len(cases)}")
    return 0


def _header_alias_raises() -> bool:
    try:
        header_index(["序号", "型号X", "状态Y"], ("model", "status", "note"))
    except ValueError:
        return True
    return False


# --------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------
def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        description="按 D-213 口径实测 R（有来源 URL + verified + 非补录 + role=finished）",
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    p.add_argument("--strict-url", action="store_true", help="要求 source_url 含 http(s):// 或 www.")
    p.add_argument("--verified-only", action="store_true", help="只取 verified=true 的证据行")
    p.add_argument("--role", default="finished", help="参与 R 的角色，默认 finished；all 仅供对照")
    p.add_argument("--include-manual", action="store_true", help="仅对照用：产出含补录的非正式 R；补录行永不进正式 R（D-105）")
    p.add_argument("--coverage", help="覆盖表 xlsx 路径；默认读 .env.local 的 SPEC_COVERAGE_XLSX")
    p.add_argument("--coverage-sheet", default="型号覆盖核对", help="覆盖表 sheet 名")
    p.add_argument("--evidence", help="证据清单 JSONL/CSV；默认读 .env.local 的 SPEC_EVIDENCE_JSONL，缺失按空清单")
    p.add_argument("--roles", help="角色契约路径；默认 contracts/sku-roles.yaml")
    p.add_argument("--json", action="store_true", help="在文本报告后追加 JSON 结果")
    p.add_argument("--out", help="把报告写入指定文件（业务数据不进仓库）")
    p.add_argument("--fail-under", type=float, help="CI 用：R 低于该百分比时退出码 1（默认不启用）")
    p.add_argument("--self-test", action="store_true", help="运行内置正反例后退出")
    return p


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.self_test:
        return self_test()

    repo_root = Path(__file__).resolve().parent.parent
    coverage_raw = resolve_from_env("SPEC_COVERAGE_XLSX", args.coverage)
    if not coverage_raw:
        print(
            "ERROR: 未指定覆盖表。请用 --coverage 指定，或在 .env.local 写 SPEC_COVERAGE_XLSX=<路径>",
            file=sys.stderr,
        )
        return 2
    coverage_path = Path(coverage_raw).expanduser()
    if not coverage_path.exists():
        print(f"ERROR: 覆盖表不存在: {coverage_path}", file=sys.stderr)
        return 2

    evidence_raw = resolve_from_env("SPEC_EVIDENCE_JSONL", args.evidence)
    evidence_path = Path(evidence_raw).expanduser() if evidence_raw else None
    roles_path = Path(args.roles).expanduser() if args.roles else repo_root / "contracts" / "sku-roles.yaml"

    try:
        coverage, sheet_name = load_coverage(coverage_path, args.coverage_sheet)
        roles = load_roles(roles_path)
        evidence = load_evidence(evidence_path)
    except (ValueError, OSError, zipfile.BadZipFile, ET.ParseError) as exc:
        print(f"ERROR: 输入读取失败: {exc}", file=sys.stderr)
        return 2

    result = measure(
        coverage,
        roles,
        evidence,
        strict_url=args.strict_url,
        verified_only=args.verified_only,
        role=args.role,
        include_manual=args.include_manual,
    )
    result.coverage_path = str(coverage_path)
    result.coverage_sheet = sheet_name
    result.coverage_sha256 = hashlib.sha256(coverage_path.read_bytes()).hexdigest()[:16]
    result.evidence_path = str(evidence_path) if evidence_path else ""

    report = render_text(result, role=args.role)
    if args.json:
        report += "\n\n=== JSON ===\n" + json.dumps(result.to_dict(), ensure_ascii=False, indent=2)
    if args.out:
        out_path = Path(args.out).expanduser()
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(report + "\n", encoding="utf-8")
    print(report)

    if args.fail_under is not None and result.r_percent is not None:
        if result.r_percent < args.fail_under:
            return 1
    if args.fail_under is not None and result.r_percent is None:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
