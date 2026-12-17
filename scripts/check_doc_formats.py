#!/usr/bin/env python3
"""M3 多格式文档固定夹具回归门禁（D-626 / M3 第 2 项，旧二进制格式补齐）。

走真实入口 `parse_doc_table`（AnyDoc → doc.rs 切表 → tables_to_demand → 需求 JSON），
逐个喂 `fixtures/doc_formats/sample.*`，断言：
  ① 表格类（docx/pptx/xlsx/csv/pdf/doc/xls）：退出码 0、无 panic、不出现 OCR / 托管兜底提示；
     `--json`：仅 1 个型号「接入交换机」，数量 2，归槽 24 电口 + 4 光口，无待人工；
     `--demand-out`：1 层 switch，台数 2，硬约束 24 电口 + 4 光口，无 E_NO_HEAD_TABLE。
  ② ppt：AnyDoc 0.2.5 的 ppt 前端只抽文本段落、没有表格模型，最小合法 ppt 夹具必须
     能被解析但如实走 C 档拒答（退出码 1、0 张表、E_NO_HEAD_TABLE，无 panic / OCR / 解析失败），
     不许伪造表格结构。

用法：
  python3 scripts/check_doc_formats.py
  python3 scripts/check_doc_formats.py --self-test   # 判据双侧自证：好样例过、坏样例红
"""
from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target" / "debug" / "parse_doc_table"
FIX_DIR = ROOT / "fixtures" / "doc_formats"
# 走同一张 5x2 中性表的格式（旧二进制 doc/xls 由 scripts/make_doc_formats.py 纯标准库生成）
TABLE_FORMATS = ["docx", "pptx", "xlsx", "csv", "pdf", "doc", "xls"]
EXPECT_MODEL = "接入交换机"
EXPECT_QTY = "2"
EXPECT_SLOTS = {"copper_ports": "24", "fiber_ports": "4"}
EXPECT_REFUSE = "E_NO_HEAD_TABLE"


def check_models_json(raw: str) -> list[str]:
    """核对 parse_doc_table --json 的归槽结果。"""
    errs: list[str] = []
    try:
        data = json.loads(raw)
    except Exception as e:
        return [f"--json 不是合法 JSON：{e}"]
    models = data.get("models")
    if not isinstance(models, list) or len(models) != 1:
        return [f"应只有 1 个型号，实际 {models!r}"]
    m = models[0]
    if m.get("model") != EXPECT_MODEL:
        errs.append(f"型号应为 {EXPECT_MODEL}，实际 {m.get('model')!r}")
    if str(m.get("qty")) != EXPECT_QTY:
        errs.append(f"数量应为 {EXPECT_QTY}，实际 {m.get('qty')!r}")
    got = {s.get("slot"): str(s.get("value")) for s in (m.get("slots") or []) if isinstance(s, dict)}
    if got != EXPECT_SLOTS:
        errs.append(f"归槽应为 {EXPECT_SLOTS}，实际 {got}")
    if m.get("unresolved") not in (0, None) or m.get("unresolved_items"):
        errs.append(f"不应有待人工项：{m.get('unresolved_items')!r}")
    notes = data.get("notes") or []
    if any(EXPECT_REFUSE in str(n) for n in notes):
        errs.append(f"不应出现 {EXPECT_REFUSE}：{notes!r}")
    return errs


def check_demand_json(raw: str) -> list[str]:
    """核对 --demand-out 需求 JSON 的层、台数、硬约束。"""
    errs: list[str] = []
    try:
        data = json.loads(raw)
    except Exception as e:
        return [f"--demand-out 不是合法 JSON：{e}"]
    lines = data.get("lines")
    if not isinstance(lines, list) or len(lines) != 1:
        return [f"需求 JSON 应只有 1 层，实际 {lines!r}"]
    ln = lines[0]
    if ln.get("label") != EXPECT_MODEL:
        errs.append(f"层名应为 {EXPECT_MODEL}，实际 {ln.get('label')!r}")
    if ln.get("class") != "switch":
        errs.append(f"class 应为 switch，实际 {ln.get('class')!r}")
    if ln.get("qty") != 2:
        errs.append(f"台数应为 2，实际 {ln.get('qty')!r}")
    hard = {}
    for h in ln.get("hard") or []:
        if isinstance(h, dict) and "slot" in h:
            hard[h["slot"]] = h.get("at_least")
    for slot, want in (("copper_ports", 24.0), ("fiber_ports", 4.0)):
        if slot not in hard or float(hard[slot]) != want:
            errs.append(f"硬约束 {slot} 应 ≥{want:g}，实际 {hard.get(slot)!r}")
    notes = data.get("parse_notes") or []
    if any(EXPECT_REFUSE in str(n) for n in notes):
        errs.append(f"需求 JSON 不应出现 {EXPECT_REFUSE}：{notes!r}")
    return errs


