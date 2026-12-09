#!/usr/bin/env python3
"""生成设备品类表 `.local/device-class.tsv`（model / class / source）。

**为什么需要**：`sku.role` 只分「成品 / 配件 / 授权」，分不出「这是交换机还是路由器还是 AP」。
没有品类，引擎会把 8 口路由器配到「8 口接入交换机」的需求上——端口数对得上，东西不对。

**两级来源，绝不混级**：
1. 官网 dump 的「产品类型」字段 = 结构直读，`source=official_field`（E1 级）；
2. 报价单「产品描述」里的品类关键词 = 线索，`source=quote_desc`（线索级，R-04 只允许做线索）；
3. 两者都没有 → 不写进表，运行时按 unknown 处理（D-415 不猜）。

产出不进仓库（R-18 / R-03：里面全是真实型号），由本脚本在使用者本机生成。
"""
from __future__ import annotations

import json
import glob
import re
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DUMP = ROOT / ".local" / "spec-dump"
DB = ROOT / ".local" / "ictwb.db"
OUT = ROOT / ".local" / "device-class.tsv"

# 官网「产品类型」→ 中性品类
OFFICIAL = {
    "盒式机箱（主机）": "switch",
    "机架式机箱（主机）": "chassis",
    "业务接口板": "board",
    "机架式业务板": "board",
    "吸顶AP": "ap",
    "面板AP": "ap",
    "室外AP": "ap",
    "主机": "gateway",
    "网桥": "bridge",
    "主控引擎": "engine",
    "AC": "ac",
}

# 描述关键词 → 品类。顺序即优先级：先判得越具体的越靠前。
DESC_RULES = [
    ("主控引擎", "engine"),
    ("业务板", "board"),
    ("接口板", "board"),
    ("无线控制器", "ac"),
    ("网桥", "bridge"),
    ("无线接入点", "ap"),
    ("吸顶", "ap"),
    ("面板式", "ap"),
    ("面板", "ap"),
    ("交换机", "switch"),
    ("路由器", "gateway"),
    ("网关", "gateway"),
]


def key(s: str) -> str:
    return re.sub(r"\s+", "", s or "").lower()


def from_dump() -> dict[str, str]:
    out: dict[str, str] = {}
    for f in sorted(glob.glob(str(DUMP / "*.json"))):
        try:
            d = json.load(open(f, encoding="utf-8"))
        except Exception:
            continue
        data = d.get("data") or {}
        items = data.get("specItems") or []
        model = ""
        kind = ""
        for it in items:
            title = (it.get("title") or "").strip()
            if not model and it.get("productModel"):
                model = it["productModel"]
            if title == "产品类型" and not kind:
                kind = (it.get("val") or "").strip()
        if not model or not kind:
            continue
        cls = OFFICIAL.get(kind)
        if cls:
            out[key(model)] = cls
    return out


def from_desc() -> dict[str, str]:
    if not DB.exists():
        return {}
    conn = sqlite3.connect(DB)
    out: dict[str, str] = {}
    try:
        rows = conn.execute("SELECT sku_id, note FROM sku WHERE note IS NOT NULL AND note <> ''")
        for model, note in rows:
            # D-486：按**关键词在描述里出现的位置**判定，而不是规则列表顺序。
            # 反例：某安全网关的描述开头是「10 口路由器」，末尾却提到「可管理…网管交换机」，
            # 按列表顺序会被判成交换机，于是「防火墙」需求把一台 4Gbps 的网关判为品类不符。
            hits = [(note.find(kw), cls) for kw, cls in DESC_RULES if kw in note]
            if hits:
                out[key(model)] = min(hits, key=lambda x: x[0])[1]
    finally:
        conn.close()
    return out


def main() -> int:
    official = from_dump()
    desc = from_desc()
    models: list[str] = []
    if DB.exists():
        conn = sqlite3.connect(DB)
        models = [r[0] for r in conn.execute("SELECT sku_id FROM sku")]
        conn.close()

    lines = ["model\tclass\tsource"]
    n_off = n_desc = n_unknown = 0
    for m in models:
        k = key(m)
        if k in official:
            lines.append(f"{m}\t{official[k]}\tofficial_field")
            n_off += 1
        elif k in desc:
            lines.append(f"{m}\t{desc[k]}\tquote_desc")
            n_desc += 1
        else:
            n_unknown += 1

    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"写 {OUT}：{len(lines)-1} 行")
    print(f"  官网产品类型（E1）{n_off} / 描述线索 {n_desc} / 判不出 {n_unknown}")
    if n_unknown:
        print(f"  判不出的 {n_unknown} 个按 unknown 处理：不进品类受限的候选池（D-415 不猜）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
