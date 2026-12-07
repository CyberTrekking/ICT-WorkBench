"""补齐交换容量与包转发率：从官网批量拉「整机交换容量 / 整机包转发率」写入 specs.json。

背景：选型池 158 台交换机里有 69 台读不出交换容量，而核心 / 汇聚层的硬约束
（清单常写「交换容量≥1.36T」「包转发率≥426Mpps」）全靠它，读不到就直接判「无满足」。

官网写法是「598Gbps(bit/s)/5.98Tbps(bit/s)」这种「基础/满配」两段，
包转发率同理「148Mpps/222Mpps」。这里两段都存，选型时按需取。
"""
import json
import os
import re
import ssl
import sys
import time
import urllib.parse
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
PATH = os.path.join(ROOT, "spikes", "pick", "specs.json")
API = "https://BRAND.com/anno/api/spec/specTable"
SSL = ssl._create_unverified_context()


def _to_gbps(v):
    """'598Gbps(bit/s)/5.98Tbps(bit/s)' → (598.0, 5980.0)；'1.2Tbps' → (1200.0, None)"""
    if not v or v in ("不支持", "无", "-", "—"):
        return None, None
    nums = []
    for m in re.finditer(r"([\d.]+)\s*(T|G|M)", str(v), re.I):
        x = float(m.group(1))
        u = m.group(2).upper()
        nums.append(x * 1000 if u == "T" else (x if u == "G" else x / 1000))
    if not nums:
        return None, None
    return nums[0], (nums[1] if len(nums) > 1 else None)


def _to_mpps(v):
    if not v or v in ("不支持", "无", "-", "—"):
        return None, None
    nums = [float(m.group(1)) for m in re.finditer(r"([\d.]+)\s*Mpps", str(v), re.I)]
    if not nums:
        return None, None
    return nums[0], (nums[1] if len(nums) > 1 else None)


def main():
    sp = json.load(open(PATH, encoding="utf-8"))
    todo = [m for m in sp if not (sp[m] or {}).get("cap_g")]
    print(f"待补 {len(todo)} 台")
    ok = 0
    for m in todo:
        q = urllib.parse.urlencode({"productModel": m, "software": "不涉及"})
        try:
            req = urllib.request.Request(f"{API}?{q}", headers={"User-Agent": "Mozilla/5.0"})
            d = json.loads(urllib.request.urlopen(req, timeout=20, context=SSL).read().decode())
        except Exception:
            time.sleep(0.15)
            continue
        cap_raw = pps_raw = None
        for it in (d.get("data") or {}).get("specItems") or []:
            t = (it.get("title") or "").strip()
            if t == "整机交换容量":
                cap_raw = (it.get("val") or "").strip()
            elif t == "整机包转发率":
                pps_raw = (it.get("val") or "").strip()
        c1, c2 = _to_gbps(cap_raw)
        p1, p2 = _to_mpps(pps_raw)
        sp.setdefault(m, {})
        sp[m].update({"cap_raw": cap_raw, "pps_raw": pps_raw,
                      "cap_g": c1, "cap_g_full": c2, "pps_m": p1, "pps_m_full": p2})
        if c1:
            ok += 1
        time.sleep(0.12)
    json.dump(sp, open(PATH, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    print(f"拿到交换容量 {ok} 台")


if __name__ == "__main__":
    main()
