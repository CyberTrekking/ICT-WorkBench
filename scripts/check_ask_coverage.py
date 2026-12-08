#!/usr/bin/env python3
"""补参提问的覆盖自检（D-450）。

查两件事，都是「静默失效」类问题：

1. **登记槽位里谁没人管**：既不在任何题的 gates、也不在任何题的 fills。
   这种槽位永远问不到，引擎缺它也没人补——N-173-4 就是这么来的。
2. **只在 fills 里的槽位**：它不会自己触发提问，只能被别的 gate 带出来。
   逐个点名，逼人确认「这是有意为之」，而不是漏了。

退出码：发现「没人管」→ 1；只有「只在 fills」→ 0（但要打印，别当没事）。
"""
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASK = ROOT / "config/ask-flow.json"
REG = ROOT / "core/registry/slot-registry.yaml"

# 由选项直接推导、不需要单独提问的槽位（写明理由，不是白名单摆着好看）
DERIVED_BY_OPTION = {
    "load_type": "由「有没有要网线供电的设备」这题的选项推导（摄像头/AP/话机）",
    "form": "由「楼栋/楼层之间要连吗」「室内还是室外」的选项推导",
    "scene_area_band": "并入「大概多大」这题一起问，靠 copper_ports 的缺失带动，不单独 gate",
    "need_ac": "无线台数上去了才需要统一管理，按 AP 台数推，不问客户「要不要 AC」",
    "wifi_rate_mbps": "跟着「要不要 WiFi」一起问，客户只需要回答「能上网就行 / 要快一点」，不报 Mbps",
}

# 产品侧参数：客户永远答不上来，问了就是自欺。这些靠补参队列，不靠提问。
PRODUCT_SIDE = {
    "poe_in_w": "设备整机功耗，是产品事实",
    "poe_port_w": "单口 PoE 输出，是产品事实",
}


def slots_from_registry() -> list[str]:
    out = []
    for line in REG.read_text(encoding="utf-8").splitlines():
        s = line.strip()
        if s.startswith("- id:"):
            out.append(s.split(":", 1)[1].strip().strip('"').strip("'"))
    return out


def main() -> int:
    flow = json.loads(ASK.read_text(encoding="utf-8"))
    gates, fills = set(), set()
    for q in flow["questions"]:
        gates.update(q.get("gates") or [])
        fills.update(q.get("fills") or [])

    registered = slots_from_registry()
    orphan = [
        s
        for s in registered
        if s not in gates and s not in fills and s not in PRODUCT_SIDE and s not in DERIVED_BY_OPTION
    ]
    fills_only = [s for s in fills if s not in gates]

    print(f"登记槽位 {len(registered)} 个；gates 覆盖 {len(gates)} 个；fills 覆盖 {len(fills)} 个")

    unjudged = [s for s in fills_only if s not in DERIVED_BY_OPTION and s not in PRODUCT_SIDE]
    if fills_only:
        print("\n只在 fills（不会自己触发提问）：")
        for s in fills_only:
            why = DERIVED_BY_OPTION.get(s, "**没有登记理由**")
            print(f"  - {s}：{why}")

    if orphan:
        print("\n没人管（既不在 gates 也不在 fills，也不是产品侧参数）：")
        for s in orphan:
            print(f"  - {s}")

    if orphan:
        print("\n结论：有槽位没人补 → 视为缺陷，请加题或登记为推导槽位")
        return 1
    if unjudged:
        print(f"\n结论：{len(unjudged)} 个槽位只在 fills 且未登记理由 → 请补理由")
        return 1
    print("\n结论：ASK_COVERAGE_OK（没有无人管的槽位）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
