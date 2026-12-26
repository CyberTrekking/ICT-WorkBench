#!/usr/bin/env python3
"""生成设备品类表 `.local/device-class.tsv`（model / class / source）。

**为什么需要**：`sku.role` 只分「成品 / 配件 / 授权」，分不出「这是交换机还是路由器还是 AP」。
没有品类，引擎会把 8 口路由器配到「8 口接入交换机」的需求上——端口数对得上，东西不对。

**两级来源，绝不混级**：
1. 官网 dump 的「产品类型」字段 = 结构直读，`source=official_field`（E1 级）；
2. 报价单「产品描述」里的品类关键词 = 线索，`source=quote_desc`（线索级，R-04 只允许做线索）；
3. 报价单描述里的**强线索词**（光纤收发器 / 日志审计 / 上网行为管理 / 防火墙）= 线索级，
   但词本身已经点明品类，优先于系列；
4. 官网「产品线 / 系列」名（`SMB交换机产品` / `SMB网关产品` / `SMB无线产品` / `SMB安全&云桌面产品`）
   = 类目级（E1 系列名，不是「产品类型」字段），用于 dump 里没有「产品类型」字段的型号；
5. 全都没有 → 不写进表，运行时按 unknown 处理（D-415 不猜）。
   配件（`role=accessory`）不配品类：品类是给能整机交付的东西用的，硬盘/电源不是交换机也不是网关。

产出不进仓库（R-18 / R-03：里面全是真实型号），由本脚本在使用者本机生成。
"""
from __future__ import annotations

import json
import glob
import os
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

# 官网系列名（evidence.jsonl 的 product_series）→ 中性品类。
# 只有「系列名本身就等于品类」的才映射；易光 / 家用 / 服务 三类不映射（同一系列里混着
# 光 AP、易光交换机、光模块，按系列一律判成 AP 会闹出「光交换机当 AP 报」）。
SERIES = {
    "SMB交换机产品": "switch",
    "SMB网关产品": "gateway",
    "SMB无线产品": "ap",
    "SMB安全&云桌面产品": "security",
}

# 描述里的强线索词：词义已经点明品类，优先级高于系列名（系列会把收发器归到「交换机产品」，
# 但一台 80 块的 4 口收发器当交换机进候选池会直接顶掉真交换机）。
DESC_STRONG = [
    ("收发器", "media_converter"),
    ("日志审计", "security"),
    ("审计带宽", "uac"),
    ("上网行为管理", "uac"),
]
# 「防火墙」**不能**进强线索：大量网关的描述里写着「内置状态检测防火墙」，那是功能不是品类，
# 按词判会把这批网关全判成防火墙（62 台）。真防火墙靠官网「产品类型」字段进表。

# 百兆机识别（round 298）：报价单描述里只有「百兆 / 10/100M」这种接入速率，
# 没有任何「千兆 / 10/100/1000」字样的交换机，接入侧就是百兆。
# **为什么单开一个品类**：引擎的 `copper_ports` 只数「有几个电口」，不分速率——
# 一台 24 口百兆非网管交换机（两百多块）能直接满足「24 口接入交换机」，
# 把千兆机顶掉。实测：案例3 形状（24 口 ×2）经济/均衡两档都选中了百兆机。
# 归到 `fe_switch` 后它不进 `switch` 候选；真要做百兆单再单开一层。
# 只认「接入侧是千兆」的写法。光写「千兆」不算——百兆 PoE 机的描述里常带
# 「2 个千兆上联口」，上联千兆不代表接入千兆（实测这样会漏掉 16 口百兆 PoE 机）。
GIGA_MARKS = ("千兆电口", "10/100/1000", "1000Mbps")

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
            elif (
                ("电口" in note or "以太网口" in note)
                and ("SFP" in note or "光口" in note)
                and any(k in note for k in ("三冗余", "宽温", "IP40", "工业"))
            ):
                # 工业交换机描述常不写「交换机」三个字，只列电口/光口 + 宽温/三冗余/IP40。
                # 这是描述级线索（source=quote_desc），不是型号前缀硬编码。
                out[key(model)] = "switch"
    finally:
        conn.close()
    return out


