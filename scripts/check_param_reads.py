#!/usr/bin/env python3
"""读能力的入口守卫：`FROM sku_param` 只许出现在「写/登记/存在性检查」那几处。

为什么要有这道闸（round 422，P2-413-1 的第二半）：round 421 只把 `plan.rs` 的第一处
取参挡上了，同一文件里还有三处直接查 `sku_param`——子件能力、主控引擎槽、配套网关。
那种漏法最难查：装配路径看不见作废行、选型路径看得见，同一台机器两条路给出两个结论。
口径收进视图 `sku_param_live` 之后，本闸负责「别有人再写回去」。

允许清单（写清理由，不许图省事整目录放过）：
  - core/db/**             ：建表、迁移、指纹自检本身要按原表操作
  - import_spec_dump.rs    ：检出旧口径遗留行、撤登记都按原表读写（它就是登记方）
  - core/spec_job/src/**   ：`params_present` 问的是「行还在不在」，不是「能不能当能力」
  - tests / *_test / 用例  ：造数据必须写原表，读断言按被测口径
"""
from __future__ import annotations

import re
import sys
import tempfile
from pathlib import Path

BAD = re.compile(r"FROM\s+sku_param(?!_live)\b", re.IGNORECASE)
ALLOW_FILES = {
    "core/ingest/src/bin/import_spec_dump.rs",
}
ALLOW_DIRS = ("core/db/", "core/spec_job/src/", "core/schema/")


def in_test_path(rel: str) -> bool:
    return "/tests/" in rel or rel.endswith("_test.rs")


def scan(root: Path) -> list[str]:
    hits: list[str] = []
    for f in sorted(root.glob("core/**/*.rs")):
        rel = f.relative_to(root).as_posix()
        if in_test_path(rel) or rel in ALLOW_FILES or rel.startswith(ALLOW_DIRS):
            continue
        for i, line in enumerate(f.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            if "param-reads: raw" in line:  # 显式豁免：统计口径，不是能力读取
                continue
            code = line.split("//", 1)[0]
            if BAD.search(code):
                hits.append(f"{rel}:{i}: {line.strip()[:100]}")
    return hits


def selftest() -> int:
    """自证：造的坏样例必须被抓到，好样例不许误报。"""
    with tempfile.TemporaryDirectory() as td:
        root = Path(td)
        (root / "core/ingest/src").mkdir(parents=True)
        bad = root / "core/ingest/src/bad.rs"
        bad.write_text('let q = "SELECT sku_model FROM sku_param WHERE x";\n', encoding="utf-8")
        good = root / "core/ingest/src/good.rs"
        good.write_text(
            'let q = "SELECT sku_model FROM sku_param_live";\n'
            'let q2 = "INSERT INTO sku_param (sku_model) VALUES (?)";\n'
            '// 注释里写 FROM sku_param 不算\n'
            'let n = "SELECT count(*) FROM sku_param"; // param-reads: raw 统计\n',
            encoding="utf-8",
        )
        hits = scan(root)
        if len(hits) != 1 or "bad.rs" not in hits[0]:
            print(f"PARAM_READS_SELFTEST_FAIL：应只抓 bad.rs 一处，实得 {hits}", file=sys.stderr)
            return 1
    return 0


def main() -> int:
    root = Path(sys.argv[1] if len(sys.argv) > 1 else ".")
    if selftest() != 0:
        return 1
    hits = scan(root)
    if hits:
        print(f"PARAM_READS_FAIL：{len(hits)} 处直接读 sku_param（能力口径应走 sku_param_live）")
        for h in hits:
            print("  " + h)
        return 1
    print("PARAM_READS_OK：读能力一律走 sku_param_live")
    return 0


if __name__ == "__main__":
    sys.exit(main())
