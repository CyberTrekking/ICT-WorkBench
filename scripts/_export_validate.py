#!/usr/bin/env python3
"""公开导出后的内容完整性校验（只看 HEAD 树，不联网）。

- PNG：校验签名、每个 chunk 的 CRC 与 IDAT 解压，防脱敏器改坏压缩数据
- Python：compile 语法检查，防占位替换破坏变量名/语法
- JSON：解析校验
- 可选 JS：本机有 node 时做 `node --check`（无 node 跳过，不静默假装通过）
"""
from __future__ import annotations

import json
import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path


def check_png(data: bytes) -> str | None:
    if not data.startswith(b"\x89PNG\r\n\x1a\n"):
        return "PNG 签名不对"
    pos = 8
    idat = bytearray()
    ended = False
    while pos + 8 <= len(data):
        length, ctype = struct.unpack(">I4s", data[pos : pos + 8])
        end = pos + 8 + length
        if end + 4 > len(data):
            return f"chunk {ctype!r} 长度越界"
        body = data[pos + 8 : end]
        crc = struct.unpack(">I", data[end : end + 4])[0]
        if (zlib.crc32(ctype + body) & 0xFFFFFFFF) != crc:
            return f"chunk {ctype.decode('latin1', 'replace')} CRC 不符"
        if ctype == b"IDAT":
            idat.extend(body)
        if ctype == b"IEND":
            ended = True
            break
        pos = end + 4
    if not ended:
        return "缺少 IEND"
    try:
        dec = zlib.decompressobj()
        out = dec.decompress(bytes(idat)) + dec.flush()
    except zlib.error as exc:
        return f"IDAT 解压失败：{exc}"
    if dec.unconsumed_tail or not dec.eof:
        return "IDAT 数据流未完整结束"
    if not out:
        return "IDAT 解压结果为空"
    return None


def main() -> int:
    if len(sys.argv) != 2:
        print("用法：_export_validate.py <repo>", file=sys.stderr)
        return 2
    repo = Path(sys.argv[1])
    proc = subprocess.run(
        ["git", "-C", str(repo), "ls-tree", "-r", "-z", "--name-only", "HEAD"],
        capture_output=True,
        check=True,
    )
    names = [p.decode("utf-8", "surrogateescape") for p in proc.stdout.split(b"\0") if p]
    node = shutil.which("node")
    bad: list[str] = []
    png_n = py_n = json_n = js_n = 0
    for rel in names:
        path = repo / rel
        if not path.is_file():
            continue
        data = path.read_bytes()
        suffix = path.suffix.lower()
        if suffix == ".png":
            png_n += 1
            err = check_png(data)
            if err:
                bad.append(f"{rel}: {err}")
        elif suffix == ".py":
            py_n += 1
            try:
                compile(data.decode("utf-8"), rel, "exec")
            except (UnicodeDecodeError, SyntaxError) as exc:
                bad.append(f"{rel}: Python 语法错误：{exc}")
        elif suffix == ".json":
            json_n += 1
            try:
                json.loads(data.decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError) as exc:
                bad.append(f"{rel}: JSON 解析失败：{exc}")
        elif node and suffix in (".js", ".mjs"):
            js_n += 1
            chk = subprocess.run([node, "--check", str(path)], capture_output=True)
            if chk.returncode != 0:
                bad.append(f"{rel}: node --check 失败：{chk.stderr.decode('utf-8', 'replace').strip()[:200]}")
    if bad:
        print(f"EXPORT_VALIDATE_FAIL：{len(bad)} 项")
        for b in bad[:20]:
            print("  " + b)
        return 1
    print(
        f"EXPORT_VALIDATE_OK：PNG {png_n} / Python {py_n} / JSON {json_n}"
        + (f" / JS {js_n}" if node else " / JS 跳过（无 node）")
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
