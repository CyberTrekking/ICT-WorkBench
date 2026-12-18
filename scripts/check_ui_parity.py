#!/usr/bin/env python3
"""UI 契约双壳对拍门禁（P-04）：
- must / replaced 条目必须在 A 版 SwiftUI 源码与 B 版 Svelte 源码同时有落点标记；
- removed 条目（UI-S01 / UI-S03）两版均不得渲染控件，只允许只读替代说明；
- replaced 条目逐条挂 better-alt / 等价性证据指针，指针指向的文件与关键词必须真实存在。

用法：
  python3 scripts/check_ui_parity.py --static
  python3 scripts/check_ui_parity.py --self-test
"""
from __future__ import annotations

import argparse
import re
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONTRACT = "contracts/ui-contract.yaml"
SWIFT_DIRS = ["ui-macos/Sources/ICTWorkBench", "ui-macos/Sources/ICTWorkBenchKit"]
SVELTE_DIR = "ui-tauri/src"
SWIFT_EXTS = {".swift"}
SVELTE_EXTS = {".svelte", ".js"}

# replaced 条目：better-alt / 等价性证据指针（文件:关键词）
REPLACED_EVIDENCE = {
    "UI-G06": [
        ("ui-macos/Sources/ICTWorkBench/ContentView.swift", "modelSwitchingAllowed"),
        ("ui-macos/Sources/ICTWorkBench/ContentView.swift", ".disabled(true)"),
        ("ui-tauri/src/App.svelte", "model_switching_allowed"),
        ("ui-tauri/src/App.svelte", "disabled"),
    ],
    "UI-L02": [
        ("ui-macos/Sources/ICTWorkBench/ContentView.swift", "ictwb.library.priceSource"),
        ("ui-tauri/src/App.svelte", "PRICE_SOURCES"),
        ("ui-tauri/src/lib/workbench.js", "ictwb.library.priceSource"),
        ("ui-tauri/tests/workbench.test.mjs", "价格列来源切换"),
    ],
    "UI-M03": [
        ("ui-macos/Sources/ICTWorkBench/ContentView.swift", "无网络获取"),
        ("ui-macos/Sources/ICTWorkBench/ContentView.swift", "无凭据"),
        ("ui-tauri/src/App.svelte", "无网络获取"),
        ("ui-tauri/src/App.svelte", "无凭据"),
    ],
    "UI-S02": [
        ("ui-macos/Sources/ICTWorkBench/ContentView.swift", "接口保留"),
        ("ui-tauri/src/App.svelte", "接口保留"),
        ("core/ffi/src/lib.rs", "未启用"),
    ],
}

# removed 条目：两版都只允许只读替代说明，不得出现可交互控件标记
REMOVED_ALT_NOTE = {
    "UI-S01": ("替代说明：模型随包只读", "本页不提供管理控件", "只读说明"),
    "UI-S03": ("替代说明：阈值由 config 承载", "本页不展示调节控件", "只读说明"),
}


def parse_contract(text: str) -> list[dict]:
    items = []
    in_items = False
    cur: dict | None = None
    for line in text.splitlines():
        if line.startswith("items:"):
            in_items = True
            continue
        if in_items and (line.startswith("freeze:") or (line and not line.startswith(" "))):
            break
        if not in_items:
            continue
        m = re.match(r"^\s*-\s+id:\s*(\S+)\s*$", line)
        if m:
            if cur:
                items.append(cur)
            cur = {"id": m.group(1)}
            continue
        if cur is not None:
            m = re.match(r"^\s{4}([a-z_]+):\s*(.*)$", line)
            if m:
                cur[m.group(1)] = m.group(2).strip().strip('"')
    if cur:
        items.append(cur)
    return items


def collect_sources(root: Path, dirs: list[str], exts: set[str]) -> dict[str, str]:
    out: dict[str, str] = {}
    for d in dirs:
        p = root / d
        if not p.exists():
            continue
        for f in sorted(p.rglob("*")):
            if f.is_file() and f.suffix in exts:
                out[f.relative_to(root).as_posix()] = f.read_text(encoding="utf-8", errors="replace")
    return out


def has_marker(text: str, item_id: str, kind: str) -> bool:
    if kind == "swift":
        pat = rf'accessibilityIdentifier\("{re.escape(item_id)}"\)'
    else:
        pat = rf'data-ui="{re.escape(item_id)}"'
    return re.search(pat, text) is not None


