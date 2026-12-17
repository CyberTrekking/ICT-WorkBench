#!/usr/bin/env python3
"""M3 规则前自然语言归一化层 · 轻量改写模型训练/导出（D-767）。

输入：build_normalizer_dataset.py 产出的 train.jsonl（含程序化 edits 监督）。
模型：确定性「字符修正表 + 说法改写表 + 数字/全半角/空格规范化」轻量改写模型，
     纯 Python 标准库训练，权重写成紧凑二进制供 Rust core 内嵌推理；无外部下载、
     无网络、无 Token；固定输入时字节可复现。

模型二进制（小端）：
  magic 8 = `ICTWBNRM`
  u32 format_version = 1
  u32 entry_count
  每条：u32 kind (0=char, 1=literal phrase), u32 weight, u32 from_len, u32 to_len,
        from utf8 bytes, to utf8 bytes
用法：
  python3 scripts/train_normalizer.py --train 临时/norm-v1/train.jsonl \
      --val 临时/norm-v1/val.jsonl --out models/builtin-normalizer-v1.bin \
      --metrics-out 临时/norm-v1/train-metrics.json
"""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re
import struct
import sys
from collections import Counter

ROOT = pathlib.Path(__file__).resolve().parent.parent
MODEL_VERSION = "builtin-normalizer-v1"
MAGIC = b"ICTWBNRM"
FORMAT_VERSION = 1
UNITS = "台套只件个口路根条块张片对间米人"
NUM_CHARS = "零〇一二两三四五六七八九十百千万廿卅壹贰叁肆伍陆柒捌玖拾佰仟俩"
DIGITS = {
    "零": 0, "〇": 0, "一": 1, "二": 2, "两": 2, "俩": 2, "三": 3, "四": 4,
    "五": 5, "六": 6, "七": 7, "八": 8, "九": 9,
    "壹": 1, "贰": 2, "叁": 3, "肆": 4, "伍": 5, "陆": 6, "柒": 7, "捌": 8, "玖": 9,
}
MULT = {"十": 10, "拾": 10, "百": 100, "佰": 100, "千": 1000, "仟": 1000, "万": 10000}


def parse_cn_number(s: str) -> int | None:
    if not s:
        return None
    if s[0] in ("廿", "卅"):
        total = 20 if s[0] == "廿" else 30
        rest = s[1:]
        if not rest:
            return total
        if len(rest) == 1 and rest in DIGITS:
            return total + DIGITS[rest]
        return None
    total = 0
    section = 0
    number = 0
    saw = False
    for ch in s:
        if ch in DIGITS:
            number = DIGITS[ch]
            saw = True
        elif ch in MULT:
            mult = MULT[ch]
            if ch == "万":
                section = (section + number) * mult
                total += section
                section = 0
                number = 0
            else:
                if number == 0:
                    number = 1
                section += number * mult
                number = 0
            saw = True
        else:
            return None
    if not saw:
        return None
    return total + section + number


def normalize_numerals(text: str) -> str:
    out = []
    i = 0
    n = len(text)
    while i < n:
        if text[i] in NUM_CHARS:
            j = i
            while j < n and text[j] in NUM_CHARS:
                j += 1
            is_unit = j < n and text[j] in UNITS
            port_after = j < n and text[j] in "电光网" and j + 1 < n and (text[j + 1] == "口" or text[j + 1] in NUM_CHARS)
            if is_unit or port_after:
                k = i
                while k > 0 and (text[k - 1] == " " or text[k - 1] in "，,;；:："):
                    k -= 1
                prev = text[k - 1] if k > 0 else ""
                run = text[i:j]
                if prev == "上":
                    approx_before = any(c in run for c in "百千万十")
                else:
                    approx_before = bool(prev) and prev in "几数约近超多成余"
                lone_nienser = text[i] in "廿卅" and j - i == 1
                if not approx_before and not lone_nienser:
                    val = parse_cn_number(text[i:j])
                    if val is not None and val > 0:
                        if is_unit:
                            out.append(str(val) + text[j])
                            i = j + 1
                        else:
                            out.append(str(val))
                            i = j
                        continue
            out.append(text[i:j])
            i = j
        else:
            out.append(text[i])
            i += 1
    return "".join(out)


