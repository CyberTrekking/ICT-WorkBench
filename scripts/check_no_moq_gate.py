#!/usr/bin/env python3
"""D-571 门禁：最小提货量不得进入任何选型 / 计价 / 台数 / 提示口径。

用户 2026-12-10 拍板：**「取消任何产品的最小提货量要求，最小提货量仅针对代理商，不针对客户。」**

所以报价单里的「最小提货量」列只作为**进货事实**留库（代理商侧），对客户侧一律不生效：
不算台数、不抬高成本、不拦单、不在结果页提示「按 N 台起订」。

允许读取的地方只有「导入与存储」这一层：
  - `core/ingest/src/lib.rs`（解析列名、写 sku 表）
  - `scripts/xlsx_to_csv.py`（原始表转 csv）
  - schema / 迁移 / 测试夹具

**扫描范围是客户能看到的一切代码**（round 220 审查：只扫 core 守不住客户那张页面）：
`core/`、`ui-tauri/src/`、`ui-swift/`、`config/`。目录不存在就跳过（UI 还没落地时不能让 CI 变红）。
`prototype/` 不扫——它是只读视觉契约（R-19）。`reports/` 与 `.md` 不扫——文档必须能写清楚这条规则本身，
扫文档只会把「解释规则」判成「违反规则」。
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# 整文件豁免：只放导入层（读报价单、写库）。
ALLOWED = {
    "core/ingest/src/lib.rs",
    "scripts/xlsx_to_csv.py",
}

# 报价单列名登记文件：**不是整文件豁免，而是结构校验**（round 224 审查：整文件豁免等于
# 宣布「这个 json 里写什么都合法」，实测塞一句 `result_copy` 就能过）。
ALIAS_FILE = "config/quote-aliases.json"
ALIAS_TOP_KEYS = {"aliases", "version"}
# 允许登记的值：报价单已知列名。**不在脚本里抄一份**，运行时从唯一权威
# `core/ingest/src/lib.rs` 的 `SemanticColumn::aliases()` 解析（round 226：两份名单早晚漂）。
ALIAS_SOURCE = "core/ingest/src/lib.rs"


def strip_comments(text: str) -> str:
    """剥掉 `/* … */` 与 `// …`。

    round 230 审查实测：不剥注释时，别名数组里写一句
    `/* 代理商口径 "最小提货量 4 台" */`，注释里的引号会被当成合法列名，
    于是这句话能合法地躺进 `config/quote-aliases.json`——闸看不见，配置能带。
    """
    text = re.sub(r"/\*.*?\*/", " ", text, flags=re.S)
    return re.sub(r"//[^\n]*", " ", text)


def quote_columns() -> set[str]:
    """从 lib.rs 的别名表抓列名。

    round 228 审查：只认 `=> &[ "…" ]` 这一种写法，等于把「一份名单」押在语法形状上——
    有人把别名抽成常量，解析出的列名变少但仍 ≥8，闸不报错、只拒绝正确配置。
    所以这里同时数臂数，必须与枚举变体数相等；写法一变立刻硬失败，别静默。
    """
    src = ROOT / ALIAS_SOURCE
    try:
        text = src.read_text(encoding="utf-8")
    except FileNotFoundError:
        raise SystemExit(f"MOQ_GATE_FAIL：找不到 {ALIAS_SOURCE}——先恢复文件或修解析，别让校验静默放行")

    m = re.search(r"pub enum SemanticColumn\s*\{(.*?)\n\}", text, re.S)
    if not m:
        raise SystemExit(f"MOQ_GATE_FAIL：{ALIAS_SOURCE} 里找不到 SemanticColumn 枚举——先修解析")
    variants = re.findall(r"^\s*([A-Z]\w*)\s*,", m.group(1), re.M)

    # 只看别名表本体：`as_str()` 里也有 `SemanticColumn::X => "…"`，不截出来会全部认成「非数组」
    fn = text.find("pub fn aliases")
    if fn < 0:
        raise SystemExit(f"MOQ_GATE_FAIL：{ALIAS_SOURCE} 里找不到 aliases()——先修解析")
    start = text.find("{", fn)
    depth, i = 0, start
    while i < len(text):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                break
        i += 1
    body = text[start:i + 1]

    cols: set[str] = set()
    arms: list[str] = []
    opaque: list[str] = []
    for am in re.finditer(r"SemanticColumn::(\w+)\s*=>", body):
        arms.append(am.group(1))
        lit = re.match(r"\s*&\[(.*?)\]", body[am.end():], re.S)
        if lit:
            cols.update(re.findall(r'"([^"]+)"', strip_comments(lit.group(1))))
        else:
            opaque.append(am.group(1))

    if opaque:
        raise SystemExit(
            f"MOQ_GATE_FAIL：{ALIAS_SOURCE} 有 {len(opaque)} 个臂不是字面量数组"
            f"（{opaque}），可能改成了常量——先修解析器，别让校验静默放行"
        )
    if len(set(arms)) != len(variants) or len(variants) < 8:
        raise SystemExit(
            f"MOQ_GATE_FAIL：{ALIAS_SOURCE} 解析到 {len(set(arms))} 个臂、枚举 {len(variants)} 个变体"
            f"，已取到 {len(cols)} 个列名——别名表写法变了，先修解析"
        )
    return cols


# 客户可见的代码面；目录不存在就跳过。round 226 审查：根 `fixtures/` 与 `reports/*.py`
# 原来都不在扫描面内，已补。`reports/` 只扫 `.py`，`.md` 继续排除（文档必须能写清规则本身）。
SCAN_ROOTS = {
    "core": None,
    "ui-tauri/src": None,
    "ui-swift": None,
    "config": None,
    "fixtures": None,
    "reports": (".py",),
}
# 导出模板将来若用 hbs/tpl/html，落在代码目录里也要扫
SUFFIXES = (".rs", ".ts", ".tsx", ".svelte", ".swift", ".json", ".yaml", ".yml", ".hbs", ".tpl", ".html")

PATTERNS = [
    re.compile(r"min_order_qty"),
    re.compile(r"最小提货量"),
    re.compile(r"起订量|起订数"),
]


def check_alias_file(path: Path) -> list[str]:
    """报价单列名登记文件只允许「列名映射」，不许夹带任何客户侧文案。"""
    rel = path.relative_to(ROOT).as_posix()
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception as e:  # noqa: BLE001 - 解析失败本身就是问题
        return [f"{rel}: JSON 解析失败（{e}）"]
    if not isinstance(data, dict):
        return [f"{rel}: 顶层必须是对象"]
    extra = set(data) - ALIAS_TOP_KEYS
    if extra:
        return [f"{rel}: 出现未允许的顶层键 {sorted(extra)}（只许 aliases / version）"]
    aliases = data.get("aliases", {})
    if not isinstance(aliases, dict):
        return [f"{rel}: aliases 必须是对象"]
    known = quote_columns()
    bad = [v for v in aliases.values() if v not in known]
    if bad:
        return [
            f"{rel}: aliases 的值不在 {ALIAS_SOURCE} 的别名表里，出现 {bad}——"
            "要登记新列，先把它加进 lib.rs 的 aliases()（唯一来源），再改配置"
        ]
    return []


def main() -> int:
    # 先无条件解析一次别名表：没有 quote-aliases.json 时也要能发现解析漂移（round 228）
    quote_columns()
    hits = []
    files = []
    for root, only in SCAN_ROOTS.items():
        base = ROOT / root
        if not base.exists():
            continue
        allowed = only if only else SUFFIXES
        for path in sorted(base.rglob("*")):
            if path.is_file() and path.suffix in allowed:
                files.append(path)
    for path in files:
        rel = path.relative_to(ROOT).as_posix()
        if rel in ALLOWED:
            continue
        if rel == ALIAS_FILE:
            hits.extend(check_alias_file(path))
            continue
        # 测试源码（.rs）不给客户看，三套 pattern 全豁免；
        # 但**非 .rs 的夹具照拦**——它们是页面产物，将来就是客户看到的东西（round 224）。
        is_test = path.suffix == ".rs" and (
            "/tests/" in rel
            or rel.endswith("/tests.rs")
            # 根目录的 fixtures/ 没有前导斜杠，单独判一次（round 228）
            or rel.startswith("fixtures/")
            or "/fixtures/" in rel
        )
        text = path.read_text(encoding="utf-8", errors="ignore")
        for i, line in enumerate(text.splitlines(), 1):
            for pat in PATTERNS:
                if not pat.search(line):
                    continue
                if is_test:
                    continue
                hits.append(f"{rel}:{i}: {line.strip()}")
    if hits:
        print("MOQ_GATE_FAIL：最小提货量出现在客户侧代码里（D-571 只允许留在导入层）")
        for h in hits:
            print("  " + h)
        return 1
    print("MOQ_GATE_OK：最小提货量未被任何选型 / 计价 / 提示代码读取")
    return 0


if __name__ == "__main__":
    sys.exit(main())
