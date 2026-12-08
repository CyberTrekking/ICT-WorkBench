#!/usr/bin/env python3
"""恢复被中断的变异体留下的 `*.orig` —— 但**绝不静默覆盖当前源码**。

为什么需要这层（第 148 轮 E-1）：
    `--mutation-check` 会原地改 `core/fetch/src/lib.rs` 再还原。若被 `kill -9`，
    磁盘上会留下 `lib.rs.orig`（= 当时那一版源码）。此时如果直接
    `cp lib.orig lib.rs`，就会把用户**之后改的、还没提交的**版本换掉，
    而且所有检查都是在旧代码上跑绿的——「有人知道，但报的是喜」。

规则（三条分支）：
    1. 源文件不存在        → 只告警、**不创建**，且把 `.orig` 改名 `.orphan.<ts>` 保留内容；
    2. `.orig` 与源文件相同 → 直接删 `.orig`，不动源码；
    3. 两者不同            → 先把当前源码另存 `<target>.pre-restore.<ts>`，
                             打印两者 sha256 + 明确提示「可能有未提交改动」，
                             然后再还原。

用法：
    python3 scripts/restore_stale_orig.py              # 扫 core/ scripts/ tests/
    python3 scripts/restore_stale_orig.py --self-test  # 三个分支的自检
"""
from __future__ import annotations

import hashlib
import os
import sys
import time
from pathlib import Path

