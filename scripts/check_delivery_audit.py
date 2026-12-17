#!/usr/bin/env python3
"""D-771 导出审计口径门禁：字段结构齐、两种指纹口径标明、append-only、不混用。

口径（写进 audit 记录的 `fingerprint_kind`）：
- Rust `plan-fields-sha256-v1`：方案字段规范化文本 SHA-256（交付行业务字段 + 偏离六要素），
  失败/阻断/未写文件也能算；不是 CSV 文件字节哈希。
- Python `input-files-sha256-v1`：输入 CSV 文件字节 SHA-256（按传入顺序拼接）。
二者不是同一基准，不能拿 Rust 的方案指纹去和 Python 的文件指纹对账；本门禁只保证
每条记录都标明口径、字段齐全且只追加，不把两种口径当同一种。

用法：
  python3 scripts/check_delivery_audit.py --self-test
  python3 scripts/check_delivery_audit.py --file .local/export-audit.jsonl
退出码：有问题 1，通过 0。
"""
import argparse
import hashlib
import json
import sys
import tempfile
from pathlib import Path

from delivery_audit import FINGERPRINT_KIND_FILES, append_export_audit, fingerprint_files

ROOT = Path(__file__).resolve().parent.parent
PLAN_KIND = "plan-fields-sha256-v1"
REQUIRED = ("time", "tier", "view", "fingerprint_kind", "fingerprint", "success", "reason")
KNOWN_KINDS = {PLAN_KIND, FINGERPRINT_KIND_FILES}


def check_record(rec: dict) -> list[str]:
    errs = []
    for k in REQUIRED:
        if k not in rec:
            errs.append(f"缺字段 {k}: {rec}")
    if rec.get("fingerprint_kind") not in KNOWN_KINDS:
        errs.append(f"未知指纹口径 {rec.get('fingerprint_kind')!r}（只认 {sorted(KNOWN_KINDS)}）")
    fp = str(rec.get("fingerprint", ""))
    if len(fp) != 64 or any(c not in "0123456789abcdef" for c in fp):
        errs.append(f"fingerprint 不是 64 位小写 SHA-256 hex: {fp!r}")
    if not str(rec.get("time", "")).endswith("Z"):
        errs.append(f"time 不是 UTC ...Z: {rec.get('time')!r}")
    if not isinstance(rec.get("success"), bool):
        errs.append(f"success 不是布尔值: {rec.get('success')!r}")
    return errs


def check_log(path: str) -> list[str]:
    p = Path(path)
    if not p.exists():
        return [f"读不到审计日志 {p}"]
    errs = []
    for i, line in enumerate(p.read_text(encoding="utf-8").splitlines(), start=1):
        if not line.strip():
            continue
        try:
            rec = json.loads(line)
        except json.JSONDecodeError as e:
            errs.append(f"第 {i} 行不是合法 JSON: {e}")
            continue
        for e in check_record(rec):
            errs.append(f"第 {i} 行 {e}")
    return errs


def check_rust_side() -> list[str]:
    errs = []
    lib = (ROOT / "core/delivery/src/lib.rs").read_text(encoding="utf-8")
    if f'FINGERPRINT_KIND_PLAN: &str = "{PLAN_KIND}"' not in lib:
        errs.append("Rust 侧 FINGERPRINT_KIND_PLAN 与门禁口径不一致")
    if '"fingerprint_kind\\":' not in lib and '\\"fingerprint_kind\\"' not in lib:
        errs.append("Rust 侧 append_export_audit 未输出 fingerprint_kind 字段")
    plan = (ROOT / "core/ingest/src/bin/plan_network.rs").read_text(encoding="utf-8")
    if "FINGERPRINT_KIND_PLAN" not in plan:
        errs.append("plan_network 未使用 FINGERPRINT_KIND_PLAN")
    if PLAN_KIND == FINGERPRINT_KIND_FILES:
        errs.append("两种指纹口径被写成同一个字符串，无法区分")
    return errs


def self_test() -> int:
    if check_rust_side():
        print("SELFTEST_FAIL", "; ".join(check_rust_side()))
        return 1
    with tempfile.TemporaryDirectory(prefix="delivery-audit-selftest-") as td:
        d = Path(td)
        data = d / "in.external.csv"
        data.write_text("层,型号\n接入,SKU-A\n", encoding="utf-8")
        log = d / "audit.jsonl"
        fp = fingerprint_files([str(data)])
        assert fp == hashlib.sha256(data.read_bytes()).hexdigest(), "文件字节指纹应对应输入文件 SHA-256"
        append_export_audit(str(log), "经济档", "对外报价", fp, True, "成功")
        first = log.read_text(encoding="utf-8").splitlines()
        assert len(first) == 1 and not check_log(str(log)), f"好记录被误判：{check_log(str(log))}"
        append_export_audit(str(log), "均衡档", "内部核价", fp, False, "失败原因")
        lines = log.read_text(encoding="utf-8").splitlines()
        assert len(lines) == 2 and lines[0] == first[0], "必须 append-only 且旧记录一字不动"
        rec = json.loads(lines[0])
        assert rec["fingerprint_kind"] == FINGERPRINT_KIND_FILES, rec
        assert not check_log(str(log)), f"好日志被误判：{check_log(str(log))}"

        # 负向：缺 fingerprint_kind / 未知口径 / 指纹长度不对 → 必须拦住
        for name, bad in [
            ("缺口径", {k: v for k, v in rec.items() if k != "fingerprint_kind"}),
            ("未知口径", {**rec, "fingerprint_kind": "whatever"}),
            ("短指纹", {**rec, "fingerprint": "abc"}),
            ("混口径字符串", {**rec, "fingerprint_kind": PLAN_KIND + "|" + FINGERPRINT_KIND_FILES}),
        ]:
            if not check_record(bad):
                print(f"SELFTEST_FAIL 负向样例未拦住：{name}")
                return 1
    print("DELIVERY_AUDIT_SELFTEST_OK（两种指纹口径标明 / Rust 侧常量与字段一致 / append-only / 缺口径与短指纹必红）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--file")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not a.file:
        ap.error("--file 必填（或使用 --self-test）")
    errs = check_log(a.file)
    if errs:
        for e in errs:
            print(f"FAIL {e}")
        return 1
    print(f"DELIVERY_AUDIT_OK：{a.file}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
