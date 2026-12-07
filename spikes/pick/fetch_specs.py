"""从厂家官网接口批量拉取业务板卡/机箱的端口与容量参数，落成本地缓存。

用法：python3 spikes/pick/fetch_specs.py [--force]
产物：spikes/pick/specs.json
"""
import json
import os
import ssl
import sys
import time
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)

API = "https://BRAND.com/anno/api/spec/specTable"
OUT = "spikes/pick/specs.json"
ssl._create_default_https_context = ssl._create_unverified_context

# 端口/容量相关的官网参数名 → 本地字段
FIELD = {
    "千兆电口": "ge", "2.5G电口": "ge25", "万兆电口": "ge10",
    "千兆SFP光口": "sfp", "千兆SC光口": "spsc", "万兆SFP+光口": "xs",
    "25G SFP光口": "xs25", "40G SFP光口": "xs40", "100G SFP光口": "xs100",
    "总电口数": "ge_total", "总光口数": "fo_total",
    "交换容量": "sw_cap", "包转发率": "pps",
    "业务模块槽位": "slots", "业务线卡槽位": "slots",
    "电源槽位": "psu_slots", "适配产品": "fits",
}


def num(v):
    """官网值可能是「8」「不支持」「—」「8 个」等，取第一个整数。"""
    if not v:
        return None
    s = str(v).strip()
    if s in ("不支持", "无", "-", "—", "／", "/"):
        return 0
    digits = "".join(ch if ch.isdigit() else " " for ch in s).split()
    return int(digits[0]) if digits else None


def fetch(model):
    q = urllib.parse.urlencode({"productModel": "MODEL-" + model if not model.upper().startswith("MODEL-") else model,
                                "software": "不涉及"})
    req = urllib.request.Request(f"{API}?{q}", headers={"User-Agent": "Mozilla/5.0"})
    raw = json.loads(urllib.request.urlopen(req, timeout=20).read().decode("utf-8"))
    out = {}
    for it in (raw.get("data") or {}).get("specItems") or []:
        key = FIELD.get((it.get("title") or "").strip())
        if key:
            out[key] = it.get("val")
    return out


def main():
    force = "--force" in sys.argv
    cache = {}
    if os.path.exists(OUT) and not force:
        cache = json.load(open(OUT, encoding="utf-8"))
    sku = json.load(open("spikes/pick/sku.json", encoding="utf-8"))
    all_flag = "--all" in sys.argv
    if all_flag:
        targets = [r["model"] for r in sku]
    else:
        targets = [r["model"] for r in sku
                   if r["model"].startswith(("M6", "M7", "M8")) or r["model"] in
                   ("MODEL-0533", "MODEL-0537", "MODEL-0539", "MODEL-0540", "MODEL-0542",
                    "MODEL-0441", "MODEL-0443", "MODEL-0444")]
    done = 0
    for m in targets:
        if m in cache and not force:
            continue
        try:
            cache[m] = fetch(m)
            done += 1
            print(f"✓ {m:<28} {cache[m]}")
        except Exception as e:
            print(f"✗ {m:<28} {type(e).__name__}: {e}")
        time.sleep(0.12)
    json.dump(cache, open(OUT, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(f"\n新增 {done} 条，缓存共 {len(cache)} 条 → {OUT}")


if __name__ == "__main__":
    main()
