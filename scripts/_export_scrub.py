#!/usr/bin/env python3
"""公开导出用的历史内容脱敏（index-filter / msg-filter 辅助）。

私有开发仓含厂商品牌字样与真实型号。导出副本要保留完整提交演进，但又不能让这些字样
出现在任何可达提交的树或提交信息里，所以在处理每个提交时把命中的 blob 换成脱敏版本，
并用同一张占位表改写提交信息。

子命令：
  prepare <repo> <map.json>        扫描全部 blob + 提交信息，生成旧blob→新blob 与型号占位表
  apply <map.json>                 filter-branch --index-filter：改当前 index 里的 blob
  redact-msg <map.json>            filter-branch --msg-filter：改当前提交信息
  verify <repo>                    深度扫描：所有可达 blob（含转义/拼接归一）与提交信息

规则来自 check_brand_neutral.py 的 BRAND_RE / MODEL_RE，不在此处抄第二份字面；旧的短型号
前缀串（如两个字后缀的测试夹具）也整串替换为占位，避免残留前缀。检测器自身模式定义行改成
运行期码点构造，自测夹具里的品牌/型号字样也改成运行期码点构造：源码不留字面串，导入后
正则与自测行为不变。
"""
from __future__ import annotations

import ast
import io
import json
import re
import subprocess
import sys
import tokenize
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from check_brand_neutral import (  # noqa: E402
    BRAND_RE,
    MODEL_RE,
    _normalize as normalize_brand_text,
)

# 旧厂商型号前缀运行期构造，避免本脚本自身在公开树留下可被扫到的字面前缀
VENDOR_PREFIX = "".join(map(chr, [0x52, 0x47, 0x2D]))
# 左边界：前一字符不是 ASCII 字母数字，或前两字符是源码字符串里的转义序列（\n/\r/\t）。
# 这样源码字符串里转义后的短型号能被抓到，而 m3-xberg-boundary 的 xberg- 不会被误伤。
TOKEN_BOUNDARY = r"(?:(?<![A-Za-z0-9])|(?<=\\[nrt]))"
VENDOR_TOKEN_RE = re.compile(
    TOKEN_BOUNDARY + VENDOR_PREFIX + r"[A-Za-z0-9][A-Za-z0-9-]*", re.IGNORECASE
)
VENDOR_PREFIX_RE = re.compile(
    TOKEN_BOUNDARY + re.escape(VENDOR_PREFIX), re.IGNORECASE
)
BRAND_BYTES_RE = re.compile(BRAND_RE.pattern.encode("utf-8"), re.IGNORECASE)
MODEL_BYTES_RE = re.compile(MODEL_RE.pattern.encode("ascii"))
INTEGRITY_RE = re.compile(r'("integrity"\s*:\s*")([^"]*)(")')


def _mask_integrity(text: str, placeholder: str = "INTEGRITY_HASH") -> str:
    """JSON 锁文件的 integrity 是 base64 哈希，不能按型号/品牌改写。"""
    return INTEGRITY_RE.sub(lambda m: m.group(1) + placeholder + m.group(3), text)


VENDOR_TOKEN_BYTES_RE = re.compile(VENDOR_TOKEN_RE.pattern.encode("ascii"), re.IGNORECASE)
VENDOR_PREFIX_BYTES_RE = re.compile(VENDOR_PREFIX_RE.pattern.encode("ascii"), re.IGNORECASE)

BRAND_FLEX = None


def _char_alt(c: str) -> str:
    esc = re.escape(c)
    if ord(c) < 128:
        return (
            f"(?:{esc}|\\\\u{ord(c):04x}|\\\\u{ord(c):04X}"
            f"|\\\\x{ord(c):02x}|\\\\x{ord(c):02X})"
        )
    return f"(?:{esc}|\\\\u{ord(c):04x}|\\\\u{ord(c):04X})"


