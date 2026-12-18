#!/usr/bin/env python3
"""把官网规格 dump 的**全部官网参数**（含参数名与原值）写入本地库只读展示表。

为什么单独一张表：`sku_param` 只放命中槽位注册表的受控槽位（参与选型与证据门禁）；
官网规格页上的其它参数（如无线速率、业务端口、尺寸等）仍要能在「型号参数详情」里
按官网原名查看，但**不参与选型、不改证据等级**。

用法：
  python3 scripts/import_official_params.py
  python3 scripts/import_official_params.py --db .local/ictwb.db --dump .local/spec-dump
  python3 scripts/import_official_params.py --sku <型号主键>
"""
from __future__ import annotations

import argparse
import glob
import json
import os
import sqlite3
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def file_name(model: str) -> str:
    unsafe = str.maketrans({"/": "_", "\\": "_", ":": "_", "*": "_", "?": "_",
                            '"': "_", "<": "_", ">": "_", "|": "_",
                            "\n": "_", "\r": "_"})
    return model.translate(unsafe).strip()


def load_skus(conn: sqlite3.Connection) -> list[str]:
    return [r[0] for r in conn.execute("SELECT sku_id FROM sku ORDER BY sku_id")]


def match_sku(dump_model: str, skus: list[str], by_file: dict[str, str]) -> str | None:
    if dump_model in by_file:
        return by_file[dump_model]
    hit = by_file.get(file_name(dump_model))
    if hit:
        return hit
    # 与 import_spec_dump 一致：仅唯一候选才接受（`/` 与 `_` 的落盘差异）
    cands = [s for s in skus if s.replace("/", "_") == dump_model.replace("/", "_")]
    return cands[0] if len(cands) == 1 else None


def read_dump(path: Path) -> list[tuple[str, str, str]]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return []
    items = (data.get("data") or {}).get("specItems") or []
    out: list[tuple[str, str, str]] = []
    for it in items:
        if not isinstance(it, dict):
            continue
        name = str(it.get("title") or it.get("spec2") or "").strip()
        val = str(it.get("val") or "").strip()
        cat = str(it.get("spec1") or "").strip()
        if not name or not val:
            continue
        out.append((cat, name, val))
    return out


def ensure_table(conn: sqlite3.Connection) -> None:
    conn.execute(
        """
        CREATE TABLE IF NOT EXISTS sku_official_param (
            sku_model   TEXT NOT NULL,
            seq         INTEGER NOT NULL,
            category    TEXT NOT NULL DEFAULT '',
            param_name  TEXT NOT NULL,
            param_value TEXT NOT NULL,
            PRIMARY KEY (sku_model, seq)
        )
        """
    )
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_official_param_sku ON sku_official_param (sku_model)"
    )


def import_one(conn: sqlite3.Connection, sku: str, dump_path: Path) -> int:
    rows = read_dump(dump_path)
    conn.execute("DELETE FROM sku_official_param WHERE sku_model = ?", (sku,))
    conn.executemany(
        "INSERT OR REPLACE INTO sku_official_param (sku_model, seq, category, param_name, param_value) VALUES (?,?,?,?,?)",
        [(sku, i, cat, name, val) for i, (cat, name, val) in enumerate(rows)],
    )
    return len(rows)


def main() -> int:
    ap = argparse.ArgumentParser(description="官网全部参数 → 本地库展示表")
    ap.add_argument("--db", default=str(ROOT / ".local/official-params.db"), help="官网参数展示边库（不写主库 ictwb.db）")
    ap.add_argument("--skus-db", default=str(ROOT / ".local/ictwb.db"), help="主库（只读型号名单）")
    ap.add_argument("--dump", default=str(ROOT / ".local/spec-dump"))
    ap.add_argument("--sku", default="", help="只重导一个型号（型号主键）")
    args = ap.parse_args()

    skus_conn = sqlite3.connect(args.skus_db)
    skus = load_skus(skus_conn)
    skus_conn.close()
    if not skus:
        raise SystemExit(f"库里没有型号：{args.skus_db}")
    conn = sqlite3.connect(args.db)
    try:
        by_file = {file_name(s): s for s in skus}
        ensure_table(conn)
        if not args.sku:
            conn.execute("DELETE FROM sku_official_param")
        if args.sku:
            targets = [(args.sku, Path(args.dump) / f"{file_name(args.sku)}.json")]
        else:
            targets = []
            for path in sorted(glob.glob(os.path.join(args.dump, "*.json"))):
                p = Path(path)
                sku = match_sku(p.stem, skus, by_file)
                if sku:
                    targets.append((sku, p))
        total = 0
        covered = 0
        for sku, path in targets:
            if not path.is_file():
                continue
            n = import_one(conn, sku, path)
            if n:
                covered += 1
                total += n
        conn.commit()
        print(f"官网参数展示表：覆盖 {covered} 个型号，写入 {total} 条参数")
        return 0
    finally:
        conn.close()


if __name__ == "__main__":
    raise SystemExit(main())