def is_fe_only(note: str) -> bool:
    """接入侧只有百兆：描述里出现百兆/10-100M，且没有任何千兆电口的写法。"""
    if not note:
        return False
    fe = ("百兆" in note) or ("10/100M" in note) or ("10/100Mbps" in note)
    giga = any(m in note for m in GIGA_MARKS)
    return fe and not giga


def notes_by_model() -> dict[str, str]:
    if not DB.exists():
        return {}
    conn = sqlite3.connect(DB)
    try:
        return {k.strip(): (v or "") for k, v in conn.execute("SELECT sku_id, note FROM sku")}
    finally:
        conn.close()


def from_strong_desc() -> dict[str, str]:
    if not DB.exists():
        return {}
    conn = sqlite3.connect(DB)
    out: dict[str, str] = {}
    try:
        for model, note in conn.execute("SELECT sku_id, note FROM sku WHERE note IS NOT NULL AND note <> ''"):
            hits = [(note.find(kw), cls) for kw, cls in DESC_STRONG if kw in note]
            if hits:
                out[key(model)] = min(hits, key=lambda x: x[0])[1]
    finally:
        conn.close()
    return out


def from_series(enabled: bool = False, gateway_only: bool = False) -> dict[str, str]:
    """官网系列名 → 品类。型号键去掉 `MODEL-` 前缀 + 去空格，两侧都归一。

    **整表默认关闭**（round 298）：这条来源会把 37 台「官网缺产品类型」的机型一次性放进
    候选池，实测金额会动（三单各省 21 元），而且会暴露「12 口网关电口参数没入库 → 一单
    0 候选」。这属于口径变更，等用户拍板后再用 `--series` 打开。

    D-857：`--series-gateway` 只补「SMB网关产品」系列里的网关（NBR 出口路由器），
    不打开其余交换机 / AP / 防火墙，用于出口带机量硬门槛选型，口径更窄。
    """
    if not (enabled or gateway_only):
        return {}
    path = os.environ.get("SPEC_EVIDENCE_JSONL", "")
    if not path:
        env = ROOT / ".env.local"
        if env.is_file():
            for raw in env.read_text(encoding="utf-8").splitlines():
                if raw.startswith("SPEC_EVIDENCE_JSONL="):
                    path = raw.split("=", 1)[1].strip()
    if not path or not Path(path).is_file():
        return {}
    out: dict[str, str] = {}
    for raw in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        try:
            rec = json.loads(raw)
        except Exception:
            continue
        series = (rec.get("product_series") or "").strip()
        cls = SERIES.get(series)
        if gateway_only and cls != "gateway":
            continue
        model = (rec.get("model") or "").strip()
        if cls and model:
            out.setdefault(key(model), cls)
    return out


def strip_brand(k: str) -> str:
    return k[3:] if k.startswith("MODEL-") else k


MANUAL_SOURCES = ("manual-", "user_defined_")


def load_manual() -> dict[str, tuple[str, str]]:
    """读已有表里的人工裁决行（manual-* / user_defined_*）。

    **为什么必须保留**：这张表不是纯脚本产物——D-501 / D-503 的人工裁决和易光拓扑的
    `user_defined_optical_topo` 是脚本推不出来的。早期版本直接重写整表，一跑就把这 54 行
    冲掉（本轮实测：35 行易光拓扑 + 19 行人工裁决全丢）。人工行优先级最高。
    """
    out: dict[str, tuple[str, str]] = {}
    if not OUT.is_file():
        return out
    for line in OUT.read_text(encoding="utf-8").splitlines()[1:]:
        p = line.split("\t")
        if len(p) < 3:
            continue
        if p[2].startswith(MANUAL_SOURCES):
            out[p[0].strip()] = (p[1], p[2])
    return out


