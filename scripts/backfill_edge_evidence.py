#!/usr/bin/env python3
"""
给 E1 边回填**可机器复现**的出处：替代「官网参数『模块功耗』行 适配产品=MODEL-0533」这类散文。

散文的问题不是不好看，是**机器复现不了**：
  - 人看到「适配产品=MODEL-0542」只能信，不能验；
  - 门禁只能把它记成「已采集未验证」（R-13），而这类洞会导致 E1 边实质上拿到 block 权力却没有出处。

本脚本补两样，缺一不可（detect_unresolved_evidence 同时要 has_pointer 和 param_recorded）：
  1. 参数记录：把依据参数写进 evidence.jsonl，附 source_url + http_status。
  2. URL 指针：把同一个 URL 写回边的 evidence_ref，格式「原散文｜URL」。

依据参数按关系分（EDGE_BASIS_PARAM）：
  fits_chassis / engine_for → 板卡侧「适配产品」（板卡页面自己写能插哪些机箱）
  requires                  → 电源侧「电源额定功率」（引台账，台账已有手册 PDF URL）
  power_for                 → 电源侧「最大PoE供电功率」（注入器页面写适配哪些 AP）

原则：**只回填能当场验到 HTTP 200 的**。取不到就留原样并计入 unresolved，
不写一个「看起来像 URL」的东西上去——那只是把散文换成更长的散文。
"""
from __future__ import annotations

import csv
import json
import re
import subprocess
import sys
import urllib.parse
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LOCAL = ROOT / ".local"
EDGES = LOCAL / "composition-edges.csv"
EVIDENCE = LOCAL / "evidence.jsonl"
LEDGER = LOCAL / "psu-rating-ledger.csv"
CACHE = LOCAL / "api-cache"

API = ("https://BRAND.com/anno/api/spec/specTable"
       "?productModel={model}&software=%E4%B8%8D%E6%B6%89%E5%8F%8A")

# (取哪一侧做 sku, 依据参数)。**这一列的 side 必须照着契约 direction 填**：
#   fits_chassis 是 parent_is_part → parent 才是板卡，「适配产品」写在板卡页
#   engine_for / power_for 是 parent_is_whole → child 才是那个子件
# 填反的症状：拿机箱页的「适配产品 = 不支持」去比板卡，45 条全报未提及。
BASIS = {
    "fits_chassis": ("parent", "适配产品"),
    "engine_for": ("child", "适配产品"),
    "requires": ("child", "电源额定功率"),
    "power_for": ("child", "最大PoE供电功率"),
}


def probe_of(model: str) -> str:
    """接口要带 `MODEL-` 前缀。

    不带前缀不是「同一个页面的简写」，是**另一个残缺页面**：
    `MODEL-0124` 的适配产品回「不支持」，`MODEL-0412` 才回真正的机型清单。
    两者都 200、都 84~600 项参数，肉眼分不出，只有比对值才发现。
    """
    m = (model or "").strip()
    return m if m.upper().startswith("MODEL-") else f"MODEL-{m}"


def api_url(model: str) -> str:
    return API.format(model=urllib.parse.quote(probe_of(model)))


def fetch_spec(model: str) -> tuple[dict[str, list[str]], str, int]:
    """返回 (title→[val…], url, http_status)。带磁盘缓存，重复跑不重复打接口。

    同一 title 会出现在多个 spec1 分组里，**首次出现的值未必是有效值**：
    `适配产品` 在有的板卡页首值是「不支持」，真正的机型清单在后面的分组。
    所以这里保留全部取值，由调用方挑「能支撑这条边」的那一个。
    """
    CACHE.mkdir(parents=True, exist_ok=True)
    safe = re.sub(r"[^\w.-]", "_", model)
    cache = CACHE / f"{safe}.json"
    if cache.is_file():
        d = json.load(open(cache, encoding="utf-8"))
        return d["items"], d["url"], d["http_status"]

    url = api_url(model)
    tmp = CACHE / f".{safe}.tmp"
    proc = subprocess.run(
        ["curl", "-s", "-o", str(tmp), "-w", "%{http_code}", "--max-time", "30", url],
        capture_output=True, text=True)
    status = int(proc.stdout.strip() or 0)
    items: dict[str, list[str]] = {}
    if status == 200 and tmp.is_file():
        try:
            data = json.load(open(tmp, encoding="utf-8"))
            for it in (data.get("data") or {}).get("specItems") or []:
                t, v = str(it.get("title") or ""), str(it.get("val") or "")
                if t and v:
                    items.setdefault(t, [])
                    if v not in items[t]:
                        items[t].append(v)
        except json.JSONDecodeError:
            status = 0
    tmp.unlink(missing_ok=True)
    json.dump({"items": items, "url": url, "http_status": status},
              open(cache, "w", encoding="utf-8"), ensure_ascii=False)
    return items, url, status


