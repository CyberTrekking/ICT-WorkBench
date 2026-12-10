#!/usr/bin/env python3
"""`check_moq_in_binary.py` 的回归用例（round 236：覆盖面要变成判据，不靠人记）。

每个用例造一个影子产物目录（`MOQ_BIN_DIRS` 指过去），跑断言看退出码；用完当场删。
"""
from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECK = ROOT / "scripts" / "check_moq_in_binary.py"
MOQ = "最小提货量 4 台起订"


def case(name: str, files: dict[str, bytes], want: int, side: str | None = None) -> str:
    tmp = Path(tempfile.mkdtemp(prefix="moq-bin-"))
    try:
        for rel, body in files.items():
            p = tmp / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(body)
            p.chmod(0o755)
        env = dict(os.environ, MOQ_BIN_DIRS=str(tmp))
        if side:
            env["MOQ_BIN_SIDE"] = side
        r = subprocess.run([sys.executable, str(CHECK), "--self-test"], capture_output=True, text=True, env=env)
        if r.returncode != want:
            last = (r.stdout + r.stderr).strip().splitlines()[-1][:140]
            return f"{name}: FAIL｜退出码 {r.returncode}，期望 {want}｜{last}"
        return f"{name}: OK"
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main() -> int:
    out = [
        case("客户产物干净", {"plan_network": b"\x7fELF clean"}, 0),
        case("未登记的新产物", {"plan_network": b"clean", "ui_plan": b"clean"}, 1),
        case("客户产物里带那句", {"plan_network": MOQ.encode()}, 1),
        case("登记成 dealer 的不查", {"import_spec_dump": MOQ.encode()}, 0),
        case("bundle 里的未登记产物", {"plan_network": b"clean",
                                    "bundle/macos/Demo.app/Contents/MacOS/Demo": b"clean"}, 1),
        case("dealer 错登记（含出方案专有串）", {"import_cases": "不可交付".encode()}, 1),
        case("bundle 资源 .strings 带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/zh-Hans.lproj/Localizable.strings":
                '"moq_note" = "最小提货量 4 台起订";'.encode()}, 1),
        case("bundle 资源干净不误红", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/zh-Hans.lproj/Localizable.strings":
                '"moq_note" = "最少 1 台";'.encode()}, 0),
        # round 241 A1/A1b/A4：同一句话换编码 / 换后缀 / 换位置，判据不能跟着换
        case("bundle 里 binary plist（UTF-16）带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/Info.plist":
                MOQ.encode("utf-16-le")}, 1),
        case("bundle 里 UTF-16 存盘的 .strings 带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/zh-Hans.lproj/Localizable.strings":
                MOQ.encode("utf-16-be")}, 1),
        case("bundle 里 .nib（后缀不在白名单）带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/Base.lproj/Main.storyboardc/abc.nib":
                MOQ.encode("utf-16-le")}, 1),
        # round 241 A2/A3：不在 .app 内的同级产物——没登记就 FAIL，不让它两层都不管
        case("外置资源未登记", {"plan_network": b"clean", "resources/zh.json": b"clean"}, 1),
        case("sidecar 未登记（带 +x 也会被拦）", {"plan_network": b"clean", "sidecar.js": b"clean"}, 1),
        case("外置资源登记后按字节扫（带那句）", {"plan_network": b"clean",
            "resources/zh.json": MOQ.encode("utf-16-le")}, 1, side="resources:customer"),
        case("外置资源登记后干净不误红", {"plan_network": b"clean",
            "resources/zh.json": "最少 1 台".encode()}, 0, side="resources:customer"),
    ]
    bad = [o for o in out if not o.endswith("OK")]
    for line in out:
        print(line)
    print(f"\n{len(out) - len(bad)}/{len(out)} 通过")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