def main() -> int:
    official = from_dump()
    strong = from_strong_desc()
    series = from_series(
        enabled="--series" in sys.argv,
        gateway_only="--series-gateway" in sys.argv,
    )
    desc = from_desc()
    models: list[tuple[str, str]] = []
    if DB.exists():
        conn = sqlite3.connect(DB)
        models = [(r[0], r[1]) for r in conn.execute("SELECT sku_id, role FROM sku")]
        conn.close()

    manual = load_manual()
    notes = notes_by_model()
    lines = ["model\tclass\tsource"]
    n_off = n_ser = n_str = n_desc = n_skip = n_man = n_fe = n_unknown = 0
    matched_manual: set[str] = set()
    for m, role in models:
        k = key(m)
        sk = strip_brand(k)
        if m.strip() in manual:
            cls, src = manual[m.strip()]
            lines.append(f"{m}\t{cls}\t{src}")
            n_man += 1
            matched_manual.add(m.strip())
            continue
        if role != "finished":
            # 品类只配给**能整机交付**的东西（D-415 的边界）。两类坑：
            # ①配件：某块网关硬盘的描述里写着「请搭载…网关」，按描述词会把这盘硬盘判成网关；
            # ②授权 / 板卡 / 套包 / 线缆：描述里也带「交换机」「无线」，round 297 审查实测
            #   系列名来源一开，132 行授权 + 59 行板卡 + 28 行套包都被写了品类（两张
            #   WS 授权还被判成 ac）。引擎只推成品，这些行除了把「库里有多少台某品类」数大、
            #   让报错句数错台数，没有别的用处，所以一律不写。
            n_skip += 1
            continue
        if k in official:
            cls = official[k]
            if cls == "switch" and is_fe_only(notes.get(m.strip(), "")):
                lines.append(f"{m}\tfe_switch\tquote_desc_speed")
                n_fe += 1
                continue
            lines.append(f"{m}\t{cls}\tofficial_field")
            n_off += 1
        elif k in strong or sk in strong:
            cls = strong.get(k) or strong[sk]
            lines.append(f"{m}\t{cls}\tquote_desc_strong")
            n_str += 1
        elif k in series or sk in series:
            cls = series.get(k) or series[sk]
            if cls == "switch" and is_fe_only(notes.get(m.strip(), "")):
                lines.append(f"{m}\tfe_switch\tquote_desc_speed")
                n_fe += 1
                continue
            lines.append(f"{m}\t{cls}\tofficial_series")
            n_ser += 1
        elif k in desc:
            if desc[k] == "switch" and is_fe_only(notes.get(m.strip(), "")):
                lines.append(f"{m}\tfe_switch\tquote_desc_speed")
                n_fe += 1
                continue
            lines.append(f"{m}\t{desc[k]}\tquote_desc")
            n_desc += 1
        else:
            n_unknown += 1

    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"写 {OUT}：{len(lines)-1} 行")
    print(f"  官网产品类型（E1）{n_off} / 官网系列名（E1 类目）{n_ser} / "
          f"描述强线索 {n_str} / 描述弱线索 {n_desc} / 百兆改判 {n_fe} / 人工保留 {n_man} / "
          f"非成品跳过 {n_skip} / 判不出 {n_unknown}")
    # 人工裁决静默丢失是 round 297 审查实测出来的坑：把一台机框改个名（加 -V2 后缀）重跑，
    # 人工保留从 54 掉到 53，那台机框被描述词重新判成 switch，整个输出一句提示都没有。
    # 人工行是对不上就消失的，必须报出来，否则下次「少了一行」只能靠人去数。
    lost = sorted(set(manual) - matched_manual)
    if lost:
        print(f"  **警告：{len(lost)} 行人工裁决没匹配上任何在库型号**（改名 / 下架？）：")
        for m in lost:
            print(f"    - {m}\t{manual[m][0]}\t{manual[m][1]}")
    if n_unknown:
        print(f"  判不出的 {n_unknown} 个按 unknown 处理：不进品类受限的候选池（D-415 不猜）")
    if "--series" not in sys.argv:
        extra = "；已用 --series-gateway 补网关系列" if "--series-gateway" in sys.argv else ""
        print(
            "  注：官网系列名来源**未启用**（加 --series 才用）——"
            f"37 台缺「产品类型」的机型仍按 unknown 处理，等口径拍板{extra}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