def normalize_pre(text: str) -> str:
    # 全角 ASCII / 全角空格 → 半角
    chars = []
    for ch in text:
        code = ord(ch)
        if code == 0x3000:
            chars.append(" ")
        elif 0xFF01 <= code <= 0xFF5E and ch not in "，；：。！？（）【】《》「」『』“”‘’、":
            chars.append(chr(code - 0xFEE0))
        else:
            chars.append(ch)
    s = "".join(chars)
    s = s.replace("\r", "，").replace("\n", "，").replace("\t", " ")
    # 去掉中文字符相邻/数字与中文之间的空格；ASCII 词间空格保留
    def cjk(ch: str) -> bool:
        return "\u4e00" <= ch <= "\u9fff"
    out = []
    for i, ch in enumerate(s):
        if ch == " ":
            prev = s[i - 1] if i > 0 else ""
            nxt = s[i + 1] if i + 1 < len(s) else ""
            if (prev and (cjk(prev) or prev.isdigit())) or (nxt and (cjk(nxt) or nxt.isdigit())):
                continue
        out.append(ch)
    s = "".join(out).strip()
    s = normalize_numerals(s)
    # 24电4光 → 24电口4光口（只认紧邻的 数字+电+数字+光）
    s = re.sub(r"(\d+)电(\d+)光", r"\1电口\2光口", s)
    return s


def apply_char_entries(text: str, char_map: dict[str, str], max_passes: int = 3) -> str:
    for _ in range(max_passes):
        out = []
        changed = False
        for ch in text:
            repl = char_map.get(ch)
            if repl is not None and repl != ch:
                out.append(repl)
                changed = True
            else:
                out.append(ch)
        text = "".join(out)
        if not changed:
            break
    return text


def apply_literal_entries(text: str, entries: list[tuple[str, str, int]], max_passes: int = 3) -> str:
    """长串优先、从左到右单次扫描；最多 3 轮直到稳定。entries 已按 from 长度降序。"""
    for _ in range(max_passes):
        out = []
        i = 0
        changed = False
        n = len(text)
        while i < n:
            matched = False
            for frm, to, _w in entries:
                if frm and text.startswith(frm, i):
                    out.append(to)
                    i += len(frm)
                    changed = True
                    matched = True
                    break
            if not matched:
                out.append(text[i])
                i += 1
        text = "".join(out)
        if not changed:
            break
    return text


def load_model(path: pathlib.Path) -> tuple[list[tuple[str, str, int]], list[tuple[str, str, int]]]:
    blob = path.read_bytes()
    if blob[:8] != MAGIC:
        raise SystemExit("模型 magic 不符")
    version, count = struct.unpack_from("<II", blob, 8)
    if version != FORMAT_VERSION:
        raise SystemExit(f"模型版本不符: {version}")
    off = 16
    char_entries, lit_entries = [], []
    for _ in range(count):
        kind, weight, flen, tlen = struct.unpack_from("<IIII", blob, off)
        off += 16
        frm = blob[off:off + flen].decode("utf-8"); off += flen
        to = blob[off:off + tlen].decode("utf-8"); off += tlen
        (char_entries if kind == 0 else lit_entries).append((frm, to, weight))
    if off != len(blob):
        raise SystemExit("模型尾部有多余字节")
    return char_entries, lit_entries