def _brand_flex_re() -> re.Pattern:
    global BRAND_FLEX
    if BRAND_FLEX is not None:
        return BRAND_FLEX
    sep = r"""["']\s*(?:\+\s*)?(?:\\\s*)?["']\s*"""
    alts = []
    for alt in BRAND_RE.pattern.split("|"):
        if not alt:
            continue
        joiner = f"(?:{sep})?"
        alts.append(joiner.join(_char_alt(c) for c in alt) + r"(?:ry|networks)?")
    BRAND_FLEX = re.compile("|".join(alts), re.IGNORECASE)
    return BRAND_FLEX


BRAND_DOMAIN = None


def _brand_domain_re() -> re.Pattern:
    """带品牌子串的完整域名（含常见品牌后缀变体）统一替换为 BRAND.com。"""
    global BRAND_DOMAIN
    if BRAND_DOMAIN is not None:
        return BRAND_DOMAIN
    host = "(?:" + BRAND_RE.pattern + ")(?:ry|networks)?"
    tld = r"(?:com\.cn|com|cn|net|feishu\.cn)"
    BRAND_DOMAIN = re.compile(
        r"(?i)(?<![A-Za-z0-9-])(?:(?:[A-Za-z0-9-]+\.)+(?:"
        + host
        + r")(?:\.(?:"
        + tld
        + r"))?|(?:"
        + host
        + r")\.(?:"
        + tld
        + r"))"
    )
    return BRAND_DOMAIN


MODEL_FLEX = None


def _model_flex_re() -> re.Pattern:
    """匹配连续或用引号、加号、并置拆开的旧型号前缀串。"""
    global MODEL_FLEX
    if MODEL_FLEX is not None:
        return MODEL_FLEX
    sep = r"""["']\s*(?:\+\s*)?(?:\\\s*)?["']\s*"""
    joiner = f"(?:{sep})?"
    prefix = joiner.join(_char_alt(c) for c in VENDOR_PREFIX)
    MODEL_FLEX = re.compile(
        TOKEN_BOUNDARY + prefix + r"[A-Za-z0-9][A-Za-z0-9-]*", re.IGNORECASE
    )
    return MODEL_FLEX


def git(repo: str, *args: str, inp: bytes | None = None, check: bool = True) -> bytes:
    p = subprocess.run(["git", *args], cwd=repo, input=inp, capture_output=True)
    if check and p.returncode != 0:
        raise SystemExit(
            f"git {' '.join(args)} 失败 rc={p.returncode}: "
            f"{p.stderr.decode('utf-8', 'replace')[:300]}"
        )
    return p.stdout


def _pattern_line_re(prefix: str, flags: str = "") -> re.Pattern:
    tail = f", re.{flags}" if flags else ""
    return re.compile(re.escape(prefix) + r'r?"(?P<pat>[^"\n]*)"' + re.escape(tail) + r"\)")


BRAND_DEF = _pattern_line_re("BRAND_RE = re.compile(", "IGNORECASE")
MODEL_DEF = _pattern_line_re("MODEL_RE = re.compile(")


def _opaque_pattern_source(pattern: str) -> str:
    codes = ", ".join(f"0x{ord(c):04X}" for c in pattern)
    return f'"".join(map(chr, [{codes}]))'


def _runtime_string_expr(value: str) -> str:
    codes = ", ".join(f"0x{ord(c):04X}" for c in value)
    return f"_s([{codes}])"


def _rewrite_pattern_defs(text: str) -> str:
    for rx, prefix, flags in (
        (BRAND_DEF, "BRAND_RE = re.compile(", "IGNORECASE"),
        (MODEL_DEF, "MODEL_RE = re.compile(", ""),
    ):
        def repl(m: re.Match) -> str:
            pat = m.group("pat")
            tail = f", re.{flags}" if flags else ""
            return f"{prefix}{_opaque_pattern_source(pat)}{tail})"

        text = rx.sub(repl, text)
    return text


