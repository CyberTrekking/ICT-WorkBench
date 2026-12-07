"""全量体检：不依赖案例，直接扫数据与规则，提前暴露「案例碰不到」的问题。

用法：python3 spikes/pick/doctor.py
退出码：0 = 无 P0/P1；1 = 有 P0/P1（可挂进门禁）
"""
import collections
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_engine as E          # noqa: E402
import pick_any as A             # noqa: E402

P0, P1, P2 = [], [], []


def add(level, msg):
    {"P0": P0, "P1": P1, "P2": P2}[level].append(msg)


# ---------- 1. 数据字段完整性 ----------
raw = json.load(open("spikes/pick/sku.json", encoding="utf-8"))
skus = E.load()
sw = [s for s in skus if s.fam == "交换机"]

no_w = [s.model for s in sw if s.poe and not s.poe_w]
if no_w:
    add("P2", f"PoE 机功率仍读不到 {len(no_w)} 台：{no_w[:8]}（功率是硬约束，读不到会误判）")

no_cap = [s.model for s in sw if not s.sw_cap]
if len(no_cap) > len(sw) * 0.4:
    add("P2", f"交换机交换容量未知 {len(no_cap)}/{len(sw)} 台，容量类硬约束会退化为「无满足」")

no_port = [s.model for s in sw if not s.ports and s.model not in A.CHASSIS]
if no_port:
    add("P1", f"非机箱交换机端口数未知 {len(no_port)} 台：{no_port[:8]}")

# ---------- 2. 机箱配套完整性 ----------
for box, cfg in A.CHASSIS.items():
    if not cfg.get("psu"):
        add("P1", f"机箱 {box} 无配套电源型号 → 永远配不成整机（案例7/8 核心会整行不出价）")
    if not cfg.get("slots"):
        add("P1", f"机箱 {box} 槽位数未登记")

# ---------- 3. 套包解析完整性 ----------
kits = A.parse_kits()
all_bundle = [m for m in A.RAW if "套包" in m]
parsed = {k["kit"] for k in kits}
unparsed = [m for m in all_bundle if m not in parsed]
if unparsed:
    add("P2", f"套包无法解析构成 {len(unparsed)}/{len(all_bundle)}：{unparsed[:6]}"
              f"（描述为空或缺型号，只能人工核价）")

# ---------- 4. 每个分支至少能出价一次（不依赖案例） ----------
PROBE = {
    "switch": ("24口接入交换机", "24个千兆电口，4个千兆SFP光口，交换容量≥336G，包转发率≥120Mpps"),
    "poe": ("24口POE交换机", "24个千兆POE端口，4个千兆SFP光口，包转发率≥100Mpps，整机最大输出PoE功率370W"),
    "core": ("核心交换机", "千兆SFP光口≥24，电口≥4，SFP+光口≥4，交换容量≥598Gbps，包转发率≥309Mpps"),
    "router": ("出口路由器", "千兆电口≥4，带机量≥500台，支持IPSec VPN"),
    "firewall": ("边界防火墙", "吞吐量≥4Gbps，支持IPSec VPN，L2-L7威胁防护"),
    "ac": ("无线控制器", "管理AP≥60个，管理交换机≥30台"),
    "ap": ("无线AP", "Wi-Fi 6，802.11ax，整机速率≥2975Mbps，千兆上联"),
    "bridge": ("无线网桥", "5KM传输距离，千兆端口"),
    "onu": ("光网络单元ONU", "千兆电口≥4，1个SC光口"),
    "olt": ("OLT主机", "支持GPON，业务槽位≥4"),
    "industrial": ("工业交换机", "工业级，IP40防护，8个千兆电口"),
}
for kind, (name, feat) in PROBE.items():
    try:
        k = A.kind_of(name, feat)
    except Exception as e:
        add("P0", f"分类函数异常（{kind}）：{e}")
        continue
    if k != kind:
        add("P1", f"分类错位：{name} 被判成 {k}，应为 {kind}")

# ---------- 4b. 选型池里不允许有「无处可归」的机型 ----------
# 家族无法识别的机型，清单里出现同类设备时会落到「未识别」。
# 注意：kind_of 认的是清单项名称，这里只能拿型号+描述做近似判断，
# 因此只对 fam 未能归类的机型报警，不能对全量型号报警（否则全是假阳性）。
orphan = [f"{x.model}(fam={x.fam})" for x in skus
          if x.fam in ("其他", None, "") and A.kind_of(x.model, x.desc or "") is None]
if orphan:
    add("P1", f"{len(orphan)} 台机型家族与用途都认不出，清单出现同类设备会落到未识别：{orphan[:10]}")

# ---------- 4c. 价格倒挂（成本价高于售价）----------
abn = [(m, r.get("cost"), r.get("price")) for m, r in A.RAW.items()
       if r.get("cost") and r.get("price") and r["cost"] > r["price"]]
if abn:
    add("P2", f"成本价高于售价 {len(abn)} 条，报价前须人工核实：{abn[:5]}")

# ---------- 5. 同一规格多写法一致性 ----------
# 同一台机器的功率，换九种写法必须解析出同一个数
SYNONYMS = ["支持POE/POE+，POE功率370W", "支持PoE，PoE功率 370W",
            "整机POE最大输出功率370W", "PoE总输出功率370W",
            "最大PoE输出370W", "PoE预算370W", "PoE输出功率370W",
            "poe功率370w", "PoE输出 370W"]
vals = [A.E.poe_w_of(x) for x in SYNONYMS]
if any(v != 370 for v in vals):
    add("P0", f"同一功率多种写法解析不一致：{list(zip(SYNONYMS, vals))}")

# ---------- 输出 ----------
total = len(P0) * 100 + len(P1) * 10 + len(P2)
print("=" * 62)
print(f"体检：{len(raw)} 个报价单型号 / {len(skus)} 进入选型池 / 交换机 {len(sw)}")
print(f"套包：{len(all_bundle)} 个，可解析 {len(parsed)}")
print("=" * 62)
for tag, arr in (("P0 阻断", P0), ("P1 严重", P1), ("P2 关注", P2)):
    print(f"\n【{tag}】{len(arr)} 条")
    for m in arr:
        print("  -", m)
print(f"\n合计权重 {total}（P0×100 + P1×10 + P2×1）")
sys.exit(1 if (P0 or P1) else 0)
