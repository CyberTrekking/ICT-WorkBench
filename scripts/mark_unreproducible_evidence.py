#!/usr/bin/env python3
"""把「非 API 可复现」的证据行从正式 R 轨移入人工轨（D-105 / R-13 / D 口径收尾）。

背景（2026-12-03 第 20 轮）：
补完 source_title 后发现 17 条 verified 行拿不到官网原字段名。逐条查证后分成两类，
**都不该留在正式 qualified 里**：

  A. 15 条 —— source_url 指向 PDF 手册 / 产品分类列表页 / 本地截图（电源额定功率、适配产品）。
     值是人工从手册或截图抄录的，括注里写着「表1-3」「铭牌 460」「§2.2.3」。
     这些是官方一手材料，但不是 API 可复现值。原标 manual_entry=false，等于把
     「人工抄录」算成了「机器可复现」——这正是 R-13 要拦的那种混淆。

  B. 1 条 —— source_url 是 specTable 端点，但现在重取返回 0 字段
     （型号名含空格，编码后仍无数据）。当初怎么取的不可考，**现在复现不了**。
     按「已采集 ≠ 已验证」，不能因为「表里写着 verified=true」就继续算数。

  C. 1 条 —— MODEL-0604+MM850：型号名含 `+`，未编码时被解成空格导致取不到；
     编码后可取 11 字段。属 URL 编码缺陷，不是人工值，**保持正式轨**，
     由 backfill_source_title.py 的编码修复另行处理。

处置：A + B 标 manual_entry=true 并写 provenance，进入 manual_track，不再计入正式 R。
不删行、不改等级、不改值——只改「这值算不算机器可复现」这一个布尔。

幂等：已标过的行跳过。整表 .tmp + replace 原子写。
"""

from __future__ import annotations

import argparse
import json
import os
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT = ROOT / ".local" / "evidence.jsonl"
SPEC_ENDPOINT = "search.厂商甲.com.cn/anno/api/spec/specTable"


def classify(row: dict) -> str | None:
    """返回处置类型 A / B，或 None 表示不动。"""
    if not row.get("verified") or str(row.get("manual_entry")).lower() == "true":
        return None
    if str(row.get("source_title") or "").strip():
        return None                                  # 已能定位原字段，留在正式轨
    url = str(row.get("source_url") or "")
    if SPEC_ENDPOINT in url:
        return "B"                                   # 端点对，但重取不出数据
    return "A"                                       # 值来自手册 / 列表页 / 截图


def main() -> int:
    ap = argparse.ArgumentParser(description="把非 API 可复现证据移入人工轨")
    ap.add_argument("--evidence", type=Path, default=DEFAULT)
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()

    rows = [json.loads(ln) for ln in a.evidence.read_text(encoding="utf-8").splitlines() if ln.strip()]
    now = datetime.now(timezone.utc).isoformat(timespec="seconds")
    hit: list[tuple[str, str, str, str]] = []
    for row in rows:
        kind = classify(row)
        if not kind:
            continue
        row["manual_entry"] = True
        row["provenance"] = "manual_transcription" if kind == "A" else "unreproducible_now"
        row["provenance_note"] = (
            "值出自官方手册 PDF / 产品列表页 / 本地截图，非 API 可复现（原标 manual_entry=false 有误）"
            if kind == "A" else
            "source_url 为 specTable 端点，但重取返回 0 字段；当初取法不可考，现无法复现（R-13）"
        )
        row["quarantined_at"] = now
        row["quarantine_rule"] = "D-105 双轨：人工 / 不可复现值不进正式 qualified"
        hit.append((kind, str(row.get("model")), str(row.get("param")), str(row.get("source_url"))[:56]))

    for kind, model, param, url in hit:
        print(f"  [{kind}] {model:30s} {param:8s} {url}")
    print(f"共 {len(hit)} 条：A 类（人工抄录）{sum(1 for k, *_ in hit if k == 'A')} / "
          f"B 类（现在复现不了）{sum(1 for k, *_ in hit if k == 'B')}")

    if a.dry_run or not hit:
        print("dry-run，未写盘" if a.dry_run else "无命中，未写盘")
        return 0
    tmp = a.evidence.with_suffix(a.evidence.suffix + ".tmp")
    tmp.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), encoding="utf-8")
    os.replace(tmp, a.evidence)
    print(f"已写回 {a.evidence}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