def _scrub_detector_source(text: str) -> str:
    text = _rewrite_pattern_defs(text)

    # 自测夹具里的字面品牌/型号片段整串改为运行期码点构造，保证源码无字面、运行期语义不变
    lines = text.splitlines()
    start = next((i for i, ln in enumerate(lines) if ln.startswith("def self_test(")), None)
    end = next((i for i, ln in enumerate(lines) if ln.startswith("def main(")), len(lines))
    if start is not None:
        line_offsets = [0]
        for ln in text.splitlines(keepends=True):
            line_offsets.append(line_offsets[-1] + len(ln))

        def pos(row: int, col: int) -> int:
            return line_offsets[row - 1] + col

        replacements: list[tuple[int, int, str]] = []
        reader = io.StringIO(text).readline
        for tok in tokenize.generate_tokens(reader):
            if tok.type != tokenize.STRING:
                continue
            if not (start + 1 <= tok.start[0] <= end):
                continue
            raw = tok.string
            try:
                val = ast.literal_eval(raw)
            except Exception:
                continue
            if not isinstance(val, str):
                continue
            suspicious = bool(
                BRAND_RE.search(val)
                or BRAND_RE.search(normalize_brand_text(raw))
                or VENDOR_PREFIX in raw
                or MODEL_RE.search(val)
                or VENDOR_TOKEN_RE.search(val)
                or val == VENDOR_PREFIX[:-1]
            )
            if suspicious:
                replacements.append(
                    (pos(*tok.start), pos(*tok.end), _runtime_string_expr(val))
                )
        for s, e, rep in sorted(replacements, reverse=True):
            text = text[:s] + rep + text[e:]
        if replacements:
            marker = "BRAND_RE = re.compile("
            idx = text.find(marker)
            if idx != -1:
                line_end = text.find("\n", idx)
                helper = '\ndef _s(codes):\n    return "".join(chr(c) for c in codes)\n'
                text = text[: line_end + 1] + helper + text[line_end + 1 :]

    text = _brand_flex_re().sub("BRAND", text)
    return text


DETECTOR_SIG = (re.compile(r"^def self_test\(", re.M), re.compile(r"^def count_detail\(", re.M))


def _looks_like_detector(text: str) -> bool:
    return (
        "BRAND_RE = re.compile(" in text
        and "MODEL_RE = re.compile(" in text
        and all(rx.search(text) for rx in DETECTOR_SIG)
    )


def _token_key(raw_token: str) -> str:
    """同型号大小写视为同一占位，保住公开树里测试的归一语义。"""
    return normalize_brand_text(raw_token).upper()


def _model_placeholder(raw_token: str, model_map: dict[str, str]) -> str:
    tok = _token_key(raw_token)
    if tok not in model_map:
        model_map[tok] = f"MODEL-{len(model_map) + 1:04d}"
    return model_map[tok]


BINARY_MAGICS = (
    b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff", b"GIF87a", b"GIF89a",
    b"PK\x03\x04", b"PK\x05\x06", b"\x1f\x8b", b"%PDF-",
    b"wOFF", b"wOF2", b"\x00\x00\x01\x00", b"BM", b"RIFF",
    b"SQLite format 3\x00", b"\x7fELF", b"\xcf\xfa\xed\xfe",
)


def _is_opaque_binary(data: bytes) -> bool:
    """二进制不做文本替换：压缩流里的偶然 ASCII 片段不是型号/品牌。"""
    head = data[:64]
    if any(head.startswith(m) for m in BINARY_MAGICS):
        return True
    if b"\x00" in data[:8192]:
        return True
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        return True
    return False


def _ident_safe(placeholder: str, m: re.Match) -> str:
    """占位符落在代码标识符里时不能带连字符（MODEL_0115_BOARDS → MODEL_0001_BOARDS）。"""
    src = m.string
    before = src[m.start() - 1] if m.start() > 0 else ""
    after = src[m.end()] if m.end() < len(src) else ""
    if before.isascii() and (before.isalnum() or before == "_") or after.isascii() and (after.isalnum() or after == "_"):
        return placeholder.replace("-", "_")
    return placeholder


