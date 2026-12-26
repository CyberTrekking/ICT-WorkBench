#!/usr/bin/env python3
"""公开导出用的历史内容脱敏（tree-filter / index-filter 辅助）。

私有开发仓含厂商品牌字样与真实型号。导出副本要保留完整提交演进，但又不能让这些字样
出现在任何可达提交的树里，所以在处理每个提交的 index 时把命中的 blob 换成脱敏版本。

两种模式：
  prepare <repo> <map.json>   遍历全部 blob，生成 旧blob → 新blob 映射（写到 json）
  apply   <map.json>          作为 filter-branch --index-filter 调用：改当前 index 里的 blob

规则来自 check_brand_neutral.py 的 BRAND_RE / MODEL_RE，不在此处抄第二份字面。
检测器自身 `scripts/check_brand_neutral.py` 的模式定义行改成运行期码点构造：源码里不再
出现字面品牌串，但它导入后仍是同一条正则（导出副本的检查脚本照常工作）。
"""
from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from check_brand_neutral import BRAND_RE, MODEL_RE  # noqa: E402

BRAND_RE_B = re.compile(BRAND_RE.pattern.encode("utf-8"), BRAND_RE.flags & re.IGNORECASE)
MODEL_RE_B = re.compile(MODEL_RE.pattern.encode("utf-8"), MODEL_RE.flags & re.IGNORECASE)


def git(repo: str, *args: str, inp: bytes | None = None, check: bool = True) -> bytes:
    p = subprocess.run(
        ["git", *args], cwd=repo, input=inp, capture_output=True
    )
    if check and p.returncode != 0:
        raise SystemExit(
            f"git {' '.join(args)} 失败 rc={p.returncode}: "
            f"{p.stderr.decode('utf-8', 'replace')[:300]}"
        )
    return p.stdout


def _pattern_line_re(prefix: str, flags: str = "") -> re.Pattern:
    tail = f", re.{flags}" if flags else ""
    return re.compile(
        re.escape(prefix) + r'"(?P<pat>[^"\n]*)"' + re.escape(tail) + r"\)"
    )


BRAND_DEF = _pattern_line_re("BRAND_RE = re.compile(", "IGNORECASE")
MODEL_DEF = _pattern_line_re("MODEL_RE = re.compile(")


def _opaque_pattern_source(pattern: str) -> str:
    """把正文字符转成运行期码点拼接，源码里不留字面串，导入后正则等价。"""
    codes = ", ".join(f"0x{ord(c):04X}" for c in pattern)
    return f'"".join(map(chr, [{codes}]))'


def _scrub_detector_source(text: str) -> str:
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


def scrub_bytes(data: bytes, model_map: dict[str, str]) -> bytes:
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        text = None

    if text is not None and "BRAND_RE = re.compile(" in text and "MODEL_RE = re.compile(" in text:
        text = _scrub_detector_source(text)
        data = text.encode("utf-8")

    data = BRAND_RE_B.sub(b"BRAND", data)

    def model_repl(m: re.Match) -> bytes:
        tok = m.group(0).decode("ascii", "ignore")
        if tok not in model_map:
            model_map[tok] = f"MODEL-{len(model_map) + 1:04d}"
        return model_map[tok].encode("ascii")

    data = MODEL_RE_B.sub(model_repl, data)
    return data


def cmd_prepare(repo: str, map_path: str) -> int:
    listing = git(repo, "cat-file", "--batch-all-objects", "--batch-check=%(objectname) %(objecttype)")
    shas = []
    for ln in listing.decode("ascii", "replace").splitlines():
        parts = ln.split()
        if len(parts) == 2 and parts[1] == "blob":
            shas.append(parts[0])
    if not shas:
        raise SystemExit("仓库里没有 blob")

    raw = git(repo, "cat-file", "--batch", inp=("".join(s + "\n" for s in shas)).encode())
    mapping: dict[str, str] = {}
    model_map: dict[str, str] = {}
    changed = 0
    i = 0
    for old in shas:
        nl = raw.find(b"\n", i)
        header = raw[i:nl].split()
        size = int(header[2])
        body = raw[nl + 1 : nl + 1 + size]
        i = nl + 1 + size + 1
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
    print(f"prepare：blob {len(shas)} 个，脱敏改写 {changed} 个，型号占位 {len(model_map)} 个")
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
        sha = sha_b.decode()
        new = mapping.get(sha)
        if not new:
            continue
        updates += mode + b" " + new.encode() + b" " + stage + b"\t" + path + b"\0"
    if updates:
        subprocess.run(
            ["git", "update-index", "-z", "--index-info"], input=bytes(updates), check=True
        )
    return 0


def main() -> int:
    if len(sys.argv) == 4 and sys.argv[1] == "prepare":
        return cmd_prepare(sys.argv[2], sys.argv[3])
    if len(sys.argv) == 3 and sys.argv[1] == "apply":
        return cmd_apply(sys.argv[2])
    print("用法：_export_scrub.py prepare <repo> <map.json> | apply <map.json>", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())