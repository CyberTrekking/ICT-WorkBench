#!/usr/bin/env python3
"""批量拉取官网参数表整表快照 → .local/spec-dump/<model>.json

【为什么存在】
  判据 SUSPECT_FIXED_OPTICAL_UPLINK（SC 类光口 > 0 且 SFP 类光口 = 0）需要在
  **全部 537 个型号**上测召回与误报。此前 .local/spec-dump 只有 64 份，且是零散
  下载的（先知道 MODEL-0652/MODEL-0658 才去下它们，存在选择偏差）。本脚本补齐剩余型号，
  使「零误报」从「已见样本」升级为「全量测量」。

【幂等】已存在的 dump 直接跳过，可反复跑、可中断续跑。
【只读】只 GET 官网参数接口，不写业务库、不改 evidence.jsonl。
【失败】不写 dump（保持「有文件 = 有参数」的语义），失败型号记入
        .local/spec-dump-misses.csv，供后续人工判断是「型号不存在」还是「网络问题」。

用法：
  python3 scripts/bulk_dump_spec.py                 # 补全缺口
  python3 scripts/bulk_dump_spec.py --limit 20      # 只跑 20 个（试水）
  python3 scripts/bulk_dump_spec.py --delay 1.2     # 放慢
"""

from __future__ import annotations

import argparse
import csv
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import spec_probe as sp  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
LOCAL = ROOT / ".local"


UNSAFE = str.maketrans({"/": "_", "\\": "_", ":": "_", "*": "_",
                        "?": "_", '"': "_", "<": "_", ">": "_", "|": "_",
                        "\n": "_", "\r": "_"})


def file_name(model: str) -> str:
    """型号名里有 `/`（如 MODEL-0485/1SFP-P）会让文件名变成路径，必须替换。

    只在落盘时替换，不改变发给官网的 probe_model；分析侧靠 json 内的
    productModel 还原真名，不依赖文件名。
    """
    return model.translate(UNSAFE).strip()


def probe_name(model: str) -> str:
    """报价单型号无前缀，官网接口要 MODEL-。已有前缀的不重复加。"""
    m = model.strip()
    return m if m.upper().startswith("MODEL-") else f"MODEL-{m}"


def load_models(roles_csv: Path, evidence: Path) -> list[tuple[str, str]]:
    """返回 [(model, role)]；角色取自 roles csv，缺角色记空。"""
    out: list[tuple[str, str]] = []
    seen: set[str] = set()
    if roles_csv.is_file():
        with roles_csv.open(encoding="utf-8", newline="") as fh:
            for row in csv.DictReader(fh):
                m = (row.get("产品型号") or "").strip()
                if m and m not in seen:
                    seen.add(m)
                    out.append((m, (row.get("建议角色") or "").strip()))
    # 兜底：evidence 里出现的型号也算（防止 roles csv 漏行）
    if evidence.is_file():
        import json

        for line in evidence.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            m = (json.loads(line).get("model") or "").strip()
            if m and m not in seen:
                seen.add(m)
                out.append((m, ""))
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description="批量补齐 spec-dump")
    ap.add_argument("--roles", default=str(LOCAL / "roles-266.csv"))
    ap.add_argument("--evidence", default=str(LOCAL / "evidence.jsonl"))
    ap.add_argument("--dump", default=str(LOCAL / "spec-dump"))
    ap.add_argument("--misses", default=str(LOCAL / "spec-dump-misses.csv"))
    ap.add_argument("--base-url", default=None)
    ap.add_argument("--timeout", type=int, default=20)
    ap.add_argument("--delay", type=float, default=0.7, help="每次请求间隔秒（含版本接口）")
    ap.add_argument("--retry", type=int, default=2, help="网络类失败重试次数")
    ap.add_argument("--limit", type=int, default=0, help="最多处理多少个（0=全部）")
    ap.add_argument("--model", default="", help="只抓指定型号（无视 roles 名单，忽略已有 dump）")
    ap.add_argument("--finished-only", action="store_true", help="只补 finished 角色型号")
    args = ap.parse_args()

    base = sp.resolve_base_url(args.base_url)
    dump = Path(args.dump)
    dump.mkdir(parents=True, exist_ok=True)
    misses = Path(args.misses)

    models = load_models(Path(args.roles), Path(args.evidence))
    if args.model:
        if args.finished_only:
            models = [(m, r) for m, r in models if r.startswith("finished")]
        todo = [(args.model, "finished")] if args.finished_only else [(args.model, "")]
    else:
        todo = [(m, r) for m, r in models if not (dump / f"{file_name(m)}.json").is_file()]
        if args.finished_only:
            todo = [(m, r) for m, r in todo if r.startswith("finished")]
    # finished 优先：整机才可能有光口，license / bundle / 配件注定 NO_DATA，
    # 排在后面跑，万一中途被打断也已拿到判据最需要的那部分。
    todo.sort(key=lambda x: (0 if x[1].startswith("finished") else 1, x[0]))
    if args.limit:
        todo = todo[: args.limit]

    print(f"总计 {len(models)} 型号；已有 dump {len(models) - len([1 for m, _ in models if not (dump / f'{file_name(m)}.json').is_file()])}；"
          f"本轮待补 {len(todo)}", flush=True)
    if not todo:
        return 0

    ok = 0
    failed: list[dict[str, str]] = []
    t0 = time.time()
    for idx, (model, role) in enumerate(todo, 1):
        pm = probe_name(model)
        last_err = ""
        for attempt in range(args.retry + 1):
            try:
                software, _, _, _ = sp.resolve_software(base, pm, args.timeout, args.delay)
                payload, _, _, _ = sp.fetch_table(base, pm, software, args.timeout, args.delay)
                fn = file_name(model)
                tmp = dump / f".{fn}.json.tmp"
                tmp.write_text(
                    __import__("json").dumps(payload, ensure_ascii=False, indent=2),
                    encoding="utf-8",
                )
                os.replace(tmp, dump / f"{fn}.json")
                ok += 1
                last_err = ""
                break
            except sp.ProbeError as exc:
                last_err = f"{exc.status}:{exc.message}"
                if exc.status in ("MODEL_NOT_FOUND", "NO_DATA"):
                    break  # 确定性失败，重试无意义
                if attempt < args.retry:
                    time.sleep(2.0 * (attempt + 1))
        if last_err:
            failed.append({"model": model, "probe_model": pm, "role": role, "error": last_err})
        if idx % 25 == 0 or idx == len(todo):
            el = time.time() - t0
            print(f"  [{idx}/{len(todo)}] ok={ok} fail={len(failed)} "
                  f"已用 {el:.0f}s 预计剩余 {el / idx * (len(todo) - idx):.0f}s", flush=True)

    if failed:
        new = not misses.is_file()
        with misses.open("a", encoding="utf-8", newline="") as fh:
            w = csv.DictWriter(fh, fieldnames=["model", "probe_model", "role", "error"])
            if new:
                w.writeheader()
            w.writerows(failed)

    print(f"\n完成：成功 {ok}，失败 {len(failed)}（明细 {misses}）", flush=True)
    if args.model and failed:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
