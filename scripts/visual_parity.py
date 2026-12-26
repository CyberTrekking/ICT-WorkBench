#!/usr/bin/env python3
"""M5 视觉对拍（D-780 / plans/023 v3.1）。

判据：真实窗口截图（优先 `screencapture -l <windowNumber>`，空画面或失败时回退
全屏截图按窗口 bounds 裁剪），F0 正常 / F1 被测根视图 opacity(0)，
双帧差分 D1–D3 + P1 + golden G1（B 版单壳基线 b-workbench-main.png）。
只依赖 Python 标准库与系统 screencapture/swift。屏幕锁定时拒绝截图（ENV_LOCKED）。

用法：
  python3 scripts/visual_parity.py --self-test
  python3 scripts/visual_parity.py --diff F0.png F1.png [--frame x,y,w,h] [--out report.json]
  python3 scripts/visual_parity.py --capture --app "ICT WorkBench" --out out.png
  python3 scripts/visual_parity.py --golden F0.png
"""
from __future__ import annotations

import argparse
import json
import os
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GOLDEN_DIR = ROOT / "fixtures" / "visual-golden"
D1_RATIO = 0.3
D2_TOLERANCE = 16
DIFF_THRESHOLD = 8
G1_MAX_DIFF = 0.05
GOLDEN_FILE = GOLDEN_DIR / "b-workbench-main.png"


