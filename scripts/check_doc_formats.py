#!/usr/bin/env python3
"""M3 多格式文档固定夹具回归门禁（D-626 / M3 第 2 项）。

走真实入口 `parse_doc_table`（AnyDoc → doc.rs 切表 → tables_to_demand → 需求 JSON），
逐个喂 `fixtures/doc_formats/sample.*`，断言：
  ① 退出码 0、无 panic、不出现 OCR / 托管兜底提示；
  ② `--json`：仅 1 个型号「接入交换机」，数量 2，归槽 24 电口 + 4 光口，无待人工；
  ③ `--demand-out`：1 层 switch，台数 2，硬约束 24 电口 + 4 光口，无 E_NO_HEAD_TABLE。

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
# 已覆盖且可稳定生成的格式（旧二进制 doc/ppt/xls 见 fixtures/doc_formats/README.md）
FORMATS = ["docx", "pptx", "xlsx", "csv", "pdf"]
EXPECT_MODEL = "接入交换机"
EXPECT_QTY = "2"
EXPECT_SLOTS = {"copper_ports": "24", "fiber_ports": "4"}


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
    if any("E_NO_HEAD_TABLE" in str(n) for n in notes):
        errs.append(f"不应出现 E_NO_HEAD_TABLE：{notes!r}")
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
    if any("E_NO_HEAD_TABLE" in str(n) for n in notes):
        errs.append(f"需求 JSON 不应出现 E_NO_HEAD_TABLE：{notes!r}")
    return errs


def check_one(ext: str) -> list[str]:
    path = FIX_DIR / f"sample.{ext}"
    if not path.is_file():
        return [f"缺少夹具 {path.relative_to(ROOT)}"]
    if not BIN.is_file():
        return [f"缺少可执行文件 {BIN.relative_to(ROOT)}（先 cargo test / cargo build）"]
    errs: list[str] = []
    with tempfile.TemporaryDirectory(prefix="ictwb-docfmt-") as td:
        jpath = Path(td) / "models.json"
        dpath = Path(td) / "demand.json"
        p = subprocess.run(
            [str(BIN), str(path), "--json", str(jpath), "--demand-out", str(dpath)],
            cwd=ROOT, capture_output=True, text=True,
        )
        if p.returncode != 0:
            errs.append(f"退出码 {p.returncode}（期望 0）：stderr={p.stderr.strip()[:200]}")
        if "panicked at" in p.stdout or "panicked at" in p.stderr:
            errs.append("出现 panic")
        if "OCR" in p.stdout or "OCR" in p.stderr:
            errs.append(f"多格式入口不应走 OCR：stdout={p.stdout[:120]!r} stderr={p.stderr[:120]!r}")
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
    cases = [
        ("好样例", good_models, good_demand, False),
        ("少光口归槽", good_models.replace('"fiber_ports", "value": "4"', '"fiber_ports", "value": "0"'), good_demand, True),
        ("台数读错", good_models.replace('"qty": "2"', '"qty": "1"'), good_demand, True),
        ("需求层为空", good_models, json.dumps({"lines": [], "parse_notes": []}), True),
        ("硬约束缺电口", good_models, good_demand.replace('"copper_ports", "at_least": 24', '"copper_ports", "at_least": 8'), True),
        ("出现 C 档码", good_models, good_demand.replace("需求 JSON：1 层", "E_NO_HEAD_TABLE"), True),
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
    total = len(cases)
    if fails:
        print(f"doc_formats self-test: {total - fails}/{total} passed")
        return 1
    print(f"doc_formats self-test: {total}/{total} passed")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return self_test()
    bad: list[str] = []
    for ext in FORMATS:
        errs = check_one(ext)
        if errs:
            bad.append(f"sample.{ext}: " + "；".join(errs))
        else:
            print(f"  sample.{ext}: ok（1 表 2 行，24 电口 + 4 光口，1 层需求）")
    if bad:
        print("DOC_FORMATS_FAIL：多格式夹具回归未通过")
        for b in bad:
            print("  - " + b)
        return 1
    print(f"DOC_FORMATS_OK：{len(FORMATS)} 种格式（{', '.join(FORMATS)}）走真实 parse_doc_table → 需求 JSON 全一致")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
