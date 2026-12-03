#!/usr/bin/env python3
"""以报价单型号为基准批量探测官网参数，生成 R 门禁证据清单（D-213 / D-105）。

用户拍板规则（2026-12-03）：
- 型号基准 = 本地配置 SPEC_PRICE_XLSX 指向的价格表型号；无 MODEL- 前缀则补前缀再探测。
- verified=true 当且仅当：探针 status=OK 且 http_status=200 且 repeatable=true
  且 cookie_free=true 且 session_params_in_url 为空。
- 入库证据等级恒为 E1-s、无淘汰权、不判 E0（D-105 不变）；本机证据清单按 R-18
  不进仓库（.local/ 已被 .gitignore 排除）。
- 输出 model 用报价单原始型号（不带补出的前缀），以便与覆盖表逐字对齐。

断点续跑：已写入 JSONL 的 model 会被跳过；--fresh 可强制重跑。
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROBE = ROOT / "scripts" / "spec_probe.py"
DEFAULT_OUT = ROOT / ".local" / "evidence.jsonl"


def default_price() -> Path:
    """品牌中性：价格表路径只从环境变量或本地未跟踪配置读取，不进仓库。"""
    value = os.environ.get("SPEC_PRICE_XLSX", "")
    if not value:
        local = ROOT / ".env.local"
        if local.exists():
            for line in local.read_text(encoding="utf-8").splitlines():
                if line.startswith("SPEC_PRICE_XLSX="):
                    value = line.split("=", 1)[1].strip()
                    break
    if not value:
        raise SystemExit("请在 .env.local 配置 SPEC_PRICE_XLSX（本地路径不入仓库）")
    return Path(value)

PARAMS = ("电源", "尺寸", "端口", "重量", "工作温度", "型号")
SHEET = "Sheet1"
VERIFICATION_RULE = (
    "user-rule@2026-12-03: status=OK AND http_status=200 AND repeatable=true "
    "AND cookie_free=true AND session_params_in_url=[]; grade stays E1-s, no elimination right"
)


def load_models(path: Path) -> list[tuple[str, str, str]]:
    """只读读报价单，返回 (原始型号, 产品系列, 产品描述)。"""
    try:
        import openpyxl
    except ImportError as exc:  # pragma: no cover - 环境依赖提示
        raise SystemExit("需要 openpyxl 读取报价单（仅本地数据准备用，不进 APP 依赖）") from exc
    wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
    if SHEET not in wb.sheetnames:
        raise SystemExit(f"报价单缺少 sheet {SHEET!r}: {wb.sheetnames}")
    ws = wb[SHEET]
    rows: list[tuple[str, str, str]] = []
    for row in ws.iter_rows(min_row=2, values_only=True):
        model = str(row[0] or "").strip()
        if not model:
            continue
        series = str(row[1] or "").strip()
        desc = str(row[5] or "").strip()
        rows.append((model, series, desc))
    return rows


def probe_one(model: str, timeout: int) -> dict:
    """探测一个型号；MODEL_NOT_FOUND 立即停止换参，PARAM_NOT_FOUND 继续换参。"""
    candidate = model if model.startswith("MODEL-") else "MODEL-" + model
    last: dict = {"status": "NO_PROBE_OUTPUT", "model": candidate}
    for param in PARAMS:
        try:
            done = subprocess.run(
                [
                    sys.executable,
                    str(PROBE),
                    "--model",
                    candidate,
                    "--param",
                    param,
                    "--timeout",
                    str(timeout),
                ],
                capture_output=True,
                text=True,
                timeout=timeout + 15,
            )
        except subprocess.TimeoutExpired:
            last = {"status": "PROBE_TIMEOUT", "model": candidate}
            break
        payloads = [line for line in done.stdout.splitlines() if line.startswith("{")]
        if not payloads:
            last = {"status": "NO_PROBE_OUTPUT", "model": candidate}
            continue
        try:
            item = json.loads(payloads[-1])
        except json.JSONDecodeError:
            last = {"status": "BAD_PROBE_JSON", "model": candidate}
            continue
        last = item
        status = item.get("status")
        if status == "OK":
            return item
        if status == "MODEL_NOT_FOUND":
            break
    return last


def verdict(item: dict) -> tuple[bool, str, str]:
    """按用户拍板规则判定 verified；返回 (verified, source_url, evidence_grade)。"""
    if item.get("status") != "OK":
        return False, "", ""
    url = str(item.get("source_url") or "").strip()
    checks = (
        item.get("http_status") == 200,
        item.get("repeatable") is True,
        item.get("cookie_free") is True,
        not item.get("session_params_in_url"),
        bool(url),
    )
    return (all(checks), url, str(item.get("evidence_grade") or ""))


def main() -> int:
    ap = argparse.ArgumentParser(description="报价单基准官网参数证据清单生成器（断点续跑）")
    ap.add_argument("--price", type=Path, default=default_price(), help="报价单 xlsx 路径")
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT, help="证据清单 JSONL 路径")
    ap.add_argument("--timeout", type=int, default=20, help="单次探测超时秒数")
    ap.add_argument("--delay", type=float, default=0.15, help="每次探测间隔秒数")
    ap.add_argument("--fresh", action="store_true", help="忽略已有清单，从头重跑")
    ap.add_argument("--limit", type=int, default=0, help="只处理前 N 个型号（调试用）")
    args = ap.parse_args()

    if not args.price.exists():
        raise SystemExit(f"报价单不存在: {args.price}")
    models = load_models(args.price)
    if args.limit:
        models = models[: args.limit]

    done: set[str] = set()
    if args.out.exists() and not args.fresh:
        for line in args.out.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            try:
                done.add(str(json.loads(line).get("model") or ""))
            except json.JSONDecodeError:
                continue
        print(f"[resume] 已有 {len(done)} 条，跳过", flush=True)

    args.out.parent.mkdir(parents=True, exist_ok=True)
    fetched_at = datetime.now(timezone.utc).isoformat(timespec="seconds")
    stats: dict[str, int] = {}
    total_ok = 0

    with args.out.open("a", encoding="utf-8") as fh:
        for idx, (model, series, desc) in enumerate(models, start=1):
            if model in done:
                stats["skipped"] = stats.get("skipped", 0) + 1
                continue
            item = probe_one(model, args.timeout)
            status = str(item.get("status") or "UNKNOWN")
            verified, url, grade = verdict(item)
            row = {
                "model": model,
                "probe_model": item.get("model") or (model if model.startswith("MODEL-") else "MODEL-" + model),
                "product_series": series,
                "quote_description": desc,
                "param": item.get("param") or "",
                "param_value_raw": item.get("value_raw") or "",
                "source_title": item.get("source_title") or "",
                "source_group": item.get("source_group") or "",
                "match_mode": item.get("match_mode") or "",
                "probe_status": status,
                "source_url": url,
                "verified": verified,
                "verification_rule": VERIFICATION_RULE if verified else "",
                "manual_entry": False,
                "evidence_grade": grade,
                "http_status": item.get("http_status"),
                "repeatable": item.get("repeatable"),
                "cookie_free": item.get("cookie_free"),
                "session_params_in_url": item.get("session_params_in_url") or [],
                "software": item.get("software") or "",
                "fetched_at": fetched_at,
            }
            fh.write(json.dumps(row, ensure_ascii=False) + "\n")
            fh.flush()
            os.fsync(fh.fileno())
            stats[status] = stats.get(status, 0) + 1
            total_ok += int(verified)
            if idx % 20 == 0 or verified:
                print(
                    f"[{idx}/{len(models)}] {model[:32]:32s} {status:18s} "
                    f"verified={verified} 累计合格={total_ok}",
                    flush=True,
                )
            if args.delay:
                time.sleep(args.delay)

    print("\n=== 探测完成 ===")
    print(f"输出: {args.out}")
    print(f"型号总数: {len(models)}")
    print(f"verified=true: {total_ok}")
    for key in sorted(stats):
        print(f"  {key}: {stats[key]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
