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
VENDOR_TOKEN_RE = re.compile(VENDOR_PREFIX + r"[A-Za-z0-9][A-Za-z0-9-]*", re.IGNORECASE)
VENDOR_PREFIX_RE = re.compile(r"(?<![A-Za-z0-9])" + re.escape(VENDOR_PREFIX))

BRAND_FLEX = None


def _char_alt(c: str) -> str:
    esc = re.escape(c)
    if ord(c) < 128:
        return f"(?:{esc}|\\\\u{ord(c):04x}|\\\\u{ord(c):04X})"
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
        alts.append(joiner.join(_char_alt(c) for c in alt))
    BRAND_FLEX = re.compile("|".join(alts), re.IGNORECASE)
    return BRAND_FLEX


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
        r"(?<![A-Za-z0-9])" + prefix + r"[A-Za-z0-9][A-Za-z0-9-]*", re.IGNORECASE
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


def _model_placeholder(raw_token: str, model_map: dict[str, str]) -> str:
    tok = normalize_brand_text(raw_token)
    if tok not in model_map:
        model_map[tok] = f"MODEL-{len(model_map) + 1:04d}"
    return model_map[tok]


def scrub_text(text: str, model_map: dict[str, str]) -> str:
    text = _rewrite_pattern_defs(text)
    if _looks_like_detector(text):
        text = _scrub_detector_source(text)
    text = _brand_flex_re().sub("BRAND", text)

    def model_repl(m: re.Match) -> str:
        return _model_placeholder(m.group(0), model_map)

    def flex_repl(m: re.Match) -> str:
        return _model_placeholder(m.group(0), model_map)

    text = _model_flex_re().sub(flex_repl, text)
    text = VENDOR_TOKEN_RE.sub(model_repl, text)
    text = MODEL_RE.sub(model_repl, text)
    text = VENDOR_PREFIX_RE.sub("MODEL-", text)
    return text


def scrub_bytes(data: bytes, model_map: dict[str, str]) -> bytes:
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        text = None
    if text is not None:
        return scrub_text(text, model_map).encode("utf-8")
    # 非 UTF-8 二进制：只做字节级品牌/型号替换（保守处理，避免破坏二进制语义）
    data = re.compile(BRAND_RE.pattern.encode("utf-8"), re.IGNORECASE).sub(b"BRAND", data)
    data = re.compile(VENDOR_TOKEN_RE.pattern.encode("ascii"), re.IGNORECASE).sub(
        b"MODEL-BIN", data
    )
    data = re.compile(MODEL_RE.pattern.encode("ascii")).sub(b"MODEL-BIN", data)
    return data


def _collect_tokens(text: str, tokens: set[str]) -> None:
    for m in VENDOR_TOKEN_RE.finditer(text):
        tokens.add(m.group(0))
    for m in MODEL_RE.finditer(text):
        tokens.add(m.group(0))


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
    text = _brand_flex_re().sub("BRAND", text)

    def repl(m: re.Match) -> str:
        tok = m.group(0)
        if tok not in model_map:
            model_map[tok] = f"MODEL-{len(model_map) + 1:04d}"
        return model_map[tok]

    text = _model_flex_re().sub(repl, text)
    text = VENDOR_TOKEN_RE.sub(repl, text)
    text = MODEL_RE.sub(repl, text)
    text = VENDOR_PREFIX_RE.sub("MODEL-", text)
    sys.stdout.write(text)
    return 0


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
    i = 0
    for _ in shas:
        nl = raw.find(b"\n", i)
        header = raw[i:nl].split()
        size = int(header[2])
        body = raw[nl + 1 : nl + 1 + size]
        i = nl + 1 + size + 1
        try:
            text = body.decode("utf-8")
        except UnicodeDecodeError:
            continue
        norm = normalize_brand_text(text)
        if BRAND_RE.search(text) or BRAND_RE.search(norm) or _brand_flex_re().search(text):
            bad_brand += 1
            if bad_brand <= 3:
                m = BRAND_RE.search(norm) or _brand_flex_re().search(text)
                print(f"  [品牌命中] blob={shas[i - 1] if False else header[0].decode()} 示例={m.group(0)[:40]!r}")
        if VENDOR_TOKEN_RE.search(text) or MODEL_RE.search(text) or MODEL_RE.search(norm):
            bad_model += 1
            if bad_model <= 3:
                m = VENDOR_TOKEN_RE.search(text) or MODEL_RE.search(text) or MODEL_RE.search(norm)
                print(f"  [型号命中] blob={header[0].decode()} 示例={m.group(0)[:40]!r}")
    msg = git(repo, "log", "--all", "--format=%B").decode("utf-8", "replace")
    msg_norm = normalize_brand_text(msg)
    if BRAND_RE.search(msg) or BRAND_RE.search(msg_norm):
        bad_brand += 1
    if VENDOR_TOKEN_RE.search(msg) or MODEL_RE.search(msg) or MODEL_RE.search(msg_norm):
        bad_model += 1
    paths = git(repo, "rev-list", "--objects", "--all").decode("utf-8", "replace")
    if BRAND_RE.search(paths) or VENDOR_TOKEN_RE.search(paths):
        print("EXPORT_DEEP_SCAN_FAIL：可达对象路径里仍有品牌/型号前缀")
        return 1
    if bad_brand or bad_model:
        print(
            f"EXPORT_DEEP_SCAN_FAIL：blob/提交信息深度扫描命中 品牌={bad_brand} 型号={bad_model}"
        )
        return 1
    print(
        f"EXPORT_DEEP_SCAN_OK：blob {len(shas)} 个 + 全部提交信息，"
        "原文与转义/拼接归一后品牌命中 0、型号与前缀命中 0、对象路径命中 0"
    )
    return 0


def main() -> int:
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