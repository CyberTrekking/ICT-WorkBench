#!/usr/bin/env python3
"""按报价单型号抓官网参数表，落成 `import_spec_dump` 能吃的 dump 文件。

为什么单独一个脚本而不是在脚本里算槽位：槽位映射（先排除再包含、prefer、速率归一、
PoE 瓦数换算）只在 `core` 实现一次（R-01 / 3.2）。这里只做「下载并原样落盘」，
解析与入库交给 `core/ingest/src/bin/import_spec_dump.rs`。

用法：
    python3 scripts/dump_model_specs.py --models-from .local/board-ports.csv --column board --out .local/spec-dump

R-03：脚本本体不含任何厂商品牌字样 / 真实型号 / 域名；型号来自入参文件，
接口基地址来自环境变量 SPEC_API_BASE 或仓库根 `.env.local`（均不入库）。

退出码：0 全部成功（或无可抓）；1 有失败（逐条打印原因）。
"""
from __future__ import annotations

import argparse
import csv
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ENV_BASE = "SPEC_API_BASE"
ENV_FILE = ".env.local"
USER_AGENT = "spec-probe/1.0"
TIMEOUT = 60
DELAY = 0.35


def read_env_file(path: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    if not path.exists():
        return out
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        k, v = line.split("=", 1)
        out[k.strip()] = v.strip()
    return out


def base_url() -> str:
    v = os.environ.get(ENV_BASE, "").strip()
    if v:
        return v
    v = read_env_file(Path(ENV_FILE)).get(ENV_BASE, "").strip()
    if not v:
        raise SystemExit(f"未配置 {ENV_BASE}（环境变量或 {ENV_FILE}）")
    return v


def get_json(url: str) -> dict:
    req = urllib.request.Request(url, headers={"Accept": "application/json", "User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=TIMEOUT) as r:
        return json.loads(r.read().decode("utf-8"))


def build(base: str, endpoint: str, params: dict[str, str]) -> str:
    return base.rstrip("/") + "/" + endpoint + "?" + urllib.parse.urlencode(params, quote_via=urllib.parse.quote)


def pick_software(base: str, probe: str) -> str:
    data = get_json(build(base, "spec/productSoftware", {"productModel": probe}))
    versions = data.get("data") if isinstance(data.get("data"), list) else []
    if not versions:
        raise RuntimeError("版本接口空 data（型号不存在或库内无数据）")
    for it in versions:
        if isinstance(it, dict) and it.get("latest") in (True, "true", 1, "1"):
            s = str(it.get("software", "")).strip()
            if s:
                return s
    for it in versions:
        if isinstance(it, dict):
            s = str(it.get("software", "")).strip()
            if s:
                return s
    raise RuntimeError("版本列表无可用 software 值")


def fetch_table(base: str, probe: str, software: str) -> dict:
    data = get_json(build(base, "spec/specTable", {"productModel": probe, "software": software}))
    payload = data.get("data")
    if not isinstance(payload, dict) or not payload.get("specItems"):
        raise RuntimeError("参数表返回空 specItems")
    return data


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--models-from", required=True, help="含型号列的 CSV/TSV")
    ap.add_argument("--column", required=True, help="型号所在列名")
    ap.add_argument("--out", required=True, help="dump 输出目录")
    ap.add_argument("--prefix", default="", help="型号查询前缀（如厂商通用前缀），仅用于请求，不改文件名")
    ap.add_argument("--skip-existing", action="store_true", help="已有同名 dump 则跳过")
    a = ap.parse_args()

    base = base_url()
    src = Path(a.models_from)
    text = src.read_text(encoding="utf-8-sig")
    delim = "\t" if src.suffix.lower() in (".tsv", ".txt") else ","
    rows = list(csv.DictReader(text.splitlines(), delimiter=delim))
    if not rows or a.column not in rows[0]:
        raise SystemExit(f"列 `{a.column}` 不在 {src} 里")

    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    ok = fail = skip = 0
    for row in rows:
        model = (row.get(a.column) or "").strip()
        if not model:
            continue
        dst = out / f"{model}.json"
        if a.skip_existing and dst.exists():
            skip += 1
            continue
        probe = model if model.upper().startswith("MODEL-") else f"{a.prefix}{model}"
        try:
            sw = pick_software(base, probe)
            time.sleep(DELAY)
            data = fetch_table(base, probe, sw)
            # 把取数地址一起落盘：`sku_param.source_url` 要能回答「这条是哪个页面来的」，
            # 事后拼不出来（software 版本会变），只能在抓的那一刻记下（R-13）。
            data["_source"] = {
                "url": build(base, "spec/specTable", {"productModel": probe, "software": sw}),
                "fetched_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            }
            dst.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
            ok += 1
            print(f"OK   {model}  ({len(data['data']['specItems'])} 条参数)")
        except (urllib.error.URLError, RuntimeError, json.JSONDecodeError) as e:
            fail += 1
            print(f"FAIL {model}  {e}")
        time.sleep(DELAY)
    print(f"\n合计 ok={ok} fail={fail} skip={skip}  → {out}")
    return 0 if fail == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
