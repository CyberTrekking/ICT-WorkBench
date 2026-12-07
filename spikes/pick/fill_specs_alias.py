"""补齐 specs.json：对官网查不到端口的型号做别名回退（-V2 ↔ 「 V2」空格写法，D-268）。"""
import json
import os
import ssl
import sys
import time
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

API = "https://BRAND.com/anno/api/spec/specTable"
SSL = ssl._create_unverified_context()
PATH = os.path.join(ROOT, "spikes", "pick", "specs.json")

FIELDS = {"千兆电口": "ge", "2.5G电口": "ge25", "百兆电口": "ge10", "千兆SFP光口": "sfp",
          "千兆光电复用口": "spsc", "万兆SFP+光口": "xs", "25G SFP28光口": "xs25",
          "40G QSFP+光口": "xs40", "100G QSFP28光口": "xs100",
          "总光口数": "fo_total", "总电口数": "ge_total", "适配产品": "fits"}


def one(model):
    q = urllib.parse.urlencode({"productModel": model, "software": "不涉及"})
    req = urllib.request.Request(f"{API}?{q}", headers={"User-Agent": "Mozilla/5.0"})
    d = json.loads(urllib.request.urlopen(req, timeout=20, context=SSL).read().decode())
    out = {}
    for it in (d.get("data") or {}).get("specItems") or []:
        t = (it.get("title") or "").strip()
        if t in FIELDS:
            out[FIELDS[t]] = (it.get("val") or "").strip()
    return out


def main():
    sp = json.load(open(PATH, encoding="utf-8"))
    todo = [m for m, v in sp.items()
            if not (v or {}).get("ge_total") and not (v or {}).get("fo_total")]
    print(f"待补 {len(todo)} 台")
    fixed = 0
    for m in todo:
        alts = [m.replace("-V2", " V2"), m.replace(" V2", "-V2"),
                m.replace(" V2", ""), m.replace("-V2", "")]
        got = {}
        for a in dict.fromkeys(alts):
            if a == m:
                continue
            try:
                g = one(a)
            except Exception:
                continue
            if g and (g.get("ge_total") or g.get("fo_total")):
                got = g
                got["_alias"] = a
                break
            time.sleep(0.1)
        if got:
            sp[m] = got
            fixed += 1
            print(f"  ✓ {m:<26} → 用别名「{got['_alias']}」拿到 电{got.get('ge_total')} 光{got.get('fo_total')}")
        time.sleep(0.12)
    json.dump(sp, open(PATH, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(f"补齐 {fixed} 台")


if __name__ == "__main__":
    main()
