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
# 探针语料不是「客户侧代码」，是**输入样本**：`fixtures/probes/d571-moq-gw.json` 的标题
# 就在问「会不会按起订量 4 凑数」——把它判红等于禁止测试这条规则本身（D-760 入库时撞到）。
# 按前缀豁免，不登记整文件名：以后新增的探针也不用逐个加。
PROBE_PREFIX = "fixtures/probes/"
ALLOWED = {
    "scripts/xlsx_to_csv.py",          # 导入层：读报价单、写库
    "scripts/check_no_moq_gate.py",    # 本闸：必须写明要禁什么
    "scripts/test_no_moq_gate.py",     # 本闸用例：同上
    "scripts/check_moq_in_binary.py",  # 二进制断言：必须写明要找的字样
    "scripts/test_moq_in_binary.py",   # 二进制断言用例：同上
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


def lex_regions(text: str) -> list[tuple[str, int, int]]:
    """把源码切成 (kind, start, end) 区段，kind ∈ {"comment", "string"}。

    round 236：判据只要停在「这行里有没有某个词」，挂个注释就能洗白；掩码只要按字符数花括号，
    测试里写一句 `"{"` 就能让掩码跑到文件尾。所以这一层必须认词法（注释可嵌套、字符串里可以是任何字符）。
    """
    out: list[tuple[str, int, int]] = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(("comment", i, j))
            i = j
            continue
        if c == "/" and i + 1 < n and text[i + 1] == "*":
            d, j = 1, i + 2
            while j < n and d:
                if text.startswith("/*", j):
                    d, j = d + 1, j + 2
                elif text.startswith("*/", j):
                    d, j = d - 1, j + 2
                else:
                    j += 1
            out.append(("comment", i, j))
            i = j
            continue
        if c == "'":
            j = i + 1
            if j < n and text[j] == "\\":
                j += 1
                if j < n and text[j] == "u" and j + 1 < n and text[j + 1] == "{":
                    k = text.find("}", j)
                    j = n if k < 0 else k + 1
                else:
                    j += 1
                if j < n and text[j] == "'":
                    out.append(("string", i, j + 1))
                    i = j + 1
                    continue
            elif j + 1 < n and text[j + 1] == "'":
                out.append(("string", i, j + 2))  # `'x'`
                i = j + 2
                continue
            # 剩下的 `'` 是生命周期（`&'static str`）：跳到标识符结尾，不当作字符字面量
            while j < n and (text[j].isalnum() or text[j] == "_"):
                j += 1
            i = j
            continue
        if c == "r" and i + 1 < n and text[i + 1] in "#\"":
            j, hashes = i + 1, 0
            while j < n and text[j] == "#":
                hashes, j = hashes + 1, j + 1
            if j < n and text[j] == '"':
                j += 1
                closer = '"' + "#" * hashes
                k = text.find(closer, j)
                k = n if k < 0 else k
                out.append(("string", i, min(k + len(closer), n)))
                i = k + len(closer)
                continue
        if c == '"':
            j = i + 1
            while j < n:
                if text[j] == "\\" and j + 1 < n:
                    j += 2
                    continue
                if text[j] == '"':
                    break
                j += 1
            out.append(("string", i, min(j + 1, n)))
            i = j + 1
            continue
        i += 1
    return out


def find_matching_brace(text: str, open_idx: int, regions: list[tuple[str, int, int]]) -> int:
    """从 `{` 找配对的 `}`，跳过注释与字符串里的花括号。"""
    depth, i, n = 0, open_idx, len(text)
    # **必须按起点排序**（round 386 修）：原来无 key 的 `sorted(regions)` 按
    # (kind, start, end) 排，字符串/注释两类分区后起点不再单调，下面「跳到下一个
    # 区段」的指针就会乱跳——实测后果是模块末尾的 `}` 被跳过、整份文件被当成
    # 一个没闭合的测试模块，追加在文件尾的禁用文案因此全部漏检（4 个自测臂红）。
    skips = sorted(regions, key=lambda r: r[1])
    k = 0
    while i < n:
        # 跳到下一个区段起点（若当前位置在某区段里，直接跳过）
        while k < len(skips) and skips[k][2] <= i:
            k += 1
        if k < len(skips) and skips[k][1] <= i < skips[k][2]:
            i = skips[k][2]
            continue
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return n


def mask_test_modules(text: str) -> str:
    """把 `#[cfg(test)] mod X { … }` 的内容换成空格（保留换行与行号），花括号按词法配对。"""
    regions = lex_regions(text)
    out = list(text)
    for m in re.finditer(r"#\[cfg\(test\)\]\s*mod\s+\w+\s*\{", text):
        open_idx = text.find("{", m.start())
        close_idx = find_matching_brace(text, open_idx, regions)
        for k in range(m.start(), min(close_idx + 1, len(text))):
            if out[k] != "\n":
                out[k] = " "
    return "".join(out)


def region_at(regions: list[tuple[str, int, int]], pos: int) -> str:
    for kind, a, b in regions:
        if a <= pos < b:
            return kind
    return "code"


def find_in_code(text: str, regions: list[tuple[str, int, int]], needle: str, start: int) -> int:
    """找 needle，但只认代码区（字符串/注释里的不算）。"""
    i = start
    while True:
        k = text.find(needle, i)
        if k < 0 or region_at(regions, k) == "code":
            return k
        i = k + 1


def reason_context_ok(text: str, string_start: int) -> bool:
    """字符串是不是某个 `reason:` 字段（可包一层 `format!(…)` / `concat!(…)`）。

    round 236：原来用「这行里有没有 `reason:`」判，`let reason: &str = "…"` 也能过——
    这是子串判定的形状问题，不是漏写法。现在看**这个字符串前面紧挨着什么**。
    """
    window = text[max(0, string_start - 200):string_start]
    tail = re.sub(r"\s+", "", window)
    # round 238：`reason:` 放行必须落在导入错误构造里——不然 `let _e = IngestError{…reason: "客户话"}`
    # 甚至别处随手写个 reason 字段都能洗白。判据：紧挨 `reason:` 且同一窗口里有 `IngestError`。
    return ("IngestError" in window) and re.search(r"reason:(?:format!\(|concat!\(|\(){0,3}$", tail) is not None


def lib_rs_hits(path: Path) -> list[str]:
    """lib.rs 不整文件豁免，也不按「行里有没有词」放行——按词法 + 语法位置判。

    放行只有三类：注释里的说明、`aliases()` 里 `MinOrder` 那条数组、`reason:` 字段的字符串。
    其余（如 `pub fn customer_note() -> &'static str { "…" }`、`let reason: &str = "…"`）一律红。
    """
    rel = path.relative_to(ROOT).as_posix()
    masked = mask_test_modules(path.read_text(encoding="utf-8", errors="ignore"))
    regions = lex_regions(masked)

    # 只在 aliases() 本体里找 MinOrder 臂：`as_str()` 里也有同名的臂，从文件头找会找错
    fn = masked.find("pub fn aliases")
    body_open = masked.find("{", fn) if fn >= 0 else -1
    body_end = find_matching_brace(masked, body_open, regions) if body_open >= 0 else -1
    arm_start = find_in_code(masked, regions, "SemanticColumn::MinOrder", max(body_open, 0))
    arm_end = find_in_code(masked, regions, "]", arm_start) if arm_start >= 0 else -1

    out: list[str] = []
    for pat in PATTERNS:
        for m in pat.finditer(masked):
            if m.group(0) == "min_order_qty":
                # 英文列名是导入层 / 库表字段（含 SQL 字面量里的列名），不是客户侧文案
                continue
            pos = m.start()
            kind = region_at(regions, pos)
            if kind == "comment":
                continue
            if kind == "string":
                s_start = next(a for k, a, b in regions if k == "string" and a <= pos < b)
                if arm_start >= 0 and arm_start <= s_start <= arm_end:
                    continue
                if reason_context_ok(masked, s_start):
                    continue
            line_no = masked.count("\n", 0, pos) + 1
            out.append(f"{rel}:{line_no}: {masked.splitlines()[line_no - 1].strip()}")
    return out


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
    # round 241：原来只许小写标识符，`userPrice` / `price.cost` 会被误红。真正的威胁只有「任意文本」，
    # 放宽到「字母开头的标识符 + 点」，长度 32；中文与空格照样拦得住。
    bad_keys = [k for k in aliases if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_.]{0,31}", k)]
    if bad_keys:
        return [f"{rel}: 键名只许标识符（字母开头，可带点，≤32 字符），出现 {bad_keys[:3]}"]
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
    # round 240：同名路径若是目录，原来的 is_file 过滤会把它静默跳过——存在但不是文件就是错
    alias_path = ROOT / ALIAS_FILE
    if alias_path.exists() and not alias_path.is_file():
        print(f"MOQ_GATE_FAIL：{ALIAS_FILE} 存在但不是文件——先修仓库状态")
        return 1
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
        if rel.startswith(PROBE_PREFIX):
            # 探针语料是输入样本，不是客户侧代码（D-760 入库时撞到：d571 那条的标题就在问
            # 「会不会按起订量 4 凑数」）。扫它等于禁止测试这条规则本身。
            continue
        if rel == ALIAS_FILE:
            # config 只走结构校验，**文本扫必须跳过它**（round 238）：
            # 合法配置里就得写「最小提货量」这个列名，两道叠着跑 = 合法配置永远红。
            hits.extend(check_alias_file(path))
            continue
        if rel == ALIAS_SOURCE:
            hits.extend(lib_rs_hits(path))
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