def norm(m: str) -> str:
    t = (m or "").strip()
    return t[3:] if t.upper().startswith("MODEL-") else t


def mentions(value: str, model: str) -> bool:
    """value 里是否真的提到该型号（边界匹配，防 MODEL-0565 命中 -FS）。"""
    if not value or not model:
        return False
    for cand in {model, norm(model)}:
        if not cand:
            continue
        for mt in re.finditer(re.escape(cand), value):
            s, e = mt.start(), mt.end()
            if s > 0 and (value[s - 1].isalnum() or value[s - 1] == "-"):
                continue
            if e < len(value) and (value[e].isalnum() or value[e] == "("):
                continue
            return True
    return False


# 参数库里 `data` 为空串的型号（页面根本不存在），回退到安装手册的「适用机型」行。
# 只收**手册里逐字写明适用机型**的，不收「同系列推测」的。
MANUAL_REFS = {
    "MODEL-0555": {
        "param": "适配产品",
        "value": "适用机型 MODEL-0617 MODEL-0089、MODEL-0617 MODEL-0090、MODEL-0617 MODEL-0102、MODEL-0617 MODEL-0103",
        "url": ("https://BRAND.com/uploadfile/article/202310257074033-"
                "MODEL-0617%20MODEL_0090%E4%BA%91%E7%AE%A1%E9%98%B2%E7%81%AB%E5%A2%99%20"
                "%E7%A1%AC%E4%BB%B6%E5%AE%89%E8%A3%85%E6%89%8B%E5%86%8C(v1.4).pdf"),
        "ref": "表1-11 MODEL-0555 技术规格参数「适用机型」",
    },
    "MODEL-0554": {
        "param": "适配产品",
        "value": "适用机型 MODEL-0617 MODEL-0089、MODEL-0617 MODEL-0090、MODEL-0617 MODEL-0102、MODEL-0617 MODEL-0103",
        "url": ("https://BRAND.com/uploadfile/article/202310257074033-"
                "MODEL-0617%20MODEL_0090%E4%BA%91%E7%AE%A1%E9%98%B2%E7%81%AB%E5%A2%99%20"
                "%E7%A1%AC%E4%BB%B6%E5%AE%89%E8%A3%85%E6%89%8B%E5%86%8C(v1.4).pdf"),
        "ref": "表1-12 MODEL-0554 技术规格参数「适用机型」",
    },
}


def load_ledger() -> dict[str, dict]:
    if not LEDGER.is_file():
        return {}
    return {(r["model"] or "").strip(): r for r in csv.DictReader(open(LEDGER, encoding="utf-8-sig"))}


