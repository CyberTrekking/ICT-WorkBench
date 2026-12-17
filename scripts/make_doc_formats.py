#!/usr/bin/env python3
"""生成 M3 旧二进制格式（doc / ppt / xls）中性固定夹具。

纯 Python 标准库，不依赖外部 Office、LibreOffice、pandoc 或任何第三方包：
- OLE2 Compound File v3 writer（512B 扇区 + 64B 迷你扇区 + FAT/迷你 FAT/目录树）
- .xls：BIFF8 Workbook 流（BOF/CODEPAGE/XF/BOUNDSHEET + 一页 LABEL 单元格）
- .doc：FIB + 0Table 的 PAPX PLC/FKP + GBK 压缩文本 + sprmPFInTable/sprmPFTtp/sprmTDefTable（5 列 2 行表格）
- .ppt：Current User + PowerPoint Document 流（UserEditAtom/PersistDirectoryAtom/DocumentContainer/
  SlideContainer + TextHeaderAtom/TextCharsAtom，单页 3 段纯文本）

注意：AnyDoc 0.2.5 的 ppt 前端只抽文本段落，没有表格模型；因此 ppt 夹具只用于验证
「合法最小 ppt 可被 AnyDoc 解析并如实走 C 档拒答」，不伪造表格结构。doc / xls 夹具
与 docx/pptx/xlsx/csv/pdf 使用同一张中性表（接入交换机 2 台、24 电口 + 4 光口）。

用法：python3 scripts/make_doc_formats.py [输出目录，默认 fixtures/doc_formats]
"""
from __future__ import annotations

import struct
import sys
from pathlib import Path

FREE = 0xFFFFFFFF
END = 0xFFFFFFFE
FATSECT = 0xFFFFFFFD
ROWS = [
    ["序号", "设备名称", "项目特征", "单位", "数量"],
    ["1", "接入交换机", "24个千兆电口，4个千兆光口", "台", "2"],
]


def make_ole(streams: dict[str, bytes]) -> bytes:
    """Minimal valid CFB v3 writer (512-byte sectors, 64-byte mini sectors)."""
    ss, mss, cutoff = 512, 64, 4096
    names = sorted(streams, key=lambda n: (len(n), n.upper()))
    mini = bytearray()
    minifat: list[int] = []
    chains: dict[str, list[int]] = {}
    starts: dict[str, int] = {}
    regular: list[bytes] = []

    def alloc_sectors(data: bytes) -> list[int]:
        assert len(data) % ss == 0
        ids = []
        for i in range(0, len(data), ss):
            ids.append(len(regular))
            regular.append(data[i : i + ss])
        return ids

    for name in names:
        data = streams[name]
        size = len(data)
        if size == 0:
            starts[name] = END
            chains[name] = []
        elif size < cutoff:
            start = len(mini) // mss
            n = (size + mss - 1) // mss
            mini.extend(data + b"\0" * (n * mss - size))
            minifat.extend(start + k + 1 if k + 1 < n else END for k in range(n))
            starts[name] = start
            chains[name] = []
        else:
            ids = alloc_sectors(data + b"\0" * ((-size) % ss))
            starts[name] = ids[0]
            chains[name] = ids

    mini_len = len(mini)
    mini_ids = alloc_sectors(bytes(mini) + b"\0" * ((-mini_len) % ss)) if mini_len else []
    mf_start, mf_ids = END, []
    if minifat:
        mfb = b"".join(struct.pack("<I", x) for x in minifat)
        mfb += b"\xff" * ((-len(mfb)) % ss)
        mf_ids = alloc_sectors(mfb)
        mf_start = mf_ids[0]

    ndir = (1 + len(names) + 3) // 4
    dir_start = len(regular)
    regular.extend(b"\0" * ss for _ in range(ndir))
    nfat = 1
    while True:
        total = len(regular) + nfat
        need = (total + 127) // 128
        if need <= nfat:
            break
        nfat = need
    fat_start = len(regular)
    regular.extend(b"\0" * ss for _ in range(nfat))

    fat = [FREE] * (nfat * 128)
    for name in names:
        ids = chains[name]
        for k, sid in enumerate(ids):
            fat[sid] = ids[k + 1] if k + 1 < len(ids) else END
    for k, sid in enumerate(mini_ids):
        fat[sid] = mini_ids[k + 1] if k + 1 < len(mini_ids) else END
    for k, sid in enumerate(mf_ids):
        fat[sid] = mf_ids[k + 1] if k + 1 < len(mf_ids) else END
    for k in range(ndir):
        fat[dir_start + k] = dir_start + k + 1 if k + 1 < ndir else END
    for k in range(nfat):
        fat[fat_start + k] = FATSECT

    left: dict[int, int] = {}
    right: dict[int, int] = {}

    def build(lo: int, hi: int) -> int:
        if lo > hi:
            return FREE
        mid = (lo + hi) // 2
        left[mid] = build(lo, mid - 1)
        right[mid] = build(mid + 1, hi)
        return mid + 1

    root_child = build(0, len(names) - 1) if names else FREE

    def dent(name: str, typ: int, lft: int, rgt: int, child: int, start: int, size: int) -> bytes:
        nb = name.encode("utf-16le") + b"\0\0"
        assert len(nb) <= 64
        b = bytearray(128)
        b[: len(nb)] = nb
        struct.pack_into("<H", b, 64, len(nb))
        b[66] = typ
        b[67] = 1  # black
        struct.pack_into("<III", b, 68, lft, rgt, child)
        struct.pack_into("<I", b, 116, start)
        struct.pack_into("<Q", b, 120, size)
        return bytes(b)

    ents = [
        dent("Root Entry", 5, FREE, FREE, root_child, mini_ids[0] if mini_ids else END, mini_len)
    ]
    for i, name in enumerate(names):
        size = len(streams[name])
        st = END if size == 0 else starts[name]
        ents.append(dent(name, 2, left.get(i, FREE), right.get(i, FREE), FREE, st, size))
    dirbytes = b"".join(ents) + b"\0" * (ndir * ss - 128 * len(ents))
    for k in range(ndir):
        regular[dir_start + k] = dirbytes[k * ss : (k + 1) * ss]

    fatbytes = b"".join(struct.pack("<I", x) for x in fat)
    fatbytes += b"\xff" * (nfat * ss - len(fatbytes))
    for k in range(nfat):
        regular[fat_start + k] = fatbytes[k * ss : (k + 1) * ss]

    hdr = bytearray(ss)
    hdr[:8] = bytes.fromhex("D0CF11E0A1B11AE1")
    struct.pack_into("<HH", hdr, 24, 0x003E, 3)  # minor, major v3
    struct.pack_into("<H", hdr, 28, 0xFFFE)  # little endian
    struct.pack_into("<HH", hdr, 30, 9, 6)  # sector shift, mini sector shift
    struct.pack_into("<I", hdr, 40, 0)  # num dir sectors (v3 = 0)
    struct.pack_into("<I", hdr, 44, nfat)
    struct.pack_into("<I", hdr, 48, dir_start)
    struct.pack_into("<I", hdr, 56, cutoff)
    struct.pack_into("<I", hdr, 60, mf_start)
    struct.pack_into("<I", hdr, 64, len(mf_ids))
    struct.pack_into("<I", hdr, 68, END)  # no DIFAT chain
    struct.pack_into("<I", hdr, 72, 0)
    for i in range(109):
        struct.pack_into("<I", hdr, 76 + 4 * i, fat_start + i if i < nfat else FREE)
    return bytes(hdr) + b"".join(regular)