ROOTS = ("core", "scripts", "tests")


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _unique_path(base: Path) -> Path:
    """同秒多次恢复时不许覆盖前一份备份（第 149 轮 N-149-2）。"""
    for i in range(0, 1000):
        cand = base if i == 0 else base.with_name(f"{base.name}-{i}")
        try:
            fd = os.open(cand, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        except FileExistsError:
            continue
        os.close(fd)
        return cand
    raise RuntimeError(f"备份文件名冲突过多：{base}")


def restore_one(target: Path, orig: Path) -> str:
    """返回 'orphan' | 'cleaned' | 'restored' | 'missing'。调用方据此决定要不要报红。"""
    if not orig.is_file():
        return "missing"
    if not target.is_file():
        # 分支 1：不创建源文件，**也不许删掉这唯一的副本**（第 149 轮 N-149-1）。
        # 上一版这里是 orig.unlink()，等于把「放错位置」升级成「字节消失」。
        keep = _unique_path(orig.with_name(f"{orig.name}.orphan.{int(time.time())}"))
        keep.write_bytes(orig.read_bytes())
        orig.unlink()
        print(
            f"告警：{orig} 没有对应的源文件 {target}——不创建源文件（N-148-2），"
            f"内容已原样留下：{keep}（请人工判断它该回到哪）"
        )
        return "orphan"

    if _sha(target) == _sha(orig):
        orig.unlink()
        return "cleaned"

    # 先占位再写：同秒第二次恢复会拿到 -2 / -3，不会吃掉前一份（N-149-2）
    backup = _unique_path(target.with_name(f"{target.name}.pre-restore.{int(time.time())}"))
    tmp = backup.with_name(f"{backup.name}.tmp")
    try:
        tmp.write_bytes(target.read_bytes())
        os.replace(tmp, backup)  # 原子替换：不会留下 0 字节「备份」（第 150 轮 残 2）
    except Exception:
        for p in (tmp, backup):
            if p.exists():
                p.unlink()
        raise
    print(
        f"注意：{orig} 与当前 {target} 内容不同（可能是上一轮变异未还原）。\n"
        f"      当前源码 sha256={_sha(target)[:16]}… 已另存 {backup}\n"
        f"      即将还原的 .orig sha256={_sha(orig)[:16]}…\n"
        f"      若你本来就在改这个文件，请从备份取回（这不是「已恢复正常」，是「换回了旧版」）。"
    )
    target.write_bytes(orig.read_bytes())
    orig.unlink()
    return "restored"


def _count_debris(d: Path) -> tuple[int, int]:
    """返回 (现存 orphan 总数, 崩溃垃圾数)。垃圾 = *.pre-restore.*.tmp 或 0 字节备份。"""
    orphans = len(list(d.rglob("*.orphan.*")))
    junk = 0
    for p in d.rglob("*.pre-restore.*"):
        if p.name.endswith(".tmp") or p.stat().st_size == 0:
            junk += 1
    return orphans, junk


def sweep(root: Path) -> int:
    found = 0
    restored = 0
    orphan = 0
    orphan_total = 0
    junk_total = 0
    for base in ROOTS:
        d = root / base
        if not d.is_dir():
            continue
        for orig in sorted(d.rglob("*.orig")):
            found += 1
            status = restore_one(orig.with_suffix(""), orig)
            if status == "restored":
                restored += 1
            elif status == "orphan":
                orphan += 1
            print(f"  {status:<9}{orig}")
    # 第 152 轮 N-152-1：必须在**处理之后**再数，否则 orphan 出生的那一轮汇总报 0
    for base in ROOTS:
        d = root / base
        if not d.is_dir():
            continue
        o_all, j_all = _count_debris(d)
        orphan_total += o_all
        junk_total += j_all
    if not found:
        print("变异残留：无（没有 *.orig）")
    if restored:
        # 第 149 轮 N-149-3：绿灯不等于「你的未提交改动还在」——这句话必须出现在汇总里
        print(f"注意：本轮源码曾被换回旧版 {restored} 处（备份见同目录 *.pre-restore.*）；绿灯不代表你的未提交改动还在")
    if orphan:
        # 第 150 轮 N-150-1：orphan 是「源文件不见了、这堆字节不知道该放哪」，必须可见
        print(f"注意：本次有 {orphan} 个 orphan 待人工归位（*.orphan.*），它们不在 git 里、也不参与编译")
    # 机读出口（第 150 轮 N-150-2）：数由脚本自己数，别让 shell 去 grep 中文句子
    print(f"RESTORED={restored}")
    # 第 151 轮 §三：orphan 是「留着等人归位」的状态，必须数**积压**，不是数本轮新生——
    # 已改名的 orphan 下轮扫不到，只数新生等于永远报 0。
    print(f"ORPHAN_NEW={orphan}")
    print(f"ORPHAN_TOTAL={orphan_total}")
    if junk_total:
        print(f"注意：有 {junk_total} 个崩溃残留（*.pre-restore.*.tmp 或 0 字节备份），sweep 不删，请人工看一眼")
    print(f"DEBRIS={junk_total}")
    return 0


def self_test() -> int:
    import tempfile

    bad: list[str] = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)

        # 分支 1：源文件缺失 → 不创建
        (root / "ghost.rs.orig").write_text("// orig\n")
        st = restore_one(root / "ghost.rs", root / "ghost.rs.orig")
        kept = list(root.glob("ghost.rs.orig.orphan.*"))
        ok = (
            st == "orphan"
            and not (root / "ghost.rs").exists()
            and len(kept) == 1
            and kept[0].read_text() == "// orig\n"
        )
        print(f"  SELF-TEST {'ok' if ok else '!!'} 无源文件：不创建且不丢内容（{st}，留 {len(kept)} 份）")
        if not ok:
            bad.append("无源文件")

        # 分支 2：内容相同 → 只清 .orig，不动源码 mtime 之外的东西
        (root / "same.rs").write_text("// same\n")
        (root / "same.rs.orig").write_text("// same\n")
        st = restore_one(root / "same.rs", root / "same.rs.orig")
        ok = st == "cleaned" and (root / "same.rs").read_text() == "// same\n" and not (root / "same.rs.orig").exists()
        print(f"  SELF-TEST {'ok' if ok else '!!'} 内容相同：只清残留（{st}）")
        if not ok:
            bad.append("内容相同")

        # 分支 3：内容不同 → 先备份当前、再还原
        (root / "diff.rs").write_text("// new work, uncommitted\n")
        (root / "diff.rs.orig").write_text("// old mutated version\n")
        st = restore_one(root / "diff.rs", root / "diff.rs.orig")
        backups = list(root.glob("diff.rs.pre-restore.*"))
        ok = (
            st == "restored"
            and (root / "diff.rs").read_text() == "// old mutated version\n"
            and len(backups) == 1
            and backups[0].read_text() == "// new work, uncommitted\n"
        )
        print(f"  SELF-TEST {'ok' if ok else '!!'} 内容不同：先备份再还原（{st}，备份 {len(backups)} 份）")
        if not ok:
            bad.append("内容不同")

        # 分支 4：同一秒两次恢复 → 两份备份并存（N-149-2）
        (root / "twice.rs").write_text("// v1 uncommitted\n")
        (root / "twice.rs.orig").write_text("// old\n")
        restore_one(root / "twice.rs", root / "twice.rs.orig")
        (root / "twice.rs").write_text("// v2 uncommitted\n")
        (root / "twice.rs.orig").write_text("// old\n")
        restore_one(root / "twice.rs", root / "twice.rs.orig")
        backups = sorted(root.glob("twice.rs.pre-restore.*"))
        contents = sorted(p.read_text().strip() for p in backups)
        ok = len(backups) == 2 and contents == ["// v1 uncommitted", "// v2 uncommitted"]
        print(f"  SELF-TEST {'ok' if ok else '!!'} 同秒两次：两份备份并存（{len(backups)} 份）")
        if not ok:
            bad.append("同秒覆盖")

    if bad:
        print(f"RESTORE-STALE-ORIG SELF-TEST FAIL：{', '.join(bad)}")
        return 1
    print("RESTORE-STALE-ORIG SELF-TEST PASS 4 个分支（不创建且留内容 / 只清残留 / 先备份再还原 / 同秒不覆盖）")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()
    return sweep(Path(__file__).resolve().parent.parent)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
