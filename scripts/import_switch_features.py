#!/usr/bin/env python3
"""把官网参数表里的交换机二层功能能力接入 sku_param（D-897）。

来源：`.local/official-params.db` 的 `sku_official_param`（官网参数全量边库），
按 `.local/device-class.tsv` 限定交换机 / 百兆交换机 / OLT / 机框。
- ieee8021q_vlan：官网 `IEEE802.1Q VLAN` / `802.1Q VLAN` = 支持/不支持
- port_vlan：官网 `接口支持配置VLAN` / `LAN口支持配置VLAN` / `Port based VLAN`
  （任一为支持记 true；全为不支持才记 false；缺字段不写）
- trunk：官网没有独立 Trunk 布尔字段，按与 port_vlan 相同的接口/端口 VLAN 配置字段映射；
  param_value_raw 保留原始字段名，避免伪装成官网独立字段
- lacp：官网 `LACP` / `链路聚合协议LACP` = 支持/不支持
- dhcp_snooping：官网 `DHCP snooping` / `DHCP Snooping` = 支持/不支持
- stp：官网 `STP (IEEE802.1d)` / `STP(生成树协议)` / `IEEE802.1d STP`
- rstp：官网 `RSTP (IEEE802.1w)` / `RSTP(快速生成树协议)` / `IEEE802.1w RSTP`

只写有值的官方字段（source_type=official_field, verified=1, manual_entry=0, E1）；
重复跑幂等（先删这七个槽位再写）；不改其它槽位。
"""
import argparse
import csv
import os
import sqlite3
import sys

DB = os.environ.get("ICTWB_DB", ".local/ictwb.db")
OFFICIAL = os.environ.get("ICTWB_OFFICIAL_PARAMS", ".local/official-params.db")
CLASSES = os.environ.get("ICTWB_DEVICE_CLASS", ".local/device-class.tsv")
TARGET_CLASSES = {"switch", "fe_switch", "olt", "chassis"}
SLOTS = (
    "ieee8021q_vlan",
    "port_vlan",
    "trunk",
    "lacp",
    "dhcp_snooping",
    "stp",
    "rstp",
)
FIELD_MAP = {
    "ieee8021q_vlan": ("IEEE802.1Q VLAN", "802.1Q VLAN"),
    "lacp": ("LACP", "链路聚合协议LACP"),
    "dhcp_snooping": ("DHCP snooping", "DHCP Snooping"),
    "stp": ("STP (IEEE802.1d)", "STP(生成树协议)", "IEEE802.1d STP"),
    "rstp": ("RSTP (IEEE802.1w)", "RSTP(快速生成树协议)", "IEEE802.1w RSTP"),
}
PORT_VLAN_FIELDS = ("接口支持配置VLAN", "LAN口支持配置VLAN", "Port based VLAN")


def bool_text(v: str | None) -> str | None:
    v = (v or "").strip()
    if v in ("支持", "是", "有", "true", "True"):
        return "true"
    if v in ("不支持", "否", "无", "false", "False"):
        return "false"
    return None


def first_bool(kv: dict[str, str], names: tuple[str, ...]) -> tuple[str | None, str | None]:
    for name in names:
        raw = kv.get(name)
        if raw is not None:
            b = bool_text(raw)
            if b is not None:
                return b, raw
    return None, None


def any_bool(kv: dict[str, str], names: tuple[str, ...]) -> tuple[str | None, str | None]:
    parts = []
    positives = 0
    negatives = 0
    for name in names:
        raw = kv.get(name)
        if raw is None:
            continue
        b = bool_text(raw)
        if b is None:
            continue
        parts.append(f"{name}={raw}")
        if b == "true":
            positives += 1
        else:
            negatives += 1
    if positives:
        return "true", "；".join(parts)
    if negatives:
        return "false", "；".join(parts)
    return None, None


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", default=DB)
    ap.add_argument("--official", default=OFFICIAL)
    ap.add_argument("--classes", default=CLASSES)
    args = ap.parse_args()

    db = sqlite3.connect(args.db)
    models = {r[0] for r in db.execute("select sku_id from sku")}
    targets = set()
    with open(args.classes, encoding="utf-8") as f:
        for r in csv.DictReader(f, delimiter="\t"):
            cls = (r.get("class") or "").strip()
            model = (r.get("model") or "").strip()
            if cls in TARGET_CLASSES and model in models:
                targets.add(model)
    off = sqlite3.connect(args.official)
    params: dict[str, dict[str, str]] = {}
    for model, name, value in off.execute(
        "select sku_model, param_name, param_value from sku_official_param"
    ):
        if model in targets:
            params.setdefault(model, {})[name.strip()] = (value or "").strip()

    out = []
    for model, kv in sorted(params.items()):
        for slot, names in FIELD_MAP.items():
            b, raw = first_bool(kv, names)
            if b is not None:
                out.append((model, slot, b, raw, "official_field", 1, 0, "E1"))
        pv_b, pv_raw = any_bool(kv, PORT_VLAN_FIELDS)
        if pv_b is not None:
            out.append((model, "port_vlan", pv_b, pv_raw, "official_field", 1, 0, "E1"))
            out.append((
                model, "trunk", pv_b,
                f"官网无独立Trunk字段，按接口/端口VLAN配置映射：{pv_raw}",
                "official_field", 1, 0, "E1",
            ))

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
    return 0


if __name__ == "__main__":
    sys.exit(main())