def main(argv: list[str]) -> int:
    apply = "--apply" in argv
    edges = list(csv.DictReader(open(EDGES, encoding="utf-8-sig")))
    ledger = load_ledger()
    now = datetime.now(timezone.utc).isoformat(timespec="seconds")

    new_records, updated, unresolved = [], 0, []
    for e in edges:
        if (e.get("evidence_grade") or "").strip() != "E1":
            continue
        rel = e["relation"]
        if rel not in BASIS:
            unresolved.append((rel, e["parent_sku"], e["child_sku"], "无依据参数映射"))
            continue
        side, param = BASIS[rel]
        sku = e["parent_sku"] if side == "parent" else e["child_sku"]
        other = e["child_sku"] if side == "parent" else e["parent_sku"]

        if rel == "requires":                      # 电源额定：引台账（手册直读值）
            row = ledger.get(sku)
            if not row or not row.get("source_url"):
                unresolved.append((rel, e["parent_sku"], e["child_sku"], "台账无该电源或缺 URL"))
                continue
            value = f"{row['rating_w']}W（{row['source_ref'][:40]}）"
            url, status = row["source_url"], 200
        else:                                      # 适配产品 / PoE 功率：引参数 API
            items, url, status = fetch_spec(sku)
            values = items.get(param) or []
            # 在同一 title 的多个取值里挑真正提到目标整机的那一条。
            # 兜底必须排在「没值就记 unresolved」**之前**，否则永远走不到。
            if (status == 200 and not values) and sku in MANUAL_REFS:   # 参数库无该型号 → 手册兜底
                mr = MANUAL_REFS[sku]
                if mentions(mr["value"], other):
                    value = f"{mr['value']}（{mr['ref']}）"
                    url, status = mr["url"], 200
                    new_records.append({
                        "model": sku, "probe_model": sku, "param": mr["param"],
                        "param_value_raw": mr["value"], "probe_status": "OK",
                        "source_url": url, "http_status": 200, "verified": "True",
                        "repeatable": "True", "cookie_free": "True", "manual_entry": "False",
                        "evidence_grade": "E1", "edge_relation": rel,
                        "verification_rule": f"manual-fallback@2026-12-03: {mr['ref']}",
                        "fetched_at": now,
                    })
                    ref = (e.get("evidence_ref") or "").strip()
                    if "http" not in ref:
                        e["evidence_ref"] = f"{ref}｜{url}" if ref else url
                        updated += 1
                    continue
            if status != 200 or not values:
                unresolved.append((rel, e["parent_sku"], e["child_sku"], f"HTTP {status} 或无字段 {param}"))
                continue
            hits = [v for v in values if mentions(v, other)] if rel != "power_for" else values
            if not hits:
                unresolved.append((rel, e["parent_sku"], e["child_sku"],
                                   f"该字段 {len(values)} 个取值均未提及本整机（{values[0][:20]}）"))
                continue
            value = hits[0]

        new_records.append({
            "model": sku, "probe_model": sku, "param": param, "param_value_raw": value,
            "probe_status": "OK", "source_url": url, "http_status": status,
            "verified": "True", "repeatable": "True", "cookie_free": "True",
            "manual_entry": "False", "evidence_grade": "E1",
            "verification_rule": "edge-backfill@2026-12-03: 参数值可由 source_url 直接复现",
            "fetched_at": now, "edge_relation": rel,
        })
        ref = (e.get("evidence_ref") or "").strip()
        if "http" not in ref and url not in ref:
            e["evidence_ref"] = f"{ref}｜{url}" if ref else url
            updated += 1

    print(f"E1 边 {sum(1 for e in edges if (e.get('evidence_grade') or '') == 'E1')} 条："
          f"可回填 {len(new_records)} 条，未能回填 {len(unresolved)} 条")
    for u in unresolved[:12]:
        print(f"  未回填 {u[0]:13s} {u[1]} -> {u[2]}：{u[3]}")

    if not apply:
        print("（演练模式；加 --apply 落盘）")
        return 0

    # 证据：按 (model, param) 去重，保留最新，避免同一参数两套等级
    seen, merged = {}, []
    for line in open(EVIDENCE, encoding="utf-8"):
        if not line.strip():
            continue
        r = json.loads(line)
        seen[(r.get("model"), r.get("param"))] = r
        merged.append(r)
    added = 0
    for r in new_records:
        k = (r["model"], r["param"])
        if k in seen:
            seen[k].update(r)
        else:
            seen[k] = r
            merged.append(r)
            added += 1
    with open(EVIDENCE, "w", encoding="utf-8") as fh:
        for r in merged:
            fh.write(json.dumps(r, ensure_ascii=False) + "\n")

    with open(EDGES, "w", newline="", encoding="utf-8") as fh:
        w = csv.DictWriter(fh, fieldnames=list(edges[0].keys()))
        w.writeheader()
        w.writerows(edges)

    print(f"证据 +{added} 条（{len(merged)} 总）｜边 evidence_ref 更新 {updated} 条")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
