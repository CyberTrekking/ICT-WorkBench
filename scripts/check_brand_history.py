#!/usr/bin/env python3
"""扫历史、不只扫当前树：禁止进历史的路径里，历史上有没有留下品牌词。

为什么不能只靠 check_brand_neutral.py：那个脚本扫 `git ls-files`，看的是**当前索引**。
一个文件被 `git rm --cached` 之后，当前树干净了，历史里那份原样躺着；push 一按，
它就直接进公开仓库且不可撤回。这是工具范围决定的盲区，不是谁的疏忽，所以补一把。

判定两路（D-573 要求 ③：只扫文件内容会漏掉「品牌词直接写在提交信息里」这条路）：

① 内容路：config/brand-history-forbidden.yaml 里每条路径，取 `git log --all` 触达它的所有提交，
   逐提交把该路径的内容读出来（`git show <sha>:<path>`），搜品牌词。
② 信息路：`git log --all --format=%H%x01%s%x01%b`，逐提交扫 subject + body。
   这条路与文件无关——文件删了、路径改了，写在 -m 里的话照样跟到底。

- 全部命中 0 → exit 0，输出 OK。
- 任一命中 → exit 1，逐条列出「路径 / 提交 / 命中示例」，并明确说这是 push 前置条件。

规则位置：R-31（M0 未通过前不得 push）+ T12 r171 要求（历史清理是 push 前置条件）。
品牌词与否由 check_brand_neutral.py 的正则提供，本脚本不复制字面。
"""
from __future__ import annotations

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from check_brand_neutral import BRAND_RE  # noqa: E402  复用同一份正则，避免两处字面漂移

TABLE = ROOT / "config" / "brand-history-forbidden.yaml"


def git(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["git", *args], cwd=ROOT, capture_output=True, text=True, errors="replace"
    )


def load_paths() -> list[str]:
    """极简解析：只认 `  - path: xxx` 行，不引入 yaml 依赖（本机无 pyyaml）。"""
    if not TABLE.exists():
        raise SystemExit(f"缺清单文件：{TABLE}")
    out = []
    for line in TABLE.read_text(encoding="utf-8").splitlines():
        s = line.strip()
        if s.startswith("- path:"):
            out.append(s.split(":", 1)[1].strip())
    if not out:
        raise SystemExit(f"{TABLE} 里没有任何 path 条目")
    return out


def commits_touching(path: str) -> list[str]:
    p = git("log", "--all", "--format=%H", "--", path)
    if p.returncode != 0:
        raise SystemExit(p.stderr.strip() or "git log 失败")
    return [x for x in p.stdout.split() if x]


def blob(sha: str, path: str) -> str | None:
    p = git("show", f"{sha}:{path}")
    return p.stdout if p.returncode == 0 else None


def message_hits() -> list[tuple[str, str, str]]:
    """② 信息路：扫提交 subject / body。报告里叫 <msg> 以区别于文件路径。"""
    p = git("log", "--all", "--format=%H%x01%s%x01%b%x02")
    if p.returncode != 0:
        raise SystemExit(p.stderr.strip() or "git log 失败")
    out: list[tuple[str, str, str]] = []
    for rec in p.stdout.split("\x02"):
        rec = rec.strip()
        if not rec:
            continue
        sha, _, rest = rec.partition("\x01")
        subject, _, body = rest.partition("\x01")
        for src, text in (("subject", subject), ("body", body)):
            m = BRAND_RE.search(text)
            if m:
                line = text.strip().splitlines()[0][:80] if text.strip() else ""
                out.append((f"<msg:{src}>", sha[:7], line))
                break
    return out


def main() -> int:
    paths = load_paths()
    hits: list[tuple[str, str, str]] = []
    scanned = 0
    for path in paths:
        for sha in commits_touching(path):
            content = blob(sha, path)
            if content is None:
                continue
            scanned += 1
            for m in BRAND_RE.finditer(content):
                line_start = content.rfind("\n", 0, m.start()) + 1
                line_end = content.find("\n", m.start())
                line = content[line_start : line_end if line_end > 0 else len(content)].strip()
                hits.append((path, sha[:7], line[:80]))
                break  # 一个提交一条就够定位，不必刷屏

    msg_hits = message_hits()
    hits.extend(msg_hits)

    if not hits:
        print(
            f"BRAND_HISTORY_OK：{len(paths)} 条禁止路径、{scanned} 个历史版本、"
            f"提交信息逐条扫描，命中 0"
        )
        return 0

    print(
        f"BRAND_HISTORY_FAIL：{len(hits)} 处命中"
        f"（文件内容 {len(hits) - len(msg_hits)} / 提交信息 {len(msg_hits)}；"
        "这是 push 前置条件，不清不得 push）",
        file=sys.stderr,
    )
    for path, sha, line in hits:
        print(f"  {path}  @ {sha}  {line}", file=sys.stderr)
    print(
        "  处置：与 D-413 的历史清理同轮处理；清理后本检查必须转绿，"
        "再作为 R-31 之外的第二条 push 前置条件。",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    sys.exit(main())
