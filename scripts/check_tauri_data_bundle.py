#!/usr/bin/env python3
"""校验 B 版随包业务数据种子 / 安装包内数据目录。

用法：
  python3 scripts/check_tauri_data_bundle.py \
      [--data-dir ui-tauri/src-tauri/resources/data] \
      [--app '/path/ICT WorkBench.app'] \
      [--unpack-dir /path/to/unpacked] \
      [--source .]

正式包不得含 SKIPPED.txt；SQLite 必须能打开并 quick_check=ok；非 SQLite 文件与源数据字节/SHA-256 一致，
SQLite 文件与源数据逻辑内容（iterdump 摘要）一致（种子经 SQLite backup API 生成，节点头可能不同）。
"""
from __future__ import annotations

import argparse
import hashlib
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from prepare_tauri_data import RUNTIME_EMPTY_TABLES, REQUIRED_FILES, REQUIRED_SQLITE, validate_seed  # noqa: E402


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def sqlite_logical_sha256(path: Path, include_wal: bool = False, strip_runtime: bool = False, materialize_seed: bool = False) -> str:
    h = hashlib.sha256()
    # 源库可能带未 checkpoint 的 WAL：用普通只读连接读取（含 WAL 事务）；
    # 随包输出无侧车，用 immutable=1 避免在校验时生成 -wal/-shm。
    uri = path.resolve().as_uri() + ("?mode=ro" if include_wal else "?mode=ro&immutable=1")
    conn = sqlite3.connect(uri, uri=True)
    mem = None
    try:
        if strip_runtime:
            # 源库可能带经验/规则，随包全量清空；比较逻辑内容前在内存副本上做同样清理，
            # 同时 validate_seed 会单独断言输出库确实为 0 行。
            mem = sqlite3.connect(":memory:")
            conn.backup(mem)
            if materialize_seed:
                # 源库尚无随包种子表；按 prepare_tauri_data.clear_runtime_experience 的做法
                # 先由 sku_param / composition_edge 生成 *_seed，再清空运行表。
                for seed, base in (("sku_param_seed", "sku_param"), ("composition_edge_seed", "composition_edge")):
                    exists = mem.execute(
                        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", (base,)
                    ).fetchone()
                    if exists:
                        mem.execute(f'DROP TABLE IF EXISTS "{seed}"')
                        mem.execute(f'CREATE TABLE "{seed}" AS SELECT * FROM "{base}"')
            for table in RUNTIME_EMPTY_TABLES:
                exists = mem.execute(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", (table,)
                ).fetchone()
                if exists:
                    mem.execute(f'DELETE FROM "{table}"')
            mem.commit()
            dump_conn = mem
        else:
            dump_conn = conn
        # 排序后再摘要：VACUUM 会改变 sqlite_master 中视图/触发器的顺序，
        # 逻辑内容相同不应因对象顺序不同而误报。
        for line in sorted(dump_conn.iterdump()):
            h.update(line.encode("utf-8"))
            h.update(b"\n")
    finally:
        if mem is not None:
            mem.close()
        conn.close()
    return h.hexdigest()


def find_bundle_data(app: Path | None, unpack: Path | None) -> list[Path]:
    out: list[Path] = []
    if app:
        out.append(app / "Contents/Resources/data")
    if unpack:
        out.extend([unpack / "Contents/Resources/data", unpack / "resources/data", unpack / "data"])
    return [p for p in out if p.is_dir()]


def verify_against_source(data_dir: Path, source: Path) -> None:
    errs: list[str] = []
    for rel in REQUIRED_FILES:
        src = source / rel
        if not src.is_file():
            continue
        dst = data_dir / rel
        if not dst.is_file():
            errs.append(f"缺少：{rel}")
            continue
        if rel in REQUIRED_SQLITE:
            if sqlite_logical_sha256(src, include_wal=True, strip_runtime=(rel == ".local/ictwb.db"), materialize_seed=(rel == ".local/ictwb.db")) != sqlite_logical_sha256(dst, strip_runtime=(rel == ".local/ictwb.db")):
                errs.append(f"SQLite 逻辑内容与源不一致：{rel}")
        elif src.stat().st_size != dst.stat().st_size or sha256_file(src) != sha256_file(dst):
            same_text = False
            try:
                same_text = (
                    src.read_text(encoding="utf-8").replace("\r\n", "\n")
                    == dst.read_text(encoding="utf-8").replace("\r\n", "\n")
                )
            except UnicodeDecodeError:
                pass
            if not same_text:
                errs.append(f"与源不一致：{rel}")
    if errs:
        raise RuntimeError("；".join(errs))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--data-dir", default=str(ROOT / "ui-tauri/src-tauri/resources/data"))
    ap.add_argument("--app", default=None)
    ap.add_argument("--unpack-dir", default=None)
    ap.add_argument("--source", default=str(ROOT))
    ap.add_argument("--skip-source-compare", action="store_true")
    args = ap.parse_args()

    targets: list[Path] = []
    if args.app or args.unpack_dir:
        found = find_bundle_data(Path(args.app) if args.app else None,
                                 Path(args.unpack_dir) if args.unpack_dir else None)
        if not found:
            print("CHECK_TAURI_DATA 失败：安装包内未找到 data 资源目录", file=sys.stderr)
            return 1
        targets.extend(found)
    else:
        targets.append(Path(args.data_dir))

    for target in targets:
        try:
            validate_seed(target, f"随包数据（{target}）", reject_sidecars=True)
            if not args.skip_source_compare:
                verify_against_source(target, Path(args.source))
        except RuntimeError as e:
            print(f"CHECK_TAURI_DATA 失败：{e}", file=sys.stderr)
            return 1
        print(f"CHECK_TAURI_DATA OK：{target}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())