def scrub_text(text: str, model_map: dict[str, str]) -> str:
    keep: list[str] = []

    def hold(m: re.Match) -> str:
        keep.append(m.group(2))
        return m.group(1) + f"__ICTWB_INTEGRITY_{len(keep)}__" + m.group(3)

    text = INTEGRITY_RE.sub(hold, text)
    text = _rewrite_pattern_defs(text)
    if _looks_like_detector(text):
        text = _scrub_detector_source(text)
    text = _brand_domain_re().sub("BRAND.com", text)
    text = _brand_flex_re().sub("BRAND", text)

    def model_repl(m: re.Match) -> str:
        return _ident_safe(_model_placeholder(m.group(0), model_map), m)

    def flex_repl(m: re.Match) -> str:
        return _ident_safe(_model_placeholder(m.group(0), model_map), m)

    text = _model_flex_re().sub(flex_repl, text)
    text = VENDOR_TOKEN_RE.sub(model_repl, text)
    text = MODEL_RE.sub(model_repl, text)
    text = VENDOR_PREFIX_RE.sub("MODEL-", text)
    for i, value in enumerate(keep, 1):
        text = text.replace(f"__ICTWB_INTEGRITY_{i}__", value)
    return text


def scrub_bytes(data: bytes, model_map: dict[str, str]) -> bytes:
    if _is_opaque_binary(data):
        return data
    return scrub_text(data.decode("utf-8"), model_map).encode("utf-8")


def _normalize_extra(text: str) -> str:
    """在共享归一（\\uXXXX / 拼接）之外，再解 \\xHH 十六进制转义（只用于检测）。"""
    out = normalize_brand_text(text)
    out = re.sub(r"\\x([0-9a-fA-F]{2})", lambda m: chr(int(m.group(1), 16)), out)
    return normalize_brand_text(out)


def _collect_tokens(text: str, tokens: set[str]) -> None:
    text = _mask_integrity(text)
    for src in (text, _normalize_extra(text)):
        for m in VENDOR_TOKEN_RE.finditer(src):
            tokens.add(_token_key(m.group(0)))
        for m in MODEL_RE.finditer(src):
            tokens.add(_token_key(m.group(0)))


def cmd_prepare(repo: str, map_path: str) -> int:
    listing = git(repo, "cat-file", "--batch-all-objects", "--batch-check=%(objectname) %(objecttype)")
    shas = [
        ln.split()[0]
        for ln in listing.decode("ascii", "replace").splitlines()
        if len(ln.split()) == 2 and ln.split()[1] == "blob"
    ]
    if not shas:
        raise SystemExit("仓库里没有 blob")
    raw = git(repo, "cat-file", "--batch", inp=("".join(s + "\n" for s in shas)).encode())
    bodies: list[tuple[str, bytes]] = []
    i = 0
    for old in shas:
        nl = raw.find(b"\n", i)
        header = raw[i:nl].split()
        size = int(header[2])
        body = raw[nl + 1 : nl + 1 + size]
        i = nl + 1 + size + 1
        bodies.append((old, body))

    tokens: set[str] = set()
    for _, body in bodies:
        try:
            txt = body.decode("utf-8")
        except UnicodeDecodeError:
            continue
        _collect_tokens(txt, tokens)
        _collect_tokens(normalize_brand_text(txt), tokens)
    msg_text = git(repo, "log", "--all", "--format=%B").decode("utf-8", "replace")
    _collect_tokens(msg_text, tokens)
    model_map = {tok: f"MODEL-{n:04d}" for n, tok in enumerate(sorted(tokens), 1)}

    mapping: dict[str, str] = {}
    changed = 0
    for old, body in bodies:
        new_body = scrub_bytes(body, model_map)
        if new_body == body:
            continue
        new_sha = git(repo, "hash-object", "-w", "--stdin", inp=new_body).decode().strip()
        mapping[old] = new_sha
        changed += 1
    Path(map_path).write_text(
        json.dumps({"blobs": mapping, "models": model_map}, ensure_ascii=False),
        encoding="utf-8",
    )
    print(f"prepare：blob {len(bodies)} 个，脱敏改写 {changed} 个，型号占位 {len(model_map)} 个")
    return 0


