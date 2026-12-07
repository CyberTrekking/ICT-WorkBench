#!/usr/bin/env python3
"""
从「官网参数页」和「报价单描述」抽 power_for / license_for / optional 三类候选边。

口径（五条，缺一条就会造出假边）：
  1) 只在**显式适用文本**里抽：官网写「适配于 …」，或描述写「适用于 / 支持型号 / 可适配 / 搭载」。
     不做「看起来像」的推断——模块能插任何 SFP 口这种，不是边，是端口类型匹配。
  2) **最长匹配优先**：`MODEL-0296(E) V2` 必须整串吃掉，不能退化成 `MODEL-0296(E)`。
     否则 V2 的配件会被安到非 V2 机型上，且这种错在条数上看不出来。
  3) 命中必须在**边界**上：前一个字符不能是字母数字，后一个字符不能是字母数字或 `(`。
     防 `MODEL-0565` 命中 `MODEL-0566` 内部。
  4) **part_kind 由子件自己的角色定，不由抽取顺序定**：
     授权的子件只能进 license_for，配件的子件只能进 optional。
     同一子件在两类里各出现一次 → part_kind 矛盾，validate_edges 会红，且语义上就是把配件当授权。
  5) **已被主表覆盖的不再抽**：板卡已有 fits_chassis、电源已有 requires，再抽一条 optional 是语义降级
     （把必配件写成可缺件）。判据是 (parent, child) 已存在任意关系即跳过。

输出 `.local/edge-candidates.csv`，不直接改主表：候选与已验边分开，合入由人裁决。
"""
from __future__ import annotations

def _supplier_facts(key: str) -> dict:
    """供应商侧的型号级事实（手册适用清单、配件例外），属业务数据，按 R-18 不入库。

    .local/ 已 gitignore；文件缺失时返回空表并打印——不静默当成「没有这条事实」，
    但也不阻断：这条线只影响回填与出边，不影响放行判定。
    """
    import json as _json
    from pathlib import Path as _Path
    p = _Path(__file__).resolve().parent.parent / ".local" / "supplier-facts.json"
    if not p.is_file():
        print(f"[supplier-facts] 缺 {p}，{key} 按空表处理（业务数据不在库内）", file=__import__("sys").stderr)
        return {}
    try:
        return _json.loads(p.read_text(encoding="utf-8")).get(key) or {}
    except Exception as exc:
        print(f"[supplier-facts] 解析失败（{exc}），{key} 按空表处理", file=__import__("sys").stderr)
        return {}



import csv
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCAL = ROOT / ".local"
DUMP = LOCAL / "spec-dump"
ROLES = LOCAL / "roles-266.csv"
MAIN = LOCAL / "composition-edges.csv"
OUT = LOCAL / "edge-candidates.csv"

TRIGGER = re.compile(r"适配于|适用于|支持型号|可适配|可搭载|搭载|配套")

# 子件角色 → (relation, part_kind, parent_side)。
# parent_side 必须与契约 direction 一致，否则 direction_twin 会判方向反了：
#   license_for 是 parent_is_part → parent 是授权，child 是主机
#   optional    是 parent_is_whole → parent 是整机，child 是配件
ROLE_ROUTE = {
    "license": ("license_for", "license", "part"),
    "accessory": ("optional", "other", "whole"),
}

# 已知「看起来是配件、实际必配」的例外：宁可不出边，也不出一张错边。数据在 .local/supplier-facts.json。
EXCLUDE_SUPPLIER = _supplier_facts("exclude_supplier")


def longest_first(text: str, models: list[str]) -> list[str]:
    """在 text 中做最长匹配优先的型号抽取（不重叠）。"""
    cand = []
    for m in models:
        if not m:
            continue
        for mt in re.finditer(re.escape(m), text):
            s, e = mt.start(), mt.end()
            if s > 0 and (text[s - 1].isalnum() or text[s - 1] == "-"):
                continue
            if e < len(text) and (text[e].isalnum() or text[e] == "("):
                continue
            cand.append((s, e, m))
    cand.sort(key=lambda x: (x[0], -(x[1] - x[0])))
    out, last_end = [], -1
    for s, e, m in cand:
        if s < last_end:
            continue
        out.append(m)
        last_end = e
    return out


