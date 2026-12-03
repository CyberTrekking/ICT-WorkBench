#!/usr/bin/env python3
"""官网参数探针 —— D.5 第 4 行 / Q15 的可机检判据实现。

用法：
    python3 scripts/spec_probe.py --model <型号> --param <参数名>

配置（R-03：品牌中性，脚本本体不含任何厂商品牌字样 / 真实型号 / 域名）：
    1) 环境变量 SPEC_API_BASE=<接口基地址>，或
    2) 写入仓库根 .env.local：SPEC_API_BASE=<接口基地址>
    3) 或显式传 --base-url <接口基地址>

stdout 只输出一行 JSON；诊断信息走 stderr。

退出码：
    0   OK                       非空原值 + 可复现 source_url
    1   PARAM_NOT_FOUND          接口通但该型号无此参数
    2   NO_DATA / MODEL_NOT_FOUND 接口通但型号无数据（含伪造型号 code=0 空 data 陷阱）
    3   CONFIG_ERROR             未配置接口基地址
    4   NETWORK_ERROR            网络 / HTTP 层失败

契约要点（T10 限缩，不得在调用方被绕过）：
    - 只发 GET，不携带 cookie / token / 签名，不绕鉴权，不伪造渠道身份。
    - 只判 code==0 会误成功：必须同时判 data 非空。
    - 多版本型号须取 latest，用「不涉及」可能得到空数据。
    - 官网是单一来源：证据等级固定 E1-s、无淘汰权（D-105），绝不输出 E0。
    - val 存在重复行 / 说明性文字，输出 value_raw 与 value_clean 双轨，不静默清洗。
    - channelPermission 非空字段标记 RANGE_PENDING，不自行裁定合规性。
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

SCHEMA_VERSION = 1
DEFAULT_TIMEOUT = 60           # 与站点 axios timeout=6e4 对齐
DEFAULT_DELAY = 0.3            # 请求间隔，避免连发触发风控
ENV_BASE = "SPEC_API_BASE"
ENV_FILE = ".env.local"
USER_AGENT = "spec-probe/1.0"

# URL 里若出现这些查询参数，视为会话态 / 签名态，判据不通过
SESSION_PARAM_HINTS = (
    "token", "sign", "signature", "timestamp", "nonce", "session", "sid", "jsessionid",
)

# 说明性文字特征：命中者不作为干净参数值（仅标记，不静默删除）
DESCRIPTIVE_PATTERNS = (
    re.compile(r"请在.{0,40}(输入|查询|选择)"),
    re.compile(r"依赖于安装的"),
    re.compile(r"详见|请参考|如有疑问"),
)


class ProbeError(Exception):
    """带稳定退出码的探针错误。"""

    def __init__(self, code: int, status: str, message: str) -> None:
        super().__init__(message)
        self.code = code
        self.status = status
        self.message = message


def _log(msg: str) -> None:
    print(msg, file=sys.stderr)


def load_env_file(path: Path) -> dict[str, str]:
    """极简 KEY=VALUE 解析；忽略空行与 # 注释。不执行任何 shell 展开。"""
    out: dict[str, str] = {}
    if not path.is_file():
        return out
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        out[key.strip()] = value.strip().strip("'\"")
    return out


def resolve_base_url(explicit: str | None) -> str:
    """优先级：CLI > 环境变量 > .env.local（cwd 或脚本父目录）。"""
    if explicit:
        base = explicit.strip()
    else:
        base = os.environ.get(ENV_BASE, "").strip()
        if not base:
            candidates = [Path.cwd() / ENV_FILE, Path(__file__).resolve().parent.parent / ENV_FILE]
            for cfg in candidates:
                base = load_env_file(cfg).get(ENV_BASE, "").strip()
                if base:
                    break
    if not base:
        raise ProbeError(
            3,
            "CONFIG_ERROR",
            f"未配置接口基地址：设置环境变量 {ENV_BASE}=<接口基地址>，或写入 .env.local，或传 --base-url",
        )
    if not base.endswith("/"):
        base += "/"
    parsed = urllib.parse.urlparse(base)
    if parsed.scheme not in ("http", "https") or not parsed.netloc:
        raise ProbeError(3, "CONFIG_ERROR", f"接口基地址格式非法：{base}")
    return base


