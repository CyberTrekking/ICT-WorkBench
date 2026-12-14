#!/usr/bin/env python3
"""R-15 / D-626 静态断言：解析层不许出现任何「把文件发到云端」的路径。

背景（review 490 P3-490-3）：D-626 写死了两条禁令——「扫描件不许走 AnyDoc 的
`ocr: hosted` 分支」「解析层无网络、无 key」。但当时仓里**没有任何断言**：
`grep -rn "firecrawl|hosted"` 只命中 AGENTS 与 decision-log 两处文字，
`scripts/` 与 `core/` 里一条机检都没有。禁令没有断言，就等于一条注释。

判据（只看「解析可执行面」，不看文档）：
  ① `core/` 与 `scripts/` 里的源码不许出现 hosted OCR / 云端解析的字样：
     `firecrawl`、`ocr: hosted`、`ocr:\"hosted\"`、`Ocr::Hosted`、`hosted_ocr`；
  ② `core/` 下任何 `Cargo.toml` 不许引入网络 HTTP 客户端
     （reqwest / ureq / hyper / isahc / surf / attohttpc），也不许出现 api key 字段名
     （`api_key` / `firecrawl_api_key`）。
  ③ 唯一允许的解析入口签名是 `to_markdown_bytes(&bytes, None)`——第二参必须是 `None`；
     传 `Some(...)` 视为启用 OCR 配置，直接失败。

退出码：0 = 干净；1 = 命中。`--self-test` 先自证判据（正例三条必须命中、反例三条必须干净）。

用法：
  python3 scripts/check_no_hosted_ocr.py
  python3 scripts/check_no_hosted_ocr.py --self-test
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# ① 源码里绝不许出现的字样（大小写不敏感扫一遍）
FORBIDDEN_TEXT = [
    "firecrawl",
    "ocr: hosted",
    'ocr: "hosted"',
    "ocr:\"hosted\"",
    "Ocr::Hosted",
    "hosted_ocr",
]

# ② 解析层（core/）不许引入的 HTTP 客户端
FORBIDDEN_CRATES = ["reqwest", "ureq", "hyper", "isahc", "surf", "attohttpc"]

# ③ 唯一允许的 anydoc 调用形状：第二参必须是 None
CALL_RE = re.compile(r"to_markdown_bytes\s*\(\s*[^,]+,\s*(Some\s*\(|None\s*\))")

SKIP_DIRS = {"target", "node_modules", ".git", "临时", ".local", "reports", "docs"}

# 判据只作用于「解析层」：`core/ingest` 与 `core/model`。
# `core/fetch` 是官网抓取的独立模块（按用户配置的官网域名取参数），联网是它的本职，
# 不归这条断言管；把它一起禁掉等于把参数补全整块砍了。
NET_SCOPE = ("ingest", "model")


def _walk(dirs: list[Path], suffix: tuple[str, ...]):
    for d in dirs:
        if not d.exists():
            continue
        for p in d.rglob("*"):
            if not p.is_file() or p.suffix not in suffix:
                continue
            if any(part in SKIP_DIRS for part in p.parts):
                continue
            yield p


def scan(text: str) -> list[str]:
    """返回命中的字样（对一段文本）。供 self-test 复用。"""
    low = text.lower()
    hits: list[str] = []
    for token in FORBIDDEN_TEXT:
        if token.lower() in low:
            hits.append(token)
    return hits


def check_call_shape(text: str) -> list[str]:
    bad: list[str] = []
    for m in CALL_RE.finditer(text):
        if m.group(1).startswith("Some"):
            bad.append(m.group(0))
    return bad


def main() -> int:
    code_files = list(_walk([ROOT / "core", ROOT / "scripts"], (".rs", ".py")))
    problems: list[str] = []
    for p in code_files:
        if p.resolve() == Path(__file__).resolve():
            continue  # 判据自己写禁令字样，不扫自己
        rel = p.relative_to(ROOT)
        text = p.read_text(encoding="utf-8", errors="ignore")
        for hit in scan(text):
            problems.append(f"{rel}: 出现禁用字样「{hit}」")
        for bad in check_call_shape(text):
            problems.append(f"{rel}: anydoc 调用形状不对「{bad}」——第二参必须是 None（无 OCR 配置）")
    for toml in (ROOT / "core").rglob("Cargo.toml"):
        if any(part in SKIP_DIRS for part in toml.parts):
            continue
        if not any(x in toml.relative_to(ROOT / "core").parts[0] for x in NET_SCOPE):
            continue
        rel = toml.relative_to(ROOT)
        text = toml.read_text(encoding="utf-8", errors="ignore")
        low = text.lower()
        for crate in FORBIDDEN_CRATES:
            if re.search(rf"(?m)^\s*{crate}\s*=", low):
                problems.append(f"{rel}: 解析层引入 HTTP 客户端 `{crate}`（R-15：无网络）")
        if "api_key" in low or "apikey" in low:
            problems.append(f"{rel}: 出现 api key 字段（R-15 / D-626：无凭据）")
    if problems:
        print("HOSTED_OCR_FOUND：解析层出现了云端解析 / 网络 / 凭据路径（R-15 / D-626）")
        for x in problems:
            print(f"  - {x}")
        return 1
    print(f"HOSTED_OCR_OK：{len(code_files)} 个源码文件 + core/ingest|model 的 Cargo.toml 均无 hosted OCR / 网络客户端 / api key")
    return 0


def self_test() -> int:
    fails = 0
    # 正例：三条必须命中
    for t, want in [
        ("anydoc::to_markdown_bytes(&b, Some(Ocr::Hosted))", "Ocr::Hosted"),
        ("let x = firecrawl_parse(url)", "firecrawl"),
        ("cfg: {ocr: hosted}", "ocr: hosted"),
    ]:
        got = scan(t)
        if want not in got:
            print(f"  FAIL 自测正例没命中：{t} → {got}")
            fails += 1
    # 反例：三条必须干净
    for t in [
        "anydoc::to_markdown_bytes(&bytes, None)",
        "// 扫描件返回 NeedsOcr，不重建单元格",
        "parse_demand_text(&text)",
    ]:
        if scan(t):
            print(f"  FAIL 自测反例被误伤：{t} → {scan(t)}")
            fails += 1
    # 调用形状：None 干净、Some 报
    if check_call_shape("to_markdown_bytes(&b, None)"):
        print("  FAIL 自测：None 形状被误判")
        fails += 1
    if not check_call_shape("to_markdown_bytes(&b, Some(cfg))"):
        print("  FAIL 自测：Some 形状没被拦")
        fails += 1
    if fails:
        print(f"self-test: {6 + 2 - fails}/8 passed")
        return 1
    print("self-test: 8/8 passed")
    return 0


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        raise SystemExit(self_test())
    raise SystemExit(main())
