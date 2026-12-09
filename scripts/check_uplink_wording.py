#!/usr/bin/env python3
"""上联口写法覆盖检查（D-553）。

`uplink_sfp_ports` 的取数靠 `val_include`（值里必须含 10G/万兆 SFP 的某个写法）。
这个白名单的坏处是**静默丢弃**：库里出现一种新写法，取值直接变成「算不出来」，
交付页就会说「请人工确认上联够不够」——把能算的说成算不出来，而没人会发现问题。

所以把「官网到底有哪些上联口写法」变成机检：扫全部 dump，凡是标题含「上联口」、
值像端口描述（含 SFP 且不是速率），就必须命中白名单之一。出现新写法即失败，
提示把它加进 config/slot-field-map.json 的 val_include。

用法：python3 scripts/check_uplink_wording.py [--dump .local/spec-dump]
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

KNOWN = ["10G SFP+", "10G SFP", "万兆 SFP+", "万兆 SFP"]

# D-554（round 196 审查 Q3）：另一条取数盲区。有些机型把上联口写在「固化业务接口」里
# （值形如「4个SFP+接口」），标题不含「上联口」，所以既进不了白名单、也不会被上面那道闸拦住。
# 实测 16 台都写在路由/防火墙上（那些口本来就是业务口，不进上联预算），今天不产生错单。
# 但同一份官网模板完全可能把 OLT 的上联写进这一栏，届时预算会静默变成「算不出来」。
# 所以这一栏**只列清单、不硬红**——对路由/防火墙来说那些口确实是业务口。
OTHER_TITLES = ("固化业务接口",)


def main() -> int:
    dump = Path(".local/spec-dump")
    args = sys.argv[1:]
    if "--dump" in args:
        dump = Path(args[args.index("--dump") + 1])
    if not dump.is_dir():
        print(f"UPLINK_WORDING_SKIP: 没有 {dump}（CI 环境无 dump 副本）")
        return 0
    unknown: dict[str, list[str]] = {}
    unclassified: dict[str, list[str]] = {}
    seen = 0
    for f in sorted(dump.glob("*.json")):
        try:
            data = json.loads(f.read_text(encoding="utf-8"))
        except Exception:
            continue
        for it in data.get("data", {}).get("specItems", []):
            title = it.get("title") or ""
            val = it.get("val") or ""
            if any(t in title for t in OTHER_TITLES):
                if "SFP+" in val or "万兆 SFP" in val or "10G SFP" in val:
                    unclassified.setdefault(val.strip().replace("\n", " / ")[:60], []).append(f.stem)
                continue
            if "上联口" not in title:
                continue
            # 速率/标准类不是端口描述；「根据实际业务卡」是机框的未定值，按设计不取
            if "Mbps" in val or "Gbps" in val or "根据实际" in val:
                continue
            # 只认「SFP 类」的值：光 AP 的 `1 x 千兆SC分光口` 是 PON 侧端口，
            # 本来就该被排除，不算「未识别的上联写法」。
            if "SFP" not in val:
                continue
            seen += 1
            if any(k in val for k in KNOWN):
                continue
            unknown.setdefault(val.strip(), []).append(f.stem)
    if unknown:
        print("UPLINK_WORDING_FAIL: 有上联口写法不在白名单里，会被静默丢掉（取值变成「算不出来」）")
        for val, models in unknown.items():
            print(f"  - `{val}`  ← {', '.join(models[:4])}{' 等' if len(models) > 4 else ''}")
        print("  处置：加进 config/slot-field-map.json 的 slots.uplink_sfp_ports.val_include，再重导该槽位")
        return 1
    print(f"UPLINK_WORDING_OK: 上联口写法共 {seen} 条，全部在 {len(KNOWN)} 种已知写法内")
    if unclassified:
        n = sum(len(v) for v in unclassified.values())
        print(
            f"UPLINK_WORDING_NOTE: 另有 {n} 条把 SFP+ 口写在「固化业务接口」里（不进上联预算）。"
            "今天全是路由/防火墙的业务口，不拦；若哪天 OLT 也这么写，上联预算会变成「算不出来」："
        )
        for val, models in list(unclassified.items())[:8]:
            print(f"  - `{val}`  ← {', '.join(models[:3])}{' 等' if len(models) > 3 else ''}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