def http_get_json(url: str, timeout: int) -> tuple[dict[str, Any], int, list[str]]:
    """裸 GET：不携带 cookie / token；返回 (JSON, HTTP 状态码, Set-Cookie 名称列表)。"""
    req = urllib.request.Request(url, headers={"Accept": "application/json", "User-Agent": USER_AGENT})
    # 显式不使用 HTTPCookieProcessor：请求永不携带 cookie
    opener = urllib.request.build_opener()
    try:
        with opener.open(req, timeout=timeout) as resp:
            status = getattr(resp, "status", 200)
            payload = resp.read().decode("utf-8", errors="replace")
            set_cookie_names: list[str] = []
            for header, value in resp.headers.items():
                if header.lower() == "set-cookie" and "=" in value:
                    set_cookie_names.append(value.split("=", 1)[0].strip())
    except urllib.error.HTTPError as exc:
        raise ProbeError(4, "NETWORK_ERROR", f"HTTP {exc.code} @ {url}") from exc
    except Exception as exc:  # noqa: BLE001 - 网络层异常统一收口
        raise ProbeError(4, "NETWORK_ERROR", f"请求失败 @ {url}: {exc}") from exc
    try:
        data = json.loads(payload)
    except json.JSONDecodeError as exc:
        raise ProbeError(4, "NETWORK_ERROR", f"响应非 JSON @ {url}: {exc}") from exc
    if not isinstance(data, dict):
        raise ProbeError(4, "NETWORK_ERROR", f"响应顶层非对象 @ {url}")
    return data, int(status), set_cookie_names


def build_url(base: str, endpoint: str, params: dict[str, str]) -> str:
    return (base.rstrip("/") + "/" + endpoint.lstrip("/")
            + "?" + urllib.parse.urlencode(params, quote_via=urllib.parse.quote))


def endpoint_path(name: str) -> str:
    """接口相对路径集中在此，便于用户按实际站点配置调整，不散落各处。"""
    paths = {
        "software": "spec/productSoftware",
        "table": "spec/specTable",
    }
    if name not in paths:
        raise ProbeError(3, "CONFIG_ERROR", f"未知接口标识：{name}")
    return paths[name]


def resolve_software(base: str, model: str, timeout: int, delay: float) -> tuple[str, str, int, dict[str, Any]]:
    """取 latest 版本；伪造 / 无数据型号返回 code=0 但 data 为空，须显式拦截。"""
    url = build_url(base, endpoint_path("software"), {"productModel": model})
    if delay:
        time.sleep(delay)
    data, status, cookies = http_get_json(url, timeout)
    if status != 200:
        raise ProbeError(4, "NETWORK_ERROR", f"版本接口非 200：{status}")
    if data.get("code") not in (0, "0", None):
        raise ProbeError(4, "NETWORK_ERROR", f"版本接口 code 非 0：{data.get('code')}")
    raw = data.get("data")
    versions = raw if isinstance(raw, list) else []
    if not versions:
        raise ProbeError(2, "MODEL_NOT_FOUND", "版本接口返回空 data（型号不存在或库内无数据）")
    chosen: str | None = None
    for item in versions:
        if isinstance(item, dict) and item.get("latest") in (True, "true", 1, "1"):
            chosen = str(item.get("software", ""))
            break
    if not chosen:
        for item in versions:
            if isinstance(item, dict) and str(item.get("software", "")).strip():
                chosen = str(item["software"]).strip()
                break
    if not chosen:
        raise ProbeError(2, "NO_DATA", "版本列表存在但无可用 software 值")
    return chosen, url, status, {"software_status": status, "software_url": url, "software_set_cookie": cookies,
                                 "software_count": len(versions)}