def check_ppt_payloads(models_raw: str, demand_raw: str) -> list[str]:
    """核对 ppt 的 C 档拒答载荷：0 型号、0 需求层、两侧都带 E_NO_HEAD_TABLE。"""
    errs: list[str] = []
    try:
        m = json.loads(models_raw)
    except Exception as e:
        return [f"ppt --json 不是合法 JSON：{e}"]
    try:
        d = json.loads(demand_raw)
    except Exception as e:
        return [f"ppt --demand-out 不是合法 JSON：{e}"]
    if m.get("models") != []:
        errs.append(f"ppt 应无归槽型号，实际 {m.get('models')!r}")
    if not any(EXPECT_REFUSE in str(n) for n in (m.get("notes") or [])):
        errs.append(f"ppt --json notes 缺 {EXPECT_REFUSE}：{m.get('notes')!r}")
    if d.get("lines") != []:
        errs.append(f"ppt 需求 JSON 应 0 层，实际 {d.get('lines')!r}")
    if not any(EXPECT_REFUSE in str(n) for n in (d.get("parse_notes") or [])):
        errs.append(f"ppt parse_notes 缺 {EXPECT_REFUSE}：{d.get('parse_notes')!r}")
    return errs


def _run(path: Path) -> tuple[subprocess.CompletedProcess[str], Path, Path]:
    td = tempfile.TemporaryDirectory(prefix="ictwb-docfmt-")
    jpath = Path(td.name) / "models.json"
    dpath = Path(td.name) / "demand.json"
    p = subprocess.run(
        [str(BIN), str(path), "--json", str(jpath), "--demand-out", str(dpath)],
        cwd=ROOT, capture_output=True, text=True,
    )
    # Keep the temp dir alive until caller reads files via attached attribute.
    setattr(p, "_td", td)
    return p, jpath, dpath


def _base_checks(p: subprocess.CompletedProcess[str], expect_rc: int) -> list[str]:
    errs: list[str] = []
    if p.returncode != expect_rc:
        errs.append(f"退出码 {p.returncode}（期望 {expect_rc}）：stderr={p.stderr.strip()[:200]}")
    if "panicked at" in p.stdout or "panicked at" in p.stderr:
        errs.append("出现 panic")
    if "OCR" in p.stdout or "OCR" in p.stderr:
        errs.append(f"多格式入口不应走 OCR：stdout={p.stdout[:120]!r} stderr={p.stderr[:120]!r}")
    if "AnyDoc 解析失败" in p.stderr:
        errs.append(f"AnyDoc 未接受夹具：{p.stderr.strip()[:200]}")
    return errs


def check_format(ext: str) -> list[str]:
    path = FIX_DIR / f"sample.{ext}"
    if not path.is_file():
        return [f"缺少夹具 {path.relative_to(ROOT)}"]
    if not BIN.is_file():
        return [f"缺少可执行文件 {BIN.relative_to(ROOT)}（先 cargo test / cargo build）"]
    p, jpath, dpath = _run(path)
    td = getattr(p, "_td")
    try:
        if ext == "ppt":
            errs = _base_checks(p, 1)
            if "【表格】0 张，0 行" not in p.stdout:
                errs.append(f"stdout 应报「【表格】0 张，0 行」：{p.stdout.strip()[:160]!r}")
            if EXPECT_REFUSE not in p.stdout:
                errs.append(f"stdout 缺 {EXPECT_REFUSE}：{p.stdout.strip()[:160]!r}")
            if jpath.is_file() and dpath.is_file():
                errs += check_ppt_payloads(
                    jpath.read_text(encoding="utf-8"), dpath.read_text(encoding="utf-8")
                )
            else:
                errs.append("未写出 --json / --demand-out 结果")
            return errs
        errs = _base_checks(p, 0)
        if "【表格】1 张，2 行" not in p.stdout:
            errs.append(f"stdout 缺少「【表格】1 张，2 行」：{p.stdout.strip()[:160]!r}")
        if jpath.is_file():
            errs += check_models_json(jpath.read_text(encoding="utf-8"))
        else:
            errs.append("未写出 --json 结果")
        if dpath.is_file():
            errs += check_demand_json(dpath.read_text(encoding="utf-8"))
        else:
            errs.append("未写出 --demand-out 结果")
        return errs
    finally:
        td.cleanup()


