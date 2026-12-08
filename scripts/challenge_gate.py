#!/usr/bin/env python3
"""反爬（challenge）识别覆盖率门禁（T12 第 132 轮 N-131-3 / 第 138 轮 X1 / 第 139 轮 Y1）。

**判定顺序与代码一致（结构优先）**：能解析出参数行 ⇒ 正常页，永不判反爬；
只有「非 200 / 非 JSON / 解析失败」才看标记表。这条顺序本身是本次修错的根因。

两条门槛（N-131-3）：
  1. 已标注的被挡页，判为 Blocked{Challenge} 的比例 ≥ 90%
  2. 正常参数页被误判为 challenge 的比例 = 0

本脚本**总是打印实测数字**（命中 x/y、误判 a/b），退出码：
  0 = PASS 达标；2 = SKIP（正样本不足，无法给覆盖率结论）；1 = FAIL（达标线破了，或批量开关已开而未达标）
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

MARKERS = ["captcha", "验证码", "安全验证", "just a moment", "cf-challenge", "access denied", "访问被阻断", "安全威胁"]
MIN_POSITIVES = 5  # 少于这个数就算不出「≥90%」，只能 SKIP
DUMP_DIR = Path(".local/spec-dump")
ANNOTATED_DIR = DUMP_DIR / "blocked"
FIXTURE_BLOCKED = Path("tests/fixtures/step1/malformed.html")


def looks_like_challenge(body: str) -> bool:
    low = body.lower()
    return any(m.lower() in low for m in MARKERS)


def parses_into_params(body: str) -> bool:
    try:
        v = json.loads(body)
    except Exception:
        return False
    data = v.get("data") if isinstance(v, dict) else None
    items = data.get("specItems") if isinstance(data, dict) else None
    if not isinstance(items, list):
        return False
    return any(str(i.get("val", "")).strip() for i in items if isinstance(i, dict))


def judged_challenge(status: int, body: str) -> bool:
    """复刻 fetch_once 的判定顺序：结构能解析 → 正常；解析失败/非 200 → 才看标记。"""
    if parses_into_params(body) and status == 200:
        return False
    return looks_like_challenge(body)


def collect_negatives() -> list[Path]:
    out = []
    if DUMP_DIR.exists():
        for p in sorted(DUMP_DIR.rglob("*")):
            if p.is_file() and p.suffix == ".json":
                out.append(p)
    return out


def collect_positives() -> list[Path]:
    """正样本 = `blocked/manifest.tsv` 里登记过的文件 + 入仓夹具。

    第 140 轮 R4：不认目录里「随便扔进去的文件」，必须有 manifest（文件名 / 来源 /
    抓取时间 / 人工确认人）；否则误把正常页丢进去会让命中率虚高，等于自证。
    """
    out = []
    manifest = ANNOTATED_DIR / "manifest.tsv"
    if manifest.exists():
        for line in manifest.read_text(encoding="utf-8").splitlines():
            if not line.strip() or line.startswith("#"):
                continue
            name = line.split("\t")[0].strip()
            f = ANNOTATED_DIR / name
            if not f.exists():
                print(f"  CHALLENGE-GATE 警告 manifest 登记了不存在的文件：{name}")
                continue
            out.append(f)
    if FIXTURE_BLOCKED.exists():
        out.append(FIXTURE_BLOCKED)
    return out


def batch_enabled() -> bool:
    import os

    if os.environ.get("ICTWB_BATCH_FETCH") == "1":
        return True
    cfg = Path("config/fetch.yaml")
    if not cfg.exists():
        return False
    m = re.search(r"^batch:\s*$(.*?)(?=^\S|\Z)", cfg.read_text(encoding="utf-8"), re.M | re.S)
    if not m:
        return False
    return re.search(r"enabled:\s*true", m.group(1)) is not None


def main() -> int:
    pos = collect_positives()
    hit = 0
    for p in pos:
        body = p.read_text(encoding="utf-8", errors="replace")
        status = 405 if p.suffix in {".html", ".htm"} else 200
        if judged_challenge(status, body):
            hit += 1

    neg = 0
    miss = 0
    excluded: list[str] = []
    for p in collect_negatives():
        body = p.read_text(encoding="utf-8", errors="replace")
        if not parses_into_params(body):
            # 能解析出参数行的才算「正常页」；step1 的型号列表应答不是页面，必须显式计数，
            # 否则下一个人看到 338≠340 会怀疑口径（第 140 轮 R2）。
            excluded.append(p.name)
            continue
        neg += 1
        if judged_challenge(200, body):
            miss += 1

    rate = (hit / len(pos)) if pos else 0.0
    print(
        f"CHALLENGE-GATE 命中 {hit}/{len(pos)}（{rate:.0%}，门槛 ≥90%）"
        f"、误判 {miss}/{neg}（门槛 =0）"
    )
    if excluded:
        print(f"  排除 {len(excluded)} 份非页面应答（step1 型号列表等）：{', '.join(sorted(excluded))}")

    ok = rate >= 0.9 and miss == 0
    enough = len(pos) >= MIN_POSITIVES
    # 第 140 轮 Z1：PASS 的谓词必须包含「样本充分」，否则开关一开仍是 SKIP。
    if batch_enabled() and not (ok and enough):
        print(
            f"CHALLENGE-GATE FAIL 批量开关已打开但覆盖率证明不足（正样本 {len(pos)} 份，需 ≥{MIN_POSITIVES}）"
        )
        return 1
    if not ok:
        print("CHALLENGE-GATE FAIL 覆盖率未达标（批量开关未开，先修规则）")
        return 1
    if not enough:
        print(
            f"CHALLENGE-GATE SKIP 正样本 {len(pos)} 份 < {MIN_POSITIVES}，不足以证明覆盖率；"
            "批量开关打开前必须补到 5 份以上并转 PASS"
        )
        return 2
    print("CHALLENGE-GATE PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