def check(root: Path) -> list[str]:
    errors: list[str] = []
    cpath = root / CONTRACT
    if not cpath.exists():
        return [f"缺少契约 {CONTRACT}"]
    items = parse_contract(cpath.read_text(encoding="utf-8"))
    if not items:
        return ["契约未解析出条目"]
    swift = collect_sources(root, SWIFT_DIRS, SWIFT_EXTS)
    svelte = collect_sources(root, [SVELTE_DIR], SVELTE_EXTS)
    if not swift or not svelte:
        return [f"壳层源码缺失：swift={len(swift)} svelte={len(svelte)}"]
    swift_all = "\n".join(swift.values())
    svelte_all = "\n".join(svelte.values())

    must_like = [it for it in items if it.get("classification") in ("must", "replaced")]
    removed = [it for it in items if it.get("classification") == "removed"]
    for it in must_like:
        iid = it["id"]
        if not has_marker(swift_all, iid, "swift"):
            errors.append(f"{iid}（{it.get('classification')}）在 A 版 SwiftUI 无落点")
        if not has_marker(svelte_all, iid, "svelte"):
            errors.append(f"{iid}（{it.get('classification')}）在 B 版 Svelte 无落点")

    for it in removed:
        iid = it["id"]
        if has_marker(swift_all, iid, "swift"):
            errors.append(f"{iid}（removed）A 版仍渲染该控件标记")
        if has_marker(svelte_all, iid, "svelte"):
            errors.append(f"{iid}（removed）B 版仍渲染该控件标记")
        if iid in REMOVED_ALT_NOTE:
            _, swift_kw, svelte_kw = REMOVED_ALT_NOTE[iid]
            if swift_kw not in swift_all:
                errors.append(f"{iid}（removed）A 版缺少只读替代说明：{swift_kw}")
            if svelte_kw not in svelte_all:
                errors.append(f"{iid}（removed）B 版缺少只读替代说明：{svelte_kw}")
        for bad in ("下载模型", "导入模型", "卸载模型", "设为当前模型"):
            if bad in swift_all or bad in svelte_all:
                # 只禁止作为控件文案出现；说明性文案不含这些短语
                errors.append(f"{iid}（removed）壳层出现旧控件文案：{bad}")

    item_ids = {it["id"] for it in items}
    for iid, refs in REPLACED_EVIDENCE.items():
        if iid not in item_ids:
            continue
        for rel, kw in refs:
            f = root / rel
            if not f.exists():
                errors.append(f"{iid}（replaced）证据指针文件不存在：{rel}")
            elif kw not in f.read_text(encoding="utf-8", errors="replace"):
                errors.append(f"{iid}（replaced）证据指针未命中：{rel} :: {kw}")

    # replaced 条目必须在契约里写明 parity 行为断言
    for it in items:
        if it.get("classification") == "replaced" and "行为断言" not in it.get("parity", ""):
            errors.append(f"{it['id']}（replaced）parity 缺少行为断言")

    print(f"UI 契约：must+replaced={len(must_like)} removed={len(removed)}")
    for iid, refs in REPLACED_EVIDENCE.items():
        print(f"  {iid} better-alt / 证据指针 {len(refs)} 条")
    return errors


def self_test() -> int:
    base_contract = """contract_id: ui-contract
items:
  - id: UI-A01
    feature: x
    classification: must
    parity: "A=B"
  - id: UI-R01
    feature: y
    classification: replaced
    parity: "A=B（行为断言：只读）"
  - id: UI-X01
    feature: z
    classification: removed
    parity: "A=B（行为断言：不渲染）"
freeze:
  items_count: 3
"""
    cases = []
    with tempfile.TemporaryDirectory() as td:
        root = Path(td)
        (root / "contracts").mkdir(parents=True)
        (root / "ui-macos/Sources/ICTWorkBench").mkdir(parents=True)
        (root / "ui-macos/Sources/ICTWorkBenchKit").mkdir(parents=True)
        (root / "ui-tauri/src").mkdir(parents=True)
        (root / CONTRACT).write_text(base_contract, encoding="utf-8")
        (root / "ui-macos/Sources/ICTWorkBench/ContentView.swift").write_text(
            'VStack{}.accessibilityIdentifier("UI-A01")\n.accessibilityIdentifier("UI-R01")\nText("本页不提供管理控件")',
            encoding="utf-8")
        (root / "ui-tauri/src/App.svelte").write_text(
            '<div data-ui="UI-A01"></div><div data-ui="UI-R01"></div><span>只读说明</span>',
            encoding="utf-8")
        cases.append(("正例双壳齐全", check(root), 0))
        (root / "ui-tauri/src/App.svelte").write_text(
            '<div data-ui="UI-A01"></div><span>只读说明</span>', encoding="utf-8")
        cases.append(("反例缺 must 落点", check(root), 1))
        (root / "ui-tauri/src/App.svelte").write_text(
            '<div data-ui="UI-A01"></div><div data-ui="UI-R01"></div><div data-ui="UI-X01"></div><span>只读说明</span>',
            encoding="utf-8")
        cases.append(("反例 removed 仍渲染", check(root), 1))
    ok = True
    for name, errs, want_fail in cases:
        failed = len(errs) > 0
        if failed != bool(want_fail):
            ok = False
            print(f"SELFTEST FAIL {name}: errs={errs}")
        else:
            print(f"SELFTEST PASS {name}" + (f" -> {errs[0]}" if errs else ""))
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--static", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    errs = check(ROOT)
    if errs:
        for e in errs:
            print("FAIL " + e)
        print(f"RESULT FAIL {len(errs)}")
        return 1
    print("RESULT PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
