#!/usr/bin/env python3
"""P-01 绑定一致性门禁（A 版已删除，仅 B 版 Tauri 单壳）：
- B 版 Tauri 绑定加载 core 版本 / 模型哈希（对照 fixtures/m5-cross-binding.json）；
- Tauri Rust 对固定输入调用 cross_binding_probe，输出与基线逐字段一致（含 Top1 方案指纹）；
- 静态检查 B 版测试与 FFI 探针存在。

用法：
  python3 scripts/check_m5_cross_binding.py --static
  python3 scripts/check_m5_cross_binding.py --full
  python3 scripts/check_m5_cross_binding.py --self-test
"""
from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = ROOT / "fixtures/m5-cross-binding.json"
MARK = "CROSS_BINDING "


def extract_probe(output: str) -> dict | None:
    found = None
    for line in output.splitlines():
        idx = line.find(MARK)
        if idx >= 0:
            try:
                found = json.loads(line[idx + len(MARK):].strip())
            except json.JSONDecodeError:
                return None
    return found


def compare(tauri_obj: dict | None, fixture: dict) -> list[str]:
    errs: list[str] = []
    if not tauri_obj:
        errs.append("B 版 Tauri 未输出 CROSS_BINDING 探针 JSON")
        return errs
    for k in ("core_version", "model_version", "model_sha256", "status", "tiers", "plan_sha256"):
        if tauri_obj.get(k) != fixture.get(k):
            errs.append(f"B 版 {k}={tauri_obj.get(k)!r} 与基线 {fixture.get(k)!r} 不一致")
    text = json.dumps(tauri_obj, ensure_ascii=False)
    if "MODEL-" in text or "元" in text:
        errs.append("探针输出含业务型号 / 价格明文")
    return errs


def static_check() -> list[str]:
    errs: list[str] = []
    if not FIXTURE.exists():
        return [f"缺少基线 {FIXTURE.relative_to(ROOT)}"]
    ffi = (ROOT / "core/ffi/src/lib.rs").read_text(encoding="utf-8")
    if "pub fn cross_binding_probe" not in ffi or "pub fn cross_binding_probe(text: String) -> String" not in ffi:
        errs.append("core/ffi 缺少 cross_binding_probe 导出")
    tauri = (ROOT / "ui-tauri/src-tauri/src/lib.rs").read_text(encoding="utf-8")
    if "fn cross_binding_probe" not in tauri or "CROSS_BINDING" not in tauri:
        errs.append("B 版 Tauri 缺少 cross_binding_probe 命令 / 测试")
    return errs


def run(cmd: list[str], cwd: Path) -> tuple[int, str]:
    env = os.environ.copy()
    env["PATH"] = env.get("PATH", "") + ":" + os.path.expanduser("~/.cargo/bin")
    p = subprocess.run(cmd, cwd=str(cwd), env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    return p.returncode, p.stdout


def full_check() -> list[str]:
    errs = static_check()
    if errs:
        return errs
    fixture = json.loads(FIXTURE.read_text(encoding="utf-8"))
    rc, out = run(["cargo", "test", "--offline", "-q", "--manifest-path", "ui-tauri/src-tauri/Cargo.toml",
                   "cross_binding_probe", "--", "--nocapture"], ROOT)
    if rc != 0:
        errs.append("B 版 Tauri 跨绑定测试失败：\n" + out[-1500:])
    tauri_obj = extract_probe(out)
    errs += compare(tauri_obj, fixture)
    if not errs:
        print(f"B 版绑定与基线一致：core_version={fixture['core_version']} model={fixture['model_version']} "
              f"plan_sha256={fixture['plan_sha256'][:12]}…")
    return errs


def self_test() -> int:
    fixture = {"core_version": "0.0.0", "model_version": "m", "model_sha256": "abc",
               "status": "parsed", "tiers": 3, "plan_sha256": "ff"}
    good = dict(fixture)
    cases = [
        ("正例一致", compare(good, fixture), 0),
        ("反例字段不一致", compare({**good, "plan_sha256": "00"}, fixture), 1),
        ("反例缺输出", compare(None, fixture), 1),
        ("反例明文外泄", compare({**good, "extra": "MODEL-0271"}, fixture), 1),
    ]
    ok = True
    for name, errs, want in cases:
        if bool(errs) != bool(want):
            ok = False
            print(f"SELFTEST FAIL {name}: {errs}")
        else:
            print(f"SELFTEST PASS {name}" + (f" -> {errs[0]}" if errs else ""))
    sample = "noise\nCROSS_BINDING {\"a\":1}\n"
    if extract_probe(sample) != {"a": 1}:
        ok = False
        print("SELFTEST FAIL 解析 CROSS_BINDING 行")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--static", action="store_true")
    ap.add_argument("--full", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    errs = full_check() if args.full else static_check()
    if errs:
        for e in errs:
            print("FAIL " + e)
        print(f"RESULT FAIL {len(errs)}")
        return 1
    print("RESULT PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