# ---------- .xls (BIFF8) ----------
def _rec(t: int, body: bytes = b"") -> bytes:
    return struct.pack("<HH", t, len(body)) + body


def _bof(dt: int, vers: int = 0x0600) -> bytes:
    return _rec(0x0809, struct.pack("<HH", vers, dt) + b"\0" * 12)


def _ustr(s: str) -> bytes:
    return struct.pack("<H", len(s)) + b"\x01" + s.encode("utf-16le")


def _short_ustr(s: str) -> bytes:
    return bytes([len(s), 1]) + s.encode("utf-16le")


def make_xls(rows: list[list[str]]) -> bytes:
    sheet = bytearray(_bof(0x0010))
    for r, row in enumerate(rows):
        for c, val in enumerate(row):
            sheet += _rec(0x0204, struct.pack("<HHH", r, c, 0) + _ustr(val))
    sheet += _rec(0x000A)
    wb = bytearray(_bof(0x0005))
    wb += _rec(0x0042, struct.pack("<H", 1200))  # UTF-16 code page
    wb += _rec(0x00E0, struct.pack("<H", 0) + b"\0" * 18)  # one General XF
    off_pos = len(wb) + 4
    wb += _rec(0x0085, struct.pack("<I", 0) + bytes([0, 0]) + _short_ustr("清单"))
    wb += _rec(0x000A)
    struct.pack_into("<I", wb, off_pos, len(wb))
    wb += sheet
    return make_ole({"Workbook": bytes(wb)})