def normalize(text: str, char_map: dict[str, str], lit_entries: list[tuple[str, str, int]]) -> str:
    s = normalize_pre(text)
    s = apply_char_entries(s, char_map)
    s = apply_literal_entries(s, lit_entries)
    return s


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--train", required=True)
    ap.add_argument("--val")
    ap.add_argument("--out", required=True)
    ap.add_argument("--metrics-out")
    args = ap.parse_args()

    train_path = pathlib.Path(args.train)
    if not train_path.is_absolute():
        train_path = ROOT / train_path
    rows = [json.loads(l) for l in train_path.read_text(encoding="utf-8").splitlines() if l.strip()]
    counts: Counter[tuple[int, str, str]] = Counter()
    for row in rows:
        for ed in row.get("edits", []):
            frm, to = ed.get("from", ""), ed.get("to", "")
            kind = ed.get("kind", "literal")
            if not frm or frm == to:
                continue
            if kind == "char" and len(frm) == 1 and len(to) == 1:
                k = 0
            else:
                k = 1
            counts[(k, frm, to)] += 1

    # 保序：char 先按 from 字节序；literal 按 (from 长度降序, from, to)
    char_items = sorted([(frm, to, w) for (k, frm, to), w in counts.items() if k == 0], key=lambda x: (x[0], x[1]))
    lit_items = sorted([(frm, to, w) for (k, frm, to), w in counts.items() if k == 1], key=lambda x: (-len(x[0]), x[0], x[1]))
    char_map = {frm: to for frm, to, _ in char_items}
    # 防止 char map 把规范句改坏：用训练目标文本做幂等检查（由外部 gate 再做一次）
    out_path = pathlib.Path(args.out)
    if not out_path.is_absolute():
        out_path = ROOT / out_path
    out_path.parent.mkdir(parents=True, exist_ok=True)
    entries = [(0, frm, to, w) for frm, to, w in char_items] + [(1, frm, to, w) for frm, to, w in lit_items]
    blob = bytearray(MAGIC + struct.pack("<II", FORMAT_VERSION, len(entries)))
    for kind, frm, to, weight in entries:
        fb, tb = frm.encode("utf-8"), to.encode("utf-8")
        blob += struct.pack("<IIII", kind, weight, len(fb), len(tb)) + fb + tb
    out_path.write_bytes(bytes(blob))
    sha = hashlib.sha256(bytes(blob)).hexdigest()

    metrics = {
        "model_version": MODEL_VERSION,
        "model_sha256": sha,
        "model_bytes": len(blob),
        "format_version": FORMAT_VERSION,
        "train_rows": len(rows),
        "char_entries": len(char_items),
        "literal_entries": len(lit_items),
        "entries": len(entries),
        "max_weight": max([w for _, _, w in char_items + lit_items], default=0),
        "top_literal_entries": [{"from": f, "to": t, "weight": w} for f, t, w in lit_items[:20]],
    }
    if args.val:
        val_path = pathlib.Path(args.val)
        if not val_path.is_absolute():
            val_path = ROOT / val_path
        vals = [json.loads(l) for l in val_path.read_text(encoding="utf-8").splitlines() if l.strip()]
        exact = 0
        for row in vals:
            pred = normalize(row["source_text"], char_map, lit_items)
            if pred == row["target_text"]:
                exact += 1
        canonical_bad = []
        for target in sorted({r["target_text"] for r in vals + rows}):
            if normalize(target, char_map, lit_items) != target:
                canonical_bad.append(target)
        metrics["val_rows"] = len(vals)
        metrics["val_exact_target"] = exact
        metrics["val_exact_target_rate"] = round(exact / len(vals), 4) if vals else None
        metrics["canonical_idempotence_bad"] = len(canonical_bad)
        metrics["canonical_idempotence_samples"] = canonical_bad[:5]
        if canonical_bad:
            print("CANONICAL_NOT_IDEMPOTENT", canonical_bad[:5], file=sys.stderr)
            return 1
    print(json.dumps(metrics, ensure_ascii=False, indent=2))
    if args.metrics_out:
        mp = pathlib.Path(args.metrics_out)
        mp.parent.mkdir(parents=True, exist_ok=True)
        mp.write_text(json.dumps(metrics, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())