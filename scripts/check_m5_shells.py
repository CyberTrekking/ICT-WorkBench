#!/usr/bin/env python3
"""M5 双 UI 壳门禁：只读垂直切片 + 两版共用 core + UI 零业务逻辑。

用法：
    python3 scripts/check_m5_shells.py --self-test   # 判据自检（干净/注入网络或库访问都要判准）
    python3 scripts/check_m5_shells.py --static      # 静态门禁（接 ci_local，不依赖 npm/cargo 构建）
    python3 scripts/check_m5_shells.py --full        # 全量：静态 + core FFI + 绑定同步 + Swift + Tauri

为什么分开：
    --static 只读仓库，可在任何环境跑；--full 需要本机 Xcode/Swift、cargo 缓存与
    ui-tauri/node_modules（锁定依赖由 package-lock.json 管，不在 CI 里临时联网装包）。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

SHELL_DIRS = [
    "ui-macos/Sources/ICTWorkBench",
    "ui-macos/Sources/ICTWorkBenchKit",
    "ui-macos/Tests",
    "ui-tauri/src",
    "ui-tauri/src-tauri/src",
]
REQUIRED = [
    "core/ffi/src/lib.rs",
    "ui-macos/Package.swift",
    "ui-macos/Sources/ICTWorkBench/ContentView.swift",
    "ui-macos/Sources/ICTWorkBenchKit/EngineStatusModel.swift",
    "ui-macos/Sources/ICTWorkBenchKit/DemandPreviewModel.swift",
    "ui-macos/Sources/ICTWorkBenchKit/WorkbenchModels.swift",
    "ui-macos/Tests/ICTWorkBenchTests/WorkbenchTests.swift",
    "ui-macos/Tests/ICTWorkBenchTests/CrossBindingTests.swift",
    "core/ingest/src/plan_preview.rs",
    "ui-macos/Sources/ICTWorkBenchFFI/ictwb_ffi.swift",
    "ui-macos/Sources/ictwb_ffiFFI/include/module.modulemap",
    "ui-tauri/package.json",
    "ui-tauri/package-lock.json",
    "ui-tauri/src/App.svelte",
    "ui-tauri/src/lib/preview.js",
    "ui-tauri/src/lib/workbench.js",
    "ui-tauri/tests/workbench.test.mjs",
    "ui-tauri/src-tauri/src/lib.rs",
    "ui-tauri/src-tauri/Cargo.toml",
    "ui-tauri/src-tauri/tauri.conf.json",
]
# 壳层只允许把 core 结果排成展示；不得自己读库、联网、实现业务规则。
FORBIDDEN = [
    (
        re.compile(
            r"URLSession|URLRequest|NWConnection|Network\.framework|https?://|fetch\s*\(|"
            r"WebSocket|XMLHttpRequest|sendBeacon|@tauri-apps/plugin-http|tauri_plugin_http",
            re.I,
        ),
        "壳层出现网络访问",
    ),
    (re.compile(r"sqlite|rusqlite|ictwb_db|(?:^|[;'\"\s])SELECT\s+(?:(?!<select)[\s\S])*?\bFROM\b", re.I), "壳层直接访问数据库 / SQL"),
    (
        re.compile(
            r"\b(?:hyper|socket2|reqwest|ureq|tonic|axum|warp)\b|std::net|TcpStream", re.I
        ),
        "壳层引入网络或数据库依赖",
    ),
    (
        re.compile(
            r"over_penalty|Score\s*=|coverage\s*[-+]|plan_all_tiers|judge_all|pick_tier|"
            r"choose_tier|select_model|hard_constraint\s*\(",
            re.I,
        ),
        "壳层实现打分 / 业务规则",
    ),
]
FORBIDDEN_PACKAGES = {
    "@tauri-apps/plugin-http",
    "@tauri-apps/plugin-sql",
    "axios",
    "better-sqlite3",
    "node-fetch",
    "socket.io-client",
    "sql.js",
    "ws",
}
SCAN_SUFFIXES = {".swift", ".rs", ".ts", ".svelte", ".js", ".css", ".html"}


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def scan_text(text: str) -> list[str]:
    hits = []
    for pat, why in FORBIDDEN:
        if pat.search(text):
            hits.append(why)
    return sorted(set(hits))


def check_static(root: Path = ROOT) -> list[str]:
    errors: list[str] = []
    for rel in REQUIRED:
        if not (root / rel).is_file():
            errors.append(f"缺少 M5 骨架文件：{rel}")
    if errors:
        return errors

    # 原型本体一字不动（R-19）：以 prototype-integrity.yaml 的基线为准。
    integrity = (root / "contracts/prototype-integrity.yaml").read_text(encoding="utf-8")
    m = re.search(r"^\s*sha256:\s*([0-9a-f]{64})", integrity, re.M)
    if not m:
        errors.append("prototype-integrity.yaml 读不到 sha256")
    else:
        actual = sha256(root / "prototype/index.html")
        if actual != m.group(1):
            errors.append("prototype/index.html 哈希与基线不符（R-19：不得改原型本体）")

    # 双壳必须调用同一 core 只读函数，且壳内不得自己读库 / 联网 / 写规则。
    swift_view = (root / "ui-macos/Sources/ICTWorkBench/ContentView.swift").read_text(encoding="utf-8")
    swift_model = (root / "ui-macos/Sources/ICTWorkBenchKit/EngineStatusModel.swift").read_text(encoding="utf-8")
    swift_preview = (root / "ui-macos/Sources/ICTWorkBenchKit/DemandPreviewModel.swift").read_text(encoding="utf-8")
    swift_wb = (root / "ui-macos/Sources/ICTWorkBenchKit/WorkbenchModels.swift").read_text(encoding="utf-8")
    tauri_lib = (root / "ui-tauri/src-tauri/src/lib.rs").read_text(encoding="utf-8")
    tauri_app = (root / "ui-tauri/src/App.svelte").read_text(encoding="utf-8")
    if "engineStatus()" not in swift_model:
        errors.append("Swift 壳未调用 core 的 engineStatus()")
    if "parseDemandPreview(text:" not in swift_preview:
        errors.append("Swift 壳未调用 core 的 parseDemandPreview(text:)")
    if "core_ffi::engine_status()" not in tauri_lib:
        errors.append("Tauri 命令层未调用 core 的 engine_status()")
    if "core_ffi::parse_demand_preview(" not in tauri_lib:
        errors.append("Tauri 命令层未调用 core 的 parse_demand_preview()")
    if "invoke('engine_status')" not in tauri_app:
        errors.append("Svelte 壳未通过 invoke 调用 engine_status")
    if "invoke('parse_demand_preview'" not in tauri_app:
        errors.append("Svelte 壳未通过 invoke 调用 parse_demand_preview")
    if "engineStatus()" not in swift_view and "EngineStatus" not in swift_view:
        errors.append("Swift 视图未消费 EngineStatus")
    if "DemandPreview" not in swift_view:
        errors.append("Swift 视图未消费 DemandPreview")
    if "engineStatus()" not in swift_wb and "engineStatus()" not in swift_view:
        errors.append("Swift 壳未调用 core 的 engineStatus()")
    if "settingsSnapshot()" not in swift_wb or "librarySnapshot()" not in swift_wb:
        errors.append("Swift 工作台模型未调用 settingsSnapshot()/librarySnapshot()")
    has_plan_call = (
        "planPreview(text:" in swift_wb
        or "planPreviewWithBroadband(" in swift_wb
        or "planPreviewWithRefinement(" in swift_wb
    )
    has_export_call = (
        "exportPlanCsv(text:" in swift_wb
        or "exportPlanCsvWithBroadband(" in swift_wb
        or "exportPlanCsvWithRefinement(" in swift_wb
    )
    if not has_plan_call or not has_export_call:
        errors.append("Swift 工作台模型未调用 planPreview/exportPlanCsv（含 WithBroadband / WithRefinement 入口）")
    for core_fn in ("settings_snapshot", "library_snapshot", "plan_preview", "export_plan_csv", "cross_binding_probe"):
        if core_fn not in tauri_lib:
            errors.append(f"Tauri 命令层未覆盖 core 的 {core_fn}")
    for core_fn in ("settings_snapshot", "library_snapshot", "plan_preview", "export_plan_csv"):
        if f"invoke('{core_fn}'" not in tauri_app:
            errors.append(f"Svelte 壳未通过 invoke 调用 {core_fn}")

    for rel_dir in SHELL_DIRS:
        base = root / rel_dir
        if not base.is_dir():
            continue
        for p in sorted(base.rglob("*")):
            if not p.is_file() or p.suffix not in SCAN_SUFFIXES:
                continue
            try:
                text = p.read_text(encoding="utf-8", errors="ignore")
            except OSError as exc:
                errors.append(f"读取失败 {p.relative_to(root)}: {exc}")
                continue
            for why in scan_text(text):
                errors.append(f"{p.relative_to(root)}: {why}")

    # 依赖方向：壳只依赖 FFI 入口，不把数据库 / 抓取 crate 拉进 UI 层。
    tauri_cargo = (root / "ui-tauri/src-tauri/Cargo.toml").read_text(encoding="utf-8")
    if "ictwb-ffi" not in tauri_cargo:
        errors.append("Tauri 壳未依赖 ictwb-ffi")
    for forbidden_crate in ("ictwb-db", "ictwb-ingest", "ictwb-fetch", "rusqlite"):
        if forbidden_crate in tauri_cargo:
            errors.append(f"Tauri 壳直接依赖业务 crate：{forbidden_crate}")
    try:
        pkg = json.loads((root / "ui-tauri/package.json").read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001
        errors.append(f"ui-tauri/package.json 读取失败：{exc}")
        pkg = {}
    deps = {}
    for section in ("dependencies", "devDependencies", "optionalDependencies"):
        if isinstance(pkg.get(section), dict):
            deps.update(pkg[section])
    for bad_pkg in sorted(FORBIDDEN_PACKAGES & set(deps)):
        errors.append(f"ui-tauri/package.json 引入禁用网络/数据库依赖：{bad_pkg}")

    # 生成绑定必须含双壳共享的只读类型与函数。
    binding = (root / "ui-macos/Sources/ICTWorkBenchFFI/ictwb_ffi.swift").read_text(encoding="utf-8")
    if "public struct EngineStatus" not in binding or "public func engineStatus()" not in binding:
        errors.append("Swift 绑定缺少 EngineStatus / engineStatus()")
    if (
        "public struct DemandPreview" not in binding
        or "public func parseDemandPreview(text: String)" not in binding
    ):
        errors.append("Swift 绑定缺少 DemandPreview / parseDemandPreview(text:)")
    return errors


def run(cmd: list[str], cwd: Path) -> None:
    env = os.environ.copy()
    env["PATH"] = f"{Path.home() / '.cargo/bin'}:/opt/homebrew/bin:" + env.get("PATH", "")
    print(f"[m5] $ {' '.join(cmd)}  (cwd={cwd.relative_to(ROOT) if cwd.is_relative_to(ROOT) else cwd})")
    subprocess.run(cmd, cwd=cwd, env=env, check=True)


def check_bindings_in_sync() -> None:
    tmp_parent = ROOT / "临时"
    tmp_parent.mkdir(exist_ok=True)
    tmp = Path(tempfile.mkdtemp(prefix="m5-bindgen-", dir=tmp_parent))
    try:
        run(
            [
                "cargo", "run", "--offline", "-q", "-p", "ictwb-ffi",
                "--bin", "uniffi-bindgen", "--", "generate",
                "--library", str(ROOT / "target/debug/libictwb_ffi.dylib"),
                "--language", "swift", "--out-dir", str(tmp),
            ],
            ROOT,
        )
        pairs = [
            (tmp / "ictwb_ffi.swift", ROOT / "ui-macos/Sources/ICTWorkBenchFFI/ictwb_ffi.swift"),
            (tmp / "ictwb_ffiFFI.h", ROOT / "ui-macos/Sources/ictwb_ffiFFI/include/ictwb_ffiFFI.h"),
            (tmp / "ictwb_ffiFFI.modulemap", ROOT / "ui-macos/Sources/ictwb_ffiFFI/include/module.modulemap"),
        ]
        for got, want in pairs:
            if got.read_text(encoding="utf-8") != want.read_text(encoding="utf-8"):
                raise SystemExit(f"FFI 绑定与生成物不同步：{want.relative_to(ROOT)}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def check_full() -> None:
    errors = check_static()
    if errors:
        for e in errors:
            print(f"FAIL  {e}")
        raise SystemExit(1)

    run(["cargo", "test", "--offline", "-p", "ictwb-ffi", "-q"], ROOT)
    run(["cargo", "build", "--offline", "-p", "ictwb-ffi", "-q"], ROOT)
    check_bindings_in_sync()
    print("PASS  core/ffi 只读接口 + Swift 绑定同步")

    run(["swift", "test"], ROOT / "ui-macos")
    run(["swift", "build"], ROOT / "ui-macos")
    print("PASS  ui-macos 壳构建与 Swift Testing")

    node_modules = ROOT / "ui-tauri/node_modules"
    if not node_modules.is_dir():
        raise SystemExit(
            "FAIL  ui-tauri/node_modules 不存在；请先在 ui-tauri 执行 npm ci（package-lock.json 已锁版本）"
        )
    run(["npm", "test", "--silent"], ROOT / "ui-tauri")
    run(["npm", "run", "build", "--silent"], ROOT / "ui-tauri")
    run(["cargo", "test", "--offline", "-q"], ROOT / "ui-tauri/src-tauri")
    print("PASS  ui-tauri 壳（Svelte 5 + Tauri 2 命令层）构建与测试")


def self_test() -> None:
    ok = True
    bad_cases = [
        ("const x = await fetch('https://example.invalid');\n", "注入网络访问（fetch）"),
        ("let s = URLSession.shared\n", "注入网络访问（URLSession）"),
        ("let c = NWConnection(host: h, port: p, using: .tcp)\n", "注入网络访问（Network）"),
        ("use hyper::Client;\n", "注入网络客户端依赖（hyper）"),
        ("const rows = preview.lines.map((l) => String(l.qty));\n", "干净展示代码"),
        ("const text = constraintLabel(item);\n", "干净约束文案映射"),
        ("<select value={roleFilter} aria-label=\"按角色筛选\"></select>\n", "干净 Svelte select 标签"),
    ]
    for text, name in bad_cases[:4]:
        if not scan_text(text):
            print(f"FAIL  {name}应被拦")
            ok = False
        else:
            print(f"PASS  {name}被拦")
    for text, name in bad_cases[4:]:
        if scan_text(text):
            print(f"FAIL  {name}不应误拦：{scan_text(text)}")
            ok = False
        else:
            print(f"PASS  {name}不误拦")
    for text, name in [
        ("const x = await fetch('https://example.invalid');\n", "负向：fetch"),
        ("const x = 1; SELECT * FROM sku;\n", "负向：SQL"),
        ("const x = select_model(candidates);\n", "负向：业务选型"),
        ("let x = score + over_penalty\n", "负向：打分"),
        ("const x = plan_all_tiers(demand);\n", "负向：整网业务"),
    ]:
        if not scan_text(text):
            print(f"FAIL  {name}应被拦")
            ok = False
        else:
            print(f"PASS  {name}被拦")

    # 静态检查对禁用 npm 依赖敏感。
    with tempfile.TemporaryDirectory(prefix="m5-selftest-", dir=ROOT / "临时") as td:
        root = Path(td)
        for rel in REQUIRED:
            dst = root / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            if rel == "ui-macos/Sources/ICTWorkBench/ContentView.swift":
                dst.write_text("import SwiftUI\n// EngineStatus DemandPreview engineStatus()\n", encoding="utf-8")
            elif rel == "ui-macos/Sources/ICTWorkBenchKit/EngineStatusModel.swift":
                dst.write_text("// engineStatus()\n", encoding="utf-8")
            elif rel == "ui-macos/Sources/ICTWorkBenchKit/DemandPreviewModel.swift":
                dst.write_text("// parseDemandPreview(text:\n", encoding="utf-8")
            elif rel == "ui-macos/Sources/ICTWorkBenchKit/WorkbenchModels.swift":
                dst.write_text("// settingsSnapshot() librarySnapshot() planPreview(text: exportPlanCsv(text:\n", encoding="utf-8")
            elif rel == "ui-tauri/src-tauri/src/lib.rs":
                dst.write_text("// core_ffi::engine_status()\n// core_ffi::parse_demand_preview(\n// settings_snapshot library_snapshot plan_preview export_plan_csv cross_binding_probe\n", encoding="utf-8")
            elif rel == "ui-tauri/src/App.svelte":
                dst.write_text("// invoke('engine_status')\n// invoke('parse_demand_preview')\n// invoke('settings_snapshot' invoke('library_snapshot' invoke('plan_preview' invoke('export_plan_csv'\n", encoding="utf-8")
            elif rel == "ui-tauri/src-tauri/Cargo.toml":
                dst.write_text("[dependencies]\nictwb-ffi = { path = '../../core/ffi' }\n", encoding="utf-8")
            elif rel == "ui-macos/Sources/ICTWorkBenchFFI/ictwb_ffi.swift":
                dst.write_text(
                    "public struct EngineStatus {}\npublic func engineStatus() {}\n"
                    "public struct DemandPreview {}\npublic func parseDemandPreview(text: String) {}\n",
                    encoding="utf-8",
                )
            elif rel == "ui-tauri/package.json":
                dst.write_text('{"dependencies":{"@tauri-apps/api":"2.13.0"}}\n', encoding="utf-8")
            elif rel == "ui-tauri/package-lock.json":
                dst.write_text("{}\n", encoding="utf-8")
            else:
                dst.write_text("", encoding="utf-8")
        (root / "contracts").mkdir(parents=True, exist_ok=True)
        (root / "prototype").mkdir(parents=True, exist_ok=True)
        (root / "prototype/index.html").write_text("prototype\n", encoding="utf-8")
        (root / "contracts/prototype-integrity.yaml").write_text(
            f"sha256: {sha256(root / 'prototype/index.html')}\n", encoding="utf-8"
        )
        static_errors = check_static(root)
        if static_errors:
            print("FAIL  自检干净样本不应报错：", static_errors)
            ok = False
        else:
            print("PASS  自检干净样本通过")
        (root / "ui-tauri/package.json").write_text(
            '{"dependencies":{"@tauri-apps/api":"2.13.0","axios":"1.0.0"}}\n', encoding="utf-8"
        )
        if not any("禁用网络/数据库依赖" in e for e in check_static(root)):
            print("FAIL  注入禁用 npm 依赖应判红")
            ok = False
        else:
            print("PASS  注入禁用 npm 依赖判红")
        (root / "ui-tauri/package.json").write_text('{"dependencies":{"@tauri-apps/api":"2.13.0"}}\n', encoding="utf-8")
        (root / "prototype/index.html").write_text("changed\n", encoding="utf-8")
        if not any("哈希" in e for e in check_static(root)):
            print("FAIL  原型被改应判红")
            ok = False
        else:
            print("PASS  原型被改判红")
    raise SystemExit(0 if ok else 1)


def main() -> int:
    ap = argparse.ArgumentParser()
    group = ap.add_mutually_exclusive_group()
    group.add_argument("--self-test", action="store_true")
    group.add_argument("--static", action="store_true")
    group.add_argument("--full", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        self_test()
    if args.full:
        check_full()
        print("PASS  M5 双 UI 壳全量检查")
        return 0
    errors = check_static()
    if errors:
        for e in errors:
            print(f"FAIL  {e}")
        return 1
    print("PASS  M5 双 UI 壳静态检查（骨架 / 共用 core / 零业务逻辑 / 原型未改）")
    return 0


if __name__ == "__main__":
    sys.exit(main())