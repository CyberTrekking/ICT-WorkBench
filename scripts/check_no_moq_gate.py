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
    "scripts/xlsx_to_csv.py",          # 导入层：读报价单、写库
    "scripts/check_no_moq_gate.py",    # 本闸：必须写明要禁什么
    "scripts/test_no_moq_gate.py",     # 本闸用例：同上
    "scripts/check_moq_in_binary.py",  # 二进制断言：必须写明要找的字样
}

# 报价单列名登记文件：**不是整文件豁免，而是结构校验**（round 224 审查：整文件豁免等于
# 宣布「这个 json 里写什么都合法」，实测塞一句 `result_copy` 就能过）。
ALIAS_FILE = "config/quote-aliases.json"
ALIAS_TOP_KEYS = {"aliases", "version"}
# 允许登记的值：报价单已知列名。**不在脚本里抄一份**，运行时从唯一权威
# `core/ingest/src/lib.rs` 的 `SemanticColumn::aliases()` 解析（round 226：两份名单早晚漂）。
ALIAS_SOURCE = "core/ingest/src/lib.rs"


def array_literals(src: str, pos: int) -> list[str]:
    """从 `&[` 之后开始，按 Rust 词法取出数组里的字符串字面量。

    round 232 审查：用两条非贪婪正则剥注释，挡住单行、挡不住嵌套（Rust 允许
    `/* /* */ */`），还会被字符串里的 `//` 误伤（`"http://example/x"` 被当注释吃掉）。
    注释在 Rust 里是「可嵌套、且可被字符串包含」的结构，正则表达不了，所以这里逐字符走：
    `in_block` 用深度计数，`in_line` 到行尾，字符串处理 `\\"` 转义与 `r#"…"#` 原始串。
    """
    out: list[str] = []
    i, n, depth = pos, len(src), 0
    while i < n:
        c = src[i]
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            j = src.find("\n", i)
            i = n if j < 0 else j + 1
            continue
        if c == "/" and i + 1 < n and src[i + 1] == "*":
            d, i = 1, i + 2
            while i < n and d:
                if src.startswith("/*", i):
                    d, i = d + 1, i + 2
                elif src.startswith("*/", i):
                    d, i = d - 1, i + 2
                else:
                    i += 1
            continue
        if c == "'":
            # 字符字面量：`'x'`、`'\\''`、`'"'`、`'\\u{…}'`。不跳过会把里面的引号当字符串开头（round 234）
            j = i + 1
            if j < n and src[j] == "\\":
                j += 2
                if j - 1 < n and src[j - 1] == "u" and j < n and src[j] == "{":
                    k = src.find("}", j)
                    j = n if k < 0 else k + 1
            else:
                j += 1
            while j < n and src[j] != "'":
                j += 1
            i = j + 1
            continue
        if c == "r" and i + 1 < n and src[i + 1] in "#\"":
            j, hashes = i + 1, 0
            while j < n and src[j] == "#":
                hashes, j = hashes + 1, j + 1
            if j < n and src[j] == '"':
                j += 1
                closer = '"' + "#" * hashes
                k = src.find(closer, j)
                if k < 0:
                    break
                out.append(src[j:k])
                i = k + len(closer)
                continue
        if c == '"':
            j, buf = i + 1, []
            while j < n:
                if src[j] == "\\" and j + 1 < n:
                    buf.append(src[j + 1])
                    j += 2
                    continue
                if src[j] == '"':
                    break
                buf.append(src[j])
                j += 1
            out.append("".join(buf))
            i = j + 1
            continue
        if c == "]" and depth == 0:
            break
        if c == "[":
            depth += 1
        elif c == "]":
            depth -= 1
        i += 1
    return out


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
        lit = re.match(r"\s*&\s*\[", body[am.end():])
        if lit:
            found = array_literals(body, am.end() + lit.end())
            if found:
                cols.update(found)
            else:
                opaque.append(am.group(1))
        else:
            # `SemanticColumn::A | SemanticColumn::B => &[…]` 这类合法重构也走这里，判红。
            # 若将来要支持，只能把同一条数组「共用」给两个变体，**不能均分**（round 232）。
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
    # round 234：脚本能生成客户看的文案，整片不扫说不过去；本闸与用例在 ALLOWED 里
    "scripts": (".py",),
}
# 导出模板将来若用 hbs/tpl/html，落在代码目录里也要扫
SUFFIXES = (".rs", ".ts", ".tsx", ".svelte", ".swift", ".json", ".yaml", ".yml", ".hbs", ".tpl", ".html")

PATTERNS = [
    re.compile(r"min_order_qty"),
    re.compile(r"最小提货量"),
    re.compile(r"起订量|起订数"),
]


def mask_test_modules(text: str) -> str:
    """把 `#[cfg(test)] mod tests { … }` 的内容替换成空格（保留换行与行号）。

    round 234：原来用 `split("\n#[cfg(test)]")` 一切到底，把「测试模块后面再追加的代码」
    也当成测试豁免了——客户成品句只要写在文件末尾就能溜过去。现在按花括号配对只挖掉测试模块本体。
    """
    out = list(text)
    for m in re.finditer(r"#\[cfg\(test\)\]\s*mod\s+\w+\s*\{", text):
        i = text.find("{", m.start())
        depth = 0
        while i < len(text):
            if text[i] == "{":
                depth += 1
            elif text[i] == "}":
                depth -= 1
                if depth == 0:
                    break
            i += 1
        for k in range(m.start(), min(i + 1, len(text))):
            if out[k] != "\n":
                out[k] = " "
    return "".join(out)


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
    if "version" in data:
        v = data["version"]
        if not (isinstance(v, int) and not isinstance(v, bool)) and not (isinstance(v, str) and v.isdigit()):
            return [f"{rel}: version 只许整数（或纯数字字符串），出现 {v!r}"]  # round 234
    aliases = data.get("aliases", {})
    if not isinstance(aliases, dict):
        return [f"{rel}: aliases 必须是对象"]
    known = quote_columns()
    not_str = [(k, v) for k, v in aliases.items() if not isinstance(v, str)]
    if not_str:
        return [f"{rel}: aliases 的值必须是字符串列名，出现非字符串 {not_str[:3]}"]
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
        if rel == ALIAS_SOURCE:
            # round 234：整文件豁免等于给最常改的那个文件开一扇门（客户成品句也能躺进去）。
            # 但「按函数边界圈地」会误杀导入层报错文案（「最小提货量必须 ≥ 1」是要留的），
            # 所以判据是「这段文本是什么」：注释、别名表、IngestError 的 reason 字段——放；
            # 其它一律红（如 `pub fn customer_note() -> &'static str { "…" }`）。
            body = mask_test_modules(path.read_text(encoding="utf-8", errors="ignore"))
            for i, line in enumerate(body.splitlines(), 1):
                if not any(pat.search(line) for pat in PATTERNS):
                    continue
                t = line.strip()
                # `min_order_qty` 是导入层/库表的字段名（代理商口径要存），不是客户侧文案
                if (
                    t.startswith("//")
                    or "min_order_qty" in t
                    or "SemanticColumn::MinOrder" in t
                    or "reason:" in t
                ):
                    continue
                hits.append(f"{rel}:{i}: {t}")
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
