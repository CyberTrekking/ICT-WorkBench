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
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# 整文件豁免：只放「报价单列名/别名的登记文件」，不放任何渲染或提示代码。
# round 222 审查：按词做正则白名单会再自伤一次，所以按文件放行。
ALLOWED = {
    "core/ingest/src/lib.rs",
    "scripts/xlsx_to_csv.py",
    "config/quote-aliases.json",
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
        # 测试文件里出现常量名属夹具，不算口径泄漏；但中文提示语照样不能出现
        is_test = "/tests/" in rel or rel.endswith("/tests.rs")
        text = path.read_text(encoding="utf-8", errors="ignore")
        for i, line in enumerate(text.splitlines(), 1):
            for pat in PATTERNS:
                if not pat.search(line):
                    continue
                if is_test and pat.pattern == "min_order_qty":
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
