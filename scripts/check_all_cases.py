#!/usr/bin/env python3
"""真实案例全量扫（round 563，T28 P3-558-2 建议）。

为什么需要这道闸：探针语料（417 条）是合成句，golden 只覆盖判过价的几个案例，
**只有「用户真会喂进来的形状」——真实工程量清单目录——能挡住解析层 panic**。
557 那个全角冒号 panic（`start byte index 9 is not a char boundary`）就是缺这道闸的代价：
它没被任何探针/golden 覆盖，靠人工撞到。

判据（三条，缺一不可）：
1. 每个 `*真实需求.xlsx` 走一遍 `parse_doc_table → plan_network`，两段 stderr 都不许出现
   `panicked at`，退出码只许是 0（正常）/ 1（整份 C 档，无可归槽依据）/ 2（需要 OCR）——
   其余退出码一律红（Rust panic 默认 101）。
2. 解析退出码 0 的案例，`plan_network` 退出码不许是 101，且必须跑完（有「成品候选」行）。
3. 三档「合计成本」必须与 `fixtures/case-amounts.txt` 逐条一致；基线里没有的条目算红
   （新案例要落基线，用 `--update` 一次性写）。

环境不齐（案例目录不在本机 / 数据库或品类表缺失 / 二进制没编）→ 打印 `ALL_CASES_SKIP` 退出 3，
由 `ci_local.sh` 记 SKIP——这不是「通过」，只是本机没法判。

用法：
  python3 scripts/check_all_cases.py              # 核对
  python3 scripts/check_all_cases.py --update     # 用当前输出重写基线（复查 diff 再提交）
  python3 scripts/check_all_cases.py --only 案例5 # 只跑一个
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN_PARSE = ROOT / "target" / "debug" / "parse_doc_table"
BIN_PLAN = ROOT / "target" / "debug" / "plan_network"
DB = ROOT / ".local" / "ictwb.db"
CLASS_FILE = ROOT / ".local" / "device-class.tsv"
BASELINE = ROOT / "fixtures" / "case-amounts.txt"

AMOUNT_RE = re.compile(r"合计成本\s*([0-9]+(?:\.[0-9]+)?)")
CANDIDATE_MARK = "成品候选"


def case_dir() -> Path:
    env = os.environ.get("ICTWB_CASE_DIR")
    if env:
        return Path(env).expanduser()
    return Path.home() / "Desktop" / "真实需求案例及人工配单成品"


def read_baseline() -> dict[str, list[str]]:
    """`案例5|8516,9206,12438`；`案例7|-` 表示这一份不出价。"""
    out: dict[str, list[str]] = {}
    if not BASELINE.exists():
        return out
    for raw in BASELINE.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        name, _, rest = line.partition("|")
        name = name.strip()
        rest = rest.strip()
        out[name] = [] if rest in ("", "-") else [x.strip() for x in rest.split(",") if x.strip()]
    return out


def write_baseline(rows: dict[str, list[str]]) -> None:
    lines = [
        "# 真实案例需求文件的三档合计成本（成本价口径）。round 563 建，T28 P3-558-2。",
        "# 格式：案例名|经济,均衡,性能（不出价的写 `-`）。核对脚本：scripts/check_all_cases.py",
    ]
    for name in sorted(rows, key=lambda s: (len(s), s)):
        amounts = rows[name]
        lines.append(f"{name}|{','.join(amounts) if amounts else '-'}")
    BASELINE.write_text("\n".join(lines) + "\n", encoding="utf-8")


def run(cmd: list[str]) -> tuple[int, str, str]:
    p = subprocess.run(cmd, capture_output=True, text=True)
    return p.returncode, p.stdout, p.stderr


def sweep_one(path: Path, tmpdir: Path) -> tuple[str, list[str], list[str]]:
    """返回 (状态, 金额列表, 问题列表)。状态 ∈ {ok, refused, ocr, broken}。"""
    problems: list[str] = []
    demand = tmpdir / "demand.json"
    rc, out, err = run([str(BIN_PARSE), str(path), "--demand-out", str(demand)])
    if "panicked at" in err or "panicked at" in out:
        problems.append("解析层 panic")
        return "broken", [], problems
    if rc == 2:
        return "ocr", [], problems
    if rc not in (0, 1):
        problems.append(f"解析退出码 {rc}（只允许 0/1/2）")
        return "broken", [], problems
    if rc == 1:
        return "refused", [], problems
    if not demand.exists():
        problems.append("解析返回 0 但没写需求 JSON")
        return "broken", [], problems

    rc2, out2, err2 = run(
        [str(BIN_PLAN), "--demand", str(demand), "--db", str(DB), "--class-file", str(CLASS_FILE)]
    )
    if "panicked at" in err2 or "panicked at" in out2:
        problems.append("配单层 panic")
        return "broken", [], problems
    if rc2 not in (0, 2):
        problems.append(f"配单退出码 {rc2}（只允许 0/2）")
        return "broken", [], problems
    if CANDIDATE_MARK not in out2 and CANDIDATE_MARK not in err2:
        problems.append("配单没跑到出候选（输出里没有「成品候选」）")
        return "broken", [], problems
    # D-788（R-30 §7 B3 选项②）：案例9 汇聚行明写二层，核心/汇聚一律按三层配，
    # 必须留下成本增量 + 需人工确认的偏离文案，且所选汇聚机型必须是已验证三层机。
    if path.name.startswith("案例9"):
        merged = out2 + err2
        if "客户写的是二层" not in merged or "需人工确认" not in merged or "成本增加" not in merged:
            problems.append("案例9 汇聚行写二层按三层配但缺成本增量/人工确认偏离文案")
        # 第六轮复核 B：偏离成本必须按最终候选池算（案例9 本行为 1090-578=512），不许固定写 245。
        if "成本增加 约 512 元" not in merged:
            problems.append("案例9 汇聚行偏离成本应为 约 512 元（1090-578）")
        import sqlite3

        with sqlite3.connect(DB) as con:
            layer3 = {
                r[0]
                for r in con.execute(
                    "select sku_model from sku_param_live where slot_id='layer3' "
                    "and norm_value='true' and verified=1 and manual_entry=0"
                )
            }
        agg = re.findall(r"^\s*监控汇聚网管交换机,([^,]+),", out2, flags=re.M)
        if not agg:
            problems.append("案例9 未找到汇聚行机型")
        for m in agg:
            if m not in layer3:
                problems.append(f"案例9 汇聚行仍选非三层机型 {m}")
    return "ok", AMOUNT_RE.findall(out2), problems


def main(argv: list[str]) -> int:
    update = "--update" in argv
    only = None
    if "--only" in argv:
        i = argv.index("--only")
        if i + 1 >= len(argv):
            print("ALL_CASES_FAIL：--only 后面要跟案例名（如 案例5）")
            return 1
        only = argv[i + 1]

    for need, label in ((BIN_PARSE, "parse_doc_table"), (BIN_PLAN, "plan_network"), (DB, "ictwb.db"), (CLASS_FILE, "device-class.tsv")):
        if not need.exists():
            print(f"ALL_CASES_SKIP：缺 {label}（{need}）——本机没法跑全量案例")
            return 3
    cdir = case_dir()
    if not cdir.is_dir():
        print(f"ALL_CASES_SKIP：案例目录不在本机（{cdir}）")
        return 3

    files = sorted(cdir.glob("*真实需求.xlsx"))
    if only:
        files = [f for f in files if only in f.name]
    if not files:
        print(f"ALL_CASES_SKIP：目录里没有 *真实需求.xlsx（{cdir}）")
        return 3

    baseline = read_baseline()
    problems: list[str] = []
    fresh: dict[str, list[str]] = {}
    counted = 0
    priced = 0

    with tempfile.TemporaryDirectory(prefix="cases_") as td:
        tmpdir = Path(td)
        for f in files:
            name = f.name.split("、")[0].strip()
            state, amounts, probs = sweep_one(f, tmpdir)
            for p in probs:
                problems.append(f"{name}：{p}")
            if state == "broken":
                print(f"  {name}：坏了（{'; '.join(probs)}）")
                continue
            if state == "ocr":
                print(f"  {name}：需要 OCR（扫描件，本路径不做），跳过金额核对")
                continue
            if state == "refused":
                amounts = []
            counted += 1
            fresh[name] = amounts
            if amounts:
                priced += 1
            want = baseline.get(name)
            if not update:
                if want is None:
                    problems.append(f"{name}：基线里没有这一条（新案例请先 --update 再复查 diff）")
                elif want != amounts:
                    problems.append(
                        f"{name}：金额与基线不一致（基线 {','.join(want) or '-'} / 现在 {','.join(amounts) or '-'}）"
                    )
            print(f"  {name}：{state}，金额 {','.join(amounts) or '-'}")

    if update:
        merged = dict(baseline)
        merged.update(fresh)
        write_baseline(merged)
        print(f"ALL_CASES_UPDATED：{len(fresh)} 条写入 {BASELINE.relative_to(ROOT)}（复查 git diff 再提交）")
        return 0

    if problems:
        print(f"ALL_CASES_FAIL：{len(problems)} 处")
        for p in problems:
            print(f"  - {p}")
        return 1

    print(f"ALL_CASES_OK：{counted} 个需求文件（{priced} 个出价），基线 {len(baseline)} 条逐条对上，无 panic")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))