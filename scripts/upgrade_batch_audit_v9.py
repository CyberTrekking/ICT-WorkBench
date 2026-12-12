#!/usr/bin/env python3
"""v9 旧形状 `batch_audit` → v10 定稿形状的升级脚本（round 387，收 386 P3-386-1）。

背景：v9 是 round 385 当日、**从未发布**的形状（`source TEXT` 可空、非 STRICT）。
`migrate` 遇到它的规则：
  · 表里 0 行 → 自动 DROP 后按新 DDL 重建（无审计可失）；
  · 表里有行 → **拒绝打开**，指向本脚本——append-only 的账不能靠删表升级。

本脚本做四件事，顺序固定：
  1. `VACUUM INTO` 生成 `<db>.pre-upgrade-v10-<ts>.db` 备份（失败即中止）；
  2. `CREATE TABLE batch_audit_keep AS SELECT * FROM batch_audit` 暂存数据；
  3. DROP 旧表 → 按 `core/schema/sql/batch_audit.sql` 建 v10 表（含 STRICT、枚举、触发器）；
  4. 逐行回灌（`source NULL → 'none'`），核对行数与「零 NULL source」，再删暂存表。

不用 `ALTER TABLE`：SQLite 改不了列约束与 STRICT，重建是唯一能真正换形状的路。
跑法：`python3 scripts/upgrade_batch_audit_v9.py --db .local/ictwb.db`
"""
from __future__ import annotations

import argparse
import sqlite3
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DDL = ROOT / "core" / "schema" / "sql" / "batch_audit.sql"
COLS = [
    "batch_id", "recorded_at", "dump_dir", "files", "understood", "models",
    "source", "reason", "due", "written", "params_empty", "not_found", "not_fetched",
]


def _norm(sql: str) -> str:
    """去掉 `--` 行注释与多余空白，把 `CREATE TABLE [IF NOT EXISTS] batch_audit` 归一。

    sqlite_master 存的是**执行时那条语句**（含写在语句内部的注释），源文件里的
    `CREATE TABLE` 前面还压着一整段表头注释——两边不先剥注释就永远「不一致」，
    脚本会每次都报要重建（本脚本自测第 4 步抓到的就是这个）。
    """
    lines = [ln.split("--", 1)[0] for ln in sql.splitlines()]
    text = " ".join(" ".join(lines).replace("IF NOT EXISTS ", "").split())
    i = text.find("CREATE TABLE")
    return text[i:] if i >= 0 else text


def expected_table_sql() -> str:
    text = DDL.read_text(encoding="utf-8")
    for stmt in text.split(";"):
        if "CREATE TABLE" in stmt and "batch_audit" in stmt:
            return _norm(stmt)
    raise SystemExit("batch_audit.sql 里找不到 CREATE TABLE")


def shape_drift(conn: sqlite3.Connection) -> str | None:
    """返回「为什么需要重建」；None 表示形状已与 v10 一致。

    三条都查：列级约束（source 可空/缺列）、表体 SQL 文本（STRICT/枚举/CHECK 改不了）、
    触发器与索引（`CREATE TABLE IF NOT EXISTS` 不会补）。任一不符就走重建——
    指纹自检报出来的「定义不同」正是这里能修的那一类。
    """
    rows = conn.execute("PRAGMA table_info(batch_audit)").fetchall()
    if not rows:
        return "表不存在"
    for _cid, name, _type, notnull, *_ in rows:
        if name == "source" and notnull == 0:
            return "source 可空（v9 旧形状）"
    if not any(r[1] == "source" for r in rows):
        return "缺 source 列（更早的试验形状）"
    actual = conn.execute(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name='batch_audit'"
    ).fetchone()
    if not actual or _norm(actual[0]) != expected_table_sql():
        return "表体定义与 v10 不一致"
    names = {
        r[0]
        for r in conn.execute(
            "SELECT name FROM sqlite_master WHERE (type='trigger' OR type='index') AND tbl_name='batch_audit'"
        )
    }
    missing = {"batch_audit_no_update", "batch_audit_no_delete", "batch_audit_no_replace",
               "idx_batch_audit_time"} - names
    if missing:
        return f"缺对象：{', '.join(sorted(missing))}"
    return None


ENUM = ("manifest", "flag", "override", "none")


def bad_source_rows(conn):
    """v10 的 `source` 是四值枚举，而 v9 那一列没有 CHECK——旧库里可能有 `FLAG` / 手写值。
    回灌前必须先查：撞 CHECK 时 SQLite 中止 INSERT，此时表已经重建、数据只剩在 keep 里，
    就会出现「App 拒开（多出对象）+ 脚本说已是 v10」的死角（round 387 审查 P3-387-1）。
    """
    marks = ", ".join("?" for _ in ENUM)
    return conn.execute(
        f"SELECT batch_id, source FROM batch_audit WHERE source IS NOT NULL AND source NOT IN ({marks})",
        ENUM,
    ).fetchall()


def next_backup(db: Path) -> Path:
    stamp = time.strftime("%Y%m%dT%H%M%S")
    backup = db.with_name(f"{db.name}.pre-upgrade-v10-{stamp}.db")
    n_dup = 2
    while backup.exists():  # 同一秒内重复跑不能覆盖上一份备份
        backup = db.with_name(f"{db.name}.pre-upgrade-v10-{stamp}-{n_dup}.db")
        n_dup += 1
    return backup


