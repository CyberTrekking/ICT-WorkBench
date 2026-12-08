#!/usr/bin/env python3
"""反爬门禁 —— fail-closed（用户 2026-12-08 拍板 A-002；第 143/144 轮整改）。

**本脚本不判定任何一份应答**（第 143 轮 N-142-1）：判定顺序只有一份，在
`ictwb_fetch::step2_verdict()`。本脚本调取证工具 `core/fetch/tests/verdict_dump.rs`
（`--ignored`），读 `VERDICT\t路径\tstatus\t分组\tverdict` 行，只做统计与门槛。

每类样本都有**应有的结论**，不是只挡一个方向（第 143 轮 N-143-1：单向断言等于没断言）：
  - blocked（被挡页，含 200 形态回放）→ 必须 `challenge`
  - api_error（接口报错体）          → 必须 `structure_changed`
  - page（正常参数页）               → 必须 `fetched`，且分母 ≥ 100
  - 任一类样本为空                    → FAIL（谓词不许为空）

`--self-check` 用合成行跑六个用例，验证本脚本的统计/门槛真的会红——这是「门禁自身有鉴别力」
的机检；真实语料侧的鉴别力由 `cargo test`（标记表、解析器、200 形态夹具）承担。

退出码：0 = PASS；1 = FAIL。
"""
from __future__ import annotations

import os
import shutil
import subprocess
import sys

MIN_PAGES = 100
EXPECT = {"blocked": "challenge", "api_error": "structure_changed"}
REQUIRE = ("blocked", "api_error", "page")


def Path_home_cargo() -> str:
    return os.path.expanduser("~/.cargo/bin/cargo")


def evaluate(rows: list[tuple[str, str, str, str]]) -> tuple[int, list[str]]:
    """纯函数：把 dump 行变成通过/失败。rows = (path, status, group, verdict)。"""
    out: list[str] = []
    by_group: dict[str, list[tuple[str, str]]] = {}
    for path, _status, group, verdict in rows:
        by_group.setdefault(group, []).append((path, verdict))

    for group in REQUIRE:
        if not by_group.get(group):
            out.append(f"FAIL {group} 样本为 0，谓词为空")

    for group, want in EXPECT.items():
        wrong = [p for p, v in by_group.get(group, []) if v != want]
        if wrong:
            out.append(f"FAIL {group} 有 {len(wrong)} 份结论不是 {want}：{', '.join(wrong[:5])}")

    pages = by_group.get("page", [])
    if len(pages) < MIN_PAGES:
        out.append(f"FAIL 正常页分母只有 {len(pages)} 份（<{MIN_PAGES}），不足以支持「零误判」")
    bad_pages = [p for p, v in pages if v != "fetched"]
    if bad_pages:
        out.append(f"FAIL 正常页有 {len(bad_pages)} 份没判成 fetched：{', '.join(bad_pages[:5])}")

    step1 = by_group.get("step1", [])
    leaked = [p for p, v in step1 if v == "fetched"]
    if leaked:
        out.append(f"FAIL 无效型号探针（空 data）被当成成功：{', '.join(leaked[:5])}")

    return (0 if not out else 1), out


def summarize(rows: list[tuple[str, str, str, str]]) -> None:
    counts: dict[str, dict[str, int]] = {}
    for _, _, group, verdict in rows:
        counts.setdefault(group, {}).setdefault(verdict, 0)
        counts[group][verdict] += 1
    for group in ("blocked", "api_error", "page", "step1"):
        if group not in counts:
            continue
        label = {
            "blocked": "被挡页",
            "api_error": "接口报错体",
            "page": "正常参数页",
            "step1": "无效型号探针（空 data，另计不混入）",
        }[group]
        dist = ", ".join(f"{k}×{v}" for k, v in sorted(counts[group].items()))
        print(f"  {label} {sum(counts[group].values())} 份：{dist}")


def run_dump() -> list[tuple[str, str, str, str]] | None:
    cargo = shutil.which("cargo") or str(Path_home_cargo())
    cmd = [cargo, "test", "-p", "ictwb-fetch", "--offline", "--", "--ignored", "verdict_dump", "--nocapture"]
    try:
        cp = subprocess.run(cmd, capture_output=True, text=True, timeout=600)
    except (OSError, subprocess.TimeoutExpired) as e:
        print(f"CHALLENGE-GATE FAIL 取证工具跑不起来：{type(e).__name__}")
        return None
    rows = []
    for line in cp.stdout.splitlines():
        if not line.startswith("VERDICT\t"):
            continue
        cols = line.split("\t")
        if len(cols) >= 5:
            rows.append((cols[1], cols[2], cols[3], cols[4]))
    if not rows:
        print("CHALLENGE-GATE FAIL 取证工具没有输出 VERDICT 行（cargo 编译失败？）")
        return None
    return rows


def self_check() -> int:
    """六个合成用例：至少一个必须通过、五个必须失败，否则本门禁没鉴别力。"""
    base = [("b1", "405", "blocked", "challenge"), ("a1", "500", "api_error", "structure_changed")]
    base += [(f"p{i}", "200", "page", "fetched") for i in range(120)]
    cases = [
        ("基线应 PASS", base, 0),
        ("被挡页被判成功（漏放）", [("b1", "200", "blocked", "fetched")] + base[1:], 1),
        ("200 形态被挡页没认出来（标记表失效的等价现象）",
         [("b1", "200", "blocked", "structure_changed")] + base[1:], 1),
        ("接口报错体被当成抓到了", [base[0], ("a1", "200", "api_error", "fetched")] + base[2:], 1),
        ("正常页没判成 fetched（解析器退化）",
         base[:2] + [("p0", "200", "page", "structure_changed")] + base[3:], 1),
        ("分母塌了（只剩 50 份正常页）", base[:2] + [(f"p{i}", "200", "page", "fetched") for i in range(50)], 1),
        ("样本为空", [], 1),
        ("无效型号探针被当成成功", base + [("s1", "200", "step1", "fetched")], 1),
    ]
    bad = []
    for name, rows, want in cases:
        got, _ = evaluate(rows)
        mark = "ok" if got == want else "!!"
        if got != want:
            bad.append(name)
        print(f"  SELF-CHECK {mark} {name}: rc={got}（期望 {want}）")
    if bad:
        print(f"CHALLENGE-GATE SELF-CHECK FAIL 这些用例没按预期翻转：{', '.join(bad)}")
        return 1
    print(f"CHALLENGE-GATE SELF-CHECK PASS {len(cases)} 个用例（1 个该绿 + {len(cases) - 1} 个该红）")
    return 0


def main(argv: list[str]) -> int:
    if "--self-check" in argv:
        return self_check()
    rows = run_dump()
    if rows is None:
        return 1
    summarize(rows)
    rc, problems = evaluate(rows)
    for p in problems:
        print("CHALLENGE-GATE " + p)
    if rc == 0:
        print("CHALLENGE-GATE PASS（fail-closed：每类样本都落在应有结论，且分母充足）")
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
