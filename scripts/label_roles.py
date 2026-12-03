#!/usr/bin/env python3
"""以报价单为基准全量标注 SKU 角色（D-202 / sku-roles.yaml）。

规则按「型号强特征 + 描述固定搭配」优先级判定，避免把描述里顺带出现的
「金属外壳」「线缆检测」「自带授权」误判为配件 / 线缆 / 授权：
  1. license     —— 型号以 -LIS / -LIC 结尾，或描述以「授权/许可」开头，或 SMB服务产品
  2. bundle      —— 描述含「组合包含/套包/套装包含/促销包/礼包」
  3. subassembly —— 描述含「业务线卡/业务模块/电源模块/管理模块/板卡」等固定搭配，
                    或型号为 MODEL-0115/MODEL-0121/MODEL-0128/MODEL-0137 线卡系列
  4. accessory   —— 描述以「外壳/Cover/供电适配器」开头，或型号含 Cover
  5. cable       —— 描述以「线缆/跳线/光纤」开头
  6. finished    —— 其余

只读报价单，输出 YAML 片段到 stdout；落盘由调用方显式完成，脚本不改任何文件。
"""

from __future__ import annotations

import argparse
import os
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def default_price() -> Path:
    """品牌中性：价格表路径只从环境变量或本地未跟踪配置读取，不进仓库。"""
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


def label(model: str, series: str, desc: str) -> str:
    upper = model.upper()
    if (
        re.search(r"LIS|LIC|LCS", upper)
        or re.match(r"^(授权|许可|威胁情报授权)", desc)
        or series == "SMB服务产品"
    ):
        return "license"
    if re.search(r"组合包含|套包|套装包含|促销包|礼包", desc):
        return "bundle"
    if (
        re.search(
            r"业务线卡|配套线卡|业务模块|配套模块|电源模块|管理模块|管理板|主控模块|接口模块|板卡|引擎模块",
            desc,
        )
        or re.match(r"^M(?:6000|6200|7000|7000M)-", model)
        or re.match(r"^(?:单模|多模|千兆光模块|百兆光模块|SFP光模块|万兆光模块)", desc)
    ):
        return "subassembly"
    if re.match(r"^(?:外壳|单端口以太网供电适配器|.*?\bCover\b)", desc, re.I) or "COVER" in upper:
        return "accessory"
    if re.match(r"^(?:线缆|跳线|光纤跳线|光纤连接线)", desc):
        return "cable"
    return "finished"


def main() -> int:
    ap = argparse.ArgumentParser(description="报价单基准 SKU 角色标注")
    ap.add_argument("--price", type=Path, default=default_price())
    args = ap.parse_args()
    try:
        import openpyxl
    except ImportError as exc:  # pragma: no cover
        raise SystemExit("需要 openpyxl 读取报价单（仅本地数据准备用）") from exc

    wb = openpyxl.load_workbook(args.price, read_only=True, data_only=True)
    ws = wb["Sheet1"]
    seen: set[str] = set()
    rows: list[tuple[str, str]] = []
    for row in ws.iter_rows(min_row=2, values_only=True):
        model = str(row[0] or "").strip()
        if not model or model in seen:
            continue
        seen.add(model)
        rows.append((model, label(model, str(row[1] or ""), str(row[5] or ""))))

    print("rows:")
    for model, role in rows:
        print(f"  - model: {model}")
        print(f"    role: {role}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
