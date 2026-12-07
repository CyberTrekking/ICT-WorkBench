"""抽样校验：拿厂家官网参数核对本地从「报价单描述」解析出来的端口/容量，找出解析错误。

用法：python3 spikes/pick/audit_ports.py [抽样台数]
"""
import json
import os
import random
import ssl
import sys
import time
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_engine as E  # noqa: E402

API = "https://BRAND.com/anno/api/spec/specTable"
SSL = ssl._create_unverified_context()


def spec(model):
    q = urllib.parse.urlencode({"productModel": model, "software": "不涉及"})
    req = urllib.request.Request(f"{API}?{q}", headers={"User-Agent": "Mozilla/5.0"})
    d = json.loads(urllib.request.urlopen(req, timeout=20, context=SSL).read().decode())
    out = {}
    for it in (d.get("data") or {}).get("specItems") or []:
        out[(it.get("title") or "").strip()] = (it.get("val") or "").strip()
    return out


def num(v):
    if not v or v in ("不支持", "无", "-", "—"):
        return 0
    digits = "".join(c if c.isdigit() else " " for c in str(v)).split()
    return int(digits[0]) if digits else 0


def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 15
    pool = [s for s in E.load() if s.fam == "交换机" and s.ports_src == "desc"]
    skus = [s for s in E.load() if s.fam == "交换机" and s.ports]
    random.seed(11)
    sample = random.sample(pool, min(n, len(pool))) if pool else random.sample(skus, min(n, len(skus)))
    print(f"（剩余仍需靠描述猜端口的交换机 {len(pool)} 台）\n")
    bad = 0
    for s in sample:
        try:
            w = spec(s.model)
        except Exception as e:
            print(f"?  {s.model:<30} 拉取失败 {type(e).__name__}")
            continue
        if not w:
            print(f"?  {s.model:<30} 官网无数据")
            continue
        # 官网口径：总电口 + 总光口
        ge = num(w.get("千兆电口")) + num(w.get("2.5G电口")) + num(w.get("万兆电口")) + num(w.get("百兆电口"))
        fo = num(w.get("总光口数"))
        tot = ge                      # 端口数口径 = 电口数（清单「24口交换机」指电口）
        if tot == 0:
            print(f"-  {s.model:<30} 官网端口全为 0/不支持，跳过")
            continue
        local = s.ports or 0
        flag = "✓" if local == tot else "✗"
        if local != tot:
            bad += 1
        print(f"{flag}  {s.model:<30} 本地 {local:>3}  | 官网 电{ge}+光{fo}={tot:<3} "
              f"| 千兆电口={w.get('千兆电口')} 千兆SFP={w.get('千兆SFP光口')} 万兆={w.get('万兆SFP+光口')}")
        time.sleep(0.25)
    print(f"\n抽样 {len(sample)} 台，端口不一致 {bad} 台")


if __name__ == "__main__":
    main()
