#!/usr/bin/env python3
"""补参提问的覆盖自检（D-450，D-460 加强）。

查「静默失效」：一个槽位在册、引擎缺它也没人补，方案就会悄悄做出错的决定。
判定一个槽位「有人管」必须满足下列**任一**条，且要有可机检的依据——不接受
「脚本里写了句理由」就算数（那是上一版的问题：一个硬编码白名单能把所有槽位放过）：

  A. 有题问它：出现在某题的 `gates` 里（缺了会触发提问）。
  B. 由选项产出：某题的某个 `option.sets` 里有这个槽位（**从 config 读，不看注释**）。
  C. 由代码推导：`core/ingest/src` 或 `core/match/src` 里真的出现该槽位名
     （说明有落值/推导/判定代码在处理它，不是只在白名单里挂个名）。
  D. 产品侧事实：客户答不上来（如整机功耗），列在 PRODUCT_SIDE 并写明为何。

退出码：有任何槽位四条都不满足 → 1。
"""
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASK = ROOT / "config/ask-flow.json"
REG = ROOT / "core/registry/slot-registry.yaml"
SRC_DIRS = [ROOT / "core/ingest/src", ROOT / "core/match/src"]
FIELD_MAP = ROOT / "config/slot-field-map.json"

# 产品侧事实：客户答不上来（问「这机器多少瓦」就是自欺）
PRODUCT_SIDE = {
    "poe_in_w": "设备整机功耗，是产品事实，客户答不上来",
    "poe_port_w": "单口 PoE 输出，是产品事实，客户答不上来",
}


def slots_from_registry() -> list[str]:
    out = []
    for line in REG.read_text(encoding="utf-8").splitlines():
        s = line.strip()
        if s.startswith("- id:"):
            out.append(s.split(":", 1)[1].strip().strip('"').strip("'"))
    return out


def option_set_slots(flow) -> set[str]:
    out = set()
    for q in flow["questions"]:
        for o in q.get("options") or []:
            out.update((o.get("sets") or {}).keys())
    return out


def in_field_map(slot: str) -> bool:
    """判定槽位在 slot-field-map 里注册了取数规则 = 产品侧真的有值可取。"""
    try:
        m = json.loads(FIELD_MAP.read_text(encoding="utf-8"))
    except Exception:
        return False
    return slot in (m.get("slots") or {})


def mentioned_in_code(slot: str) -> list[str]:
    hits = []
    for d in SRC_DIRS:
        for f in d.rglob("*.rs"):
            if f.name.endswith("_test.rs"):
                continue
            txt = f.read_text(encoding="utf-8", errors="ignore")
            # REGISTERED_SLOTS 常量本身就是「挂个名」，不能拿来证明有人处理
            if f.name == "lib.rs" and "REGISTERED_SLOTS" in txt:
                a = txt.find("pub const REGISTERED_SLOTS")
                b = txt.find("];", a)
                if a >= 0 and b > a:
                    txt = txt[:a] + txt[b + 2:]
            if slot in txt:
                hits.append(str(f.relative_to(ROOT)))
    return hits


def main() -> int:
    flow = json.loads(ASK.read_text(encoding="utf-8"))
    gates, fills = set(), set()
    for q in flow["questions"]:
        gates.update(q.get("gates") or [])
        fills.update(q.get("fills") or [])
    by_option = option_set_slots(flow)

    registered = slots_from_registry()
    print(
        f"登记槽位 {len(registered)} 个；gates {len(gates)}；由选项产出 {len(by_option)}"
        f"（{sorted(by_option)}）；产品侧 {len(PRODUCT_SIDE)}"
    )

    bad = []
    for s in registered:
        if s in gates:
            continue
        if s in by_option:
            continue
        if s in PRODUCT_SIDE:
            continue
        if in_field_map(s):
            print(f"  · {s}：没有题问它，但 slot-field-map 里有取数规则（产品侧有值可判）")
            continue
        code = mentioned_in_code(s)
        if code:
            print(f"  · {s}：没有题问它，但代码里在处理（{', '.join(code[:2])}）")
            continue
        bad.append(s)

    if bad:
        print("\n没人管（既不问、也不由选项产出、代码里也没有）：")
        for s in bad:
            print(f"  - {s}")
        print("\n结论：这些槽位永远拿不到值 → 要么加题，要么让选项产出，要么写明为何不问")
        return 1

    fills_only = sorted(s for s in fills if s not in gates)
    if fills_only:
        print(f"\n只在 fills（不会自己触发提问，但已有其他路径产出）：{fills_only}")

    print("\n结论：ASK_COVERAGE_OK（每个在册槽位都有可机检的来源）")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
