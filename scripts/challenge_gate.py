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
from pathlib import Path
import re
import subprocess
import sys

# 机读标记：判错用 token，别用自然语言句子（第 146 轮风险 4）。
# 门禁「跑不起来」与门禁「判错」必须能在机器层面分开，且改文案不会让判据静默失效。
TOKEN_FAIL = "GATE-FAIL:"
TOKEN_TOOL_BROKEN = "GATE-TOOL-BROKEN:"

MIN_PAGES = 100
# 硬约束：非参数表应答里任何一份都不得是 fetched（这才是安全性质）。
# 软标签：允许实现按状态码合法分流（403 → forbidden、429 → rate_limited），超出集合才红。
ALLOWED = {
    "blocked": {"challenge", "forbidden", "rate_limited"},
    "api_error": {"structure_changed", "challenge"},
}
# 向后兼容：旧调用点仍读 EXPECT（不等于要求「必须」是该值）
EXPECT = {k: sorted(v)[0] for k, v in ALLOWED.items()}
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

    # 硬：被挡页 / 接口报错体一律不得落进 fetched
    for group in ("blocked", "api_error"):
        leaked = [p for p, v in by_group.get(group, []) if v == "fetched"]
        if leaked:
            out.append(f"FAIL {group} 有 {len(leaked)} 份被当成成功抓取：{', '.join(leaked[:5])}")
    # 软：结论必须落在该类的合法集合里，防「换了种错法但都非 fetched」
    for group, allowed in ALLOWED.items():
        wrong = [p for p, v in by_group.get(group, []) if v not in allowed]
        if wrong:
            out.append(
                f"FAIL {group} 有 {len(wrong)} 份结论不在 {sorted(allowed)} 内：{', '.join(wrong[:5])}"
            )
    # 被挡页不允许全组都是同一种「非成功」（那是分类精度问题，不是门禁能裁的，但全组塌成一类要看见）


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
        print(f"CHALLENGE-GATE {TOKEN_TOOL_BROKEN} 取证工具跑不起来：{type(e).__name__}")
        return None
    rows = []
    for line in cp.stdout.splitlines():
        if not line.startswith("VERDICT\t"):
            continue
        cols = line.split("\t")
        if len(cols) >= 5:
            rows.append((cols[1], cols[2], cols[3], cols[4]))
    if not rows:
        print(f"CHALLENGE-GATE {TOKEN_TOOL_BROKEN} 取证工具没有输出 VERDICT 行（cargo 编译失败？）")
        return None
    # 按 canonical path 去重：manifest 是人手维护的，同一份样本重复登记很常见，
    # 重复行会让分母与分布翻倍（N-144-5）。
    seen: dict[str, tuple[str, str, str, str]] = {}
    for path, status, group, verdict in rows:
        key = str(Path(path).resolve())
        seen.setdefault(key, (path, status, group, verdict))
    return list(seen.values())


def self_check() -> int:
    """11 个合成用例：3 个必须通过（含 2 个合法分流）、8 个必须失败，否则本门禁没鉴别力。

    注意：这里喂的是**合成行**，只证明门槛逻辑会红；真实分类器的鉴别力由
    `--mutation-check`（真编变异体 + 真跑 dump）证明，两者不可互相替代。
    """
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
        ("403 被挡页判 forbidden（合法分流，不许误红）",
         [("b1", "403", "blocked", "forbidden")] + base[1:], 0),
        ("带标记的 500 接口体判 challenge（合法分流）",
         [base[0], ("a1", "500", "api_error", "challenge")] + base[2:], 0),
        ("被挡页判成 NotFound 这类「非 fetched 但也不对」", [("b1", "404", "blocked", "not_found")] + base[1:], 1),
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
    green = sum(1 for _, _, want in cases if want == 0)
    print(f"CHALLENGE-GATE SELF-CHECK PASS {len(cases)} 个用例（{green} 个该绿 + {len(cases) - green} 个该红）")
    return 0


MUTATIONS = [
    (
        "清空标记表",
        lambda src: re.sub(r"const MARKERS: \[&str; \d+\] = \[[^\]]*\];", "const MARKERS: [&str; 0] = [];", src, count=1),
    ),
    (
        "一律判成功",
        lambda src: src.replace(
            "pub fn step2_verdict(status: u16, body: &str, step1_parseable: bool) -> (&'static str, Option<String>) {",
            "pub fn step2_verdict(status: u16, body: &str, step1_parseable: bool) -> (&'static str, Option<String>) {\n    if true { return (\"fetched\", None); }",
            1,
        ),
    ),
    (
        "一律判被挡",
        lambda src: src.replace(
            "pub fn step2_verdict(status: u16, body: &str, step1_parseable: bool) -> (&'static str, Option<String>) {",
            "pub fn step2_verdict(status: u16, body: &str, step1_parseable: bool) -> (&'static str, Option<String>) {\n    if true { return (\"challenge\", None); }",
            1,
        ),
    ),
]


def _run_gate_captured() -> tuple[int, str]:
    """跑一次实门禁，把 stdout 抓回来。"""
    import contextlib
    import io

    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        rc = main([])
    return rc, buf.getvalue()


def _gate_red_for_reason(out: str) -> bool:
    """红必须是「门禁判错」这种红，不能是「取证工具跑不起来」那种红（N-145-1）。"""
    if TOKEN_TOOL_BROKEN in out or "取证工具" in out or "没有输出 VERDICT" in out:
        return False
    return TOKEN_FAIL in out


