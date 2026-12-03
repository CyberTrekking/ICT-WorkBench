#!/usr/bin/env python3
"""从 .local/spec-dump 抽取四组能力，产出 .local/sku-capability-rows.yaml。

契约：contracts/sku-capability.yaml（D-235）
原则：五态——true / false / null / unknown / 整行不写，禁止用 0 或空串冒充 false。
"""
from __future__ import annotations

import argparse
import glob
import json
import re
import sys
from datetime import datetime, timezone

DUMP_GLOB = ".local/spec-dump/*.json"
OUT = ".local/sku-capability-rows.yaml"
NEG = {"不支持", "无", "—", "-", "N/A", "n/a"}

# 字段名常量（官网原文，禁止改名）
F_RADIO_RATE = "整机最大无线速率"
F_RADIO_RATE_ALT = "无线速率"        # 仅少数机型使用；值内混两项指标（2.4G + 整机最大）
F_RADIO_2G = "2.4 GHz无线速率"
F_RADIO_5G = "5 GHz_1无线速率"
F_RADIO_5G2 = "5 GHz_2无线速率"      # 三频 AP 的第二 5G 频段
F_ANTENNA = "天线"
F_AP_ROUTED = "最大可管理AP数(路由模式)"
F_AP_ACMODE = "最大可管理AP数(AC模式)"
F_AP_APMODE = "最大可管理AP数(AP模式)"
F_AP_REPEATER = "最大可管理AP数(有线中继模式)"
# NBR 系列用另一套字段名 + 多行复合值，语义含三种模式与一条约束式
F_AP_COUNT_ALT = "最大可管理AP数量"
# MF 框式：'最大支持的AP数量' 与 '每个AP包含最大的AP成员口数量' 语义未定（可能指板卡/成员口），
# 按五态原则不猜，登记到 unresolved 供人工判定
F_AP_COUNT_UNRESOLVED = "最大支持的AP数量"
F_AP_MEMBER_UNRESOLVED = "每个AP包含最大的AP成员口数量"
F_AP_MESH = "AP Mesh管理"
F_AP_WIRED = "AP有线口管理"
F_POE_PORTS = "PoE供电接口数"
F_POE_BUDGET = "整机最大PoE输出功率"
F_POE_PER = "单口最大PoE输出功率"
F_POE_STD = "PoE供电标准"
F_SDWAN = "SD-WAN"
F_SDWAN_PERF = "SD-WAN性能"
F_SDWAN_TUN = "SD-WAN支持组网隧道数"
F_SDWAN_BR = "SD-WAN最大组网分支数"
F_SDWAN_CAM = "SD-WAN最大摄像头带机数"


def first_line(s: str) -> str:
    """取首行——处理 '200\\n说明：…' 这类值污染。"""
    return (s or "").split("\n")[0].strip()


def num(s: str):
    """抽首个数字，单位丢弃。'≤54W'→54，'1775Mbps'→1775。无数字→None。"""
    m = re.search(r"(\d+(?:\.\d+)?)", first_line(s) or "")
    if not m:
        return None
    v = float(m.group(1))
    return int(v) if v.is_integer() else v


def tri_bool(s):
    """有值且非否定→True；否定词→False；空/缺→None。"""
    if s is None:
        return None
    t = first_line(s)
    if not t:
        return None
    if t in NEG:
        return False
    return True


def split_version(s):
    """'80Mbps（ReyeeOS 2.382及后续软件版本）' → ('80Mbps', 'ReyeeOS 2.382及后续软件版本')"""
    if not s:
        return None, None
    t = first_line(s)
    m = re.match(r"^([^（(]+?)\s*[（(](.+)[）)]\s*$", t)
    if m:
        return m.group(1).strip(), m.group(2).strip()
    return t, None


def parse_dump(path: str):
    """返回 (model, kv) 或 (None, None)。kv 保留原始值。"""
    try:
        data = json.load(open(path, encoding="utf-8"))
    except Exception:
        return None, None
    items = (data.get("data") or {}).get("specItems") or []
    if not items:
        return None, None
    model = (items[0].get("productModel") or "").strip()
    if not model:
        return None, None
    kv = {}
    for x in items:
        t = (x.get("title") or "").strip()
        v = (x.get("val") or "").strip()
        if t and t not in kv:
            kv[t] = v
    return model, kv