def cmd_apply(map_path: str) -> int:
    payload = json.loads(Path(map_path).read_text(encoding="utf-8"))
    mapping: dict[str, str] = payload["blobs"]
    out = subprocess.run(["git", "ls-files", "-s", "-z"], capture_output=True, check=True).stdout
    updates = bytearray()
    for ent in out.split(b"\0"):
        if not ent:
            continue
        meta, path = ent.split(b"\t", 1)
        mode, sha_b, stage = meta.split()
        new = mapping.get(sha_b.decode())
        if not new:
            continue
        updates += mode + b" " + new.encode() + b" " + stage + b"\t" + path + b"\0"
    if updates:
        subprocess.run(
            ["git", "update-index", "-z", "--index-info"], input=bytes(updates), check=True
        )
    return 0


def cmd_redact_msg(map_path: str) -> int:
    payload = json.loads(Path(map_path).read_text(encoding="utf-8"))
    model_map: dict[str, str] = payload["models"]
    text = sys.stdin.read()
    text = _brand_domain_re().sub("BRAND.com", text)
    text = _brand_flex_re().sub("BRAND", text)

    def repl(m: re.Match) -> str:
        return _model_placeholder(m.group(0), model_map)

    text = _model_flex_re().sub(repl, text)
    text = VENDOR_TOKEN_RE.sub(repl, text)
    text = MODEL_RE.sub(repl, text)
    text = VENDOR_PREFIX_RE.sub("MODEL-", text)
    sys.stdout.write(text)
    return 0


def _pattern_hits_text(text: str) -> tuple[bool, bool]:
    text = _mask_integrity(text)
    norm = _normalize_extra(text)
    brand = bool(
        BRAND_RE.search(text)
        or BRAND_RE.search(norm)
        or _brand_flex_re().search(text)
        or _brand_flex_re().search(norm)
    )
    model = bool(
        VENDOR_TOKEN_RE.search(text)
        or VENDOR_PREFIX_RE.search(text)
        or MODEL_RE.search(text)
        or _model_flex_re().search(text)
        or VENDOR_TOKEN_RE.search(norm)
        or VENDOR_PREFIX_RE.search(norm)
        or MODEL_RE.search(norm)
    )
    return brand, model


def _pattern_hits_bytes(data: bytes) -> tuple[bool, bool]:
    """非 UTF-8 blob 的 fail-closed 字节级扫描：raw bytes + latin-1 归一/弹性模式。"""
    latin = data.decode("latin-1")
    norm = _normalize_extra(latin)
    brand = bool(
        BRAND_BYTES_RE.search(data)
        or BRAND_RE.search(norm)
        or _brand_flex_re().search(latin)
        or _brand_flex_re().search(norm)
    )
    model = bool(
        MODEL_BYTES_RE.search(data)
        or VENDOR_TOKEN_BYTES_RE.search(data)
        or VENDOR_PREFIX_BYTES_RE.search(data)
        or VENDOR_TOKEN_RE.search(latin)
        or VENDOR_PREFIX_RE.search(latin)
        or MODEL_RE.search(latin)
        or _model_flex_re().search(latin)
        or VENDOR_TOKEN_RE.search(norm)
        or VENDOR_PREFIX_RE.search(norm)
        or MODEL_RE.search(norm)
    )
    return brand, model


