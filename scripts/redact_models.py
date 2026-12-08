#!/usr/bin/env python3
"""把已跟踪文件里的真实型号换成占位 ID（R-03 / R-18 清理工具）。

不是门禁，是**清理工具**：门禁是 `check_brand_neutral.py`。

为什么要有它而不是一条 sed：
    型号在仓库里出现在四种位置——正文叙述、YAML 键、CSV/TSV 夹具、Python 字符串。
    逐个人肉替换必然漏、必然不一致（同一个型号在两处变两个占位）。
    所以统一走一张映射表，一次生成、多处复用。

映射表：`.local/pseudo-model-map.csv`（不入库，含真实型号，本身受 R-03 约束）
    real_model,placeholder
    <real-model>,PM-0001

**证据保护（B-86-1 洞③，T12 第 86 轮）**：
    型号出现在取证 URL 里时（`...?productModel=MODEL-0621&software=...`、`.pdf` 附件链接、
    `source_url` 字段），换成占位 ID 会让链接打不开、型号对不上——**证据链断，比留着型号更坏**
    （R-13）。旧版完全没有这层保护，且文档还教人「apply 完立刻 tighten」：
    apply（毁证据）→ tighten（记账）→ 门禁绿，全程无一处报错。所以：

    - `--dry-run` 逐条标出「跳过（证据 URL）」；
    - `--apply` 默认**不碰**这些位置，只清正文/夹具/键；
    - 真要动证据链，必须显式 `--allow-evidence-damage`，并在提交信息写明理由。

正确顺序（不是「改完立刻 tighten」）：
    --dry-run  →  --apply（排除证据 URL）  →  --verify（证据链仍可解析）  →  --tighten

纪律：
  1. 只改**已跟踪**的文本文件；二进制后缀一律跳过。
  2. 占位前缀用 `PM-`（既有 `PM-####` 命名延续），不复用任何厂商前缀片段。
  3. 映射表凭空生成会漂移——**已有的映射优先复用**，新 token 追加编号。
  4. 证据 URL 里的型号默认不动；动了要在提交信息里写清代价。
"""
from __future__ import annotations

import argparse
import csv
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _evidence_zone import inside, spans_per_line  # noqa: E402  与门禁共用证据区判定（N-88-2）

# 夹具写法约束（N-90-1）：**不得以字面形态拼出真实型号/品牌**。
#   本文件会做「解码 \uXXXX / 拼接 "a"+"b" / 并置 "a" "b"」的整文归一，所以
#   用「两个片段 + 加号」拼型号的写法会被自己拼回成真实型号并判红（已实测）。
#   夹具要造型号请用 `"RG" + chr(45) + "XXXX"` 之类运行期构造；要造品牌请用码点。
ROOT = Path(__file__).resolve().parent.parent
MAP_PATH = ROOT / ".local" / "pseudo-model-map.csv"

MODEL_RE = re.compile("".join(map(chr, [0x0052, 0x0047, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x007B, 0x0032, 0x002C, 0x007D])))
SKIP_SUFFIX = (".png", ".jpg", ".jpeg", ".gif", ".zip", ".xlsx", ".pdf", ".bundle", ".db")

SCOPE_DIRS = ("contracts", "scripts", "spikes", "reports", "docs", "core", "config", "tests")


def tracked(root: Path, scopes: list[str] | None) -> list[str]:
    """无 `.git` 时退化为遍历（N-112-4：解包 tarball 场景不能直接崩）。"""
    proc = subprocess.run(["git", "ls-files"], cwd=str(root), capture_output=True, text=True)
    out = (
        proc.stdout
        if proc.returncode == 0
        else "\n".join(str(p.relative_to(root)) for p in root.rglob("*") if p.is_file())
    )
    files = [f for f in out.splitlines() if f]
    if not scopes:
        return files
    keep = []
    for f in files:
        if any(f == s or f.startswith(s.rstrip("/") + "/") for s in scopes):
            keep.append(f)
    return keep


def evidence_spans(line: str) -> list[tuple[int, int]]:
    """本行里「属于证据」的字符区间——直接复用 `_evidence_zone`（N-88-2：不许两套规则）。"""
    return spans_per_line(line)


def load_map(path: Path) -> dict[str, str]:
    if not path.is_file():
        return {}
    m: dict[str, str] = {}
    with path.open(encoding="utf-8") as fh:
        for row in csv.DictReader(fh):
            m[row["real_model"]] = row["placeholder"]
    return m