def parse_ap_count_alt(s: str):
    """解析 NBR 的四行复合值。

    示例：
        仅管理墙面AP：32
        仅管理普通AP：16
        同时管理墙面AP和普通AP：墙面AP数*0.5+普通AP数≤16。
        不支持License扩容
    → {wall_only:32, normal_only:16, mixed_formula:"墙面AP数*0.5+普通AP数≤16。",
       license_expandable:false}
    """
    if not s:
        return None
    out = {"wall_only": None, "normal_only": None,
           "mixed_formula": None, "license_expandable": None}
    hit = False
    for line in s.split("\n"):
        ln = line.strip()
        if not ln:
            continue
        if ln.startswith("仅管理墙面AP"):
            v = num(ln.split("：", 1)[-1])
            if v is not None:
                out["wall_only"] = v
                hit = True
        elif ln.startswith("仅管理普通AP"):
            v = num(ln.split("：", 1)[-1])
            if v is not None:
                out["normal_only"] = v
                hit = True
        elif ln.startswith("同时管理"):
            out["mixed_formula"] = ln.split("：", 1)[-1].strip() or None
            hit = True
        elif "License" in ln:
            out["license_expandable"] = not ln.startswith("不支持")
            hit = True
    return out if hit else None


def parse_radio_alt(s: str):
    """解析 '无线速率' 的混合值。

    '2.4 GHz: 300 Mbps\\n整机最大无线传输速率：300 Mbps'
    → (max=300, g2=300)
    """
    if not s:
        return None, None
    mx = g2 = None
    for line in s.split("\n"):
        ln = line.strip()
        if not ln:
            continue
        if "整机最大" in ln:
            mx = num(ln.split("：", 1)[-1].split(":", 1)[-1])
        elif ln.lower().startswith("2.4"):
            g2 = num(ln.split(":", 1)[-1])
    return mx, g2


def build(model: str, kv: dict) -> dict:
    # ---- radio ----
    alt_mx, alt_g2 = parse_radio_alt(kv.get(F_RADIO_RATE_ALT))
    mx = num(kv.get(F_RADIO_RATE))
    g2 = num(kv.get(F_RADIO_2G))
    if mx is None and alt_mx is not None:
        mx = alt_mx
    if g2 is None and alt_g2 is not None:
        g2 = alt_g2
    radio = {
        "has_radio": tri_bool(kv.get(F_RADIO_RATE)) if mx is None else True,
        "max_rate_mbps": mx,
        "rate_2g_mbps": g2,
        "rate_5g_mbps": num(kv.get(F_RADIO_5G)),
        "rate_5g2_mbps": num(kv.get(F_RADIO_5G2)),
        "antenna": (first_line(kv.get(F_ANTENNA)) or None),
    }
    # has_radio 只要速率有数即为 True；速率为 None 但字段存在且为否定时才 False
    if radio["max_rate_mbps"] is not None:
        radio["has_radio"] = True

    # ---- ac ----
    routed = num(kv.get(F_AP_ROUTED))
    acmode = num(kv.get(F_AP_ACMODE))
    apmode = num(kv.get(F_AP_APMODE))
    repeater = num(kv.get(F_AP_REPEATER))
    alt = parse_ap_count_alt(kv.get(F_AP_COUNT_ALT))
    # 区分：明确否定（值为「不支持」）→ false；有值但解析不出 → 进 unresolved，不得静默 false
    raw_alt = kv.get(F_AP_COUNT_ALT)
    alt_explicit_neg = tri_bool(raw_alt) is False
    alt_unparsed = bool(raw_alt) and alt is None and not alt_explicit_neg
    # capable 三态：有值→True；明确否定→False；有字段但解析不出/完全无字段→None
    has_known = bool(any(v is not None for v in (routed, acmode, apmode, repeater)) or alt)
    if has_known:
        ac_capable = True
    elif alt_explicit_neg:
        ac_capable = False
    else:
        ac_capable = None  # 未知：不等同「不具备」
    ac = {
        "capable": ac_capable,
        "max_aps": {
            "routed": routed,
            "ac_mode": acmode,
            "ap_mode": apmode,
            "repeater_mode": repeater,
            # NBR 三模式：墙面 / 普通 / 混合约束式
            "wall_only": (alt or {}).get("wall_only"),
            "normal_only": (alt or {}).get("normal_only"),
            "mixed_formula": (alt or {}).get("mixed_formula"),
            "license_expandable": (alt or {}).get("license_expandable"),
        },
        "ap_mesh": tri_bool(kv.get(F_AP_MESH)),
        "ap_manage_by_wired": tri_bool(kv.get(F_AP_WIRED)),
        # 语义未定或解析不出，进人工队列（五态：不猜）
        "unresolved": [
            f"{k}={kv[k]}" for k in (F_AP_COUNT_UNRESOLVED, F_AP_MEMBER_UNRESOLVED) if k in kv
        ] + ([f"{F_AP_COUNT_ALT}={raw_alt!r}"] if alt_unparsed else []),
    }

    # ---- poe_out ----
    poe = {
        "ports": num(kv.get(F_POE_PORTS)),
        "budget_w": num(kv.get(F_POE_BUDGET)),
        "per_port_w": num(kv.get(F_POE_PER)),
        "standard": (first_line(kv.get(F_POE_STD)) or None),
    }

    # ---- sdwan ----
    perf_raw = kv.get(F_SDWAN_PERF)
    perf_num, ver = split_version(perf_raw)
    sdwan = {
        "supported": tri_bool(kv.get(F_SDWAN)),
        "throughput_mbps": num(perf_num) if perf_num else None,
        "tunnels": num(kv.get(F_SDWAN_TUN)),
        "branches": num(kv.get(F_SDWAN_BR)),
        "camera_endpoints": num(kv.get(F_SDWAN_CAM)),
        "version_condition": ver,
    }

    return {"model": model, "radio": radio, "ac": ac, "poe_out": poe, "sdwan": sdwan}


