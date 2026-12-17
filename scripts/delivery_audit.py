#!/usr/bin/env python3
"""D-770 / D-771 本机导出审计（append-only，不联网）：
时间 / 档位 / 内部或对外 / 指纹口径 / 指纹 / 成功或失败原因。

JSON Lines 存在本机（默认 `.local/export-audit.jsonl`，可用 --audit-log 指定）；只以追加方式打开，
不截断旧记录。字段结构与 core/delivery::append_export_audit 对齐，但**两种指纹口径不同、不可直接对账**：
- Rust `plan-fields-sha256-v1`：方案字段规范化文本的 SHA-256，覆盖交付行业务字段 + 偏离六要素；
  阻断/失败/未写出文件时也能算；
- Python `input-files-sha256-v1`：输入 CSV 文件字节的 SHA-256（按传入顺序拼接），只标识本次读入的文件字节。
两者都写在 `fingerprint_kind` 字段里；要看「同一份方案」请用同一口径或直接核对文件字节，不能拿
Rust 的方案指纹去和 Python 的文件指纹比。
"""
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path

DEFAULT_AUDIT_LOG = ".local/export-audit.jsonl"
FINGERPRINT_KIND_FILES = "input-files-sha256-v1"


def now_utc() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def fingerprint_files(paths: list[str]) -> str:
    """文件字节指纹（口径 `input-files-sha256-v1`）：对输入文件字节做 SHA-256（输入顺序敏感）。"""
    h = hashlib.sha256()
    for raw in paths:
        p = Path(raw)
        h.update(p.read_bytes() if p.exists() else b"")
    return h.hexdigest()


def append_export_audit(
    path: str,
    tier: str,
    view: str,
    fingerprint: str,
    success: bool,
    reason: str,
    fingerprint_kind: str = FINGERPRINT_KIND_FILES,
) -> None:
    p = Path(path)
    if p.parent and str(p.parent) not in ("", "."):
        p.parent.mkdir(parents=True, exist_ok=True)
    record = {
        "time": now_utc(),
        "tier": tier,
        "view": view,
        "fingerprint_kind": fingerprint_kind,
        "fingerprint": fingerprint,
        "success": bool(success),
        "reason": reason,
    }
    with p.open("a", encoding="utf-8") as f:
        f.write(json.dumps(record, ensure_ascii=False) + "\n")
