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
# 允许登记的值：报价单已知列名（中文原表头 + 代码里的英文别名）
QUOTE_COLUMNS = {
    "产品型号", "产品系列", "用户参考价", "最小提货量", "核心分销渠道参考价",
    "工程商参考价", "普通渠道参考价", "产品描述", "类别",
    "model", "series", "price", "min_order", "channel_price", "cost_price",
    "description", "category",
}
# 客户可见的代码面；目录不存在就跳过
SCAN_ROOTS = ["core", "ui-tauri/src", "ui-swift", "config"]
# 导出模板将来若用 hbs/tpl/html，落在 core/ 里也要扫（round 222：补后缀比补目录便宜）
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
    bad = [v for v in aliases.values() if v not in QUOTE_COLUMNS]
    if bad:
        return [f"{rel}: aliases 的值必须是报价单已知列名，出现 {bad}"]
    return []


def main() -> int:
    hits = []
    files = []
    for root in SCAN_ROOTS:
        base = ROOT / root
        if not base.exists():
            continue
        for path in sorted(base.rglob("*")):
            if path.is_file() and path.suffix in SUFFIXES:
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
        is_test = path.suffix == ".rs" and ("/tests/" in rel or rel.endswith("/tests.rs"))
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
