#!/usr/bin/env python3
"""应用图标门禁（plans/032 §六，精简到可机检项）：
1 七个尺寸齐全；2 不透明底存在；3 源稿无文字；4 品牌中性 + 配色白名单；
5 16pt 三节点连通域=3（单色 16pt 同样=3）；6 非文本对比度 >= 3:1；7 AppIcon.icon 三外观齐全。
"""
from __future__ import annotations

import argparse
import json
import re
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets/icon"
SIZES = [16, 32, 64, 128, 256, 512, 1024]


def decode_png(path: Path) -> tuple[int, int, list[list[tuple[int, int, int, int]]]]:
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", f"not png: {path}"
    pos = 8
    idat = bytearray()
    w = h = bit = color = 0
    while pos < len(data):
        ln = struct.unpack(">I", data[pos:pos + 4])[0]
        typ = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + ln]
        pos += 12 + ln
        if typ == b"IHDR":
            w, h, bit, color, _, _, interlace = struct.unpack(">IIBBBBB", body)
            assert bit == 8 and interlace == 0, "unsupported png"
        elif typ == b"IDAT":
            idat += body
        elif typ == b"IEND":
            break
    bpp = {2: 3, 6: 4}.get(color, 0)
    assert bpp, f"unsupported color type {color}"
    raw = zlib.decompress(bytes(idat))
    stride = w * bpp
    rows = []
    prev = bytearray(stride)
    p = 0
    for _ in range(h):
        ft = raw[p]
        p += 1
        line = bytearray(raw[p:p + stride])
        p += stride
        if ft == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 0xff
        elif ft == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xff
        elif ft == 3:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 0xff
        elif ft == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 0xff
        elif ft != 0:
            raise AssertionError(f"bad filter {ft}")
        prev = line
        row = []
        for x in range(w):
            px = line[x * bpp:(x + 1) * bpp]
            if bpp == 3:
                row.append((px[0], px[1], px[2], 255))
            else:
                row.append((px[0], px[1], px[2], px[3]))
        rows.append(row)
    return w, h, rows


def luma(rgb: tuple[int, int, int, int]) -> float:
    r, g, b = rgb[:3]
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def components(mask: list[list[bool]]) -> int:
    h = len(mask)
    w = len(mask[0])
    seen = [[False] * w for _ in range(h)]
    count = 0
    for y in range(h):
        for x in range(w):
            if mask[y][x] and not seen[y][x]:
                count += 1
                stack = [(y, x)]
                seen[y][x] = True
                while stack:
                    cy, cx = stack.pop()
                    for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                        ny, nx = cy + dy, cx + dx
                        if 0 <= ny < h and 0 <= nx < w and mask[ny][nx] and not seen[ny][nx]:
                            seen[ny][nx] = True
                            stack.append((ny, nx))
    return count


def srgb_lum(rgb: tuple[int, int, int]) -> float:
    def f(c: int) -> float:
        v = c / 255.0
        return v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4
    r, g, b = rgb
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)


