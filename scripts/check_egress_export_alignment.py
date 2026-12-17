#!/usr/bin/env python3
"""D-771 egress 字段白名单 ↔ D-770 对外 11 列口径对齐门禁（只检查草案，不启用出机）。

对齐三处：
1. `check_export_whitelist.ALLOWED_EXTERNAL_COLUMNS`（Python 对外白名单唯一列定义）
2. `core/delivery/src/lib.rs` 的 `EXTERNAL_HEADER`（Rust 对外 11 列）
3. `contracts/egress-export-draft.yaml` 的 `column_map`（egress 逻辑字段草案映射）
并确认现行 `config/egress-allowlist.yaml` 仍是 `status: pending` 且 `allow` 为空（没擅自启用网络出机），
草案 `network_egress_enabled: false`，内部数据（成本/来源/置信度/OCR/客户标识等）不混进映射。

用法：python3 scripts/check_egress_export_alignment.py [--self-test]
退出码：有问题 1，通过 0。
"""
import argparse
import re
import sys
from pathlib import Path

from check_export_whitelist import ALLOWED_EXTERNAL_COLUMNS

ROOT = Path(__file__).resolve().parent.parent
DRAFT = ROOT / "contracts/egress-export-draft.yaml"
EGRESS = ROOT / "config/egress-allowlist.yaml"
RUST = ROOT / "core/delivery/src/lib.rs"

FORBIDDEN_INTERNAL = {
    "cost", "subtotal_cost", "source", "confidence", "grade", "customer_id",
    "ocr_text", "file_id", "raw", "note", "internal_note", "last_error", "requested_url",
}


def parse_rust_header(text: str) -> list[str]:
    m = re.search(r"pub const EXTERNAL_HEADER:\s*\[&str;\s*\d+\]\s*=\s*\[(.*?)\];", text, re.S)
    if not m:
        return []
    return re.findall(r'"([^"]+)"', m.group(1))


def parse_column_map(text: str) -> list[dict]:
    out: list[dict] = []
    in_map = False
    cur: dict | None = None
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].rstrip()
        if not line.strip():
            continue
        if not line.startswith(" "):
            if line.startswith("column_map:"):
                in_map = True
                continue
            if in_map:
                break
        if not in_map:
            continue
        s = line.strip()
        if s.startswith("- "):
            if cur:
                out.append(cur)
            cur = {}
            s = s[2:].strip()
        if cur is not None and ":" in s:
            k, _, v = s.partition(":")
            cur[k.strip()] = v.strip().strip('"').strip("'")
    if cur:
        out.append(cur)
    return out


def parse_egress_allow(text: str) -> tuple[str, list[str]]:
    status = ""
    allow: list[str] = []
    in_allow = False
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].rstrip()
        if not line.strip():
            continue
        if not line.startswith(" "):
            k, _, v = line.partition(":")
            if k.strip() == "status":
                status = v.strip()
                in_allow = False
            elif k.strip() == "allow":
                in_allow = True
                if v.strip() == "[]":
                    allow = []
            else:
                in_allow = False
            continue
        if in_allow and line.strip().startswith("- "):
            allow.append(line.strip()[2:].strip())
    return status, allow


