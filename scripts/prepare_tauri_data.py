#!/usr/bin/env python3
"""B 版（Tauri）构建前准备随包业务数据种子。

开源仓库按 R-18 不提交 `.local/` 业务库；发布构建从本机数据源校验并复制到：
  ui-tauri/src-tauri/resources/data/
    ├── .local/ictwb.db
    ├── .local/official-params.db
    ├── .local/*.tsv
    ├── .local/roles-266.csv / evidence.jsonl（官网补参型号清单）
    ├── config/weights.json
    └── core/registry/slot-registry.yaml

Tauri setup 首次启动会把 resources/data 复制到可写应用数据目录，再注入 core；
安装包本身不再需要源码仓库或 `repo-root` 指针。缺必需文件/不是 SQLite 库直接失败；
仅 OCR 三端 CI 可用 ICTWB_SKIP_DATA=1 跳过并写 SKIPPED.txt（正式包门禁会拒绝）。

用法：
  python3 scripts/prepare_tauri_data.py [--source .] [--out ui-tauri/src-tauri/resources/data]
  python3 scripts/prepare_tauri_data.py --self-test
"""
from __future__ import annotations

import argparse
import os
import shutil
import sqlite3
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "ui-tauri" / "src-tauri" / "resources" / "data"

REQUIRED_FILES = [
    ".local/ictwb.db",
    ".local/official-params.db",
    ".local/device-class.tsv",
    ".local/port-capacity.tsv",
    ".local/home-router.tsv",
    ".local/chassis-no-engine.tsv",
    ".local/chassis-shared-engine.tsv",
    ".local/chassis-known-gap.tsv",
    "config/weights.json",
    "core/registry/slot-registry.yaml",
]
REQUIRED_SQLITE = {".local/ictwb.db", ".local/official-params.db"}
OPTIONAL_GLOBS = [".local/*.tsv", ".local/roles-266.csv", ".local/evidence.jsonl"]
SQLITE_MAGIC = b"SQLite format 3\x00"


def validate_seed(root: Path, label: str = "数据种子", reject_sidecars: bool = False) -> None:
    errs: list[str] = []
    if not root.is_dir():
        raise RuntimeError(f"{label}不存在：{root}")
    if (root / "SKIPPED.txt").exists():
        raise RuntimeError(f"{label}残留 SKIPPED.txt（此前显式跳过），不能当正式种子：{root}")
    for rel in REQUIRED_FILES:
        p = root / rel
        if not p.is_file() or p.stat().st_size == 0:
            errs.append(f"缺少或为空：{rel}")
            continue
        if rel in REQUIRED_SQLITE:
            if reject_sidecars:
                for suf in ("-wal", "-shm"):
                    if (root / (rel + suf)).exists():
                        errs.append(f"随包种子不得含 SQLite 侧车文件：{rel}{suf}")
            with p.open("rb") as f:
                if f.read(len(SQLITE_MAGIC)) != SQLITE_MAGIC:
                    errs.append(f"不是有效 SQLite 库：{rel}")
                    continue
            try:
                # 随包输出用 immutable=1：只读校验不生成 -wal/-shm 侧车文件，避免污染安装包；
                # 源库允许带 WAL 侧车，用普通只读模式读取（包含 WAL 中尚未 checkpoint 的事务）。
                uri = p.resolve().as_uri() + ("?mode=ro&immutable=1" if reject_sidecars else "?mode=ro")
                conn = sqlite3.connect(uri, uri=True)
                try:
                    ic = conn.execute("PRAGMA quick_check").fetchone()
                    if not ic or str(ic[0]).lower() != "ok":
                        errs.append(f"SQLite quick_check 失败：{rel} -> {ic}")
                finally:
                    conn.close()
            except sqlite3.Error as e:
                errs.append(f"SQLite 打开失败：{rel} -> {e}")
    if errs:
        raise RuntimeError(f"{label}校验失败：" + "；".join(errs))


def copy_sqlite_consistent(src: Path, dst: Path) -> None:
    """用 SQLite backup API 复制一致的数据库快照（包含源 WAL 中未 checkpoint 的事务）。"""
    sconn = sqlite3.connect(f"{src.resolve().as_uri()}?mode=ro", uri=True)
    try:
        dconn = sqlite3.connect(dst)
        try:
            sconn.backup(dconn)
            dconn.execute("PRAGMA journal_mode=DELETE")
            dconn.commit()
        finally:
            dconn.close()
    finally:
        sconn.close()