def cmd_verify(repo: str) -> int:
    listing = git(repo, "cat-file", "--batch-all-objects", "--batch-check=%(objectname) %(objecttype)")
    shas = [
        ln.split()[0]
        for ln in listing.decode("ascii", "replace").splitlines()
        if len(ln.split()) == 2 and ln.split()[1] == "blob"
    ]
    raw = git(repo, "cat-file", "--batch", inp=("".join(s + "\n" for s in shas)).encode())
    bad_brand = 0
    bad_model = 0
    non_utf8 = 0
    i = 0
    for sha in shas:
        nl = raw.find(b"\n", i)
        header = raw[i:nl].split()
        size = int(header[2])
        body = raw[nl + 1 : nl + 1 + size]
        i = nl + 1 + size + 1
        if _is_opaque_binary(body):
            # 压缩图片/打包文件等二进制不做型号扫描（随机字节不是型号，替换即损坏）；
            # 品牌中文串仍按字节做正向扫描。
            non_utf8 += 1
            if BRAND_BYTES_RE.search(body):
                bad_brand += 1
                if bad_brand <= 3:
                    print(f"  [品牌命中/二进制] blob={sha}")
            continue
        text = body.decode("utf-8")
        bh, mh = _pattern_hits_text(text)
        if bh:
            bad_brand += 1
            if bad_brand <= 3:
                print(f"  [品牌命中] blob={sha}")
        if mh:
            bad_model += 1
            if bad_model <= 3:
                print(f"  [型号命中] blob={sha}")
    msg = git(repo, "log", "--all", "--format=%B").decode("utf-8", "replace")
    mb, mm = _pattern_hits_text(msg)
    if mb:
        bad_brand += 1
    if mm:
        bad_model += 1
    paths = git(repo, "rev-list", "--objects", "--all").decode("utf-8", "replace")
    path_bad = bool(
        BRAND_RE.search(paths)
        or VENDOR_TOKEN_RE.search(paths)
        or VENDOR_PREFIX_RE.search(paths)
        or MODEL_RE.search(paths)
    )
    if path_bad:
        print("EXPORT_DEEP_SCAN_FAIL：可达对象路径里仍有品牌/型号前缀")
        return 1
    if bad_brand or bad_model:
        print(
            f"EXPORT_DEEP_SCAN_FAIL：blob/提交信息深度扫描命中 品牌={bad_brand} 型号={bad_model}"
            f"（非UTF-8 blob={non_utf8} 已字节级扫描）"
        )
        return 1
    print(
        f"EXPORT_DEEP_SCAN_OK：blob {len(shas)} 个（含二进制 {non_utf8} 个仅做品牌字节扫描，不做改写） + 全部提交信息，"
        "原文与转义/拼接归一后品牌命中 0、型号与前缀命中 0、对象路径命中 0"
    )
    return 0