def recover_stray_keep(conn, db: Path) -> int:
    """回收上次崩溃留下的 `batch_audit_keep`：把它还原成 `batch_audit`，让库回到「升级前」。

    上次失败的可能现场是「v10 空表 + keep 有 N 行」——App 会拒开（多出对象）、脚本又
    认为已是 v10，两条路都指不到 keep 里的账。这里先还原，再让正常流程重新走一遍。
    """
    has_keep = conn.execute(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='batch_audit_keep'"
    ).fetchone()[0]
    if not has_keep:
        return 0
    has_tbl = conn.execute(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='batch_audit'"
    ).fetchone()[0]
    keep_n = conn.execute("SELECT count(*) FROM batch_audit_keep").fetchone()[0]
    cur_n = conn.execute("SELECT count(*) FROM batch_audit").fetchone()[0] if has_tbl else 0
    if cur_n:
        raise SystemExit(
            f"batch_audit_keep 与 batch_audit 同时有行（{keep_n} / {cur_n}）：请人工核对后再跑，本脚本不动任何数据"
        )
    backup = next_backup(db)
    conn.execute("VACUUM INTO ?", (str(backup),))
    if has_tbl:
        conn.execute("DROP TABLE batch_audit")
    conn.execute("ALTER TABLE batch_audit_keep RENAME TO batch_audit")
    conn.commit()
    print(f"回收上次残留：batch_audit_keep 的 {keep_n} 行已还原为 batch_audit（备份 {backup}）")
    return keep_n


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--db", required=True)
    args = ap.parse_args()
    db = Path(args.db)
    if not db.exists():
        print(f"库不存在：{db}", file=sys.stderr)
        return 2

    conn = sqlite3.connect(db)
    try:
        try:
            recover_stray_keep(conn, db)
        except SystemExit as e:
            print(str(e), file=sys.stderr)
            return 2

        drift = shape_drift(conn)
        if drift is None:
            print("batch_audit 已是 v10 形状，无需升级")
            return 0
        print(f"需要重建：{drift}")
        if drift == "表不存在":
            conn.executescript(DDL.read_text(encoding="utf-8"))
            conn.commit()
            print("完成：按 v10 DDL 建表（原库没有 batch_audit，无数据可迁）")
            return 0

        # 0) 回灌前先验枚举：撞 CHECK 的行走不进重建流程（P3-387-1 的主修）
        bad = bad_source_rows(conn)
        if bad:
            names = "、".join(f"{i}={v!r}" for i, v in bad[:10])
            more = f" 等 {len(bad)} 行" if len(bad) > 10 else ""
            print(
                f"中止（未改任何数据）：batch_audit 里有 {len(bad)} 行 source 不在 v10 枚举 "
                f"({', '.join(ENUM)}) 内——{names}{more}。\n"
                f"请先把这些行改成上述四值之一（旧账通常改 'none'），再重跑本脚本。",
                file=sys.stderr,
            )
            return 3

        n = conn.execute("SELECT count(*) FROM batch_audit").fetchone()[0]
        backup = next_backup(db)
        conn.execute("VACUUM INTO ?", (str(backup),))
        print(f"备份：{backup}（{n} 行待迁移）")

        conn.execute("DROP TABLE IF EXISTS batch_audit_keep")
        conn.execute("CREATE TABLE batch_audit_keep AS SELECT * FROM batch_audit")

        # 2) 换形状：DROP 的是**已暂存过的空壳**，数据在 keep 表里
        dropped = False
        try:
            conn.execute("DROP TABLE batch_audit")
            dropped = True
            conn.executescript(DDL.read_text(encoding="utf-8"))
            # 3) 回灌：source NULL → 'none'（v10 的 NOT NULL + 枚举要求）
            sel = ", ".join("COALESCE(source, 'none')" if c == "source" else c for c in COLS)
            conn.execute(
                f"INSERT INTO batch_audit ({', '.join(COLS)}) SELECT {sel} FROM batch_audit_keep"
            )
            back = conn.execute("SELECT count(*) FROM batch_audit").fetchone()[0]
            nulls = conn.execute(
                "SELECT count(*) FROM batch_audit WHERE source IS NULL"
            ).fetchone()[0]
            if back != n or nulls != 0:
                raise RuntimeError(f"回灌核对失败：原 {n} 行 / 现 {back} 行 / NULL source {nulls} 行")
            conn.commit()
        except Exception as e:  # noqa: BLE001 — 任何失败都必须把库还原，不能留「空表 + keep」
            conn.rollback()
            if dropped:
                conn.execute("DROP TABLE IF EXISTS batch_audit")
                conn.execute("ALTER TABLE batch_audit_keep RENAME TO batch_audit")
                conn.commit()
                print(
                    f"回灌失败，已还原为升级前形状（数据仍在 batch_audit，{n} 行）：{e}\n"
                    f"备份：{backup}。修好原因（如枚举外值）后重跑本脚本。",
                    file=sys.stderr,
                )
            else:
                print(f"升级失败，未改表：{e}\n备份：{backup}", file=sys.stderr)
            return 1

        # 4) 暂存表只在核对通过后删
        conn.execute("DROP TABLE batch_audit_keep")
        conn.commit()
        print(f"完成：{n} 行已按 v10 形状回灌（source NULL → 'none'），备份保留在 {backup}")
        return 0
    finally:
        conn.close()


if __name__ == "__main__":
    raise SystemExit(main())