def copy_seed(source: Path, out: Path) -> bool:
    validate_seed(source, "源数据目录")
    if out.is_dir():
        try:
            validate_seed(out, "现有随包数据目录", reject_sidecars=True)
            return False
        except RuntimeError:
            pass
    tmp = out.with_name(out.name + ".tmp")
    if tmp.exists():
        shutil.rmtree(tmp)
    try:
        tmp.mkdir(parents=True)
        for rel in REQUIRED_FILES:
            src = source / rel
            dst = tmp / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            if rel in REQUIRED_SQLITE:
                copy_sqlite_consistent(src, dst)
            else:
                shutil.copy2(src, dst)
        seen = {Path(x) for x in REQUIRED_FILES}
        for pattern in OPTIONAL_GLOBS:
            for src in sorted(source.glob(pattern)):
                rel = src.relative_to(source)
                if rel in seen or not src.is_file() or src.name.endswith(("-wal", "-shm")):
                    continue
                dst = tmp / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src, dst)
                seen.add(rel)
        validate_seed(tmp, "临时随包数据目录", reject_sidecars=True)
        if out.exists():
            shutil.rmtree(out)
        tmp.replace(out)
        validate_seed(out, "随包数据目录", reject_sidecars=True)
    finally:
        if tmp.exists():
            shutil.rmtree(tmp)
    return True


def self_test() -> int:
    with tempfile.TemporaryDirectory(prefix="ictwb-prepare-tauri-data-") as td:
        base = Path(td)
        src = base / "src"
        (src / ".local").mkdir(parents=True)
        (src / "config").mkdir()
        (src / "core/registry").mkdir(parents=True)
        for rel in REQUIRED_FILES:
            p = src / rel
            if rel in REQUIRED_SQLITE:
                conn = sqlite3.connect(p)
                conn.execute("create table t(x integer)")
                conn.commit()
                conn.close()
            else:
                p.write_text("x\n", encoding="utf-8")
        validate_seed(src)
        out = base / "out"
        assert copy_seed(src, out) is True
        assert copy_seed(src, out) is False, "幂等复制应跳过"
        (out / ".local/ictwb.db-wal").write_bytes(b"wal")
        try:
            validate_seed(out, "带侧车种子", reject_sidecars=True)
            raise AssertionError("带 SQLite 侧车的种子必须拒绝")
        except RuntimeError:
            pass
        assert copy_seed(src, out) is True, "带侧车的旧输出应被重建清理"
        assert not (out / ".local/ictwb.db-wal").exists()
        # 源库非空 WAL（未 checkpoint 事务）必须完整进入快照，且输出不得带侧车。
        wal_src = base / "wal-src"
        (wal_src / ".local").mkdir(parents=True)
        (wal_src / "config").mkdir()
        (wal_src / "core/registry").mkdir(parents=True)
        for rel in REQUIRED_FILES:
            q = wal_src / rel
            if rel not in REQUIRED_SQLITE:
                q.write_text("x\n", encoding="utf-8")
        op = sqlite3.connect(wal_src / ".local/official-params.db")
        op.execute("create table t(x integer)")
        op.commit(); op.close()
        live = sqlite3.connect(wal_src / ".local/ictwb.db")
        try:
            live.execute("PRAGMA journal_mode=WAL")
            live.execute("PRAGMA wal_autocheckpoint=0")
            live.execute("create table t(x integer)")
            live.execute("insert into t values (7)")
            live.commit()
            assert (wal_src / ".local/ictwb.db-wal").stat().st_size > 0
            wal_out = base / "wal-out"
            assert copy_seed(wal_src, wal_out) is True
            assert not (wal_out / ".local/ictwb.db-wal").exists()
            assert not (wal_out / ".local/ictwb.db-shm").exists()
            got = sqlite3.connect(wal_out / ".local/ictwb.db").execute("select x from t").fetchall()
            assert got == [(7,)], f"WAL 未 checkpoint 事务丢失：{got}"
        finally:
            live.close()
        (src / ".local/ictwb.db").write_bytes(b"not sqlite")
        try:
            validate_seed(src)
            raise AssertionError("非 SQLite 库必须拒绝")
        except RuntimeError:
            pass
    print("PREPARE_TAURI_DATA_SELF_TEST_OK（必需文件 + SQLite 校验 + 幂等 + 侧车 + 非空 WAL 快照 + 负向）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--source", default=os.environ.get("ICTWB_DATA_SOURCE", str(ROOT)))
    ap.add_argument("--out", default=str(DEFAULT_OUT))
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    source, out = Path(args.source), Path(args.out)
    if os.environ.get("ICTWB_SKIP_DATA") == "1":
        try:
            validate_seed(out, "现有随包数据目录")
            print(f"PREPARE_TAURI_DATA：保留已就绪的随包数据 → {out}")
            return 0
        except RuntimeError:
            pass
        out.mkdir(parents=True, exist_ok=True)
        (out / "SKIPPED.txt").write_text(
            "业务数据准备被 ICTWB_SKIP_DATA=1 显式跳过（仅限 OCR CI）。\n",
            encoding="utf-8",
        )
        print(f"PREPARE_TAURI_DATA：按 ICTWB_SKIP_DATA=1 跳过 → {out}")
        return 0
    try:
        copied = copy_seed(source, out)
    except Exception as e:  # noqa: BLE001
        print(f"PREPARE_TAURI_DATA 失败：{e}", file=sys.stderr)
        return 1
    state = "已准备" if copied else "已是最新，跳过复制"
    print(f"PREPARE_TAURI_DATA：随包业务数据{state} → {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