def load_roles():
    rows = list(csv.DictReader(open(ROLES, encoding="utf-8-sig")))
    role = {(r["产品型号"] or "").strip(): (r["建议角色"] or "").strip() for r in rows}
    return rows, list(role), role


def existing_pairs() -> set[tuple[str, str]]:
    if not MAIN.exists():
        return set()
    return {(r["parent_sku"].strip(), r["child_sku"].strip())
            for r in csv.DictReader(open(MAIN, encoding="utf-8-sig"))}


def official_power_for(models: list[str], role: dict[str, str]) -> list[dict]:
    """官网参数页「最大PoE供电功率 / 对外输出电压」里的「适配于 …」。"""
    out = []
    for f in sorted(DUMP.glob("*.json")):
        src = f.stem
        if src not in role:
            continue
        for it in json.load(open(f, encoding="utf-8"))["data"]["specItems"]:
            val = str(it.get("val") or "")
            if "适配于" not in val:
                continue
            title = str(it.get("title") or "")
            for host in longest_first(val.split("适配于", 1)[1], models):
                if host == src:
                    continue
                out.append({
                    "relation": "power_for",
                    "parent_sku": host,
                    "child_sku": src,
                    "part_kind": "psu",
                    "required": "0",
                    "evidence_grade": "E1",
                    "evidence_ref": f"官网参数页 {src}「{title}」= {val[:60]}",
                    "source_kind": "official_spec_page",
                    "note": "PoE 注入器可配该 AP；AP 亦可由 PoE 交换机供电 → 可装不必配",
                })
    return out


def text_edges(rows, models, role, taken) -> list[dict]:
    out = []
    for r in rows:
        sku = (r["产品型号"] or "").strip()
        desc = (r["产品描述"] or "").strip()
        if sku in EXCLUDE_SUPPLIER or not TRIGGER.search(desc):
            continue
        route = ROLE_ROUTE.get((r["建议角色"] or "").strip())
        if route is None:
            continue
        relation, kind, parent_side = route
        for host in longest_first(desc, models):
            parent, child = (sku, host) if parent_side == "part" else (host, sku)
            if host == sku or (parent, child) in taken:
                continue
            if (role.get(host) or "") != "finished":
                continue  # 整机侧必须是 finished，否则是把子件当整机（D-021）
            out.append({
                "relation": relation,
                "parent_sku": parent,
                "child_sku": child,
                "part_kind": kind,
                "required": "0",
                "evidence_grade": "E1-s",
                "evidence_ref": f"报价单描述 {sku}：{desc[:80]}".replace("\n", " "),
                "source_kind": "quote_description",
                "note": "描述显式列出适用机型；报价单文本非官网 → E1-s 无淘汰权（对外唯一写法带连字符；数据里的 E1s 由导入别名映射）（R-11）",
            })
    return out


def main() -> int:
    rows, models, role = load_roles()
    taken = existing_pairs()

    edges = official_power_for(models, role) + text_edges(rows, models, role, taken)

    seen, uniq = set(), []
    for e in edges:
        k = (e["parent_sku"], e["child_sku"], e["relation"])
        if k in seen or (e["parent_sku"], e["child_sku"]) in taken:
            continue
        seen.add(k)
        uniq.append(e)

    # 自检：一个子件只能有一个 part_kind，否则是抽取口径错了
    kinds: dict[str, set[str]] = {}
    for e in uniq:
        kinds.setdefault(e["child_sku"], set()).add(e["part_kind"])
    bad = {k: v for k, v in kinds.items() if len(v) > 1}
    if bad:
        print(f"[FATAL] 同一子件 part_kind 矛盾 {len(bad)} 个：{list(bad.items())[:2]}")
        return 2

    cols = ["relation", "parent_sku", "child_sku", "part_kind", "required",
            "evidence_grade", "evidence_ref", "source_kind", "note"]
    with open(OUT, "w", newline="", encoding="utf-8") as fh:
        w = csv.DictWriter(fh, fieldnames=cols)
        w.writeheader()
        for e in sorted(uniq, key=lambda x: (x["relation"], x["parent_sku"], x["child_sku"])):
            w.writerow(e)

    by_rel: dict[str, int] = {}
    for e in uniq:
        by_rel[e["relation"]] = by_rel.get(e["relation"], 0) + 1
    print(f"候选边 {len(uniq)} 条 → {OUT}")
    for k, v in sorted(by_rel.items()):
        print(f"  {k:20s} {v}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
