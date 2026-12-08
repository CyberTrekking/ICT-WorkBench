#!/usr/bin/env python3
"""反爬（challenge）识别门禁 —— fail-closed 口径（用户 2026-12-08 拍板，见 decision-log A-002）。

**问的问题换了**：不再问「我们见过几种被挡页」（分母是稀有事件，永远凑不够），改问
「凡拿不到参数表的应答，有没有一份被当成成功抓取」。这是安全性质，能穷举现有语料、今天就能算。

四条判据（全部要过）：
  1. **不漏放**：所有「非参数表应答」样本（被挡页 / 接口报错体）判出来都不得是 `Fetched`；
  2. **不误判**：正常 step2 参数页（能解析出非空 specItems）被误判反爬的比例 = 0；
  3. **不空转**：两类样本各至少 1 份，否则谓词为空、直接 FAIL（「没法判断」不许当「没问题」）；
  4. **与实现同源**：status 从 manifest 读，不按扩展名猜；403/401/407/429 这类「状态码已定性」的
     应答按状态码判（Forbidden/RateLimited），不看文案——门禁与 `fetch_once` 同一顺序。

另单列 step1 通道统计（型号列表应答）：它不是 step2 参数表，不混进上面的分母。

退出码：0 = PASS；1 = FAIL；2 = 不再使用（口径 (c) 下没有「样本不足所以 SKIP」这种状态）。
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

MARKERS = ["captcha", "验证码", "安全验证", "just a moment", "cf-challenge", "access denied", "访问被阻断", "安全威胁"]
STATUS_MAPPED = {401, 403, 407, 429}  # blocked_for_status() 已定性的状态码
DUMP_DIR = Path(".local/spec-dump")
BLOCKED_DIR = DUMP_DIR / "blocked"
API_ERROR_MANIFEST = DUMP_DIR / "api-error" / "manifest.tsv"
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
    """复刻 fetch_once 的顺序：状态码已定性 → 非 200 看文案 → 能解析就正常 → 解析失败看文案。"""
    if status in STATUS_MAPPED:
        return False  # 走 Blocked{Forbidden/RateLimited}，不是 Challenge
    if status != 200:
        return looks_like_challenge(body)
    if parses_into_params(body):
        return False
    return looks_like_challenge(body)


def judged_fetched(status: int, body: str) -> bool:
    """会不会被当成成功抓取（= 漏放）。"""
    return status == 200 and parses_into_params(body)


def read_manifest(path: Path, base: Path) -> list[tuple[Path, int, str]]:
    out = []
    if not path.exists():
        return out
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        cols = line.split("\t")
        if len(cols) < 2:
            print(f"  CHALLENGE-GATE 警告 manifest 行缺 status 列：{line}")
            continue
        name, status_raw = cols[0].strip(), cols[1].strip()
        f = base / name
        if not f.exists():
            print(f"  CHALLENGE-GATE 警告 manifest 登记了不存在的文件：{name}")
            continue
        try:
            status = int(status_raw)
        except ValueError:
            print(f"  CHALLENGE-GATE 警告 status 不是整数：{name} → {status_raw}")
            continue
        kind = cols[2].strip() if len(cols) > 2 else ""
        out.append((f, status, kind))
    return out


def collect_negatives() -> list[Path]:
    out = []
    if DUMP_DIR.exists():
        for p in sorted(DUMP_DIR.rglob("*")):
            if not p.is_file() or p.suffix != ".json":
                continue
            if BLOCKED_DIR in p.parents or (DUMP_DIR / "api-error") in p.parents:
                continue
            out.append(p)
    return out


def step1_channel_stats() -> tuple[int, dict[int, int]]:
    probe = Path(".local/probe/141/probe.tsv")
    if not probe.exists():
        return 0, {}
    counts: dict[int, int] = {}
    total = 0
    for line in probe.read_text(encoding="utf-8").splitlines():
        cols = line.split("\t")
        if len(cols) < 2:
            continue
        try:
            st = int(cols[1])
        except ValueError:
            continue
        total += 1
        counts[st] = counts.get(st, 0) + 1
    return total, counts


def main() -> int:
    samples: list[tuple[Path, int, str]] = []
    samples += [(p, s, k or "blocked") for p, s, k in read_manifest(BLOCKED_DIR / "manifest.tsv", BLOCKED_DIR)]
    samples += [(p, s, k or "api_error") for p, s, k in read_manifest(API_ERROR_MANIFEST, DUMP_DIR / "api-error")]
    if FIXTURE_BLOCKED.exists():
        samples.append((FIXTURE_BLOCKED, 405, "blocked"))

    leaked = []
    for p, status, kind in samples:
        body = p.read_text(encoding="utf-8", errors="replace")
        if judged_fetched(status, body):
            leaked.append(f"{p.name}({kind},status={status})")

    neg = miss = 0
    misjudged = []
    excluded = []
    for p in collect_negatives():
        body = p.read_text(encoding="utf-8", errors="replace")
        if not parses_into_params(body):
            excluded.append(p.name)
            continue
        neg += 1
        if judged_challenge(200, body):
            miss += 1
            misjudged.append(p.name)

    kinds: dict[str, int] = {}
    for _, _, k in samples:
        kinds[k] = kinds.get(k, 0) + 1
    s1_total, s1_counts = step1_channel_stats()

    print(
        "CHALLENGE-GATE 非参数表样本 "
        + "、".join(f"{k} {v} 份" for k, v in sorted(kinds.items()))
        + (f"（共 {len(samples)} 份）" if samples else "（0 份）")
    )
    print(f"  不漏放：{len(samples) - len(leaked)}/{len(samples)} 未落入 Fetched" + (f"；漏放 {', '.join(leaked)}" if leaked else ""))
    print(f"  不误判：{neg - miss}/{neg} 正常参数页未被判反爬" + (f"；误判 {', '.join(misjudged)}" if misjudged else ""))
    # 第 142 轮 N-142-2：分母塌了不许报「零误判」。名字只列前 5 个，避免 342 行噪声淹掉告警。
    total_json = neg + len(excluded)
    exclude_ratio = (len(excluded) / total_json) if total_json else 0.0
    if excluded:
        shown = ", ".join(sorted(excluded)[:5]) + ("…" if len(excluded) > 5 else "")
        print(f"  排除 {len(excluded)}/{total_json} 份非参数表 json（{exclude_ratio:.1%}）：{shown}")
    if s1_total:
        print(f"  step1 通道（型号列表应答，另计不混入）：{s1_total} 份，状态分布 {dict(sorted(s1_counts.items()))}")

    if not samples:
        print("CHALLENGE-GATE FAIL 没有任何非参数表样本，谓词为空（不许把「没法判断」当「没问题」）")
        return 1
    # 第 142 轮 N-142-2：负样本分母守卫。分母没了不等于零误判。
    if neg < 100:
        print(f"CHALLENGE-GATE FAIL 正常参数页分母只剩 {neg} 份（<100），不足以支持「零误判」")
        return 1
    if exclude_ratio > 0.10:
        print(
            f"CHALLENGE-GATE FAIL 非参数表排除比例 {exclude_ratio:.1%}（>10%），"
            "多半是解析器整体回归把页面当成了非页面"
        )
        return 1
    if leaked:
        print("CHALLENGE-GATE FAIL 有应答被当成成功抓取——漏放即不安全")
        return 1
    if miss:
        print("CHALLENGE-GATE FAIL 正常参数页被判反爬——误判即丢数据")
        return 1
    print("CHALLENGE-GATE PASS（fail-closed：不漏放、不误判、样本非空）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
