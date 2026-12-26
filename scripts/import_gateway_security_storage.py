#!/usr/bin/env python3
"""把官网抓取参数表里的网关安全/存储能力接入 sku_param。

来源：`.local/official-params.db` 的 `sku_official_param`（官网参数全量边库），
按 `.local/device-class.tsv` 的 `class=gateway` 限定网关型号。
- behavior_audit：官网 `上网行为审计`（EG）或 `行为审计`（NBR/WALL）
- stateful_firewall：官网 `状态防火墙`=支持，或 `安全策略/行为管理/控制策略`=支持 且 `访问控制`=支持
  （NBR 官网表没有独立的「状态防火墙」标题，但有安全策略 + 访问控制这两项官方字段）
- storage_builtin：官网 `硬盘` 字面含「标配」且不含「标配无」才记 true
- storage_expandable：官网 `硬盘` 含「扩展」且不是「不支持」
- sdwan：官网 `SD-WAN`（兼容旧字段名「SD-WAN(软件定义广域网络)」）=支持/不支持
- sdwan_branches：官网 `SD-WAN最大组网分支数` 首数字（E1）
- sdwan_camera_endpoints：官网 `SD-WAN最大摄像头带机数` 首数字（E1）
- sdwan_throughput_mbps：官网 `SD-WAN性能` 首数字（E1）
- composition_edge(optional, E1)：官网 `硬盘扩展模块` 列出的兼容配件型号，供「硬盘槽位+1个硬盘」补件
另外把官网「2.5G电口=支持」的网关按「固化业务接口」明细补录
copper_2_5g_ports 与 copper_gige_ports（两列是分开记的，只补 2.5G 会造成
千兆电口假淘汰）；只插不改，已有官网直读值不覆盖。
只写有值的官方字段（source_type=official_field, verified=1, manual_entry=0, E1）；
重复跑幂等（先删这四个槽位与官方硬盘配件边再写）；不改其它槽位。
"""
import argparse
import csv
import os
import re
import sqlite3
import sys

DB = os.environ.get("ICTWB_DB", ".local/ictwb.db")
OFFICIAL = os.environ.get("ICTWB_OFFICIAL_PARAMS", ".local/official-params.db")
CLASSES = os.environ.get("ICTWB_DEVICE_CLASS", ".local/device-class.tsv")
SLOTS = (
    "behavior_audit",
    "stateful_firewall",
    "storage_builtin",
    "storage_expandable",
    "sdwan",
    "sdwan_branches",
    "sdwan_camera_endpoints",
    "sdwan_throughput_mbps",
)
SDWAN_NUM_FIELDS = (
    ("SD-WAN最大组网分支数", "sdwan_branches"),
    ("SD-WAN最大摄像头带机数", "sdwan_camera_endpoints"),
    ("SD-WAN性能", "sdwan_throughput_mbps"),
)


def bool_text(v: str) -> str | None:
    v = (v or "").strip()
    if v == "支持":
        return "true"
    if v == "不支持":
        return "false"
    return None