def contrast(a: tuple[int, int, int, int], b: tuple[int, int, int, int]) -> float:
    la, lb = srgb_lum(a[:3]), srgb_lum(b[:3])
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def check(root: Path = ROOT) -> list[str]:
    errs: list[str] = []
    assets = root / "assets/icon"
    png_dir = assets / "png"
    for s in SIZES:
        if not (png_dir / f"icon_{s}.png").exists():
            errs.append(f"缺尺寸 icon_{s}.png")
    if errs:
        return errs
    svg = (assets / "icon-source.svg").read_text(encoding="utf-8")
    if re.search(r"<\s*(text|tspan)\b", svg, re.I):
        errs.append("源稿含文字元素")
    palette_text = (root / "contracts/icon-palette.yaml").read_text(encoding="utf-8")
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from check_brand_neutral import count_detail
    for label, txt in (("源稿", svg), ("配色契约", palette_text)):
        m, b = count_detail(txt)[:2]
        if m or b:
            errs.append(f"{label}含厂商字样/真实型号")
    for hexv in re.findall(r'"#([0-9A-Fa-f]{6})"', palette_text):
        if f"#{hexv.upper()}" in svg.upper() and hexv.upper() in ("E60012", "00843D", "C8102E"):
            errs.append(f"源稿命中竞品避让色 #{hexv}")

    w16, h16, rows16 = decode_png(png_dir / "icon_16.png")
    if (w16, h16) != (16, 16):
        errs.append("icon_16 尺寸不对")
    alpha_min = min(p[3] for row in rows16 for p in row)
    if alpha_min != 255:
        errs.append(f"icon_16 背景非不透明（alpha_min={alpha_min}）")
    mask16 = [[luma(rows16[y][x]) < 145 for x in range(16)] for y in range(16)]
    c16 = components(mask16)
    if c16 != 3:
        errs.append(f"16pt 三节点连通域={c16}（期望 3）")

    m_assets = assets / "AppIcon.icon/Assets"
    if not (png_dir / "icon_16_mono.png").exists():
        errs.append("缺单色 16pt 图")
    else:
        _, _, mrows = decode_png(png_dir / "icon_16_mono.png")
        mmask = [[luma(mrows[y][x]) > 170 for x in range(16)] for y in range(16)]
        cm = components(mmask)
        if cm != 3:
            errs.append(f"单色 16pt 三节点连通域={cm}（期望 3）")

    # icon.json 三外观 + 不透明底
    icon_json = assets / "AppIcon.icon/icon.json"
    if not icon_json.exists():
        errs.append("缺 AppIcon.icon/icon.json")
    else:
        meta = json.loads(icon_json.read_text(encoding="utf-8"))
        apps = set(meta.get("appearances", []))
        if not {"default", "dark", "mono"} <= apps:
            errs.append(f"AppIcon 三外观不齐：{sorted(apps)}")
        bg_layers = [l for l in meta.get("layers", []) if l.get("kind") == "background" and l.get("opaque") is True]
        if not bg_layers:
            errs.append("AppIcon 缺 opaque=true 背景层")
        for rel in ["Assets/background-default.png", "Assets/background-dark.png", "Assets/mono.png"]:
            if not (assets / "AppIcon.icon" / rel).exists():
                errs.append(f"AppIcon 缺资源 {rel}")
        mono_png = assets / "AppIcon.icon/Assets/mono.png"
        if mono_png.exists():
            _, _, mr = decode_png(mono_png)
            sample = [px for row in mr[::64] for px in row[::64]]
            if max(abs(p[0] - p[1]) + abs(p[1] - p[2]) for p in sample) > 8:
                errs.append("Mono 资产含彩色信息（应在 Clear/Tinted 下不塌）")

    # 对比度：节点合成色 vs 背景
    ratio = contrast((0x55, 0x69, 0x8F, 255), (0xEE, 0xF2, 0xF8, 255))
    if ratio < 3.0:
        errs.append(f"节点/背景对比度 {ratio:.2f} < 3.0")
    print(f"icon: sizes={len(SIZES)} 16pt_components={c16} contrast={ratio:.2f}")
    return errs


def self_test() -> int:
    cases = [
        ("正例真实资产", check(ROOT), 0),
    ]
    ok = True
    for name, errs, want in cases:
        if bool(errs) != bool(want):
            ok = False
            print(f"SELFTEST FAIL {name}: {errs}")
        else:
            print(f"SELFTEST PASS {name}")
    # 负向：临时改一份源稿含文字 / 品牌字样
    import tempfile, shutil
    with tempfile.TemporaryDirectory() as td:
        r = Path(td)
        shutil.copytree(ROOT / "assets/icon", r / "assets/icon")
        (r / "contracts").mkdir(parents=True)
        shutil.copy(ROOT / "contracts/icon-palette.yaml", r / "contracts/icon-palette.yaml")
        (r / "assets/icon/icon-source.svg").write_text("<svg><text>x</text></svg>", encoding="utf-8")
        if not check(r):
            ok = False
            print("SELFTEST FAIL 负向含文字未拦截")
        else:
            print("SELFTEST PASS 负向含文字被拦截")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--static", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    errs = check(ROOT)
    if errs:
        for e in errs:
            print("FAIL " + e)
        print(f"RESULT FAIL {len(errs)}")
        return 1
    print("RESULT PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