# ---------- .doc (FIB + PAPX FKP table) ----------
def make_doc(rows: list[list[str]]) -> bytes:
    parts: list[bytes] = []
    marks: list[tuple[int, int, str, int]] = []
    cur = 0
    for ri, row in enumerate(rows):
        for val in row:
            b = val.encode("gbk")
            parts.append(b)
            cur += len(b)
            parts.append(b"\x07")
            marks.append((cur, cur + 1, "cell", ri))
            cur += 1
        parts.append(b"\x07")
        marks.append((cur, cur + 1, "row", ri))
        cur += 1
    text = b"".join(parts)
    text_start = 1024  # FIB 512B + FKP page 512B
    word = bytearray(512)
    struct.pack_into("<H", word, 0, 0xA5EC)  # FIB magic
    struct.pack_into("<H", word, 0x06, 0x0804)  # zh-CN lid -> GBK compressed piece
    struct.pack_into("<H", word, 0x0A, 0)  # 0Table, not encrypted
    struct.pack_into("<I", word, 0x18, text_start)
    struct.pack_into("<I", word, 0x1C, text_start + len(text))
    struct.pack_into("<I", word, 0x4C, len(text))  # ccpText (compressed = byte length)
    struct.pack_into("<I", word, 0x102, 0)  # fcPapx in 0Table
    struct.pack_into("<I", word, 0x106, 12)  # lcbPapx

    page = bytearray(512)
    count = len(marks)
    base = (count + 1) * 4 + count * 13
    if base % 2:
        base += 1
    fc_list = [text_start]
    entries: list[int] = []
    data_area = bytearray()
    for mstart, mend, kind, ri in marks:
        fc_list.append(text_start + mend)
        if kind == "cell":
            sprms = struct.pack("<H", 0x2416) + b"\x01"  # sprmPFInTable
        else:
            cols = len(rows[0])
            bounds = [0, 1500, 2500, 4000, 5000, 6000][: cols + 1]
            body = bytes([cols]) + b"".join(struct.pack("<h", x) for x in bounds)
            full = struct.pack("<H", 0) + body
            tdef = struct.pack("<H", 0xD608) + struct.pack("<H", len(full) - 1) + body
            sprms = (
                struct.pack("<H", 0x2416) + b"\x01"  # sprmPFInTable
                + struct.pack("<H", 0x2417) + b"\x01"  # sprmPFTtp
                + tdef
            )
            if ri == 0:
                sprms += struct.pack("<H", 0x3404) + b"\x01"  # sprmTTableHeader
        g = struct.pack("<H", 0) + sprms  # istd=0 + sprms
        blob = (bytes([(len(g) + 1) // 2]) + g) if len(g) % 2 else (bytes([0, len(g) // 2]) + g)
        off = base + len(data_area)
        if off % 2:
            data_area.append(0)
            off += 1
        entries.append(off // 2)
        data_area += blob
    for i, fc in enumerate(fc_list):
        struct.pack_into("<I", page, i * 4, fc)
    for k, boff in enumerate(entries):
        page[(count + 1) * 4 + k * 13] = boff
    page[base : base + len(data_area)] = data_area
    page[511] = count
    word[512:1024] = page
    word += text
    table = struct.pack("<III", text_start, text_start + len(text), 1)  # one PAPX FKP page
    return make_ole({"0Table": table, "WordDocument": bytes(word)})


# ---------- .ppt (minimal persist directory + one text shape) ----------
def _ppt_rec(ver_inst: int, typ: int, body: bytes) -> bytes:
    return struct.pack("<HHI", ver_inst, typ, len(body)) + body


def make_ppt(text: str) -> bytes:
    shape = _ppt_rec(0, 0x0F9F, b"\x01") + _ppt_rec(0, 0x0FA0, text.encode("utf-16le"))
    slide = _ppt_rec(0x000F, 0x03EE, _ppt_rec(0, 0x03EF, b"\0" * 16) + shape)
    sp_atom = _ppt_rec(0, 0x03F3, struct.pack("<I", 1) + b"\0" * 8 + struct.pack("<I", 1))
    slide_list = _ppt_rec(0x000F, 0x0FF0, sp_atom)
    doc = _ppt_rec(0x000F, 0x03E8, slide_list)
    edit_off = 64
    edit_body = bytearray(24)
    doc_off = edit_off + 8 + 24
    slide_off = doc_off + len(doc)
    dir_off = slide_off + len(slide)
    struct.pack_into("<II", edit_body, 12, dir_off, 0)  # dir offset, docPersistIdRef=0
    edit = _ppt_rec(0, 0x0FF5, bytes(edit_body))
    persist = _ppt_rec(
        0, 0x1772, struct.pack("<I", (2 << 20) | 0) + struct.pack("<II", doc_off, slide_off)
    )
    stream = b"\0" * 64 + edit + doc + slide + persist
    cu = bytearray(20)
    struct.pack_into("<I", cu, 16, edit_off)
    return make_ole({"Current User": bytes(cu), "PowerPoint Document": stream})


def main() -> int:
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1] / "fixtures" / "doc_formats"
    out.mkdir(parents=True, exist_ok=True)
    (out / "sample.xls").write_bytes(make_xls(ROWS))
    (out / "sample.doc").write_bytes(make_doc(ROWS))
    (out / "sample.ppt").write_bytes(
        make_ppt("接入交换机\r24个千兆电口，4个千兆光口\r数量 2")
    )
    print("wrote sample.xls / sample.doc / sample.ppt in", out)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