def leading_number(v: str) -> str | None:
    """取首行开头的数字；'300Mbps' / '60\n说明…' / '80Mbps（ReyeeOS…）' → 数字文本，'不支持' → None。"""
    first = (v or "").strip().splitlines()[0] if (v or "").strip() else ""
    m = re.match(r"\s*(\d+(?:\.\d+)?)", first)
    if not m:
        return None
    num = m.group(1)
    return num[:-2] if num.endswith(".0") else num


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", default=DB)
    ap.add_argument("--official", default=OFFICIAL)
    ap.add_argument("--classes", default=CLASSES)
    args = ap.parse_args()

    db = sqlite3.connect(args.db)
    models = {r[0] for r in db.execute("select sku_id from sku")}
    gateways = set()
    with open(args.classes, encoding="utf-8") as f:
        for r in csv.DictReader(f, delimiter="\t"):
            if (r.get("class") or "").strip() == "gateway" and (r.get("model") or "").strip() in models:
                gateways.add(r["model"].strip())
    off = sqlite3.connect(args.official)
    params = {}
    for model, name, value in off.execute(
        "select sku_model, param_name, param_value from sku_official_param"
    ):
        if model in gateways:
            params.setdefault(model, {})[name.strip()] = (value or "").strip()

    out = []
    for model, kv in sorted(params.items()):
        audit_raw = kv.get("上网行为审计") or kv.get("行为审计")
        if audit_raw is not None and (b := bool_text(audit_raw)) is not None:
            out.append((model, "behavior_audit", b, audit_raw, "official_field", 1, 0, "E1"))
        fw_raw = kv.get("状态防火墙")
        fw_b = bool_text(fw_raw) if fw_raw is not None else None
        if fw_b is None:
            sec_policy = kv.get("安全策略/行为管理/控制策略")
            access_ctrl = kv.get("访问控制")
            if sec_policy is not None and access_ctrl is not None:
                sp = bool_text(sec_policy)
                ac = bool_text(access_ctrl)
                if sp is not None and ac is not None:
                    fw_b = "true" if (sp == "true" and ac == "true") else "false"
                    fw_raw = f"安全策略/行为管理/控制策略={sec_policy}；访问控制={access_ctrl}"
        if fw_raw is not None and fw_b is not None:
            out.append((model, "stateful_firewall", fw_b, fw_raw, "official_field", 1, 0, "E1"))
        sd_raw = kv.get("SD-WAN") or kv.get("SD-WAN(软件定义广域网络)")
        if sd_raw is not None and (sd_b := bool_text(sd_raw)) is not None:
            out.append((model, "sdwan", sd_b, sd_raw, "official_field", 1, 0, "E1"))
        for field_name, slot in SDWAN_NUM_FIELDS:
            raw = kv.get(field_name)
            if raw is None:
                continue
            num = leading_number(raw)
            if num is not None:
                out.append((model, slot, num, raw, "official_field", 1, 0, "E1"))
        disk = kv.get("硬盘")
        if disk is not None:
            if "标配" in disk:
                builtin = "true" if "标配无" not in disk and "不支持" not in disk else "false"
            elif "不支持" in disk:
                builtin = "false"
            else:
                builtin = None
            if builtin is not None:
                out.append((model, "storage_builtin", builtin, disk, "official_field", 1, 0, "E1"))
            if "不支持" in disk:
                expand = "false"
            elif "扩展" in disk:
                expand = "true"
            elif "标配无" in disk:
                expand = "false"
            else:
                expand = None
            if expand is not None:
                out.append((model, "storage_expandable", expand, disk, "official_field", 1, 0, "E1"))

    # 官网「硬盘扩展模块」→ composition_edge(optional, E1)：让「硬盘槽位 + 1 个硬盘」
    # 能按选中网关自动补一个官方兼容配件，而不是拿报价单描述（E1-s）硬猜。
    db.execute(
        "delete from composition_edge where relation = 'optional' and evidence_grade = 'E1'"
        " and evidence_ref = 'official-params:硬盘扩展模块'"
    )
    edge_out = []
    for model, kv in sorted(params.items()):
        raw = kv.get("硬盘扩展模块")
        if not raw or raw == "不支持":
            continue
        seen_children = set()
        for name in raw.replace("、", "\n").replace(",", "\n").splitlines():
            child = name.strip()
            if not child or child in seen_children:
                continue
            exists = db.execute("select 1 from sku where sku_id = ? and role = 'accessory'", (child,)).fetchone()
            if not exists:
                continue
            seen_children.add(child)
            edge_out.append((
                f"OFF:storage:{model}:{child}",
                model,
                child,
                "optional",
                "module",
                1,
                None,
                0,
                "official-params:硬盘扩展模块",
                "E1",
                f"官网参数表「硬盘扩展模块」直读：{model} 兼容 {child}",
            ))
    db.executemany(
        "insert or replace into composition_edge (edge_id, parent_sku, child_sku, relation,"
        " part_kind, qty_min, qty_max, required, evidence_ref, evidence_grade, note)"
        " values (?,?,?,?,?,?,?,?,?,?,?)",
        edge_out,
    )

    # 官网部分网关（NBR）的「2.5G电口」写「支持」而不是数字，口径在「固化业务接口」
    # 明细里（如 1个10/100/1000/2.5GBASE-T接口 / 4个10/100/1000/2.5GBASE-T接口）。
    # 只补没有 copper_2_5g_ports 的网关，不覆盖既有官网直读值。
    g25_added = 0
    gige_added = 0
    for model, kv in sorted(params.items()):
        flag = (kv.get("2.5G电口") or "").strip()
        raw = flag
        count = None
        ports = kv.get("固化业务接口") or ""
        if re.fullmatch(r"\d+", flag):
            count = int(flag)
        elif flag == "支持":
            nums = [int(x) for x in re.findall(r"(\d+)\s*个[^\n]*2\.5GBASE-T", ports, re.I)]
            if nums:
                count = sum(nums)
                raw = f"2.5G电口=支持；固化业务接口：{ports}"
        if count is not None:
            cur = db.execute(
                "insert or ignore into sku_param (sku_model, slot_id, norm_value, param_value_raw,"
                " source_type, verified, manual_entry, evidence_grade, normalization_target_version)"
                " values (?,?,?,?,?,?,?,?,1)",
                (model, "copper_2_5g_ports", str(count), raw, "official_field", 1, 0, "E1"),
            )
            g25_added += cur.rowcount
            # 同步补千兆电口数：`copper_ports` 是总电口（含 2.5G），只补 2.5G 会让
            # `copper_gig_short` 把「千兆电口 8 个」误算成 0 个，凭空淘汰网关。
            g_num = re.search(r"(\d+)\s*个10/100/1000BASE-T(?![^\n]*/2\.5G)", ports, re.I)
            if g_num:
                g_n = int(g_num.group(1))
                g_raw = f"固化业务接口：{ports}"
                cur_g = db.execute(
                    "insert or ignore into sku_param (sku_model, slot_id, norm_value, param_value_raw,"
                    " source_type, verified, manual_entry, evidence_grade, normalization_target_version)"
                    " values (?,?,?,?,?,?,?,?,1)",
                    (model, "copper_gige_ports", str(g_n), g_raw, "official_field", 1, 0, "E1"),
                )
                gige_added += cur_g.rowcount

    for slot in SLOTS:
        db.execute("delete from sku_param where slot_id = ?", (slot,))
    db.executemany(
        "insert into sku_param (sku_model, slot_id, norm_value, param_value_raw, source_type,"
        " verified, manual_entry, evidence_grade, normalization_target_version) values (?,?,?,?,?,?,?,?,1)",
        out,
    )
    db.commit()
    for slot in SLOTS:
        n = db.execute("select count(*) from sku_param where slot_id=?", (slot,)).fetchone()[0]
        print(f"写入 {n} 行 {slot}")
    print(f"写入 {len(edge_out)} 条官网硬盘扩展模块兼容边（E1）")
    print(f"补写 {g25_added} 台网关 copper_2_5g_ports（官网 2.5G电口=支持）；补写 {gige_added} 台 copper_gige_ports")
    return 0


if __name__ == "__main__":
    sys.exit(main())