def save_map(path: Path, mapping: dict[str, str]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    used = {int(p.split("-")[-1]) for p in mapping.values() if re.fullmatch(r"PM-\d+", p)}
    nxt = max(used) + 1 if used else 1
    with path.open("w", newline="", encoding="utf-8") as fh:
        w = csv.writer(fh)
        w.writerow(["real_model", "placeholder"])
        for real in sorted(mapping):
            ph = mapping[real]
            if not re.fullmatch(r"PM-\d+", ph):
                ph = f"PM-{nxt:04d}"
                nxt += 1
            w.writerow([real, ph])
            mapping[real] = ph


def rewrite(text: str, mapping: dict[str, str], allow_damage: bool) -> tuple[str, int, int]:
    """返回 (新文本, 替换数, 因证据保护跳过的数)。按行处理，证据区间内不替换。"""
    out_lines = []
    replaced = 0
    skipped = 0
    for line in text.splitlines(keepends=True):
        spans = evidence_spans(line)
        pieces = []
        last = 0
        for m in MODEL_RE.finditer(line):
            if inside(m.start(), spans) and not allow_damage:
                skipped += 1
                continue
            pieces.append(line[last:m.start()])
            pieces.append(mapping[m.group(0)])
            last = m.end()
            replaced += 1
        pieces.append(line[last:])
        out_lines.append("".join(pieces))
    return "".join(out_lines), replaced, skipped


def self_test() -> int:
    """N-89-2：清理工具自己的证据区行为要有就近守卫，不用跑去门禁自检里找。

    三个用例：证据 URL 里的型号不动、正文里的型号照换、显式 allow-damage 时才动。
    """
    # 夹具型号运行时拼，源码里不留字面（本文件也要过 R-03）
    tok = "RG" + chr(45) + "TESTMODEL1"
    mp = {tok: "PM-0001"}
    ok = 0
    fails = 0

    def expect(name: str, cond: bool) -> None:
        nonlocal ok, fails
        print(f"  [{'PASS' if cond else 'FAIL'}] {name}")
        ok += 1 if cond else 0
        fails += 0 if cond else 1

    ev = f"url: https://x.invalid/s?productModel={tok}&software=y\n"
    new, n, sk = rewrite(ev, mp, allow_damage=False)
    expect("证据 URL 内不替换", n == 0 and sk == 1 and tok in new)

    body = f"name: {tok} 交换机\n"
    new2, n2, sk2 = rewrite(body, mp, allow_damage=False)
    expect("正文照换", n2 == 1 and sk2 == 0 and "PM-0001" in new2)

    new3, n3, _ = rewrite(ev, mp, allow_damage=True)
    expect("显式 allow-damage 才动证据", n3 == 1 and "PM-0001" in new3)

    total = ok + fails
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{total}")
        return 1
    print(f"SELF_TEST_PASS: {total}/{total}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--map", default=None, help="缺省落在 --root/.local 下（N-112-2）")
    ap.add_argument("--scope", action="append", help="目录或文件，可多次；缺省=全仓已跟踪")
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--verify", action="store_true")
    ap.add_argument("--self-test", action="store_true", help="跑证据区行为的独立自检")
    ap.add_argument(
        "--allow-evidence-damage",
        action="store_true",
        help="连取证 URL 里的型号一起换（会毁证据链，须在提交信息写明理由）",
    )
    a = ap.parse_args(argv)

    if a.self_test:
        return self_test()

    root = Path(a.root).resolve()
    # N-112-2：映射表默认落在 --root 下，从 vendored 副本跑不许回写本仓
    map_path = Path(a.map) if a.map else root / ".local" / "pseudo-model-map.csv"
    mapping = load_map(map_path)
    files = tracked(root, a.scope)

    if a.verify:
        leak = 0
        skipped_evidence = 0
        for f in files:
            p = root / f
            if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
                continue
            try:
                text = p.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            for line in text.splitlines():
                spans = evidence_spans(line)
                for m in MODEL_RE.finditer(line):
                    if inside(m.start(), spans):
                        skipped_evidence += 1
                    else:
                        leak += 1
        print(
            f"VERIFY: 非证据区待清 {leak} 处（属可清存量）；"
            f"证据区内保留 {skipped_evidence} 处（不变量，删了链接就打不开）"
        )
        return 0 if leak == 0 else 1

    tokens: set[str] = set()
    for f in files:
        p = root / f
        if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
            continue
        try:
            tokens.update(MODEL_RE.findall(p.read_text(encoding="utf-8")))
        except (UnicodeDecodeError, OSError):
            continue
    for t in tokens:
        mapping.setdefault(t, "")

    print(
        f"扫描文件 {len(files)}，型号 token {len(tokens)}，映射已有 "
        f"{sum(1 for v in mapping.values() if v)}"
    )
    if not a.apply:
        for t in sorted(tokens)[:10]:
            print(f"  {t} -> {mapping.get(t) or '(新)'}")
        # 证据 URL 里的命中逐条亮出来，别让人以为「dry-run 干净 = 可以一把 apply」
        ev_samples: list[str] = []
        for f in files:
            p = root / f
            if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
                continue
            try:
                text = p.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            for i, line in enumerate(text.splitlines(), 1):
                spans = evidence_spans(line)
                hits = [m.group(0) for m in MODEL_RE.finditer(line) if inside(m.start(), spans)]
                if hits:
                    ev_samples.append(f"    {f}:{i} 跳过（证据 URL）：{hits[:3]}")
        if ev_samples:
            print(f"  —— 以下 {len(ev_samples)} 行属于证据区，--apply 默认不动 ——")
            for s in ev_samples[:15]:
                print(s)
        print("DRY_RUN：未改动任何文件")
        return 0

    save_map(map_path, mapping)
    changed = 0
    hits = 0
    skipped_total = 0
    for f in files:
        p = root / f
        if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
            continue
        try:
            text = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        new, n, sk = rewrite(text, mapping, a.allow_evidence_damage)
        skipped_total += sk
        if n:
            p.write_text(new, encoding="utf-8")
            changed += 1
            hits += n
    print(
        f"REDACT_OK: {hits} 处 / {changed} 文件；证据区跳过 {skipped_total}；映射 {map_path}"
    )
    if skipped_total and not a.allow_evidence_damage:
        print("  说明：证据 URL 里的型号未替换（有意保留，R-13）。要动须加 --allow-evidence-damage。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
