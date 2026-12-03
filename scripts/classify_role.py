#!/usr/bin/env python3
"""报价单型号「成品 / 非成品」分类器（用户 2026-12-03 拍板的 266 口径）。

权威成品清单来自用户人工统计的成品基准表（本地配置，266 个独立设备）
与 537 总表的逐项对比学习，271 个被人工筛掉的型号归为 6 类：

  finished           独立设备：交换机/网关/AP/防火墙/控制器/主机箱等，能独立组网
  license            授权/许可：型号含 LIS/LIC/LCS，或描述含授权/许可/保卡/维保
  bundle             套包/组合：型号以「包」开头或含套包/促销包，描述含组合包含
  subassembly-board  板卡/引擎/线卡：MODEL-0115~MODEL-0139/MF 系列，或描述含配套业务线卡/接口板/扩展卡
  subassembly-psu    电源：MODEL-0562/PAF/MODEL-0242/NSEC-PA/MODEL-0289 系列，或描述含配套电源/适配器
  subassembly-optical 光模块：型号含 SFP/BIDI/OM-/OS-，或描述含光模块
  accessory          配件：描述含上盖/Cover/硬盘/SSD/线缆/机架/适用于/请搭载

用途：以后上传新报价单时先跑本脚本初筛，人工复核后入库。脚本只读、不改任何文件，
输出建议角色供人工确认，不自动写 sku-roles.yaml（D-106 人工确认四要素）。

**重要边界（实测）**：关键词规则在历史 537 表上初筛只得出 173 个成品，与人工 266 差 93 个
（交换机描述含「适用于/SFP光口」等被误伤）。因此规则**不得作为权威成品判定**，仅作
非成品剔除的初筛建议；权威成品以 `--reference` 传入的人工成品基准表为准（命中即 finished）。

优先级：人工基准表 > 授权 > 套包 > 板卡 > 电源 > 光模块 > 配件 > 成品。
本地价格表路径只从环境变量 SPEC_PRICE_XLSX 或 .env.local 读取（R-03，不入仓库）。
"""

from __future__ import annotations

import argparse
import csv
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

ROLE_LABELS = {
    "finished": "成品（独立设备）",
    "license": "授权/许可",
    "bundle": "套包/组合件",
    "subassembly-board": "板卡/引擎/线卡",
    "subassembly-psu": "电源",
    "subassembly-optical": "光模块",
    "accessory": "硬盘/外壳/配件",
}


def default_price() -> Path:
    value = os.environ.get("SPEC_PRICE_XLSX", "")
    if not value:
        local = ROOT / ".env.local"
        if local.exists():
            for line in local.read_text(encoding="utf-8").splitlines():
                if line.startswith("SPEC_PRICE_XLSX="):
                    value = line.split("=", 1)[1].strip()
                    break
    if not value:
        raise SystemExit("请在 .env.local 配置 SPEC_PRICE_XLSX（本地路径不入仓库）")
    return Path(value)


def classify(model: str, series: str, desc: str) -> str:
    """返回 SKU 角色；纯规则，不含品牌字面，不臆造。"""
    upper = model.upper()
    if re.search(r"LIS|LIC|LCS", upper) or re.search(r"授权|许可|保卡|维保", desc) or series == "SMB服务产品":
        return "license"
    if re.match(r"^包", model) or re.search(r"套包|促销包|组合包", model) or re.search(r"组合包含|套包|促销包|组合包", desc):
        return "bundle"
    if re.match(r"^M(?:6000|6200|7000|7000M|8000|MF\d)", model) or re.search(
        r"配套业务线卡|业务模块|管理模块|业务接口板|扩展卡|机箱搭配|插卡", desc
    ):
        return "subassembly-board"
    if re.match(r"^(?:MODEL-0562|PAF|MODEL-0242|NSEC-PA|MODEL-0289\d)", model) or re.search(
        r"配套电源|电源模块|冗余电源|供电适配器|以太网供电适配器", desc
    ):
        return "subassembly-psu"
    if re.search(r"SFP|BIDI|^OM-|^OS-", upper) or re.search(r"光模块", desc):
        return "subassembly-optical"
    if re.search(r"上盖|Cover|硬盘|SSD|配件|线缆|跳线|机架|适用于|请搭载", desc, re.I):
        return "accessory"
    return "finished"


def read_rows(path: Path) -> list[tuple[str, str, str]]:
    """只读读价格表；支持 xlsx（openpyxl）与 csv。"""
    if path.suffix.lower() == ".csv":
        with path.open(encoding="utf-8-sig", newline="") as fh:
            return [
                (str(row.get("产品型号") or "").strip(), str(row.get("产品系列") or "").strip(), str(row.get("产品描述") or "").strip())
                for row in csv.DictReader(fh)
                if row.get("产品型号")
            ]
    try:
        import openpyxl
    except ImportError as exc:  # pragma: no cover
        raise SystemExit("读 xlsx 需要 openpyxl（仅本地数据准备用，不进 APP 依赖）") from exc
    wb = openpyxl.load_workbook(path, read_only=True, data_only=True)
    ws = wb["Sheet1"] if "Sheet1" in wb.sheetnames else wb.worksheets[0]
    return [
        (str(row[0] or "").strip(), str(row[1] or "").strip(), str(row[5] or "").strip() if len(row) > 5 else "")
        for row in ws.iter_rows(min_row=2, values_only=True)
        if row[0]
    ]


def main() -> int:
    ap = argparse.ArgumentParser(description="报价单型号成品/非成品分类器（266 口径，只读）")
    ap.add_argument("--price", type=Path, default=default_price())
    ap.add_argument("--reference", type=Path, help="人工成品基准表（命中即强制 finished，权威口径）")
    ap.add_argument("--aggregate", action="store_true", help="把 subassembly-board/psu/optical 聚合为 D-202 的 subassembly")
    ap.add_argument("--out", type=Path, help="可选：输出 CSV 清单（不写仓库业务数据请放 .local/）")
    args = ap.parse_args()
    if not args.price.exists():
        raise SystemExit(f"价格表不存在: {args.price}")

    reference: set[str] = set()
    if args.reference:
        if not args.reference.exists():
            raise SystemExit(f"人工成品基准表不存在: {args.reference}")
        reference = {m for m, _, _ in read_rows(args.reference)}
        print(f"人工成品基准: {len(reference)} 个型号（强制 finished）")

    rows = read_rows(args.price)
    seen: set[str] = set()
    result: list[tuple[str, str, str, str]] = []
    for model, series, desc in rows:
        if not model or model in seen:
            continue
        seen.add(model)
        role = "finished" if model in reference else classify(model, series, desc)
        if args.aggregate and role.startswith("subassembly-"):
            role = "subassembly"
        result.append((model, series, role, desc))

    from collections import Counter

    counts = Counter(role for _, _, role, _ in result)
    print(f"型号总数: {len(result)}")
    for role in sorted(counts, key=lambda k: -counts[k]):
        print(f"  {role:20s} {counts[role]:4d}  {ROLE_LABELS.get(role, '')}")

    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        with args.out.open("w", encoding="utf-8", newline="") as fh:
            writer = csv.writer(fh)
            writer.writerow(["产品型号", "产品系列", "建议角色", "产品描述"])
            writer.writerows(result)
        print(f"清单已写出: {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