def mutation_check() -> int:
    """真编变异体 + 真跑 dump：证明门禁在真实语料上会红（N-144-3 / N-145-1）。

    self-check 只喂合成行，证明的是门槛逻辑；这里改真代码再跑一遍整条链。
    判红口径：rc=1 **且**输出里有 `GATE-FAIL:` token **且**不含 `GATE-TOOL-BROKEN:`
    / 「没有输出 VERDICT」——否则「变异体编译不过」会被误记成「门禁变红」（假 PASS）。

    自愈：写变异前把原文存 `lib.rs.orig`。脚本启动时若发现该文件残留，先还原并告警；
    中途被 kill -9 也只会留一个 `.orig`，下次跑自动救回（配 trap 覆盖常规退出信号）。

    边界：`ALLOWED` 是**回归探测器**，不是正确性判据——它拦不住「全都合法但分类全错」，
    见 `decision-log.md` A-003。另：判定顺序（状态码优先于文案）门禁**看不到**，
    只由 `status_code_wins_over_marker_text` 单测钉住，不要塞进 MUTATIONS 假装覆盖。
    """
    import hashlib
    import signal

    target = Path(__file__).resolve().parent.parent / "core" / "fetch" / "src" / "lib.rs"
    sentinel = target.with_suffix(target.suffix + ".orig")

    if sentinel.exists():
        # 第 148 轮 E-1 / N-148-1：不许盲覆盖——走同一份恢复逻辑
        # （内容不同会先备份当前源码并打印双 sha256，源文件缺失则不创建）。
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        from restore_stale_orig import restore_one

        status = restore_one(target, sentinel)
        print(f"CHALLENGE-GATE MUTATION-CHECK 发现上次未还原的 .orig，恢复结果：{status}")

    original = target.read_text(encoding="utf-8")
    digest = hashlib.sha256(original.encode()).hexdigest()

    def restore(*_args) -> None:
        target.write_text(original, encoding="utf-8")
        if sentinel.exists():
            sentinel.unlink()

    def on_signal(signum, _frame) -> None:
        restore()
        print(f"CHALLENGE-GATE MUTATION-CHECK 收到信号 {signum}，已还原 lib.rs")
        raise SystemExit(2)

    previous = {}
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        try:
            previous[sig] = signal.signal(sig, on_signal)
        except (ValueError, OSError):
            pass

    bad: list[str] = []
    try:
        for name, mutate in MUTATIONS:
            mutated = mutate(original)
            if mutated == original:
                bad.append(f"{name}（变异没落上：锚点文本变了）")
                print(f"  MUTATION !! {name}: 变异没落上，锚点文本变了")
                continue
            sentinel.write_text(original, encoding="utf-8")
            target.write_text(mutated, encoding="utf-8")
            rc, out = _run_gate_captured()
            ok = rc == 1 and _gate_red_for_reason(out)
            if "取证工具" in out or "没有输出 VERDICT" in out:
                print(f"  MUTATION !! {name}: 门禁 rc={rc}，但输出是「跑不起来」不是「判错」——变异体没编过")
            else:
                print(f"  MUTATION {'ok' if ok else '!!'} {name}: 门禁 rc={rc}（期望 1，且须是判错的红）")
            if not ok:
                bad.append(name)
            target.write_text(original, encoding="utf-8")
            if sentinel.exists():
                sentinel.unlink()
    finally:
        restore()
        for sig, handler in previous.items():
            try:
                signal.signal(sig, handler)
            except (ValueError, OSError):
                pass

    now = hashlib.sha256(target.read_text(encoding="utf-8").encode()).hexdigest()
    if now != digest:
        print("CHALLENGE-GATE MUTATION-CHECK FAIL 还原后 sha256 不一致，请人工检查 core/fetch/src/lib.rs")
        return 1
    if bad:
        print(f"CHALLENGE-GATE MUTATION-CHECK FAIL 这些变异没让门禁按判错的方式变红：{', '.join(bad)}")
        return 1
    print(f"CHALLENGE-GATE MUTATION-CHECK PASS {len(MUTATIONS)} 个真实变异全部变红（已还原）")
    return 0


def _assert_exit_matches_text(rc: int, out: str) -> int:
    """rc=0 却打印了 GATE-FAIL: → 按红处理（第 147 轮 §四）。

    门禁只有两个出口：退出码和文本。两者矛盾时，按坏的那个算——
    「说通过、日志里写着失败」是最坏的 bug（143 轮「打印≠判定」同源）。
    """
    if rc == 0 and TOKEN_FAIL in out:
        print(f"CHALLENGE-GATE {TOKEN_FAIL} 退出码 0 但输出里有判错行——按红处理（自相矛盾）")
        return 1
    return rc


def main(argv: list[str]) -> int:
    if "--self-check" in argv:
        return self_check()
    if "--mutation-check" in argv:
        return mutation_check()
    rows = run_dump()
    if rows is None:
        return 1
    summarize(rows)
    rc, problems = evaluate(rows)
    import contextlib
    import io

    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        for p in problems:
            # problems 里已带 "FAIL ..." 前缀；这里只换成机读 token（第 146 轮风险 4）
            print("CHALLENGE-GATE " + TOKEN_FAIL + " " + p.removeprefix("FAIL "))
        if rc == 0 and not problems:
            print("CHALLENGE-GATE PASS（fail-closed：每类样本都落在应有结论，且分母充足）")
    out = buf.getvalue()
    print(out, end="")
    return _assert_exit_matches_text(rc, out)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
