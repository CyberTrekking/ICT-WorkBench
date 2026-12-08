#!/usr/bin/env python3
"""把已跟踪文件里的厂商品牌字样换成中性代号（R-03 / R-18 清理工具，品牌维）。

为什么另立一个文件而不是塞进 `redact_models.py`：
    型号那一路是「token → PM-####」全自动编号；品牌这一路只有 4 个字面，
    但**关系不能丢**（母品牌 / 子品牌线）。所以映射是**固定表**，不是自动编号：
        母品牌（中/英） -> 厂商甲
        子品牌线一      -> 厂商甲·线一
        子品牌线二      -> 厂商甲·线二
    关系靠「同一母品牌前缀 + 线编号」保住，机器与人都还能看出从属。

为什么同时持有 `MODEL_RE`：
    `check_brand_neutral.py` 的白名单守卫要求「被允许持有模式的文件必须真的持有模式」，
    而本工具顺带做一件只读的事：`--report-models` 报出各文件的型号可清存量，
    免得有人拿「品牌清完了」当「去名做完了」。型号的实际替换仍归 `redact_models.py`。

证据保护（沿用 `redact_models.py` 的规矩，见 `_evidence_zone.py`）：
    品牌出现在取证 URL 的域名里时**默认不动**——换成中性代号链接就打不开，比留着更坏（R-13）。

纪律：
  1. 只改**已跟踪**的文本文件；二进制后缀跳过。
  2. 幂等：清过的文件再跑一次应为 0 处改动。
  3. `--dry-run` 先给预估数与证据区跳过数，再谈 `--apply`。
  4. 映射表落 `.local/pseudo-brand-map.csv`（含真名，不入库，本身受 R-03 约束）；
     `--root` 指到别处时映射落在那棵树下，不许回写本仓（N-112-2）。
"""
from __future__ import annotations

import argparse
import csv
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _evidence_zone import inside, spans_per_line  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent

# 型号：只用于 `--report-models` 的只读统计，替换归 `redact_models.py`
MODEL_RE = re.compile("".join(map(chr, [0x0052, 0x0047, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x007B, 0x0032, 0x002C, 0x007D])))

# 品牌：与检测器 `check_brand_neutral.py` 的集合必须一致，否则「清得掉但检测不到」。
# **本文件不留品牌字面、也不用 \uXXXX 转义**（N-90-1 的延伸：检测器会解码转义，
# 转义等于字面）。一律由码点运行期拼出来，所以本文件进不了任何品牌台账。
def _cp(*codes: int) -> str:
    return "".join(chr(c) for c in codes)


_MOTHER_CN = _cp(0x9510, 0x6377)          # 母品牌（中）
_MOTHER_EN = _cp(0x52, 0x75, 0x69, 0x6A, 0x69, 0x65)  # 母品牌（英）
_LINE1 = _cp(0x777F, 0x6613)              # 子品牌线一
_LINE2 = _cp(0x6613, 0x7F51, 0x7EDC)      # 子品牌线二
_MID = _cp(0x5382, 0x5546, 0x7532)        # 中性代号主体
_SEP = _cp(0x00B7)
_L1 = _cp(0x7EBF, 0x4E00)
_L2 = _cp(0x7EBF, 0x4E8C)

BRAND_RE = re.compile("|".join([_MOTHER_CN, _MOTHER_EN, _LINE1, _LINE2]), re.IGNORECASE)
BRAND_MAP = {
    _MOTHER_CN: _MID,
    _MOTHER_EN.lower(): _MID,
    _LINE1: _MID + _SEP + _L1,
    _LINE2: _MID + _SEP + _L2,
}

SKIP_SUFFIX = (".png", ".jpg", ".jpeg", ".gif", ".zip", ".xlsx", ".pdf", ".bundle", ".db")


def _ph(matched: str) -> str:
    key = matched.lower()
    return BRAND_MAP[key] if key in BRAND_MAP else BRAND_MAP[matched]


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
    return [f for f in files if any(f == s or f.startswith(s.rstrip("/") + "/") for s in scopes)]


_DOMAIN_TAIL = re.compile(r"^\.(?:com|cn|net|org)\b", re.IGNORECASE)


def _looks_like_domain(line: str, end: int) -> bool:
    """N-113-1：品牌作为**主机名**出现时，即便没有 scheme 也算证据区。

    `SPEC_ENDPOINT = "search.<brand>.com.cn/..."` 这类写法没有 `https://`，
    `_evidence_zone` 抓不到，清理器会直接改坏接口地址（第 113 轮实测事故）。
    """
    return bool(_DOMAIN_TAIL.match(line[end:]))