def scan() -> list[dict]:
    rows, seen = [], set()
    for path in sorted(glob.glob(DUMP_GLOB)):
        model, kv = parse_dump(path)
        if model is None or model in seen:
            continue
        seen.add(model)
        rows.append(build(model, kv))
    return rows


def dump_yaml(rows: list[dict], out: str):
    ts = datetime.now(timezone.utc).astimezone().strftime("%Y-%m-%dT%H:%M:%S%z")
    lines = [
        "# 由 scripts/gen_capability.py 从 .local/spec-dump 生成，勿手改（D-235）",
        f"# generated_at: {ts}",
        f"# rows: {len(rows)}",
        "rows:",
    ]
    for r in rows:
        lines.append(f"  - model: {json.dumps(r['model'], ensure_ascii=False)}")
        for grp in ("radio", "ac", "poe_out", "sdwan"):
            lines.append(f"    {grp}: {json.dumps(r[grp], ensure_ascii=False)}")
    open(out, "w", encoding="utf-8").write("\n".join(lines) + "\n")


def stats(rows: list[dict]):
    n = len(rows)
    print(f"总行数 {n}")
    print(f"  自带无线   {sum(1 for r in rows if r['radio']['has_radio']):>4}")
    print(f"  集成 AC    {sum(1 for r in rows if r['ac']['capable']):>4}")
    print(f"  PoE 输出   {sum(1 for r in rows if r['poe_out']['ports']):>4}")
    print(f"  SD-WAN     {sum(1 for r in rows if r['sdwan']['supported']):>4}")
    print("\n组合分布（前 8）:")
    combo = {}
    for r in rows:
        k = "".join([
            "R" if r["radio"]["has_radio"] else "-",
            "A" if r["ac"]["capable"] else "-",
            "P" if r["poe_out"]["ports"] else "-",
            "S" if r["sdwan"]["supported"] else "-",
        ])
        combo[k] = combo.get(k, 0) + 1
    for k, v in sorted(combo.items(), key=lambda x: -x[1])[:8]:
        print(f"  {k}  {v:>4}    (R=无线 A=AC P=PoE S=SD-WAN)")


