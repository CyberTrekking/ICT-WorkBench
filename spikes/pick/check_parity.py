"""双脚本对账：照单核价（pick_bom）与导出（export_bom）必须同额，否则退出非 0。

历史上两套逻辑各自演化，已漂过 191 元、40 元两次。此脚本作为门禁级自检。
"""
import re
import subprocess
import sys

BASE = "spikes/pick"


def run(script):
    r = subprocess.run([sys.executable, f"{BASE}/{script}"], capture_output=True, text=True)
    return r.stdout


def grab(text, pat):
    m = re.search(pat, text)
    return m.group(1).replace(",", "") if m else None


a = run("pick_bom.py")
b = run("export_bom.py")
pa = grab(a, r"合计\s+([\d,]+)\s+[\d,]+")
ca = grab(a, r"合计\s+[\d,]+\s+([\d,]+)")
pb, cb = grab(b, r"售价\s*([\d,]+)"), grab(b, r"成本\s*([\d,]+)")

print(f"pick_bom   : 售价 {pa}  成本 {ca}")
print(f"export_bom : 售价 {pb}  成本 {cb}")
ok = pa and pb and ca and cb and pa == pb and ca == cb
print("对账结果:", "一致 OK" if ok else "不一致 FAIL")
sys.exit(0 if ok else 1)