def validate_payloads(models_raw: str, demand_raw: str) -> list[str]:
    """自证用：把校验逻辑从进程执行里拆出来，方便坏样例攻击。"""
    return check_models_json(models_raw) + check_demand_json(demand_raw)


def self_test() -> int:
    good_models = json.dumps({
        "models": [{"model": EXPECT_MODEL, "qty": EXPECT_QTY,
                    "slots": [{"slot": "copper_ports", "value": "24"},
                              {"slot": "fiber_ports", "value": "4"}],
                    "unresolved": 0, "unresolved_items": []}],
        "notes": [],
    }, ensure_ascii=False)
    good_demand = json.dumps({
        "lines": [{"label": EXPECT_MODEL, "class": "switch", "qty": 2,
                   "hard": [{"slot": "copper_ports", "at_least": 24},
                            {"slot": "fiber_ports", "at_least": 4}], "expect": []}],
        "parse_notes": ["需求 JSON：1 层（有设备词的行），0 项进「另需采购」"],
    }, ensure_ascii=False)
    ppt_models = json.dumps({
        "models": [], "notes": [f"整份文档没有任何「参数名 + 值」结构，无法归槽（{EXPECT_REFUSE}）"],
    }, ensure_ascii=False)
    ppt_demand = json.dumps({
        "lines": [], "parse_notes": [f"无法归槽（{EXPECT_REFUSE}）"],
    }, ensure_ascii=False)
    cases = [
        ("好样例", good_models, good_demand, False),
        ("少光口归槽", good_models.replace('"fiber_ports", "value": "4"', '"fiber_ports", "value": "0"'), good_demand, True),
        ("台数读错", good_models.replace('"qty": "2"', '"qty": "1"'), good_demand, True),
        ("需求层为空", good_models, json.dumps({"lines": [], "parse_notes": []}), True),
        ("硬约束缺电口", good_models, good_demand.replace('"copper_ports", "at_least": 24', '"copper_ports", "at_least": 8'), True),
        ("出现 C 档码", good_models, good_demand.replace("需求 JSON：1 层", EXPECT_REFUSE), True),
    ]
    fails = 0
    for name, m, d, should_fail in cases:
        got = validate_payloads(m, d)
        if should_fail and not got:
            print(f"  FAIL 坏样例没被拦住：{name}")
            fails += 1
        if not should_fail and got:
            print(f"  FAIL 好样例被误伤：{name} → {got}")
            fails += 1
    ppt_cases = [
        ("ppt 好拒答", ppt_models, ppt_demand, False),
        ("ppt 偷偷出型号", json.dumps({"models": [{"model": EXPECT_MODEL}], "notes": [EXPECT_REFUSE]}), ppt_demand, True),
        ("ppt 缺 C 档码", json.dumps({"models": [], "notes": []}), ppt_demand, True),
        ("ppt 需求层非空", ppt_models, json.dumps({"lines": [{"label": "x"}], "parse_notes": [EXPECT_REFUSE]}), True),
    ]
    for name, m, d, should_fail in ppt_cases:
        got = check_ppt_payloads(m, d)
        if should_fail and not got:
            print(f"  FAIL 坏样例没被拦住：{name}")
            fails += 1
        if not should_fail and got:
            print(f"  FAIL 好样例被误伤：{name} → {got}")
            fails += 1
    total = len(cases) + len(ppt_cases)
    if fails:
        print(f"doc_formats self-test: {total - fails}/{total} passed")
        return 1
    print(f"doc_formats self-test: {total}/{total} passed")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return self_test()
    bad: list[str] = []
    for ext in TABLE_FORMATS:
        errs = check_format(ext)
        if errs:
            bad.append(f"sample.{ext}: " + "；".join(errs))
        else:
            print(f"  sample.{ext}: ok（1 表 2 行，24 电口 + 4 光口，1 层需求）")
    ppt_errs = check_format("ppt")
    if ppt_errs:
        bad.append("sample.ppt: " + "；".join(ppt_errs))
    else:
        print("  sample.ppt: ok（AnyDoc 解析成功，0 表 → E_NO_HEAD_TABLE C 档拒答，PPT 前端无表格模型）")
    if bad:
        print("DOC_FORMATS_FAIL：多格式夹具回归未通过")
        for b in bad:
            print("  - " + b)
        return 1
    print(
        f"DOC_FORMATS_OK：{len(TABLE_FORMATS)} 种表格格式（{', '.join(TABLE_FORMATS)}）走真实 "
        f"parse_doc_table → 同一需求 JSON；ppt 解析成功并如实 C 档拒答"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