def self_test() -> int:
    """对真实 dump 断言四条硬规矩。"""
    rows = {r["model"]: r for r in scan()}
    checks = []

    def chk(name, cond, detail=""):
        checks.append((name, bool(cond), detail))

    # 规矩：has_radio 只对真有速率的为 True
    e = rows.get("MODEL-0312")
    chk("EG105GW-E 自带无线 1775", e and e["radio"]["has_radio"] and e["radio"]["max_rate_mbps"] == 1775)
    chk("EG105GW-E 无 PoE（null 不是 0）", e and e["poe_out"]["ports"] is None)
    chk("EG105GW-E 不支持 SD-WAN", e and e["sdwan"]["supported"] is False)

    # 规矩 A：多口径都保留
    g = rows.get("MODEL-0307 V2")
    chk("EG105G V2 双口径 32/300",
        g and g["ac"]["max_aps"]["routed"] == 32 and g["ac"]["max_aps"]["ac_mode"] == 300)

    # 规矩 C：PoE 口数 != 电口数
    p = rows.get("MODEL-0309 V2")
    chk("EG105G-P V2 PoE 4 口 54W", p and p["poe_out"]["ports"] == 4 and p["poe_out"]["budget_w"] == 54)

    # 规矩 D：同吞吐不同容量
    a, b = rows.get("MODEL-0315"), rows.get("MODEL-0322")
    chk("750M 两台容量不同（96 vs 384）",
        a and b and a["sdwan"]["throughput_mbps"] == b["sdwan"]["throughput_mbps"] == 750
        and a["sdwan"]["tunnels"] == 96 and b["sdwan"]["tunnels"] == 384)

    # 规矩 E：版本条件独立
    v = rows.get("MODEL-0319 V2")
    chk("EG210G-P V2 版本条件剥离",
        v and v["sdwan"]["throughput_mbps"] == 80 and v["sdwan"]["version_condition"]
        and "2.382" in v["sdwan"]["version_condition"])

    # 值污染：取首行数字
    m = rows.get("MODEL-0323")
    chk("EG310MG-P 摄像头 200（未吞说明）",
        m and m["sdwan"]["camera_endpoints"] == 200)

    # 五态：无字段必须 null
    n = rows.get("MODEL-0318 V2")
    chk("EG210G-E V2 无 PoE 字段 → null",
        n and n["poe_out"]["ports"] is None and n["poe_out"]["budget_w"] is None)

    # NBR 别名 + 多行复合值
    b = rows.get("MODEL-0460")
    chk("NBR-N7102-EA 复合值拆三模式",
        b and b["ac"]["capable"]
        and b["ac"]["max_aps"]["wall_only"] == 32
        and b["ac"]["max_aps"]["normal_only"] == 16
        and b["ac"]["max_aps"]["mixed_formula"]
        and "≤16" in b["ac"]["max_aps"]["mixed_formula"]
        and b["ac"]["max_aps"]["license_expandable"] is False)

    # MF 语义未定：不猜，进 unresolved（capable 应为 None 而非 False）
    mf = rows.get("MODEL-0415")
    chk("MF 语义未定 → capable=None、记 unresolved",
        mf and mf["ac"]["capable"] is None and len(mf["ac"]["unresolved"]) >= 1)

    # 防火墙明确「不支持」→ False，不是 None
    w = rows.get("MODEL-0617 MODEL-0062")
    chk("防火墙 AP=不支持 → capable=False",
        w and w["ac"]["capable"] is False and not w["ac"]["unresolved"])

    # 别名：'无线速率' 混合值拆两指标
    e2 = rows.get("MODEL-0298")
    chk("EAP201 别名拆分 300/300",
        e2 and e2["radio"]["has_radio"] and e2["radio"]["max_rate_mbps"] == 300
        and e2["radio"]["rate_2g_mbps"] == 300)

    # 三频 AP + 值污染：说明文字里含 2882，不得污染 5765
    r2 = rows.get("MODEL-0590(H)")
    chk("RAP2370(H) 三频 5G_2=5765（未取到 2882）",
        r2 and r2["radio"]["rate_5g2_mbps"] == 5765)

    # ---- 反向验证（选项 3）----
    # PoE 两字段必须同现：不得有「有预算无端口」或「有端口无预算」
    import glob as _g
    bad = []
    for f in _g.glob(DUMP_GLOB):
        m, kv = parse_dump(f)
        if not m:
            continue
        has_p = num(kv.get(F_POE_PORTS)) is not None
        has_b = num(kv.get(F_POE_BUDGET)) is not None
        if has_p != has_b:
            bad.append(m)
    chk(f"PoE 预算与接口数同现（异常 {len(bad)} 台）", not bad,
        f"异常: {bad[:3]}")

    # null 语义：家用路由带无线但不做 AC → capable=None 且 has_radio=True
    ew = rows.get("MODEL-0395(国内)")
    chk("EW3000GX 带无线但 capable=None（不适用≠待补）",
        ew and ew["radio"]["has_radio"] and ew["ac"]["capable"] is None)

    # null 占比必须可见：超过 80% 说明「未知」与「不适用」混在一起，须按形态解读
    _null_rate = sum(1 for r in rows.values() if r["ac"]["capable"] is None) / max(len(rows), 1)
    chk(f"capable=null 占 {_null_rate:.1%}（>80% 须按形态解读）", _null_rate > 0.80)

    ok = sum(1 for _, c, _ in checks if c)
    for name, cond, _ in checks:
        print(f"  {'PASS' if cond else 'FAIL'}  {name}")
    print(f"\n{ok}/{len(checks)}")
    return 0 if ok == len(checks) else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--stats", action="store_true")
    ap.add_argument("--model", help="只看某型号")
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--write", action="store_true", help=f"写入 {OUT}")
    args = ap.parse_args()

    if args.self_test:
        sys.exit(self_test())

    rows = scan()
    if args.stats or not (args.model or args.write):
        stats(rows)
    if args.model:
        for r in rows:
            if r["model"] == args.model:
                print(json.dumps(r, ensure_ascii=False, indent=2))
                break
        else:
            print(f"未找到 {args.model}")
    if args.write:
        dump_yaml(rows, OUT)
        print(f"已写入 {OUT}（{len(rows)} 行）")


if __name__ == "__main__":
    main()
