#!/usr/bin/env python3
"""探针基线自证与跨轮比对（round 452 新增，CI 第 50 项）。

review 450 P3 / 451 P3 两次点到同一件事：**基线自己说的话没人核**。
451 的头写着 `# HEAD afec1cf`，而当轮提交是 `df9aa51`；307 行数据没错，错的是归属。
451 还点了「基线只留一份，没法比跨轮」。

这个脚本做三件机检：
1. 最新一份 `临时/now*.txt`：`# HEAD` 必须是仓库里真实存在的提交（`git cat-file -e`）；
2. `# TREE clean|dirty+N`：写 clean 就必须等于当前 HEAD，否则 FAIL（脏树声称干净＝撒谎）；
3. 与 `fixtures/probe-baseline.txt` 逐字比对：**已有行不许改、不许删，只许新增**
   —— 这条正是 review 451 P2 的病根（判类改了两轮，基线 diff 0 行）。

`--update` 把最新基线收进 fixtures，并把旧的存成 `probe-baseline-prev.txt`（留两份）。
"""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TMP = ROOT / "临时"
FIX = ROOT / "fixtures" / "probe-baseline.txt"
PREV = ROOT / "fixtures" / "probe-baseline-prev.txt"


def newest_baseline() -> Path | None:
    files = sorted(TMP.glob("now*.txt"), key=lambda p: p.stat().st_mtime, reverse=True)
    return files[0] if files else None


def parse(path: Path) -> tuple[dict[str, str], dict[str, str]]:
    head: dict[str, str] = {}
    rows: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line:
            continue
        if line.startswith("# "):
            k, _, v = line[2:].partition(" ")
            head[k] = v.strip()
            continue
        if line.startswith("#"):
            continue
        rows[line.split("|", 1)[0]] = line
    return head, rows


def git(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True)


def main() -> int:
    latest = newest_baseline()
    if latest is None:
        print("PROBE_BASELINE_NOTE：临时/ 下没有 now*.txt，本轮跳过（先跑 scripts 之外的手工基线）")
        return 0

    head, rows = parse(latest)
    bad: list[str] = []

    sha = head.get("HEAD", "")
    if not sha:
        bad.append("头里缺 `# HEAD`")
    elif git("cat-file", "-e", f"{sha}^{{commit}}").returncode != 0:
        bad.append(f"`# HEAD {sha}` 在仓库里找不到这个提交（写错了，或是别的仓的短 sha）")

    tree = head.get("TREE", "")
    if not re.fullmatch(r"clean|dirty\+\d+", tree):
        bad.append(f"`# TREE {tree or '(缺)'}` 格式不对，只认 `clean` 或 `dirty+N`")
    elif tree == "clean":
        # 干净树 + 声称属于某个提交：那就必须**复现** fixtures 里那份基线，一条不差。
        # （只比 sha 没用：脏树生成时 HEAD 也等于当前提交，照样能"声称干净"——注入实测漏过。）
        cur = git("rev-parse", "--short", "HEAD").stdout.strip()
        if sha and sha != cur:
            bad.append(f"头里声称 TREE clean 属于 {sha}，可当前 HEAD 是 {cur}")

    try:
        claimed = int(head.get("PROBES", "0"))
    except ValueError:
        claimed = -1
    if claimed != len(rows):
        bad.append(f"`# PROBES {head.get('PROBES')}` 与实有 {len(rows)} 行对不上")

    # round 454（review 452 P3-452-1）：`--update` 曾经能把手写的假行洗成永久 canon。
    # 这里加一条硬门槛：每一行都必须对应一个真实存在的探针文件
    # （`临时/probes/<name>.json` 或 `.txt`）——没有出处的行不是「新探针」，是编的。
    probes = TMP / "probes"
    known = {p.stem for p in probes.glob("*.json")} | {p.stem for p in probes.glob("*.txt")}
    if not known:
        bad.append(f"临时/probes 下没有任何探针文件，无法核对 {len(rows)} 行的出处")
    else:
        orphans = [k for k in rows if k not in known]
        if orphans:
            bad.append(f"{len(orphans)} 行找不到探针文件（编的行）：{', '.join(orphans[:6])}")

    if bad:
        print("PROBE_BASELINE_FAIL：" + "；".join(bad))
        return 1

    if not FIX.exists():
        print(f"PROBE_BASELINE_NOTE：{FIX.relative_to(ROOT)} 还没建，本轮只做自证（{len(rows)} 条）")
        return 0

    _, old = parse(FIX)
    changed = [k for k in old if k in rows and rows[k] != old[k]]
    removed = [k for k in old if k not in rows]
    added = [k for k in rows if k not in old]
    if changed or removed:
        msg = []
        if changed:
            msg.append(f"改了口径 {len(changed)} 条：{', '.join(changed[:8])}")
        if removed:
            msg.append(f"少了 {len(removed)} 条：{', '.join(removed[:8])}")
        print(
            "PROBE_BASELINE_FAIL："
            + "；".join(msg)
            + "——已有行只许「逐字不变」，口径真变了就 `--update` 并在 AGENTS 写清改哪条、为什么"
        )
        return 1

    if tree == "clean" and (changed or removed or added):
        print(
            "PROBE_BASELINE_FAIL：头里声称 TREE clean，却与 fixtures 基线有差异"
            f"（改 {len(changed)} / 删 {len(removed)} / 增 {len(added)}）"
            "——干净树不可能跑出不同的账；要么树当时是脏的（该写 dirty+N），要么这笔差异没记账"
        )
        return 1

    print(
        f"PROBE_BASELINE_OK：{latest.name} 自证通过（HEAD {sha} / TREE {tree} / {len(rows)} 条）；"
        f"对比 {FIX.name}：{len(old)} 条逐字一致，新增 {len(added)} 条"
        + (f"（{', '.join(added[:6])}{'…' if len(added) > 6 else ''}）" if added else "")
    )
    return 0


if __name__ == "__main__":
    if "--update" in sys.argv:
        # 先按只读口径自证一遍，红了就拒写——不然 `--update` 就是一键洗白。
        if main() != 0:
            print("PROBE_BASELINE_REFUSE：基线没通过自证，拒绝收编（先修基线再 --update）")
            raise SystemExit(1)
        latest = newest_baseline()
        if latest is None:
            print("PROBE_BASELINE_FAIL：没有可收的基线文件")
            raise SystemExit(1)
        if FIX.exists():
            PREV.write_text(FIX.read_text(encoding="utf-8"), encoding="utf-8")
        FIX.write_text(latest.read_text(encoding="utf-8"), encoding="utf-8")
        print(f"PROBE_BASELINE_UPDATED：{latest.name} → {FIX.relative_to(ROOT)}（旧版存入 {PREV.name}）")
        raise SystemExit(0)
    raise SystemExit(main())
