#!/usr/bin/env python3
"""D-770 本机导出审计（append-only，不联网）：时间 / 档位 / 内部或对外 / 方案内容指纹 / 成功或失败原因。

JSON Lines 存在本机（默认 `.local/export-audit.jsonl`，可用 --audit-log 指定）；只以追加方式打开，
不截断旧记录。与 core/delivery::append_export_audit 的字段结构保持一致。
"""
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path

DEFAULT_AUDIT_LOG = ".local/export-audit.jsonl"


def now_utc() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def fingerprint_files(paths: list[str]) -> str:
    """方案内容指纹：对输入文件字节做 SHA-256（输入顺序敏感）。"""
    h = hashlib.sha256()
    for raw in paths:
        p = Path(raw)
        h.update(p.read_bytes() if p.exists() else b"")
    return h.hexdigest()


def append_export_audit(path: str, tier: str, view: str, fingerprint: str, success: bool, reason: str) -> None:
    p = Path(path)
    if p.parent and str(p.parent) not in ("", "."):
        p.parent.mkdir(parents=True, exist_ok=True)
    record = {
        "time": now_utc(),
        "tier": tier,
        "view": view,
        "fingerprint": fingerprint,
        "success": bool(success),
        "reason": reason,
    }
    with p.open("a", encoding="utf-8") as f:
        f.write(json.dumps(record, ensure_ascii=False) + "\n")