def fetch_table(base: str, model: str, software: str, timeout: int, delay: float) -> tuple[dict[str, Any], str, int, list[str]]:
    url = build_url(base, endpoint_path("table"), {"productModel": model, "software": software})
    if delay:
        time.sleep(delay)
    data, status, cookies = http_get_json(url, timeout)
    if status != 200:
        raise ProbeError(4, "NETWORK_ERROR", f"参数表接口非 200：{status}")
    if data.get("code") not in (0, "0", None):
        raise ProbeError(4, "NETWORK_ERROR", f"参数表 code 非 0：{data.get('code')}")
    payload = data.get("data")
    if not isinstance(payload, dict) or not payload.get("specItems"):
        raise ProbeError(2, "NO_DATA", "参数表返回空 specItems（型号存在但无参数，或 software 版本不匹配）")
    return data, url, status, cookies


def data_fingerprint(payload: dict[str, Any]) -> str:
    """忽略顶层时间戳，仅对 data 做规范化指纹，用于判「可重复打开」。"""
    data = payload.get("data")
    normalized = json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    import hashlib
    return hashlib.sha256(normalized.encode("utf-8")).hexdigest()


def match_items(items: list[Any], param: str) -> list[dict[str, Any]]:
    def field_values(item: dict[str, Any]) -> list[str]:
        vals = []
        for key in ("spec1", "spec2", "spec3", "spec4", "title"):
            v = item.get(key)
            if isinstance(v, str) and v.strip():
                vals.append(v.strip())
        return vals

    exact = [
        it for it in items
        if isinstance(it, dict) and any(v == param for v in field_values(it))
    ]
    if exact:
        return exact
    return [
        it for it in items
        if isinstance(it, dict) and any(param in v for v in field_values(it))
    ]


def clean_value(raw: str) -> tuple[str, bool]:
    """行级去重 + 说明性文字过滤；返回 (清洗值, 是否仅剩说明性文字)。"""
    lines = [ln.strip() for ln in raw.splitlines() if ln.strip()]
    unique = list(dict.fromkeys(lines))
    kept = [ln for ln in unique if not any(p.search(ln) for p in DESCRIPTIVE_PATTERNS)]
    if not kept:
        return (unique[0] if unique else ""), bool(unique)
    return "\n".join(kept), False


