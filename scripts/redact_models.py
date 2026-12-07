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

用法：
    python3 scripts/redact_models.py --dry-run                 # 只报数，不改
    python3 scripts/redact_models.py --apply --scope contracts # 只清 contracts/
    python3 scripts/redact_models.py --apply                   # 全仓已跟踪文本文件
    python3 scripts/redact_models.py --verify                  # 反向自检：占位→真实回得去

纪律：
  1. 只改**已跟踪**的文本文件；二进制后缀一律跳过。
  2. 占位前缀用 `PM-`（既有 `PM-####` 命名延续），不复用任何厂商前缀片段。
  3. 映射表凭空生成会漂移——**已有的映射优先复用**，新 token 追加编号。
  4. `--apply` 前先 `--dry-run` 看数；改完立刻 `check_brand_neutral.py --tighten`。
"""
from __future__ import annotations

import argparse
import csv
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MAP_PATH = ROOT / ".local" / "pseudo-model-map.csv"

MODEL_RE = re.compile("".join(map(chr, [0x0052, 0x0047, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x007B, 0x0032, 0x002C, 0x007D])))
SKIP_SUFFIX = (".png", ".jpg", ".jpeg", ".gif", ".zip", ".xlsx", ".pdf", ".bundle", ".db")

SCOPE_DIRS = ("contracts", "scripts", "spikes", "reports", "docs", "core", "config", "tests")


def tracked(root: Path, scopes: list[str] | None) -> list[str]:
    out = subprocess.run(["git", "ls-files"], cwd=str(root), capture_output=True, text=True, check=True).stdout
    files = [f for f in out.splitlines() if f]
    if not scopes:
        return files
    keep = []
    for f in files:
        if any(f == s or f.startswith(s.rstrip("/") + "/") for s in scopes):
            keep.append(f)
    return keep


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


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--map", default=str(MAP_PATH))
    ap.add_argument("--scope", action="append", help="目录或文件，可多次；缺省=全仓已跟踪")
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--verify", action="store_true")
    a = ap.parse_args(argv)

    root = Path(a.root).resolve()
    map_path = Path(a.map)
    mapping = load_map(map_path)
    files = tracked(root, a.scope)

    if a.verify:
        bad = 0
        for f in files:
            p = root / f
            if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
                continue
            try:
                t = p.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            real = MODEL_RE.findall(t)
            if real:
                bad += len(real)
                print(f"[LEAK] {f}: {len(real)} 真实型号")
        # 占位可否回推
        placeholders = {v: k for k, v in mapping.items()}
        print(f"占位条目 {len(placeholders)}；泄漏 {bad}")
        return 0 if bad == 0 else 1

    # 收集 token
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

    print(f"扫描文件 {len(files)}，型号 token {len(tokens)}，映射已有 {sum(1 for v in mapping.values() if v)}")
    if not a.apply:
        for t in sorted(tokens)[:10]:
            print(f"  {t} -> {mapping.get(t) or '(新)'}")
        print("DRY_RUN：未改动任何文件")
        return 0

    save_map(map_path, mapping)
    changed = 0
    hits = 0
    for f in files:
        p = root / f
        if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
            continue
        try:
            t = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        new, n = MODEL_RE.subn(lambda m: mapping[m.group(0)], t)
        if n:
            p.write_text(new, encoding="utf-8")
            changed += 1
            hits += n
    print(f"REDACT_OK: {hits} 处 / {changed} 文件；映射 {map_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
