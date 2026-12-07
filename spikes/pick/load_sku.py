"""把报价单 + 角色表合成一张 SKU 宽表，供配单算法使用（spike，非 core 实现）。

数据来源（只读，不改动）：
  报价单 /Users/CyberTrek/Documents/BRAND/2、价格、销量及库存/2026/261123*.xlsx
  角色表 .local/sku-roles-rows.yaml

口径：
  单价 = 用户参考价；成本价 = 工程商参考价（缺失则回退核心分销渠道参考价）。
  产品描述里的端口数只作线索（R-04 禁止写入 sku_param），字段 ports_source 标明来源。
"""
import glob
import json
import os
import re

import openpyxl

import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pick_engine import ports_of, managed_of

QUOTE_GLOB = "/Users/CyberTrek/Documents/BRAND/2、价格、销量及库存/2026/261123*.xlsx"
ROLE_FILE = ".local/sku-roles-rows.yaml"
OUT_FILE = "spikes/pick/sku.json"

ALIAS = {
    "单价": ["用户参考价"],
    "成本价": ["工程商参考价", "普通渠道参考价", "核心分销渠道参考价"],
}


def load_roles(path=ROLE_FILE):
    txt = open(path, encoding="utf-8").read()
    out, cur = {}, None
    for line in txt.splitlines():
        # 型号里可能带空格（如 "MODEL-0614 MODEL-0106"、"MODEL-0295(F)(Black)"），
        # 用 \S+ 会在第一个空格处截断，导致该型号角色永远读不到、被判 unknown。
        # 曾因此 167 个型号全部丢失角色登记（数量与 unknown 数完全吻合）。
        m = re.match(r"\s*-\s*model:\s*(.+?)\s*$", line)
        if m:
            cur = m.group(1)
            continue
        m = re.match(r"\s*role:\s*(\S+)", line)
        if m and cur:
            out[cur] = m.group(1)
            cur = None
    return out


def _pick(row, idx, names):
    for n in names:
        i = idx.get(n)
        if i is not None and i < len(row) and row[i] is not None:
            try:
                return float(row[i])
            except (TypeError, ValueError):
                return None
    return None


def load_quote(pattern=QUOTE_GLOB):
    sku = {}
    for p in sorted(glob.glob(pattern)):
        wb = openpyxl.load_workbook(p, read_only=True, data_only=True)
        ws = wb.active
        rows = ws.iter_rows(values_only=True)
        header = [str(c).strip() if c is not None else "" for c in next(rows)]
        idx = {h: i for i, h in enumerate(header)}
        for row in rows:
            if not row or not row[0]:
                continue
            model = str(row[0]).strip()
            if not model:
                continue
            rec = {
                "model": model,
                "series": str(row[idx["产品系列"]]).strip()
                if "产品系列" in idx and row[idx["产品系列"]] else "",
                "price": _pick(row, idx, ALIAS["单价"]),
                "cost": _pick(row, idx, ALIAS["成本价"]),
                "desc": str(row[idx["产品描述"]]).strip()
                if "产品描述" in idx and row[idx["产品描述"]] else "",
                "channel": str(row[idx["类别"]]).strip()
                if "类别" in idx and row[idx["类别"]] else "",
                "src_file": os.path.basename(p),
            }
            old = sku.get(model)
            if old is None:
                sku[model] = rec
            elif rec["price"] is not None and old["price"] is None:
                sku[model] = rec
            elif (rec["price"] is not None and old["price"] is not None
                  and abs(rec["price"] - old["price"]) > 0.01):
                old.setdefault("price_conflicts", []).append((rec["src_file"], rec["price"]))
        wb.close()
    return sku


PORT_PATTERNS = [
    (r"(\d+)\s*个?\s*万兆(?:光|电)口", "10g"),
    (r"(\d+)\s*个?\s*千兆光口", "ge_sfp"),
    (r"(\d+)\s*个?\s*千兆电口", "ge_rj45"),
    (r"(\d+)\s*个?\s*百兆电口", "fe_rj45"),
    (r"(\d+)\s*个?\s*光口", "sfp_any"),
    (r"(\d+)\s*个?\s*电口", "rj45_any"),
]


def parse_ports(desc):
    """从产品描述抽端口数。仅作线索，非官网参数。"""
    ports = {}
    for pat, key in PORT_PATTERNS:
        for m in re.finditer(pat, desc or ""):
            ports[key] = ports.get(key, 0) + int(m.group(1))
    return ports


def build():
    roles = load_roles()
    quote = load_quote()
    out = []
    for model, rec in quote.items():
        rec = dict(rec)
        rec["role"] = roles.get(model, "unknown")
        rec["ports"] = ports_of(rec.get("desc"))
        rec["managed"] = managed_of(rec.get("desc"))
        rec["ports_source"] = "quote_description"
        out.append(rec)
    return out


def main():
    data = build()
    os.makedirs(os.path.dirname(OUT_FILE), exist_ok=True)
    json.dump(data, open(OUT_FILE, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
    import collections
    print("型号总数:", len(data))
    print("角色分布:", dict(collections.Counter(d["role"] for d in data)))
    print("有单价:", sum(1 for d in data if d["price"] is not None))
    print("有成本价:", sum(1 for d in data if d["cost"] is not None))
    print("成品中解析出端口:", sum(1 for d in data if d["role"] == "finished" and d["ports"]))
    print("unknown 角色:", sum(1 for d in data if d["role"] == "unknown"))


if __name__ == "__main__":
    main()
