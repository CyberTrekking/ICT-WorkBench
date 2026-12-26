#!/usr/bin/env python3
"""官网/补参地址统一读取：本机设置优先，其次环境变量与 `.env.local`。

真实网址只存本机（`.local/official-source.json`、环境变量或 `.env.local`），
不在仓库源码里写死。`api_base` 支持用户填入完整 spec 接口地址、带查询串的
specTable 地址、裸域名或省略协议的地址，统一归一为接口基地址。
"""

from __future__ import annotations

import json
import os
import re
from pathlib import Path
from urllib.parse import urlsplit, urlunsplit

ROOT = Path(__file__).resolve().parent.parent
CONFIG_FILE = ROOT / ".local" / "official-source.json"
ENV_LOCAL = ROOT / ".env.local"


def _read_env_local(root: Path = ROOT) -> dict[str, str]:
    out: dict[str, str] = {}
    p = root / ".env.local"
    if not p.exists():
        return out
    for line in p.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        k, v = line.split("=", 1)
        out[k.strip()] = v.strip()
    return out


def _read_config(root: Path = ROOT) -> dict[str, str]:
    p = root / ".local" / "official-source.json"
    if not p.exists():
        return {}
    try:
        data = json.loads(p.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return data if isinstance(data, dict) else {}


def normalize_api_base(raw: str) -> str:
    """把用户填入的官网补参地址归一为接口基地址。"""
    v = (raw or "").strip().strip("\"'").strip()
    if not v:
        return ""
    if any(ch.isspace() for ch in v):
        return ""
    if "://" not in v:
        v = "https://" + v
    try:
        parts = urlsplit(v)
        port = parts.port  # 触发端口合法性检查
    except ValueError:
        return ""
    if parts.scheme not in ("http", "https") or not parts.hostname or "@" in parts.netloc:
        return ""
    host = parts.hostname
    if "." not in host and host != "localhost" and not host.startswith("["):
        return ""
    netloc = parts.netloc.lower()
    _ = port
    path = parts.path.rstrip("/")
    for suffix in ("/spec/productSoftware", "/spec/specTable"):
        if path.lower().endswith(suffix.lower()):
            path = path[: -len(suffix)]
            break
    if path.lower().endswith("/spec"):
        path = path[: -len("/spec")]
    path = path.rstrip("/")
    return urlunsplit((parts.scheme.lower(), netloc, path, "", ""))


def api_base(explicit: str = "", root: Path = ROOT) -> str:
    """优先显式参数，其次 SPEC_API_BASE 环境变量，再本机设置文件，最后 .env.local。"""
    if explicit:
        v = normalize_api_base(explicit)
        if v:
            return v
    env = os.environ.get("SPEC_API_BASE", "").strip()
    if env:
        v = normalize_api_base(env)
        if v:
            return v
    cfg = _read_config(root).get("api_base", "")
    v = normalize_api_base(str(cfg)) if cfg else ""
    if v:
        return v
    env_file = _read_env_local(root).get("SPEC_API_BASE", "").strip()
    return normalize_api_base(env_file) if env_file else ""


def spec_table_url(model: str, software: str = "不涉及", base: str = "", root: Path = ROOT) -> str:
    """拼出官网补参 specTable 地址；未配置地址时抛 RuntimeError。"""
    from urllib.parse import quote

    b = api_base(base, root)
    if not b:
        raise RuntimeError("未配置 SPEC_API_BASE（环境变量、.local/official-source.json 或 .env.local）")
    return (f"{b}/spec/specTable?productModel={quote(model, safe='')}"
            f"&software={quote(software, safe='')}")


def brand_domains(root: Path = ROOT) -> list[str]:
    raw = os.environ.get("SPEC_BRAND_DOMAINS", "").strip()
    if not raw:
        raw = str(_read_config(root).get("brand_domains", "")).strip()
    if not raw:
        raw = _read_env_local(root).get("SPEC_BRAND_DOMAINS", "").strip()
    return [x for x in re.split(r"[\s,，;；]+", raw) if x]
