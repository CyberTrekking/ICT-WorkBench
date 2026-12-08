#!/usr/bin/env python3
"""恢复被中断的变异体留下的 `*.orig` —— 但**绝不静默覆盖当前源码**。

为什么需要这层（第 148 轮 E-1）：
    `--mutation-check` 会原地改 `core/fetch/src/lib.rs` 再还原。若被 `kill -9`，
    磁盘上会留下 `lib.rs.orig`（= 当时那一版源码）。此时如果直接
    `cp lib.orig lib.rs`，就会把用户**之后改的、还没提交的**版本换掉，
    而且所有检查都是在旧代码上跑绿的——「有人知道，但报的是喜」。

规则（三条分支）：
    1. 源文件不存在        → 只告警、**不创建**（否则会凭空造出一个源码文件被编译）；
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
import sys
import time
from pathlib import Path

ROOTS = ("core", "scripts", "tests")


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def restore_one(target: Path, orig: Path) -> str:
    """返回 'skipped' | 'cleaned' | 'restored'。调用方据此决定要不要报红。"""
    if not orig.is_file():
        return "skipped"
    if not target.is_file():
        print(f"告警：{orig} 没有对应的源文件 {target}，不创建、只提示（N-148-2）")
        orig.unlink()
        return "skipped"

    if _sha(target) == _sha(orig):
        orig.unlink()
        return "cleaned"

    backup = target.with_name(f"{target.name}.pre-restore.{int(time.time())}")
    backup.write_bytes(target.read_bytes())
    print(
        f"注意：{orig} 与当前 {target} 内容不同（可能是上一轮变异未还原）。\n"
        f"      当前源码 sha256={_sha(target)[:16]}… 已另存 {backup}\n"
        f"      即将还原的 .orig sha256={_sha(orig)[:16]}…\n"
        f"      若你本来就在改这个文件，请从备份取回（这不是「已恢复正常」，是「换回了旧版」）。"
    )
    target.write_bytes(orig.read_bytes())
    orig.unlink()
    return "restored"


def sweep(root: Path) -> int:
    found = 0
    for base in ROOTS:
        d = root / base
        if not d.is_dir():
            continue
        for orig in sorted(d.rglob("*.orig")):
            found += 1
            status = restore_one(orig.with_suffix(""), orig)
            print(f"  {status:<9}{orig}")
    if not found:
        print("变异残留：无（没有 *.orig）")
    return 0


def self_test() -> int:
    import tempfile

    bad: list[str] = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)

        # 分支 1：源文件缺失 → 不创建
        (root / "ghost.rs.orig").write_text("// orig\n")
        st = restore_one(root / "ghost.rs", root / "ghost.rs.orig")
        ok = st == "skipped" and not (root / "ghost.rs").exists()
        print(f"  SELF-TEST {'ok' if ok else '!!'} 无源文件：不创建（{st}）")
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

    if bad:
        print(f"RESTORE-STALE-ORIG SELF-TEST FAIL：{', '.join(bad)}")
        return 1
    print("RESTORE-STALE-ORIG SELF-TEST PASS 3 个分支（不创建 / 只清残留 / 先备份再还原）")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()
    return sweep(Path(__file__).resolve().parent.parent)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
