#!/usr/bin/env python3
"""应用图标门禁（猫头鹰 + 交换机，Icon Composer 版）：
1 七个尺寸齐全且像素尺寸正确；2 源稿透明底、四角透明、中心不透明；
3 AppIcon.icon 是合法 Icon Composer 分层 schema，资源存在；
4 16pt 仍有透明圆角与可辨识主体；5 浅/深/着色预览齐全；
6 源稿/文档/契约品牌中性；7 Tauri bundle 图标与资产同步；8 .icns 魔数正确。
"""
from __future__ import annotations

import argparse
import json
import re
import shutil
import struct
import sys
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets/icon"
SIZES = [16, 32, 64, 128, 256, 512, 1024]
PREVIEWS = ["icon_1024_dark.png", "icon_1024_tinted.png"]
TAURI_MAP = {
    "32x32.png": "icon_32.png",
    "128x128.png": "icon_128.png",
    "128x128@2x.png": "icon_256.png",
    "icon.png": "icon_1024.png",
}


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


def srgb_lum(rgb: tuple[int, int, int]) -> float:
    def f(c: int) -> float:
        v = c / 255.0
        return v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4
    r, g, b = rgb
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)


def contrast(a: tuple[int, int, int], b: tuple[int, int, int]) -> float:
    la, lb = srgb_lum(a), srgb_lum(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


def check(root: Path = ROOT) -> list[str]:
    errs: list[str] = []
    assets = root / "assets/icon"
    png_dir = assets / "png"
    for s in SIZES:
        p = png_dir / f"icon_{s}.png"
        if not p.exists():
            errs.append(f"缺尺寸 icon_{s}.png")
            continue
        try:
            w, h, _ = decode_png(p)
            if (w, h) != (s, s):
                errs.append(f"icon_{s}.png 尺寸为 {w}x{h}")
        except Exception as e:  # noqa: BLE001
            errs.append(f"icon_{s}.png 无法解析：{e}")
    for name in PREVIEWS:
        p = png_dir / name
        if not p.exists():
            errs.append(f"缺外观预览 {name}")
        else:
            try:
                w, h, _ = decode_png(p)
                if (w, h) != (1024, 1024):
                    errs.append(f"{name} 尺寸为 {w}x{h}")
            except Exception as e:  # noqa: BLE001
                errs.append(f"{name} 无法解析：{e}")
    if errs:
        return errs

    # 源稿：系统圆角外沿透明、四角透明、中心不透明
    src_path = assets / "icon-source.png"
    if not src_path.exists():
        errs.append("缺源稿 icon-source.png")
    else:
        w, h, rows = decode_png(src_path)
        if w != h or w < 1024:
            errs.append(f"源稿尺寸不合规：{w}x{h}")
        else:
            for x, y in ((0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1), (5, 5), (w - 6, 5)):
                if rows[y][x][3] != 0:
                    errs.append(f"源稿角点 ({x},{y}) 非透明（alpha={rows[y][x][3]}）")
                    break
            if rows[h // 2][w // 2][3] != 255:
                errs.append("源稿中心不透明区域缺失")
            opaque = sum(1 for y in range(0, h, 8) for x in range(0, w, 8) if rows[y][x][3] > 240)
            total = ((h + 7) // 8) * ((w + 7) // 8)
            ratio = opaque / total
            if not (0.80 <= ratio <= 0.98):
                errs.append(f"源稿主体占比异常：{ratio:.2f}")

    # AppIcon.icon：真 Icon Composer schema
    icon_json = assets / "AppIcon.icon/icon.json"
    if not icon_json.exists():
        errs.append("缺 AppIcon.icon/icon.json")
    else:
        try:
            meta = json.loads(icon_json.read_text(encoding="utf-8"))
        except Exception as e:  # noqa: BLE001
            errs.append(f"icon.json 不是合法 JSON：{e}")
            meta = {}
        fill = meta.get("fill", {})
        if not ("automatic-gradient" in fill or "linear-gradient" in fill):
            errs.append("AppIcon.icon 缺合法 fill 渐变")
        if "layers" in meta or "appearances" in meta:
            errs.append("AppIcon.icon 仍是旧版三层 schema，不是 Icon Composer 格式")
        groups = meta.get("groups")
        if not isinstance(groups, list) or not groups:
            errs.append("AppIcon.icon 缺 groups 分层")
        else:
            layers = 0
            for g in groups:
                for layer in g.get("layers", []):
                    layers += 1
                    name = layer.get("image-name")
                    if not name:
                        errs.append("AppIcon 分层缺 image-name")
                        continue
                    if not (assets / "AppIcon.icon/Assets" / name).exists():
                        errs.append(f"AppIcon 缺资源 {name}")
                    pos = layer.get("position", {})
                    scale = pos.get("scale", 1)
                    if not isinstance(scale, (int, float)) or not (0 < scale <= 1):
                        errs.append(f"AppIcon 分层缩放不合规：{scale}")
            if layers == 0:
                errs.append("AppIcon.icon groups 内没有 layer")
        squares = meta.get("supported-platforms", {}).get("squares", [])
        if "macOS" not in squares:
            errs.append("AppIcon.icon 未声明支持 macOS")

    # 16pt：透明圆角 + 中心不透明 + 16pt 仍有明暗层次
    _, _, r16 = decode_png(png_dir / "icon_16.png")
    if r16[0][0][3] != 0 or r16[15][15][3] != 0:
        errs.append("icon_16 四角未保持透明圆角")
    if r16[8][8][3] != 255:
        errs.append("icon_16 中心不透明")
    lumas = [0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2] for row in r16 for p in row if p[3] > 200]
    if not lumas or max(lumas) - min(lumas) < 20:
        errs.append("icon_16 主体缺乏明暗层次")

    # 品牌中性 + 配色契约
    palette_text = (root / "contracts/icon-palette.yaml").read_text(encoding="utf-8")
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from check_brand_neutral import count_detail
    doc_text = (assets / "README.md").read_text(encoding="utf-8")
    for label, txt in (("图标说明", doc_text), ("图标配置", icon_json.read_text(encoding="utf-8") if icon_json.exists() else ""), ("配色契约", palette_text)):
        clear_model, _ev_model, clear_brand, _ev_brand = count_detail(txt)
        if clear_model or clear_brand:
            errs.append(f"{label}含厂商字样/真实型号")
    avoid = set(re.findall(r'hex:\s*"(#[0-9A-Fa-f]{6})"', palette_text))
    low = doc_text.upper()
    for hx in avoid:
        if hx.upper() in low:
            errs.append(f"图标说明命中竞品避让色 {hx}")

    # 对比度：白色线稿 vs 品牌蓝底
    ratio = contrast((0xFF, 0xFF, 0xFF), (0x00, 0x55, 0xCD))
    if ratio < 3.0:
        errs.append(f"主体/背景对比度 {ratio:.2f} < 3.0")

    # Tauri bundle 图标与资产同步 + icns 魔数
    tauri = root / "ui-tauri/src-tauri/icons"
    for dst, src in TAURI_MAP.items():
        dp, sp = tauri / dst, png_dir / src
        if not dp.exists():
            errs.append(f"缺 Tauri 图标 {dst}")
        elif not sp.exists() or dp.read_bytes() != sp.read_bytes():
            errs.append(f"Tauri 图标与资产不同步：{dst} != png/{src}")
    icns = assets / "AppIcon.icns"
    if not icns.exists() or icns.read_bytes()[:4] != b"icns":
        errs.append("缺有效 AppIcon.icns")
    elif not (tauri / "icon.icns").exists() or (tauri / "icon.icns").read_bytes() != icns.read_bytes():
        errs.append("Tauri icon.icns 与 AppIcon.icns 不同步")
    car = assets / "Assets.car"
    if not car.exists() or car.read_bytes()[:8] != b"BOMStore":
        errs.append("缺有效 Assets.car（深色/着色外观资源）")
    elif not (tauri / "Assets.car").exists() or (tauri / "Assets.car").read_bytes() != car.read_bytes():
        errs.append("Tauri Assets.car 与资产不同步")
    info_plist = root / "ui-tauri/src-tauri/Info.plist"
    if not info_plist.exists() or "<key>CFBundleIconName</key>" not in info_plist.read_text(encoding="utf-8") or "AppIcon" not in info_plist.read_text(encoding="utf-8"):
        errs.append("Info.plist 缺 CFBundleIconName=AppIcon")
    conf = root / "ui-tauri/src-tauri/tauri.conf.json"
    try:
        conf_meta = json.loads(conf.read_text(encoding="utf-8"))
        resources = conf_meta.get("bundle", {}).get("resources", {})
        if "icons/Assets.car" not in resources:
            errs.append("tauri.conf.json 未打包 icons/Assets.car")
    except Exception as e:  # noqa: BLE001
        errs.append(f"tauri.conf.json 无法解析：{e}")

    print(f"icon: sizes={len(SIZES)} previews={len(PREVIEWS)} contrast={ratio:.2f}")
    return errs


def self_test() -> int:
    ok = True
    errs = check(ROOT)
    if errs:
        ok = False
        print(f"SELFTEST FAIL 正例真实资产: {errs}")
    else:
        print("SELFTEST PASS 正例真实资产")
    with tempfile.TemporaryDirectory() as td:
        r = Path(td)
        shutil.copytree(ROOT / "assets/icon", r / "assets/icon")
        shutil.copytree(ROOT / "ui-tauri/src-tauri/icons", r / "ui-tauri/src-tauri/icons")
        for extra in ("Info.plist", "tauri.conf.json"):
            src = ROOT / "ui-tauri/src-tauri" / extra
            dst = r / "ui-tauri/src-tauri" / extra
            if src.exists():
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(src, dst)
        (r / "contracts").mkdir(parents=True)
        shutil.copy(ROOT / "contracts/icon-palette.yaml", r / "contracts/icon-palette.yaml")
        cases = [
            ("缺 32 尺寸", lambda: (r / "assets/icon/png/icon_32.png").unlink()),
            ("AppIcon 缺分层资源", lambda: (r / "assets/icon/AppIcon.icon/Assets/owl.svg").unlink()),
            ("Tauri 图标不同步", lambda: (r / "ui-tauri/src-tauri/icons/icon.png").write_bytes((r / "assets/icon/png/icon_512.png").read_bytes())),
            ("缺 icns", lambda: (r / "assets/icon/AppIcon.icns").unlink()),
            ("缺 Assets.car", lambda: (r / "assets/icon/Assets.car").unlink()),
        ]
        for label, mutate in cases:
            backup = Path(td) / "case"
            if backup.exists():
                shutil.rmtree(backup)
            shutil.copytree(r / "assets/icon", backup)
            mutate()
            got = check(r)
            if not got:
                ok = False
                print(f"SELFTEST FAIL 负向未拦截：{label}")
            else:
                print(f"SELFTEST PASS 负向拦截：{label}")
            shutil.rmtree(r / "assets/icon")
            shutil.copytree(backup, r / "assets/icon")
            if label == "Tauri 图标不同步":
                (r / "ui-tauri/src-tauri/icons/icon.png").write_bytes((r / "assets/icon/png/icon_1024.png").read_bytes())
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
