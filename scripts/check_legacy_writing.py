#!/usr/bin/env python3
"""R-26 / 3.12「过时写法黑名单」机检器。

背景（盲审 D2 R1）：R-26 此前是**纯纸面条款**——全仓没有任何脚本在执行这条红线，
任何人写 `DispatchQueue.main.async` 或 `ObservableObject` 都不会被拦。

本脚本只做静态文本扫描，不判断语义正确性，命中即 rc=1：
- 扫 core/**/*.rs、ui-tauri/**/*.{ts,tsx,js,jsx,css}（A 版 Swift 已删除；历史 Swift 规则保留仅用于自测）
- 黑名单来自 AGENTS.md 3.12 表格；新增条目请同时改两边，不要只改这里
- 允许显式豁免：行尾写 `// legacy-ok: 原因` 或在文件头写 `legacy-scan: off`

用法：
    python3 scripts/check_legacy_writing.py            # 扫真实源码
    python3 scripts/check_legacy_writing.py --self-test # 自检（造样例，验命中与豁免）
"""
import argparse
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# (正则, 语言组, 说明) —— 语言组：rs / swift / js 任意组合
RULES = [
    (r"DispatchQueue\.main\.async", "swift", "Swift 并发：改用 async/await + @MainActor"),
    (r"\bObservableObject\b", "swift", "SwiftUI：改用 @Observable（Observation）"),
    (r"@Published\b", "swift", "SwiftUI：改用 @Observable + @State/@Bindable"),
    (r"\bPreviewProvider\b", "swift", "SwiftUI：改用 #Preview"),
    (r"\bNavigationView\b", "swift", "SwiftUI：改用 NavigationStack / NavigationSplitView"),
    (r"\bXCTest\b", "swift", "测试：改用 Swift Testing（@Test / #expect）"),
    (r"\bexport\s+let\b", "js", "Svelte：改用 Svelte 5 $props()"),
    (r"\bon:click\b", "js", "Svelte：改用原生 onclick"),
    (r"\brequire\s*\(", "js", "TS/Node：改用 ESM import"),
    (r"@ts-ignore", "js", "TS：改用 unknown + narrowing"),
    (r"!important", "js", "CSS：改用 @layer / 提高选择器特异度"),
    (r"\bjQuery\b", "js", "工程：不引入 jQuery"),
    (r"\bElectron\b", "js", "工程：用 Tauri 2 系统 WebView，不内置 Chromium"),
    (r"edition\s*=\s*\"(2015|2018)\"", "rs", "Rust：edition 2024"),
    (r"std::sync::Mutex", "rs", "Rust：async 中用 tokio::sync::Mutex"),
]

EXTS = {
    ".rs": "rs",
    ".swift": "swift",
    ".ts": "js",
    ".tsx": "js",
    ".svelte": "js",
    ".js": "js",
    ".css": "js",
}
SCAN_DIRS = ["core", "ui-tauri"]
# 构建缓存 / 依赖安装目录不是源码：SwiftPM 的 .build、Tauri 的 target、npm 的 node_modules
# 会生成带 XCTest / require 的中间文件，扫进来会把干净源码误判成过时写法。
SKIP_DIRS = {".build", ".swiftpm", "node_modules", "dist", "target"}
# 第三方原样入库目录：D-915 规定 `ui-tauri/src/components/liquid-glass/` 与上游
# 字节一致、不得本地改动，因此不能用本仓的 R-26 注释豁免去改它；第三方源码不属于本仓写法。
SKIP_REL_PREFIXES = ("ui-tauri/src/components/liquid-glass",)
# legacy-ok 豁免只许下降不许上升：新代码不得再新增豁免（D-915 残余收口）。
LEGACY_OK_BASELINE = 43
LEGACY_OK_FILE_BASELINE = {
    "core/ingest/src/text_request.rs": 4,
    "ui-tauri/src/app.css": 39,
}


def scan_text(text, lang):
    """返回 [(行号, 规则说明, 命中文本)]。"""
    out = []
    if re.search(r"legacy-scan:\s*off", text[:400]):
        return out
    for i, line in enumerate(text.splitlines(), 1):
        if "legacy-ok:" in line:
            continue
        for pat, langs, why in RULES:
            if lang not in langs:
                continue
            if re.search(pat, line):
                out.append((i, why, line.strip()[:110]))
    return out


def scan_repo(root):
    hits = []
    scanned = 0
    legacy_ok = {}
    for d in SCAN_DIRS:
        base = os.path.join(root, d)
        if not os.path.isdir(base):
            continue
        for dirpath, dirs, files in os.walk(base):
            dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
            rel_dir = os.path.relpath(dirpath, root).replace(os.sep, "/")
            if any(rel_dir == p or rel_dir.startswith(p + "/") for p in SKIP_REL_PREFIXES):
                continue
            for fn in files:
                ext = os.path.splitext(fn)[1]
                lang = EXTS.get(ext)
                if not lang:
                    continue
                p = os.path.join(dirpath, fn)
                try:
                    with open(p, encoding="utf-8", errors="ignore") as f:
                        text = f.read()
                except OSError as exc:
                    print(f"  读取失败 {p}: {exc}", file=sys.stderr)
                    continue
                scanned += 1
                c = sum(1 for line in text.splitlines() if "legacy-ok:" in line)
                if c:
                    legacy_ok[os.path.relpath(p, root)] = c
                for ln, why, frag in scan_text(text, lang):
                    hits.append((os.path.relpath(p, root), ln, why, frag))
                # 跨语言误抄：Swift 专属 API 出现在 Rust/JS 文件里，说明是抄错语言，
                # 比「样式不现代」更严重，单独报（盲审 C6 注入验证时发现原版漏检）。
                if lang != "swift":
                    for ln, why, frag in scan_text(text, "swift"):
                        hits.append((os.path.relpath(p, root), ln,
                                     "语言错位：" + why, frag))
    return scanned, hits, sum(legacy_ok.values()), legacy_ok