def validate(draft_text: str, egress_text: str, rust_text: str, py_header: list[str]) -> list[str]:
    errs: list[str] = []
    if draft_text.count("network_egress_enabled: false") != 1:
        errs.append("草案必须明确 network_egress_enabled: false（不启用网络出机）")
    if "status: pending" not in draft_text or "draft: true" not in draft_text:
        errs.append("草案必须标 status: pending 且 draft: true（契约词表只认现行状态，草案不冒充 active）")
    if "archived: true" not in draft_text:
        errs.append("D-773：M4 已按本机导出收口，草案必须标 archived: true（关闭/归档，不启用）")
    status, allow = parse_egress_allow(egress_text)
    if status != "pending" or allow:
        errs.append(f"现行 egress 必须保持 pending 且 allow 为空，实得 status={status!r} allow={allow!r}")
    map_rows = parse_column_map(draft_text)
    cols = [r.get("column", "") for r in map_rows]
    fields = [r.get("field", "") for r in map_rows]
    rust_header = parse_rust_header(rust_text)
    if rust_header != py_header:
        errs.append(f"Rust EXTERNAL_HEADER 与 Python 白名单不一致：{rust_header} vs {py_header}")
    if cols != py_header:
        errs.append(f"egress 草案 column_map 列与 D-770 11 列不一致：{cols} vs {py_header}")
    if len(fields) != len(set(fields)):
        errs.append(f"egress 草案字段名重复：{fields}")
    for row in map_rows:
        f, b = row.get("field", ""), row.get("bucket", "")
        if not f or not b:
            errs.append(f"映射行缺 field/bucket：{row}")
            continue
        if f in FORBIDDEN_INTERNAL:
            errs.append(f"内部字段 {f} 不得进入对外映射")
        if b not in ("allow_candidate", "allow_candidate_price_pending"):
            errs.append(f"草案 bucket 只能是候选（不是现行 allow），实得 {b!r}")
    for col in py_header:
        if any(x in col for x in ("成本", "来源", "置信度", "OCR", "客户标识", "内部")):
            errs.append(f"D-770 对外栏目出现内部词：{col}")
    for required in ("DIFF-1", "DIFF-2", "DIFF-3", "DIFF-4", "DIFF-5"):
        if required not in draft_text:
            errs.append(f"差异清单缺 {required}")
    return errs


def self_test() -> int:
    draft = DRAFT.read_text(encoding="utf-8")
    egress = EGRESS.read_text(encoding="utf-8")
    rust = RUST.read_text(encoding="utf-8")
    base_errs = validate(draft, egress, rust, list(ALLOWED_EXTERNAL_COLUMNS))
    if base_errs:
        print("SELFTEST_FAIL 当前草案未通过：", "; ".join(base_errs))
        return 1
    # 负向：少一列 / 重复字段 / 内部字段混入 / 出现现行 allow / 启用出机 / 现行 egress 被改成启用
    bad_cases = []
    lines = draft.splitlines()
    bad_cases.append(("少一列", "\n".join(l for l in lines if not l.strip().startswith("- column: 找谁要") and "field: who_to_ask" not in l)))
    bad_cases.append(("重复字段", draft.replace("field: who_to_ask", "field: conformity")))
    bad_cases.append(("内部字段混入", draft.replace("field: who_to_ask", "field: cost")))
    bad_cases.append(("错误桶", draft.replace("bucket: allow_candidate\n  - column: 型号", "bucket: allow\n  - column: 型号")))
    bad_cases.append(("启用出机", draft.replace("network_egress_enabled: false", "network_egress_enabled: true")))
    bad_cases.append(("去掉归档标记", draft.replace("archived: true\n", "")))
    for name, d in bad_cases:
        if not validate(d, egress, rust, list(ALLOWED_EXTERNAL_COLUMNS)):
            print(f"SELFTEST_FAIL 负向样例未拦住：{name}")
            return 1
    bad_egress = egress.replace("status: pending", "status: active")
    if not validate(draft, bad_egress, rust, list(ALLOWED_EXTERNAL_COLUMNS)):
        print("SELFTEST_FAIL 负向样例未拦住：现行 egress 改成 active")
        return 1
    print(f"EGRESS_EXPORT_ALIGNMENT_SELFTEST_OK（11 列三处一致 / 草案已归档且不启用出机 / 现行 pending+allow空 / 6 类负向全拦）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    draft = DRAFT.read_text(encoding="utf-8")
    egress = EGRESS.read_text(encoding="utf-8")
    rust = RUST.read_text(encoding="utf-8")
    errs = validate(draft, egress, rust, list(ALLOWED_EXTERNAL_COLUMNS))
    if a.self_test:
        return self_test()
    if errs:
        for e in errs:
            print(f"FAIL {e}")
        return 1
    print(f"EGRESS_EXPORT_ALIGNMENT_OK：D-770 11 列三处一致；草案已归档且未启用出机（现行 egress 仍 pending / allow 空）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