# ---------- 纯标准库 PNG（8-bit RGB/RGBA，非隔行） ----------
def read_png(path: Path) -> tuple[int, int, int, bytes]:
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"not png: {path}")
    pos = 8
    w = h = depth = ctype = interlace = None
    idat = bytearray()
    while pos < len(data):
        ln, typ = struct.unpack(">I4s", data[pos:pos + 8])
        chunk = data[pos + 8:pos + 8 + ln]
        pos += 12 + ln
        if typ == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", chunk)
        elif typ == b"IDAT":
            idat += chunk
        elif typ == b"IEND":
            break
    if depth != 8 or interlace != 0 or ctype not in (2, 6):
        raise ValueError(f"unsupported png: depth={depth} ctype={ctype} interlace={interlace}")
    bpp = 3 if ctype == 2 else 4
    raw = zlib.decompress(bytes(idat))
    stride = w * bpp
    out = bytearray()
    prev = bytearray(stride)
    p = 0
    for _ in range(h):
        f = raw[p]
        p += 1
        line = bytearray(raw[p:p + stride])
        p += stride
        if f == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 0xFF
        elif f == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif f == 3:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((a + prev[i]) >> 1)) & 0xFF
        elif f == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                pa = abs(b - c)
                pb = abs(a - c)
                pc = abs(a + b - 2 * c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 0xFF
        elif f != 0:
            raise ValueError(f"bad filter {f}")
        out += line
        prev = line
    return w, h, bpp, bytes(out)


def write_png(path: Path, w: int, h: int, bpp: int, pixels: bytes) -> None:
    stride = w * bpp
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        raw += pixels[y * stride:(y + 1) * stride]
    ctype = 2 if bpp == 3 else 6

    def chunk(typ: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + typ + body + struct.pack(">I", zlib.crc32(typ + body) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, ctype, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")
    path.write_bytes(png)


# ---------- 判据 ----------
def p1_has_alpha(w: int, h: int, bpp: int, pix: bytes) -> bool:
    if bpp != 4:
        return True
    return any(pix[i] != 0 for i in range(3, len(pix), 4))


def diff_frames(f0: tuple[int, int, int, bytes], f1: tuple[int, int, int, bytes],
                frame: tuple[int, int, int, int] | None = None) -> dict:
    w0, h0, b0, p0 = f0
    w1, h1, b1, p1 = f1
    d3 = (w0 == w1 and h0 == h1 and b0 == b1)
    result = {"D3": bool(d3), "status": "FAIL"}
    if not d3:
        result["reason"] = "D3 两帧尺寸/色深不一致"
        return result
    w, h, bpp = w0, h0, b0
    mask = bytearray(w * h)
    delta = 0
    sx = sy = 0
    for y in range(h):
        row = y * w
        base = y * w * bpp
        for x in range(w):
            i = base + x * bpp
            d = max(abs(p0[i] - p1[i]), abs(p0[i + 1] - p1[i + 1]), abs(p0[i + 2] - p1[i + 2]))
            if d > DIFF_THRESHOLD:
                mask[row + x] = 1
                delta += 1
                sx += x
                sy += y
    if frame is None:
        fx, fy, fw, fh = 0, 0, w, h
    else:
        fx, fy, fw, fh = frame
    area = max(1, fw * fh)
    ratio = delta / area
    d1 = ratio >= D1_RATIO
    if delta > 0:
        cx, cy = sx / delta, sy / delta
    else:
        cx = cy = -1.0
    d2 = delta > 0 and (fx - D2_TOLERANCE) <= cx <= (fx + fw + D2_TOLERANCE) and (fy - D2_TOLERANCE) <= cy <= (fy + fh + D2_TOLERANCE)
    p1 = p1_has_alpha(w, h, bpp, p0)
    result.update({
        "D1": bool(d1), "D2": bool(d2), "P1": bool(p1),
        "delta_pixels": delta, "area": area, "ratio": round(ratio, 4),
        "centroid": [round(cx, 2), round(cy, 2)], "frame": [fx, fy, fw, fh],
        "status": "PASS" if (d1 and d2 and p1) else "FAIL",
    })
    if result["status"] != "PASS":
        result["reason"] = "D1/D2/P1 未全过"
    return result


def golden_diff(path: Path, golden: Path = GOLDEN_FILE) -> dict:
    if not golden.exists():
        return {"G1": False, "status": "SKIP_NO_GOLDEN", "golden": str(golden)}
    a = read_png(path)
    b = read_png(golden)
    if a[0] != b[0] or a[1] != b[1]:
        return {"G1": False, "status": "FAIL", "reason": "尺寸不同"}
    w, h, bpp, pa = a
    _, _, _, pb = b
    total = w * h
    diff = 0
    for i in range(0, total * bpp, bpp):
        if max(abs(pa[i] - pb[i]), abs(pa[i + 1] - pb[i + 1]), abs(pa[i + 2] - pb[i + 2])) > DIFF_THRESHOLD:
            diff += 1
    ratio = diff / max(1, total)
    return {"G1": ratio <= G1_MAX_DIFF, "diff_ratio": round(ratio, 4), "status": "PASS" if ratio <= G1_MAX_DIFF else "FAIL"}


# ---------- 真实窗口截图 ----------
SWIFT_WINDOWS = r'''
import AppKit
import CoreGraphics
import Foundation
let d = CGSessionCopyCurrentDictionary() as? [String: Any]
let console = (d?["kCGSSessionOnConsoleKey"] as? Bool) ?? false
let locked = (d?["CGSSessionScreenIsLocked"] as? Bool) ?? false
let name = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : ""
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
var wins: [[String: Any]] = []
for w in list {
    let owner = w[kCGWindowOwnerName as String] as? String ?? ""
    let layer = w[kCGWindowLayer as String] as? Int ?? 0
    if layer != 0 || (name.isEmpty ? false : !owner.contains(name)) { continue }
    let num = w[kCGWindowNumber as String] as? Int ?? 0
    if let b = w[kCGWindowBounds as String] as? [String: Any] {
        let x = b["X"] as? Double ?? 0, y = b["Y"] as? Double ?? 0
        let ww = b["Width"] as? Double ?? 0, hh = b["Height"] as? Double ?? 0
        if ww > 40 && hh > 40 { wins.append(["owner": owner, "x": x, "y": y, "w": ww, "h": hh, "number": num]) }
    }
}
if !name.isEmpty {
    for app in NSWorkspace.shared.runningApplications {
        let n = app.localizedName ?? app.bundleIdentifier ?? ""
        if n.contains(name) || n.replacingOccurrences(of: " ", with: "").contains(name.replacingOccurrences(of: " ", with: "")) {
            app.activate(options: [.activateAllWindows])
        }
    }
}
Thread.sleep(forTimeInterval: 0.6)
let scale = NSScreen.main?.backingScaleFactor ?? 1.0
let obj: [String: Any] = ["on_console": console, "screen_locked": locked, "scale": scale, "windows": wins]
let data = try! JSONSerialization.data(withJSONObject: obj, options: [])
print(String(data: data, encoding: .utf8)!)
'''


def window_info(app_name: str, tmpdir: Path) -> dict:
    helper = tmpdir / "wininfo.swift"
    helper.write_text(SWIFT_WINDOWS)
    out = subprocess.run(["swift", str(helper), app_name], capture_output=True, text=True, timeout=60)
    if out.returncode != 0:
        raise RuntimeError(f"swift window helper failed: {out.stderr[-400:]}")
    return json.loads(out.stdout.strip().splitlines()[-1])


def _pixel_variety(path: Path) -> int:
    """采样少量像素统计不同颜色数，用于识别 -l 抓到的全空窗口。"""
    w, h, bpp, pix = read_png(path)
    seen = set()
    step_y = max(1, h // 32)
    step_x = max(1, w // 32)
    for y in range(0, h, step_y):
        for x in range(0, w, step_x):
            i = (y * w + x) * bpp
            seen.add(bytes(pix[i:i + 3]))
            if len(seen) >= 8:
                return len(seen)
    return len(seen)


def capture_window(app_name: str, out_path: Path, delay: float = 1.0) -> dict:
    with tempfile.TemporaryDirectory() as td:
        tmpdir = Path(td)
        info = window_info(app_name, tmpdir)
        if not info.get("on_console"):
            return {"status": "SKIP_UNEXECUTED", "reason": "ENV_HEADLESS"}
        if info.get("screen_locked"):
            return {"status": "ENV_LOCKED", "reason": "屏幕已锁定（CGSSessionScreenIsLocked=1），锁屏下截不到真实窗口画面"}
        wins = sorted(info.get("windows", []), key=lambda w: w["w"] * w["h"], reverse=True)
        if not wins:
            return {"status": "FAIL", "reason": f"未找到 {app_name} 的可见窗口"}
        win = wins[0]
        time_sleep(delay)
        num = int(win.get("number") or 0)
        if num > 0:
            direct = tmpdir / "win.png"
            r = subprocess.run(["screencapture", "-l", str(num), "-o", "-x", str(direct)], capture_output=True, timeout=60)
            if r.returncode == 0 and direct.exists() and direct.stat().st_size > 0:
                dw, dh, dbpp, _ = read_png(direct)
                if _pixel_variety(direct) >= 3:
                    out_path.write_bytes(direct.read_bytes())
                    return {"status": "PASS", "method": "window", "window": win,
                            "scale": float(info.get("scale") or 1.0), "size": [dw, dh], "out": str(out_path)}
        full = tmpdir / "full.png"
        subprocess.run(["screencapture", "-x", str(full)], check=True, timeout=60)
        fw, fh, fbpp, fpix = read_png(full)
        scale = float(info.get("scale") or 1.0)
        x = int(round(win["x"] * scale))
        y = int(round(win["y"] * scale))
        w = min(fw - x, int(round(win["w"] * scale)))
        h = min(fh - y, int(round(win["h"] * scale)))
        if w <= 0 or h <= 0:
            return {"status": "ENV_NO_TCC", "reason": "全屏截图空或越界，疑似无屏幕录制授权"}
        crop = bytearray()
        for row in range(h):
            src = ((y + row) * fw + x) * fbpp
            crop += fpix[src:src + w * fbpp]
        if not any(crop):
            return {"status": "ENV_NO_TCC", "reason": "裁剪区域全黑/全空，疑似无屏幕录制授权"}
        write_png(out_path, w, h, fbpp, bytes(crop))
        return {"status": "PASS", "method": "crop", "window": win, "scale": scale, "size": [w, h], "out": str(out_path)}


def time_sleep(s: float) -> None:
    import time
    if s > 0:
        time.sleep(s)


# ---------- 自测 ----------
def make_frame(w: int, h: int, bpp: int, block=None, shift=(0, 0), transparent=False) -> bytes:
    buf = bytearray(w * h * bpp)
    for y in range(h):
        for x in range(w):
            i = (y * w + x) * bpp
            buf[i:i + 3] = bytes((40, 44, 52))
            if bpp == 4:
                buf[i + 3] = 0 if transparent else 255
    if block:
        bx, by, bw, bh = block
        for y in range(by, min(h, by + bh)):
            for x in range(bx, min(w, bx + bw)):
                i = ((y + shift[1]) * w + (x + shift[0])) * bpp
                if 0 <= i < len(buf) - 2:
                    buf[i:i + 3] = bytes((220, 60, 60))
    return bytes(buf)


def self_test() -> int:
    w, h = 240, 100
    f0 = (w, h, 3, make_frame(w, h, 3, block=(20, 20, 80, 40)))
    f1 = (w, h, 3, make_frame(w, h, 3))
    ok = True

    def check(name, cond):
        nonlocal ok
        print(("PASS" if cond else "FAIL") + f"  {name}")
        ok = ok and cond

    r = diff_frames(f0, f1, (10, 10, 100, 60))
    check("D1/D2/P1 正常隐藏组件 PASS", r["status"] == "PASS" and r["D1"] and r["D2"])
    r = diff_frames(f0, f0, (10, 10, 100, 60))
    check("组件没画（两帧相同）D1 拦截", r["status"] == "FAIL" and not r["D1"])
    moved = (w, h, 3, make_frame(w, h, 3))
    mb = bytearray(moved[3])
    for y in range(20, 60):
        for x in range(160, 240):
            i = (y * w + x) * 3
            mb[i:i + 3] = bytes((220, 60, 60))
    r = diff_frames(f0, (w, h, 3, bytes(mb)), (10, 10, 100, 60))
    check("画错位置 D2 拦截", r["status"] == "FAIL" and r["D1"] and not r["D2"])
    r = diff_frames(f0, (w, h + 1, 3, make_frame(w, h + 1, 3)), None)
    check("尺寸不一致 D3 拦截", r["status"] == "FAIL" and not r["D3"])
    r = diff_frames((w, h, 4, make_frame(w, h, 4, transparent=True)), (w, h, 4, make_frame(w, h, 4, transparent=True)), None)
    check("全透明 P1 拦截", r["status"] == "FAIL" and not r["P1"])
    with tempfile.TemporaryDirectory() as td:
        t = Path(td)
        gf = t / "golden.png"
        write_png(gf, w, h, 3, f0[3])
        check("golden 相同 PASS", golden_diff(gf, gf)["status"] == "PASS")
        other = t / "other.png"
        write_png(other, w, h, 3, f1[3])
        check("golden 不同 FAIL", golden_diff(other, gf)["status"] == "FAIL")
        check("无 golden 返回 SKIP", golden_diff(gf, t / "missing.png")["status"] == "SKIP_NO_GOLDEN")
        cap_path = t / "cap.png"
        info = window_info("", t)
        check("会话/窗口探查可用（on_console / screen_locked 字段存在）", "on_console" in info and "screen_locked" in info)
    print("VISUAL_PARITY_SELF_TEST_OK" if ok else "VISUAL_PARITY_SELF_TEST_FAIL")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--diff", nargs=2, metavar=("F0", "F1"))
    ap.add_argument("--frame", help="x,y,w,h（截图像素坐标）")
    ap.add_argument("--capture", action="store_true")
    ap.add_argument("--app", default="ICT WorkBench")
    ap.add_argument("--out")
    ap.add_argument("--golden", metavar="F0")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    if args.diff:
        f0 = read_png(Path(args.diff[0]))
        f1 = read_png(Path(args.diff[1]))
        frame = tuple(int(v) for v in args.frame.split(",")) if args.frame else None
        res = diff_frames(f0, f1, frame)
        print(json.dumps(res, ensure_ascii=False))
        if args.out:
            Path(args.out).write_text(json.dumps(res, ensure_ascii=False, indent=2))
        return 0 if res["status"] == "PASS" else 1
    if args.capture:
        if not args.out:
            ap.error("--capture 需要 --out")
        res = capture_window(args.app, Path(args.out))
        print(json.dumps(res, ensure_ascii=False))
        return 0 if res["status"] == "PASS" else 1
    if args.golden:
        res = golden_diff(Path(args.golden))
        print(json.dumps(res, ensure_ascii=False))
        return 0 if res["status"] == "PASS" else 1
    ap.print_help()
    return 0


if __name__ == "__main__":
    sys.exit(main())