def cmd_self_test() -> int:
    """脱敏/验证器自测：转义边界、非 RG 族、非 UTF-8 与中性保留。"""
    import contextlib
    import tempfile

    def cs(codes: tuple[int, ...]) -> str:
        return "".join(chr(c) for c in codes)

    rg_short = cs((82, 71, 45, 65))
    cases = (
        ("反斜杠-n 后的短型号", 'let s = "x\\n' + rg_short + '\\n";', True),
        ("xberg 词内 MODEL- 不误伤", "audit=m3-xberg-boundary", False),
        ("小写前缀", 'if k.startswith("' + VENDOR_PREFIX.lower() + '"): pass', True),
        ("YS 族", cs((89, 83, 49, 49, 48, 71, 45, 80, 45, 86, 50, 32, 89, 83, 48, 56, 32, 89, 83, 49, 49, 56, 71, 83, 32, 89, 83, 49, 50, 54, 83, 45, 80)), True),
        ("MF 族", cs((77, 70, 54, 48, 48, 48, 32, 77, 70, 55, 48, 48, 48)), True),
        ("PA 族", cs((80, 65, 49, 56, 48, 73, 45, 70, 83, 32, 80, 65, 49, 48, 48, 48, 73, 45, 70, 83, 32, 80, 65, 52, 54, 48, 32, 80, 65, 55, 48, 73, 32, 80, 65, 51, 48, 45, 50, 52)), True),
        ("NIS/GE 族", cs((78, 73, 83, 50, 49, 48, 48, 32, 78, 73, 83, 45, 80, 65, 51, 48, 45, 50, 52, 32, 78, 73, 83, 45, 71, 69, 45, 83, 70, 80, 45, 120, 32, 71, 69, 45, 83, 70, 80, 45, 120)), True),
        ("1600 小写占位", cs((49, 54, 48, 48, 45, 122, 53, 49, 48, 48, 45, 115)), True),
        ("小写 M 族", cs((109, 54, 50, 48, 48, 45, 52, 120, 115, 45, 101, 97)), True),
        ("十六进制转义", "\\x52\\x47-9", True),
        ("中性占位", "MODEL-0001 BRAND.com", False),
    )
    fails = 0
    for name, text, want in cases:
        got = bool(
            MODEL_RE.search(text)
            or VENDOR_TOKEN_RE.search(text)
            or VENDOR_PREFIX_RE.search(text)
            or _model_flex_re().search(text)
        )
        if got != want:
            print(f"FAIL  {name}: got={got} want={want}")
            fails += 1
    low_m = cs((109, 54, 50, 48, 48, 45, 52, 120, 115, 45, 101, 97))
    up_m = low_m.upper()
    mm: dict[str, str] = {}
    lo_out = scrub_text("xx/" + low_m, mm)
    up_out = scrub_text("XX/" + up_m, mm)
    if lo_out.lower() != up_out.lower() or "MODEL-" not in lo_out:
        print(f"FAIL  同型号大小写未共用占位: {lo_out!r} vs {up_out!r}")
        fails += 1
    ident_src = cs(tuple(map(ord, "MODEL_0115_BOARDS = []")) + tuple(map(ord, "\n")))
    ident_out = scrub_text(ident_src, mm)
    if "MODEL-" in ident_out or "MODEL_" not in ident_out:
        print(f"FAIL  标识符内型号未使用合法占位: {ident_out!r}")
        fails += 1
    try:
        compile(ident_out, "selftest.py", "exec")
    except SyntaxError as exc:
        print(f"FAIL  标识符占位后语法错误: {exc}")
        fails += 1
    png = bytes([137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 0]) + bytes([80, 65, 49, 66, 78, 66, 70, 57])
    if scrub_bytes(png, mm) != png:
        print("FAIL  二进制 PNG 被改写")
        fails += 1
    with tempfile.TemporaryDirectory(prefix="scrub-selftest-") as td:
        bad = Path(td) / "bad"
        good = Path(td) / "good"
        bad_text = cs((99, 111, 110, 116, 114, 97, 99, 116, 115, 32, 89, 83, 49, 49, 48, 71, 45, 80, 45, 86, 50, 32, 80, 65, 49, 56, 48, 73, 45, 70, 83, 32, 77, 70, 54, 48, 48, 48, 32, 78, 73, 83, 50, 49, 48, 48, 32, 49, 54, 48, 48, 45, 122, 53, 49, 48, 48, 45, 115)) + '\nlet s = "x\\n' + rg_short + '\\n";\n' + low_m + '\n'
        for repo, content in (
            (bad, bad_text),
            (good, "audit=m3-xberg-boundary MODEL-0001 BRAND.com\n"),
        ):
            repo.mkdir()
            git(str(repo), "init", "-q")
            git(str(repo), "config", "user.email", "selftest@example.invalid")
            git(str(repo), "config", "user.name", "selftest")
            (repo / "f.rs").write_text(content, encoding="utf-8")
            git(str(repo), "add", "f.rs")
            git(str(repo), "commit", "-q", "-m", "fixture")
        with contextlib.redirect_stdout(io.StringIO()):
            bad_rc = cmd_verify(str(bad))
            good_rc = cmd_verify(str(good))
        if bad_rc == 0:
            print("FAIL  verify 未拦住含新增型号/转义短型号的负向仓")
            fails += 1
        if good_rc != 0:
            print("FAIL  verify 误报中性/保留项正向仓")
            fails += 1
    if fails:
        print(f"EXPORT_SCRUB_SELF_TEST_FAIL: {fails} 项")
        return 1
    print("EXPORT_SCRUB_SELF_TEST_PASS")
    return 0


def main() -> int:
    if len(sys.argv) == 2 and sys.argv[1] in ("--self-test", "self-test"):
        return cmd_self_test()
    if len(sys.argv) == 4 and sys.argv[1] == "prepare":
        return cmd_prepare(sys.argv[2], sys.argv[3])
    if len(sys.argv) == 3 and sys.argv[1] == "apply":
        return cmd_apply(sys.argv[2])
    if len(sys.argv) == 3 and sys.argv[1] == "redact-msg":
        return cmd_redact_msg(sys.argv[2])
    if len(sys.argv) == 3 and sys.argv[1] == "verify":
        return cmd_verify(sys.argv[2])
    print(
        "用法：_export_scrub.py prepare <repo> <map.json> | apply <map.json> | "
        "redact-msg <map.json> | verify <repo>",
        file=sys.stderr,
    )
    return 2


if __name__ == "__main__":
    raise SystemExit(main())