def main() -> int:
    parser = argparse.ArgumentParser(description="官网参数探针（D.5 第 4 行）")
    parser.add_argument("--model", required=True, help="待查型号（真实型号由调用方传入，脚本不内置）")
    parser.add_argument("--param", required=True, help="待查参数名（如端口数、光口数）")
    parser.add_argument("--base-url", default=None, help=f"接口基地址；缺省读 {ENV_BASE} 或 .env.local")
    parser.add_argument("--timeout", type=int, default=DEFAULT_TIMEOUT, help=f"超时秒数（默认 {DEFAULT_TIMEOUT}）")
    parser.add_argument("--delay", type=float, default=DEFAULT_DELAY, help=f"请求间隔秒（默认 {DEFAULT_DELAY}；设 0 关闭）")
    args = parser.parse_args()

    result: dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "status": "ERROR",
        "model": args.model,
        "param": args.param,
    }
    try:
        base = resolve_base_url(args.base_url)
        software, sw_url, sw_status, sw_meta = resolve_software(base, args.model, args.timeout, args.delay)
        payload, url, status, set_cookies = fetch_table(base, args.model, software, args.timeout, args.delay)
        items = payload.get("data", {}).get("specItems", [])
        matched = match_items(items, args.param)
        if not matched:
            raise ProbeError(
                1, "PARAM_NOT_FOUND",
                f"型号有 {len(items)} 条参数，但无字段匹配「{args.param}」",
            )

        raw_values = [str(it.get("val", "")) for it in matched if str(it.get("val", "")).strip()]
        if not raw_values:
            raise ProbeError(1, "PARAM_NOT_FOUND", f"命中参数「{args.param}」但 val 为空")
        value_raw = raw_values[0]
        value_clean, descriptive_only = clean_value(value_raw)

        # 可重复性：再取一次，仅比对 data（顶层 timestamp 每次不同属已知行为）
        if args.delay:
            time.sleep(args.delay)
        repeat_payload, _, _, _ = fetch_table(base, args.model, software, args.timeout, args.delay)
        repeatable = data_fingerprint(payload) == data_fingerprint(repeat_payload)

        parsed_url = urllib.parse.urlparse(url)
        query_keys = {k.lower() for k in urllib.parse.parse_qs(parsed_url.query).keys()}
        session_params = sorted(k for k in query_keys if any(h in k for h in SESSION_PARAM_HINTS))
        cookie_free = not session_params  # 请求侧已由 http_get_json 保证不带 cookie

        permissions = sorted({
            str(it.get("channelPermission", "")) for it in matched
            if str(it.get("channelPermission", "")).strip()
        })
        flags = ["SINGLE_SOURCE_E1S_NO_ELIMINATION_RIGHT"]
        if descriptive_only:
            flags.append("DESCRIPTIVE_VALUE_ONLY")
        if permissions:
            flags.append("CHANNEL_PERMISSION_PRESENT_RANGE_PENDING")
        if set_cookies or sw_meta["software_set_cookie"]:
            flags.append("WAF_SET_COOKIE_OBSERVED_REQUEST_SIDE_ABSENT")
        if len(raw_values) > 1:
            flags.append("MULTIPLE_MATCHES_FIRST_USED")

        # 原字段定位（审计用）：param 是**请求名**，可能命中分组名（spec1）、
        # 实际取值挂在 title 下。只记 param 会让「电源 = 固化电源供电」无法一步对位
        # ——页面里那台机的值是写在「受电类型」上的（D 口径的前提）。
        hit = next((it for it in matched if str(it.get("val", "")).strip()), {})
        source_title = str(hit.get("title") or "").strip()
        source_group = " / ".join(
            str(hit.get(k) or "").strip() for k in ("spec1", "spec2", "spec3", "spec4")
            if str(hit.get(k) or "").strip()
        )
        exact_hit = any(source_title == args.param for _ in (0,))

        result.update({
            "status": "OK",
            "value_raw": value_raw,
            "value_clean": value_clean,
            "source_title": source_title,
            "source_group": source_group,
            "match_mode": "exact" if exact_hit else "substring",
            "source_url": url,
            "http_status": status,
            "repeatable": repeatable,
            "cookie_free": cookie_free,
            "session_params_in_url": session_params,
            "request_carried_cookie": False,
            "response_set_cookie_names": sorted(set(set_cookies)),
            "evidence_grade": "E1-s",
            "flags": flags,
            "channel_permission": permissions or None,
            "software": software,
            "matched_item_count": len(matched),
            "spec_item_count": len(items),
            "software_source_url": sw_url,
            "software_count": sw_meta["software_count"],
            "notes": [
                "单源官网数据按 D-105 固定 E1-s、无淘汰权，不得判 E0。",
                "value_clean 仅做行级去重与说明文字过滤；入库前仍需人工/规则复核。",
                "channelPermission 非空时范围合规性未裁定，不得自行放行。",
            ],
        })
        if not repeatable or not cookie_free or status != 200:
            raise ProbeError(4, "NETWORK_ERROR", "判据未满足（不可重复 / 含会话参数 / 非 200）")
        return 0

    except ProbeError as exc:
        result["status"] = exc.status
        result["error"] = exc.message
        _log(f"[spec_probe] {exc.status}: {exc.message}")
        return exc.code
    except Exception as exc:  # noqa: BLE001 - 兜底，保证 stdout 永远是合法 JSON
        result["status"] = "INTERNAL_ERROR"
        result["error"] = str(exc)
        _log(f"[spec_probe] INTERNAL_ERROR: {exc}")
        return 4
    finally:
        print(json.dumps(result, ensure_ascii=False, sort_keys=False))


if __name__ == "__main__":
    sys.exit(main())