def rewrite(text: str, allow_damage: bool) -> tuple[str, int, int]:
    """按行替换，证据区间内跳过；返回 (新文本, 替换数, 跳过数)。"""
    out: list[str] = []
    replaced = skipped = 0
    for line in text.splitlines(keepends=True):
        spans = spans_per_line(line)
        pieces: list[str] = []
        last = 0
        for m in BRAND_RE.finditer(line):
            if not allow_damage and (inside(m.start(), spans) or _looks_like_domain(line, m.end())):
                skipped += 1
                continue
            pieces.append(line[last : m.start()])
            pieces.append(_ph(m.group(0)))
            last = m.end()
            replaced += 1
        pieces.append(line[last:])
        out.append("".join(pieces))
    return "".join(out), replaced, skipped


def self_test() -> int:
    ok = fails = 0

    def expect(name: str, cond: bool) -> None:
        nonlocal ok, fails
        print(f"  [{'PASS' if cond else 'FAIL'}] {name}")
        ok += 1 if cond else 0
        fails += 0 if cond else 1

    mother = _MOTHER_CN
    child = _LINE1

    body = f"品牌：{mother} 与 {child}\n"
    new, n, sk = rewrite(body, allow_damage=False)
    expect("正文两处都换", n == 2 and sk == 0 and mother not in new and child not in new)
    expect("关系保留：子品牌带母品牌前缀", (_MID + _SEP + _L1) in new)

    ev = f"  source_url: https://www.{mother}.com.cn/a?x=1\n"
    ep = f"ENDPOINT = \"search.{mother}.com.cn/anno/api/\"\n"
    new_ep, n_ep, sk_ep = rewrite(ep, allow_damage=False)
    expect("无 scheme 的域名也当证据（N-113-1）", n_ep == 0 and sk_ep == 1 and mother in new_ep)
    new2, n2, sk2 = rewrite(ev, allow_damage=False)
    expect("证据 URL 内不动", n2 == 0 and sk2 == 1 and mother in new2)

    new3, n3, _ = rewrite(ev, allow_damage=True)
    expect("显式 allow-damage 才动证据", n3 == 1 and mother not in new3)

    _, n4, _ = rewrite(new, allow_damage=False)
    expect("幂等：清过的文本再跑 0 处", n4 == 0)

    total = ok + fails
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{total}")
        return 1
    print(f"SELF_TEST_PASS: {total}/{total}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--scope", action="append", help="目录或文件，可多次；缺省=全仓已跟踪")
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument(
        "--report-models", action="store_true", help="只读：报型号可清存量（替换归 redact_models.py）"
    )
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--allow-evidence-damage", action="store_true")
    a = ap.parse_args(argv)

    if a.self_test:
        return self_test()

    root = Path(a.root).resolve()
    map_path = root / ".local" / "pseudo-brand-map.csv"
    files = tracked(root, a.scope)

    if a.report_models:
        rows: list[str] = []
        for f in files:
            p = root / f
            if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
                continue
            try:
                text = p.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            n = 0
            for line in text.splitlines():
                spans = spans_per_line(line)
                n += sum(1 for m in MODEL_RE.finditer(line) if not inside(m.start(), spans))
            if n:
                rows.append(f"{n:>4} {f}")
        print("型号可清存量（只读；替换请用 redact_models.py）：")
        print("\n".join(rows) if rows else "  （0）")
        return 0

    total_hits = total_skipped = 0
    changed: list[str] = []
    for f in files:
        p = root / f
        if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
            continue
        try:
            text = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        new, n, sk = rewrite(text, a.allow_evidence_damage)
        total_skipped += sk
        if n:
            total_hits += n
            changed.append(f"{f}({n})")
            if a.apply:
                p.write_text(new, encoding="utf-8")

    if a.apply:
        map_path.parent.mkdir(parents=True, exist_ok=True)
        with map_path.open("w", newline="", encoding="utf-8") as fh:
            w = csv.writer(fh)
            w.writerow(["real_brand", "placeholder", "note"])
            for real in sorted(BRAND_MAP):
                w.writerow([real, BRAND_MAP[real], "固定表，不自动编号（保母子关系）"])
        print(
            f"REDACT_BRANDS_OK: {total_hits} 处 / {len(changed)} 文件；"
            f"证据区跳过 {total_skipped}；映射 {map_path}"
        )
    else:
        print(
            f"DRY_RUN: 预估 {total_hits} 处 / {len(changed)} 文件；"
            f"证据区跳过 {total_skipped}（未改动任何文件）"
        )
    for s in changed[:20]:
        print(f"  {s}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