def self_test():
    ok = True
    cross = scan_text("fn f() { /* DispatchQueue.main.async */ }", "swift")
    if len(cross) != 1:
        print("  FAIL 跨语言命中判定失效")
        ok = False
    else:
        print("  PASS 跨语言命中判定（rs 文件里出现 Swift API 也算命中）")
    bad = scan_text("let x = 1\nDispatchQueue.main.async { }\n", "swift")
    if len(bad) != 1:
        print("  FAIL 应命中 DispatchQueue.main.async")
        ok = False
    else:
        print("  PASS 命中 DispatchQueue.main.async")
    ex = scan_text("DispatchQueue.main.async { }  // legacy-ok: 老代码迁移中\n", "swift")
    if ex:
        print("  FAIL 行级豁免未生效")
        ok = False
    else:
        print("  PASS 行级豁免生效")
    off = scan_text("// legacy-scan: off\nObservableObject\n", "swift")
    if off:
        print("  FAIL 文件级豁免未生效")
        ok = False
    else:
        print("  PASS 文件级豁免生效")
    if scan_text("ObservableObject", "rs"):
        print("  FAIL 语言隔离失效（Swift 规则误命中 Rust）")
        ok = False
    else:
        print("  PASS 语言隔离生效")
    import tempfile
    with tempfile.TemporaryDirectory(prefix="legacy-selftest-") as td:
        build_dir = os.path.join(td, "ui-tauri", ".build", "out")
        os.makedirs(build_dir)
        with open(os.path.join(build_dir, "generated.swift"), "w", encoding="utf-8") as f:
            f.write("import XCTest\nObservableObject\n")
        src_dir = os.path.join(td, "ui-tauri", "src")
        os.makedirs(src_dir)
        with open(os.path.join(src_dir, "clean.swift"), "w", encoding="utf-8") as f:
            f.write("import SwiftUI\n")
        scanned, repo_hits, _, _ = scan_repo(td)
        if scanned != 1 or repo_hits:
            print("  FAIL 构建目录未跳过：", scanned, repo_hits)
            ok = False
        else:
            print("  PASS 构建目录不误伤（.build 命中不计）")
        with open(os.path.join(src_dir, "bad.swift"), "w", encoding="utf-8") as f:
            f.write("import XCTest\nObservableObject\n")
        _, repo_hits, _, _ = scan_repo(td)
        if len(repo_hits) < 2:
            print("  FAIL 源码目录命中失效")
            ok = False
        else:
            print("  PASS 源码目录仍命中（旧写法不被跳过掩盖）")
        vendor_dir = os.path.join(td, "ui-tauri", "src", "components", "liquid-glass")
        os.makedirs(vendor_dir)
        with open(os.path.join(vendor_dir, "vendor.css"), "w", encoding="utf-8") as f:
            f.write(".x { color: red !important; }\n")
        _, repo_hits_after, _, _ = scan_repo(td)
        leaks = [h for h in repo_hits_after if "liquid-glass" in h[0]]
        if leaks or len(repo_hits_after) != len(repo_hits):
            print("  FAIL 第三方原样目录未跳过：", leaks)
            ok = False
        else:
            print("  PASS 第三方原样目录（liquid-glass）不误伤，源码命中仍为 %d" % len(repo_hits_after))
    print("self-test: " + ("passed" if ok else "有失败项"))
    return 0 if ok else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--root", default=ROOT)
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    scanned, hits, legacy_ok, legacy_files = scan_repo(a.root)
    if hits:
        print(f"R-26 过时写法：扫描 {scanned} 个文件，命中 {len(hits)} 处")
        for f, ln, why, frag in hits:
            print(f"  {f}:{ln}  {why}\n      {frag}")
        return 1
    total_ok = sum(legacy_files.values())
    if total_ok > LEGACY_OK_BASELINE:
        print(f"R-26 legacy-ok 豁免 {total_ok} 行 > 基线 {LEGACY_OK_BASELINE}：不得新增豁免，请清旧写法或先走决策")
        return 1
    for f, n in sorted(legacy_files.items()):
        base = LEGACY_OK_FILE_BASELINE.get(f, 0)
        if n > base:
            print(f"R-26 legacy-ok 文件 {f} 豁免 {n} 行 > 该文件基线 {base}：不得挪账或新增豁免")
            return 1
    print(f"R-26 过时写法：扫描 {scanned} 个文件，0 命中（PASS）；legacy-ok 豁免 {total_ok}/{LEGACY_OK_BASELINE} 行（按文件上限：{', '.join(f'{k}={v}' for k, v in sorted(legacy_files.items()))}）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
