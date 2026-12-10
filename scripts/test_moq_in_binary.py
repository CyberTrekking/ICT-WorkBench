#!/usr/bin/env python3
"""`check_moq_in_binary.py` 的回归用例（round 236：覆盖面要变成判据，不靠人记）。

每个用例造一个影子产物目录（`MOQ_BIN_DIRS` 指过去），跑断言看退出码；用完当场删。
"""
from __future__ import annotations

import gzip
import io
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECK = ROOT / "scripts" / "check_moq_in_binary.py"
MOQ = "最小提货量 4 台起订"
# 真压缩：够长才会走 deflate 块（短文本 gzip 走 stored、字节原样保留，测不出「压缩后看不见」）
RAW_BODY = ("A" * 2000 + MOQ).encode()
GZ_BODY = gzip.compress(RAW_BODY, 9)
Z6_BODY = zlib.compress(RAW_BODY)          # 默认档 6 → 78 9c
Z9_BODY = zlib.compress(RAW_BODY, 9)       # level 9 → 78 da
_buf = io.BytesIO()
with zipfile.ZipFile(_buf, "w", zipfile.ZIP_DEFLATED) as _zf:
    _zf.writestr("a.txt", RAW_BODY)
ZIP_BODY = _buf.getvalue()
_clean = io.BytesIO()
with zipfile.ZipFile(_clean, "w") as _cz:
    _cz.writestr("b.txt", b"clean")
CLEAN_ZIP = _clean.getvalue()
# 解压上限：64 MB 之外不查（⑤ 已声明）。造两包，句子分别放在前 1 MB 与 70 MB 处。
_L1 = ("A" * (1 << 20) + MOQ + "A" * (70 << 20)).encode()
LARGE_HEAD = zlib.compress(_L1, 9)
del _L1
_L2 = ("A" * (70 << 20) + MOQ).encode()
LARGE_TAIL = zlib.compress(_L2, 9)
del _L2
for _n, _b in (("large-head", LARGE_HEAD), ("large-tail", LARGE_TAIL)):
    assert MOQ.encode() not in _b, f"用例前提不成立：{_n} 压缩后仍含明文"
for _n, _b in (("gzip", GZ_BODY), ("zlib6", Z6_BODY), ("zlib9", Z9_BODY), ("zip", ZIP_BODY)):
    assert MOQ.encode() not in _b, f"用例前提不成立：{_n} 压缩后仍含明文"


def case(name: str, files: dict[str, bytes], want: int, side: str | None = None,
         no_exec: tuple[str, ...] = ()) -> str:
    tmp = Path(tempfile.mkdtemp(prefix="moq-bin-"))
    try:
        for rel, body in files.items():
            p = tmp / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(body)
            # `.dmg` / 资源这类不会真的可执行，用例也别给 +x，否则会被当成可执行产物去要求登记
            if rel not in no_exec:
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
        # round 242 E2：bundle 是出包目录，不是中间物——`.app` 以外的条目必须登记
        case("bundle/dmg 未登记", {"plan_network": b"clean", "bundle/dmg/App.dmg": b"clean"}, 1,
             no_exec=("bundle/dmg/App.dmg",)),
        case("bundle 下非 .app 文件未登记", {"plan_network": b"clean",
            "bundle/macos/ReadMe.txt": MOQ.encode()}, 1),
        case("dmg 登记后按字节扫（真压缩）", {"plan_network": b"clean",
            "bundle/dmg/App.dmg": GZ_BODY}, 1, side="bundle/dmg", no_exec=("bundle/dmg/App.dmg",)),
        case("dmg 登记后干净不误红", {"plan_network": b"clean",
            "bundle/dmg/App.dmg": b"clean"}, 0, side="bundle/dmg", no_exec=("bundle/dmg/App.dmg",)),
        # round 242 E3：包内资源被压缩后，明文不在字节里
        case("包内 gzip 资源带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/big.txt.gz": GZ_BODY}, 1),
        case("包内 gzip 资源干净不误红", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/small.txt.gz": gzip.compress(b"clean", 9)}, 0),
        # round 243：zlib 只看 `78 01` 等于只认最冷门的 level 1，默认档 6 / level 9 全漏
        case("包内 zlib 默认档（78 9c）带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/z6.bin": Z6_BODY}, 1),
        case("包内 zlib level 9（78 da）带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/z9.bin": Z9_BODY}, 1),
        case("包内 zip（DEFLATE）带那句", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/a.zip": ZIP_BODY}, 1),
        case("包内干净 zip 不误红", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/ok.zip": CLEAN_ZIP}, 0),
        case("假 zlib 头不误红", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/fake.bin": b"\x78\x01" + b"clean"}, 0),
        # round 244 P3：解压上限 64 MB——上限内照数，上限外不查（与 ⑤ 声明一致，别让文档说一层、行为查到底）
        case("超过 64MB 的大包、句子在 1MB 处 → 仍抓到", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/h.bin": LARGE_HEAD}, 1),
        case("超过 64MB 的大包、句子在 70MB 处 → 不查（已在 ⑤ 声明）", {"plan_network": b"clean",
            "bundle/macos/Demo.app/Contents/Resources/t.bin": LARGE_TAIL}, 0),
    ]
    bad = [o for o in out if not o.endswith("OK")]
    for line in out:
        print(line)
    print(f"\n{len(out) - len(bad)}/{len(out)} 通过")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
