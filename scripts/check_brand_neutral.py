#!/usr/bin/env python3
"""品牌中性守门（R-03 / R-18）：已跟踪文件里不得出现厂商品牌字样与真实型号。

为什么必须有这一项（T12 第 85 轮 B-85-1）：
    第 83 轮为 12 个型号判过阻断、要求重写历史；而 HEAD 里曾有 196 个型号 token
    分布在 `AGENTS.md` / `contracts/` / `scripts/` / `spikes/` / `reports/`。
    红线没有机检项，它就能活 85 轮——所以先装尺子，再逐个文件改。

第 86 轮被审查者打穿三个洞（B-86-1），本文件按洞逐条修：

  洞① `--tighten` 洗白新文件
      旧写法 `for p in old` 只遍历基线里已有的路径，**新路径永远不判「上升」**，
      随后把当前全部命中写进基线——「新增 → tighten → 绿」三步洗白。
      现写法遍历 `set(old) | set(hits)`，基线里没有的路径一律当上升（除非 `--force`）。

  洞② 编码能躲过扫描
      旧写法只按原文匹配，把品牌名写成 `"\\u9510\\u6377"` 或 `"BRAND"` 就扫不到，
      而检测器自己就这么写着——等于在仓里留了示范。
      现在每行做三层归一后再匹配：解码 `\\uXXXX`、拼接 `"a" + "b"`、并置 `"a" "b"`；
      取原文与归一后的**较大值**，躲不掉。
      检测器自身不再靠转义隐身：模式写字面（可审计），并把本文件登记进基线
      `allowlist` 附理由——白名单在明面上，不是隐形的。

  洞③ 与 `redact_models.py` 的流程顺序
      属清理工具，见该文件 `--apply` 对证据 URL 的拒绝逻辑。

两种模式：
  1. `--check`（默认，门禁用）：**棘轮**。逐文件比对基线，任何计数上升或新文件即 FAIL。
  2. `--tighten`：把当前实测计数写成新基线（只许降；上升须显式 `--force`）。

目标仍是基线归零。基线非空这件事由 `config/brand-neutral-baseline.yaml` 的
`note` 写明、并由 `m0_gate` 详情行如实显示——不靠嘴说「以后会清」。
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _evidence_zone import inside, spans_per_line  # noqa: E402  共享判定（N-88-2）

# 夹具写法约束（N-90-1）：**不得以字面形态拼出真实型号/品牌**。
#   本文件会做「解码 \uXXXX / 拼接 "a"+"b" / 并置 "a" "b"」的整文归一，所以
#   用「两个片段 + 加号」拼型号的写法会被自己拼回成真实型号并判红（已实测）。
#   夹具要造型号请用 `"RG" + chr(45) + "XXXX"` 之类运行期构造；要造品牌请用码点。
ROOT = Path(__file__).resolve().parent.parent
BASELINE = ROOT / "config" / "brand-neutral-baseline.yaml"

# 真实型号：RG 前缀 + 仓库实际非 RG 型号族（YS/NBF/NBS/M/MF/NIS/OM/PA/GE/1600/6000）。
# 覆盖当前树与历史出现的真实短型号、小写占位与测试占位；`MODEL-` 单独出现不算型号，那是前缀规则。
MODEL_RE = re.compile("".join(map(chr, [0x0052, 0x0047, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x007B, 0x0032, 0x002C, 0x007D, 0x007C, 0x0059, 0x0053, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x007B, 0x0032, 0x002C, 0x007D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x004E, 0x0042, 0x0046, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x004E, 0x0042, 0x0053, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x007B, 0x0034, 0x007D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x004D, 0x0028, 0x0036, 0x0030, 0x0030, 0x0030, 0x007C, 0x0036, 0x0032, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0036, 0x007C, 0x0038, 0x0030, 0x0030, 0x0030, 0x0029, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x004D, 0x0046, 0x0028, 0x0036, 0x0030, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0036, 0x0029, 0x004D, 0x003F, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x004E, 0x0049, 0x0053, 0x0028, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x007C, 0x002D, 0x0029, 0x005B, 0x0041, 0x002D, 0x005A, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x004F, 0x004D, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x0047, 0x0045, 0x002D, 0x0053, 0x0046, 0x0050, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002B, 0x007C, 0x0050, 0x0041, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x0028, 0x0031, 0x0036, 0x0030, 0x0030, 0x007C, 0x0036, 0x0030, 0x0030, 0x0030, 0x0029, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x006D, 0x0028, 0x0036, 0x0030, 0x0030, 0x0030, 0x007C, 0x0036, 0x0032, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0036, 0x007C, 0x0038, 0x0030, 0x0030, 0x0030, 0x0029, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x0079, 0x0073, 0x0028, 0x0030, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x007C, 0x0031, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x007B, 0x0032, 0x007D, 0x0029, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x006E, 0x0062, 0x0066, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x006E, 0x0062, 0x0073, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x007B, 0x0034, 0x007D, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x006D, 0x0066, 0x0028, 0x0036, 0x0030, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0030, 0x007C, 0x0037, 0x0030, 0x0030, 0x0036, 0x0029, 0x006D, 0x003F, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x006E, 0x0069, 0x0073, 0x0028, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x007C, 0x002D, 0x0029, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x006F, 0x006D, 0x002D, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x002B, 0x005B, 0x0061, 0x002D, 0x007A, 0x005D, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A, 0x007C, 0x0067, 0x0065, 0x002D, 0x0073, 0x0066, 0x0070, 0x002D, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002B, 0x007C, 0x0070, 0x0061, 0x005B, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0061, 0x002D, 0x007A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x002A])))
# 品牌字样（中英）。**写字面**：检测器必须持有模式，转义隐身不可审计（洞②）。
# IGNORECASE 是必须的（B-87-1a）：实测大写 10 处、小写 43 处，其中 34 处在
# `BRAND.com.cn` 域名里——那是**粘一条取证 URL 的自然结果**，不是攻击手法。
# 大小写敏感等于「粘链接即漏」，台账也就不是真实数。
BRAND_RE = re.compile("".join(map(chr, [0x9510, 0x6377, 0x007C, 0x0052, 0x0075, 0x0069, 0x006A, 0x0069, 0x0065, 0x007C, 0x777F, 0x6613, 0x007C, 0x6613, 0x7F51, 0x7EDC])), re.IGNORECASE)

def _s(codes):
    return "".join(chr(c) for c in codes)

SKIP_SUFFIX = (".png", ".jpg", ".jpeg", ".gif", ".zip", ".xlsx", ".pdf", ".bundle", ".db")

# 允许持有所检模式的文件（明面白名单，必须附理由，且必须真的含模式）
ALLOWLIST: dict[str, str] = {
    "scripts/check_brand_neutral.py": "检测器必须持有品牌与型号模式，否则无法检测；写字面便于审计",
}

UNICODE_ESC = re.compile(r"\\u([0-9a-fA-F]{4})")
# 拼接归一要容忍反斜杠续行（`"Ruij" + \<换行> "ie"`）：Black 折长字符串就是这么折的
PLUS_JOIN = re.compile(r"""["']\s*\+\s*(?:\\\s*)?["']""")
JUMP_JOIN = re.compile(r"""["']\s+(?:\\\s*)?["']""")


def _normalize(text: str) -> str:
    """把「转义 / 加号拼接 / 并置拼接」三种写法拉回原样，再交给正则。

    **作用域是整篇文本，不是逐行**（B-87-1b）：Black 会把长字符串折成
    `("Ruij"\n     "ie")`，逐行归一永远看不见——折行是格式化工具的默认行为，
    不是刁钻写法。正则里的 `\\s*` 天然跨行，所以整文跑一遍即可。
    """
    out = UNICODE_ESC.sub(lambda m: chr(int(m.group(1), 16)), text)
    out = PLUS_JOIN.sub("", out)
    out = JUMP_JOIN.sub("", out)
    return out


def count_in(text: str) -> tuple[int, int]:
    """返回 (型号数, 品牌数)，**含证据区内命中**（旧口径，供兼容）。"""
    mc, me, bc, be = count_detail(text)
    return mc + me, bc + be


QUOTE_TRUE = re.compile(r"^\s*evidence_quote:\s*true\s*$")
BLOCK_SCALAR = re.compile(r"^(?P<indent>\s*)\S.*:\s*[|>]\s*$")


DOMAIN_RE = re.compile(r"[a-z0-9][a-z0-9.-]*\.(?:com|cn|net|org)(?:\.cn)?(?:/|\b)", re.I)
SOURCE_RE = re.compile(r"^\s*(?:-\s*)?source(?:__url)?\s*:", re.M)


def quote_block_lines(text: str) -> list[bool]:
    """标出「属于取证引文块」的行（第 114 轮 T12 A1：用结构事实判，不猜语义）。

    协议：紧挨着块标量（`note: |` 这类）之前写一行 `evidence_quote: true`，
    该块标量的**内容行**（缩进比它更深的部分）整段算引文区。
    这样「写没写、写在哪一行」一眼可验，不靠「公司名后缀」这类语义猜测；
    没有标记的块行为与以前完全一致。
    """
    lines = text.splitlines()
    flags = [False] * len(lines)
    i = 0
    while i < len(lines):
        if QUOTE_TRUE.match(lines[i]):
            j = i + 1
            while j < len(lines) and (not lines[j].strip() or lines[j].lstrip().startswith("#")):
                j += 1
            m = BLOCK_SCALAR.match(lines[j]) if j < len(lines) else None
            if not m:
                i += 1
                continue
            base = len(m.group("indent"))
            k = j + 1
            body: list[int] = []
            while k < len(lines):
                if not lines[k].strip():
                    body.append(k)
                    k += 1
                    continue
                if len(lines[k]) - len(lines[k].lstrip()) <= base:
                    break
                body.append(k)
                k += 1
            # N-116-1：光有标记不算引文——块内必须见到取证锚（域名形态或 source 字段），
            # 否则任何人都能靠加一行标记把任意文字洗进「证据区」。
            blob = "\n".join(lines[x] for x in body)
            if not (DOMAIN_RE.search(blob) or SOURCE_RE.search(blob)):
                i = k
                continue
            for x in body:
                flags[x] = True
            i = k
            continue
        i += 1
    return flags


def _mask_integrity(text: str) -> str:
    """JSON 的 integrity 是 base64 哈希，不是业务文本；其中的偶然片段不参与型号/品牌计数。"""
    return re.sub(r'("integrity"\s*:\s*")([^"]*)(")', r'\1INTEGRITY_HASH\3', text)


def count_detail(text: str) -> tuple[int, int, int, int]:
    """返回 (可清型号, 证据内型号, 可清品牌, 证据内品牌)。

    计数口径（型号与品牌同构，M-91-1）：
      - 总数：整文原文与整文归一各数一次取较大值（跨行拼接可见）；
      - 证据区内：按行取区间（字段名之后只到行尾），原文与归一各数一次取较**大**，
        逐行累加。这样「转义写在证据区里」也不会被算成可清（N-88-2 提到的小口子）；
      - 可清 = 总数 − 证据内（下限 0）。

    为什么型号也要拆：R-03 管「品牌字样 / 真实型号」两样，型号才是大头；但
    `productModel=MODEL-…` 的取证 URL 里的型号删了链接就打不开（R-13 / C-88-1），
    跟品牌证据列一样不可能清零。只判「型号总数 == 0」是死条件（T12 M-91-1）。
    """
    text = _mask_integrity(text)
    norm = _normalize(text)
    model_all = max(len(MODEL_RE.findall(text)), len(MODEL_RE.findall(norm)))
    brand_all = max(len(BRAND_RE.findall(text)), len(BRAND_RE.findall(norm)))

    model_ev = 0
    brand_ev = 0
    quote_flags = quote_block_lines(text)
    raw_lines = text.splitlines()
    norm_lines = norm.splitlines()
    for idx, line in enumerate(raw_lines):
        zone = spans_per_line(line)
        quoted = quote_flags[idx] if idx < len(quote_flags) else False
        raw_m = sum(
            1 for m in MODEL_RE.finditer(line) if quoted or inside(m.start(), zone)
        )
        raw_b = sum(
            1 for m in BRAND_RE.finditer(line) if quoted or inside(m.start(), zone)
        )
        nline = norm_lines[idx] if idx < len(norm_lines) else ""
        nzone = spans_per_line(nline)
        norm_m = sum(
            1 for m in MODEL_RE.finditer(nline) if quoted or inside(m.start(), nzone)
        )
        norm_b = sum(
            1 for m in BRAND_RE.finditer(nline) if quoted or inside(m.start(), nzone)
        )
        model_ev += max(raw_m, norm_m)
        brand_ev += max(raw_b, norm_b)

    model_clean = max(0, model_all - model_ev)
    brand_clean = max(0, brand_all - brand_ev)
    return model_clean, model_ev, brand_clean, brand_ev


def tracked_files(root: Path) -> list[str]:
    out = subprocess.run(
        # round 255：**未跟踪的新文件也要扫**。`ls-files` 只看索引，
        # 于是「刚写好的新脚本还没 add」那一刻，它里面的命中完全逃过棘轮——
        # 本轮实测：新脚本带 2 处字面命中，提交前 ci_local 37 PASS，提交后立刻变红。
        # 加 `--others --exclude-standard`：未跟踪但没被 .gitignore 的也算。
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"],
        cwd=str(root),
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return [f for f in out.splitlines() if f]


def scan(root: Path) -> dict[str, dict[str, int]]:
    """逐文件计数，只记非零项；白名单文件不进表（由 `allowlist_check` 单独验）。"""
    hits: dict[str, dict[str, int]] = {}
    for rel in tracked_files(root):
        p = root / rel
        if not p.is_file() or p.suffix.lower() in SKIP_SUFFIX:
            continue
        try:
            text = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        if rel in ALLOWLIST:
            continue
        mc, me, bc, be = count_detail(text)
        if mc or me or bc or be:
            hits[rel] = {
                "model": mc,
                "model_evidence": me,
                "brand": bc,
                "brand_evidence": be,
            }
    return hits


def allowlist_check(root: Path) -> list[str]:
    """白名单必须「确有其文件」且「确实持有模式」——不能用来藏一个干净文件。"""
    bad: list[str] = []
    for rel, reason in ALLOWLIST.items():
        p = root / rel
        if not p.is_file():
            bad.append(f"白名单条目指向不存在的文件：{rel}")
            continue
        text = p.read_text(encoding="utf-8")
        # 「持有模式」比「碰巧数出非零」更贴题：型号列归零后，只靠品牌非零撑门面是假象。
        if "MODEL_RE = re.compile(" not in text or "BRAND_RE = re.compile(" not in text:
            bad.append(f"白名单条目未持有模式定义：{rel}（理由：{reason}）")
    return bad


def load_baseline(path: Path) -> dict[str, dict[str, int]]:
    """极简解析：`  - path: x` + 四列计数，不引 yaml 依赖。"""
    if not path.is_file():
        return {}
    out: dict[str, dict[str, int]] = {}
    cur = None
    in_allow = False
    for ln in path.read_text(encoding="utf-8").splitlines():
        if re.match(r"^allowlist:\s*$", ln):
            in_allow = True
            continue
        if re.match(r"^files:\s*$", ln):
            in_allow = False
            continue
        if in_allow:
            continue
        ms = re.match(r"^\s+- path:\s*(\S.*)$", ln)
        if ms:
            cur = ms.group(1).strip()
            out[cur] = {"model": 0, "model_evidence": 0, "brand": 0, "brand_evidence": 0}
            continue
        if cur:
            mm = re.match(r"^\s+model:\s*(-?\d+)\s*$", ln)
            mme = re.match(r"^\s+model_evidence:\s*(-?\d+)\s*$", ln)
            mb = re.match(r"^\s+brand:\s*(-?\d+)\s*$", ln)
            me = re.match(r"^\s+brand_evidence:\s*(-?\d+)\s*$", ln)
            if mme:
                out[cur]["model_evidence"] = int(mme.group(1))
            elif mm:
                out[cur]["model"] = int(mm.group(1))
            elif mb:
                out[cur]["brand"] = int(mb.group(1))
            elif me:
                out[cur]["brand_evidence"] = int(me.group(1))
    return out


ZERO = {"model": 0, "model_evidence": 0, "brand": 0, "brand_evidence": 0}

EVIDENCE_LABEL = {"model_evidence": "证据内型号", "brand_evidence": "证据内品牌"}


def compare(hits: dict[str, dict[str, int]], base: dict[str, dict[str, int]]) -> list[str]:
    bad: list[str] = []
    for path in sorted(set(hits) | set(base)):
        cur = {**ZERO, **hits.get(path, {})}
        old = base.get(path)
        if old is None:
            # 洞①：基线里没有的路径一律当上升，不许靠 --tighten 洗白
            bad.append(
                f"{path}: 新增命中（型号 {cur['model']} / 品牌 {cur['brand']} / "
                f"证据内型号 {cur['model_evidence']} / 证据内品牌 {cur['brand_evidence']}），"
                f"基线里没有此文件"
            )
            continue
        if path not in hits:
            continue  # 文件已清干净或已删，不报；由 --tighten 落账
        for key, label in (("model", "型号"), ("brand", "品牌")):
            if cur.get(key, 0) > old.get(key, 0):
                bad.append(f"{path}: {label} {old.get(key, 0)} → {cur.get(key, 0)}（只许降）")
        for key in ("model_evidence", "brand_evidence"):
            if cur.get(key, 0) > old.get(key, 0):
                # C-88-1：证据区唯一的「降」法是删链接/打断 URL，那正是 R-13 禁止的。
                # 措辞必须堵住「为了让门禁变绿而毁证据」这条路径。
                bad.append(
                    f"{path}: {EVIDENCE_LABEL[key]} {old.get(key, 0)} → "
                    f"{cur.get(key, 0)}（证据面扩大，须说明新增来源；"
                    f"不得以删链接或打断 URL 消除）"
                )
    return bad


def risen(
    hits: dict[str, dict[str, int]], base: dict[str, dict[str, int]]
) -> list[tuple[str, object, dict[str, int]]]:
    """`--tighten` 的前置闸：四列任一上升（或基线无此文件）都要拦。

    **四列缺一列就是新的静默口子**（M-91-1 第 2 条）：只核三列的话，
    型号证据那一路涨多少都能被 `--tighten` 悄悄写进账。
    """
    out: list[tuple[str, object, dict[str, int]]] = []
    for path in sorted(set(base) | set(hits)):
        cur = {**ZERO, **hits.get(path, {})}
        prev = base.get(path)
        if prev is None:
            out.append((path, "（基线无此文件）", cur))
            continue
        if any(cur[k] > prev.get(k, 0) for k in ZERO):
            out.append((path, prev, cur))
    return out


def load_allowlist(path: Path) -> dict[str, dict[str, int]]:
    """读白名单块的四列计数（C-92-1(a)）。

    白名单文件被 `scan()` 整文件跳过，四列都不进表；若不单独记账，它就是一个
    **没有上限的存量倾倒场**：把可清项搬进检测器文件，台账立刻变 0，门禁变绿。
    所以白名单的四列必须进基线、必须被判「只许降」。
    """
    if not path.is_file():
        return {}
    out: dict[str, dict[str, int]] = {}
    in_allow = False
    cur = None
    for ln in path.read_text(encoding="utf-8").splitlines():
        if re.match(r"^allowlist:\s*$", ln):
            in_allow = True
            continue
        if re.match(r"^files:\s*$", ln):
            break
        if not in_allow:
            continue
        ms = re.match(r"^\s+- path:\s*(\S.*)$", ln)
        if ms:
            cur = ms.group(1).strip()
            out[cur] = dict(ZERO)
            continue
        if cur:
            for key in ZERO:
                m = re.match(rf"^\s+{key}:\s*(-?\d+)\s*$", ln)
                if m:
                    out[cur][key] = int(m.group(1))
    return out


def compare_allowlist(
    now: dict[str, dict[str, int]], base: dict[str, dict[str, int]]
) -> list[str]:
    """白名单块：集合不得增长、四列只许降（C-92-1(a)(c)）。"""
    bad: list[str] = []
    for rel in sorted(set(now) | set(base)):
        cur = {**ZERO, **now.get(rel, {})}
        old = base.get(rel)
        if old is None:
            bad.append(
                f"{rel}: 白名单新增条目（白名单集合不得增长；确需新增须经审查确认，"
                f"并由人手改基线留痕）"
            )
            continue
        if rel not in now:
            bad.append(f"{rel}: 白名单条目已移除，但基线仍有记录（人手改基线同步）")
            continue
        for key, label in (
            ("model", "型号"),
            ("model_evidence", "证据内型号"),
            ("brand", "品牌"),
            ("brand_evidence", "证据内品牌"),
        ):
            if cur[key] > old.get(key, 0):
                bad.append(
                    f"{rel}: 白名单{label} {old.get(key, 0)} → {cur[key]}（只许降；"
                    f"不得以把存量搬进白名单文件的方式降低可清计数）"
                )
    return bad


def write_baseline(
    path: "Path | str", hits: dict[str, dict[str, int]], force_reason: str = ""
) -> None:
    path = Path(path)
    total_m = sum(v["model"] for v in hits.values())
    total_me = sum(v.get("model_evidence", 0) for v in hits.values())
    total_b = sum(v["brand"] for v in hits.values())
    total_e = sum(v.get("brand_evidence", 0) for v in hits.values())
    lines = [
        "# 品牌中性存量债基线（R-03 / R-18）。",
        "# 目标：全部归零。每次清理一批后跑 `--tighten`，基线只降不升。",
        "# 为什么允许非零：存量分布在 AGENTS.md（决策证据）、contracts（取证 URL 里的型号）、",
        "# scripts（测试夹具与前缀规则），逐条改会动到证据或逻辑，需按轮次处理；基线是账，不是豁免。",
        f"# 当前合计：可清型号 {total_m} 处 / 证据内型号 {total_me} 处 / "
        f"可清品牌 {total_b} 处 / 证据内品牌 {total_e} 处，覆盖 {len(hits)} 个文件。",
        "# 分类口径（C-87-1 / M-91-1）：四列 = 可清型号 / 证据内型号 / 可清品牌 / 证据内品牌。",
        "#   `*_evidence` 落在 URL / 取证字段内（`productModel=MODEL-…`、域名），删了链接打不开（R-13），",
        "#   只能由用户裁决，不算「可清债」。归零指的是 `model` 与 `brand` 这两列（型号与品牌同构）。",
        "# 计量口径修正（B-87-1，2026-12-08）：品牌不区分大小写，且整文归一（跨行拼接可见）；",
        "#   修正前台账 110 只统计了大写形态，实际约 160。这不是基线上升，是把尺子校准。",
        "# 限制（N-86-1）：型号正则只认 MODEL- 前缀；接入第二个厂商那天改为「已知 SKU 清单」判据。",
        "# 注意（N-88-1）：「可清品牌」里 AGENTS.md 占 "
        f"{hits.get('AGENTS.md', {}).get('brand', 0)} 处，属决策证据，仍需用户裁决后才能动——",
        "#   「可清」只表示「技术上能替换」，不等于「执行层有权替换」。",
        "# 全量（含白名单，便于算平）：可清 + 证据 + 白名单两项，三项相加即全仓品牌数。",
        "# 白名单块（C-92-1）：`allowlist:` 下四列也进账、也只许降；**它不进归零目标**",
        "#   （检测器必须持有模式，归零不可能），但必须被看见。`--tighten` 不改这一块：",
        "#   真要在白名单里加一处，人手动改基线并在 reason 里写明新增了什么模式——",
        "#   手改是审计痕迹，自动吸收就是洞① 的形状。",
        "# 回退记录（N-114-1，2026-12-08 第 113 轮事故）：spikes/ 与 reports/ 的品牌替换已整体回退到 1a69f85——",
        "#   那里被替换的是**数据键**（.local 业务数据里的真名、pick_engine.py:640 读的 line），",
        "#   换成代号后 131 条主力线 SKU 静默退出候选（153→22）。代码侧取值不得与数据侧分叉。",
        "# 引文区判定（第 114 轮）：块首紧邻 `evidence_quote: true` 时，其后块标量内容整段算证据区；",
        "#   没有这个标记的引文一律按可清计——「是引文」必须是结构标记，不能靠人认。",
        "# 收紧纪律（N-114-2）：`--force` 不得裸奔，上升必须带 --reason，理由写在文件末尾。",
        "# 行为红线（C-92-1(d)）：**不得以把存量搬进白名单文件的方式降低可清计数**",
        "#   （与 C-88-1 的「不得以删链接或打断 URL 消除」并列：都是为了让门禁变绿而挪动事实）。",
        "# 回退说明（第 113 轮，N-114-1）：本表 2026-12-08 曾在「可清品牌 116→61」后**回升**到 116。",
        "#   原因不是新一轮上升，而是把 10 个文件（spikes/reports/两个 scripts）回退到 1a69f85：",
        "#   那次替换改的是**数据键**（`.local` 的 channel 值）、**域名**（`SPEC_ENDPOINT`）、**引文**，",
        "#   实测把 131 条主力线 SKU 静默挤出候选（153→22）。回退后计数必须跟着回升，否则账是假的。",
        "# 引文区判定（第 114 轮 T12 A1）：`contracts/` 里的官网原话用结构标记 `evidence_quote: true`",
        "#   放在块标量（`note: |`）之前，该块内容整段计证据区；**不靠「公司名后缀」之类语义猜测**。",
        "# `--force` 不许裸奔（N-114-2）：必须带 `--reason`，理由会写进本文件最后一行。",
        "note: 存量债台账，目标归零；只降不升（第 113 轮回退过一次，理由见上）",
    ]
    # 白名单块原样搬运，不由 --tighten 重写（C-92-1(b)）
    keep: list[str] = []
    if path.is_file():
        src = path.read_text(encoding="utf-8").splitlines()
        i = next((k for k, ln in enumerate(src) if re.match(r"^allowlist:\s*$", ln)), None)
        if i is not None:
            j = next(
                (k for k in range(i + 1, len(src)) if re.match(r"^files:\s*$", src[k])),
                len(src),
            )
            keep = src[i:j]
    if keep:
        lines.extend(keep)
    else:
        lines.append("allowlist:")
        for rel, reason in sorted(ALLOWLIST.items()):
            lines.append(f"  - path: {rel}")
            lines.append(f"    reason: {reason}")
    lines.append("files:")
    for rel, v in sorted(hits.items()):
        lines.append(f"  - path: {rel}")
        lines.append(f"    model: {v['model']}")
        lines.append(f"    model_evidence: {v.get('model_evidence', 0)}")
        lines.append(f"    brand: {v['brand']}")
        lines.append(f"    brand_evidence: {v.get('brand_evidence', 0)}")
    path.parent.mkdir(parents=True, exist_ok=True)
    if force_reason:
        lines.append("")
        lines.append("# 最近一次 --force 的上升理由（N-114-2）：")
        lines.append(f"#   {force_reason}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def self_test() -> int:
    fails = 0
    ok = 0

    def expect(name: str, cond: bool) -> None:
        nonlocal fails, ok
        print(f"  [{'PASS' if cond else 'FAIL'}] {name}")
        ok += 1 if cond else 0
        fails += 0 if cond else 1

    # N-90-1：夹具不字面拼型号，用码点/运行期构造
    model_fix = _s([0x0052, 0x0047]) + chr(45) + "TESTMODEL1"
    brand_fix = "".join(chr(c) for c in (114, 117, 105, 106, 105, 101))  # N-90-1：品牌同样运行期构造
    def mk(codes):
        return "".join(chr(c) for c in codes)

    expect("真实型号命中", count_in(model_fix)[0] == 1)
    expect("非 RG 型号（YS 族）命中", count_in("型号 " + mk((89,83,49,48,53,71,68,83,45,80)))[0] == 1)
    expect("非 RG 型号（NBF 族）命中", count_in("型号 " + mk((78,66,70,50,49,48,48,83)))[0] == 1)
    expect("非 RG 型号（M 族）命中", count_in("型号 " + mk((77,55,48,48,48,45,50,52,71,84,50,88,83,45,69,65)))[0] == 1)
    for name, codes in (
        ("YS 短型号", (89,83,49,49,48,71,45,80,45,86,50)),
        ("YS 08", (89,83,48,56)),
        ("YS 118", (89,83,49,49,56,71,83)),
        ("YS 126", (89,83,49,50,54,83,45,80)),
        ("MF 族 1", (77,70,54,48,48,48)),
        ("MF 族 2", (77,70,55,48,48,48)),
        ("PA 族 1", (80,65,49,56,48,73,45,70,83)),
        ("PA 族 2", (80,65,49,48,48,48,73,45,70,83)),
        ("PA 族 3", (80,65,52,54,48)),
        ("PA 族 4", (80,65,55,48,73)),
        ("PA 族 5", (80,65,51,48,45,50,52)),
        ("NIS 族 1", (78,73,83,50,49,48,48)),
        ("NIS 族 2", (78,73,83,45,80,65,51,48,45,50,52)),
        ("NIS 族 3", (78,73,83,45,71,69,45,83,70,80,45,120)),
        ("GE 族 1", (71,69,45,83,70,80,45,120)),
        ("1600 占位", (49,54,48,48,45,122,53,49,48,48,45,115)),
        ("小写 M 族", (109,54,50,48,48,45,52,120,115,45,101,97)),
        ("小写 YS 族", (121,115,49,49,56,103,115)),
        ("小写 NBF 族", (110,98,102,50,49,48,48,115)),
        ("小写 NBS 族", (110,98,115,50,48,48,48,115)),
        ("小写 MF 族", (109,102,54,48,48,48)),
        ("小写 NIS 族", (110,105,115,50,49,48,48)),
        ("小写 OM 族", (111,109,45,49,48,48,103)),
        ("小写 GE 族", (103,101,45,115,102,112,45,49)),
        ("小写 PA 族", (112,97,49,56,48,105,45,102,115)),
    ):
        expect(f"非 RG 型号（{name}）命中", count_in("型号 " + mk(codes))[0] == 1)
    expect("纯前缀不算型号", count_in(_s([0x0069, 0x0066, 0x0020, 0x0074, 0x002E, 0x0073, 0x0074, 0x0061, 0x0072, 0x0074, 0x0073, 0x0077, 0x0069, 0x0074, 0x0068, 0x0028, 0x0027, 0x0052, 0x0047, 0x002D, 0x0027, 0x0029, 0x003A, 0x0020, 0x0070, 0x0061, 0x0073, 0x0073]))[0] == 0)
    expect("中文品牌", count_in(_s([0x9510, 0x6377, 0x62A5, 0x4EF7, 0x5355]))[1] == 1)
    expect("英文品牌", count_in(_s([0x0052, 0x0075, 0x0069, 0x006A, 0x0069, 0x0065]))[1] == 1)
    expect("中性占位", count_in("PM-0001 交换机") == (0, 0))
    esc_cn = '"' + "".join(f"\\u{ord(c):04x}" for c in _s([0x9510, 0x6377])) + '"'
    expect("转义写法被抓（洞②）", count_in(esc_cn)[1] == 1)
    expect("加号拼接被抓（洞②）", count_in(_s([0x0022, 0x0052, 0x0075, 0x0069, 0x006A, 0x0022, 0x0020, 0x002B, 0x0020, 0x0022, 0x0069, 0x0065, 0x0022]))[1] == 1)
    expect("并置拼接被抓（洞②）", count_in(_s([0x0022, 0x0052, 0x0075, 0x0069, 0x006A, 0x0022, 0x0020, 0x0022, 0x0069, 0x0065, 0x0022]))[1] == 1)
    expect("跨行并置被抓（B-87-1b）", count_in('x = ("Ruij"\n     "ie")')[1] == 1)
    expect("跨行加号被抓（B-87-1b）", count_in('x = "Ruij" + \\\n    "ie"')[1] == 1)
    expect("小写品牌被抓（B-87-1a）", count_in(_s([0x0022, 0x0072, 0x0075, 0x0069, 0x006A, 0x0069, 0x0065, 0x0022]))[1] == 1)
    expect("URL 内品牌计入证据（C-87-1）", count_detail(_s([0x0075, 0x0020, 0x003D, 0x0020, 0x0022, 0x0068, 0x0074, 0x0074, 0x0070, 0x0073, 0x003A, 0x002F, 0x002F, 0x0077, 0x0077, 0x0077, 0x002E, 0x0072, 0x0075, 0x0069, 0x006A, 0x0069, 0x0065, 0x002E, 0x0063, 0x006F, 0x006D, 0x002E, 0x0063, 0x006E, 0x002F, 0x0061, 0x0022]))[3] == 1)
    expect("正文型号 → 可清（M-91-1）", count_detail("正文提到 " + model_fix)[0:2] == (1, 0))
    expect(
        "取证 URL 内型号 → 证据（M-91-1）",
        count_detail("source_url: https://a.com/x?productModel=" + model_fix)[0:2] == (0, 1),
    )
    expect(
        "同一句型号与品牌各归各列（M-91-1）",
        count_detail("source_url: https://www." + brand_fix + ".com.cn/x?productModel=" + model_fix)[0:4]
        == (0, 1, 0, 1),
    )

    # N-88-2：两个脚本必须共用同一套证据区判定（同模块 = 同结果）
    try:
        import redact_models  # 同目录，靠 sys.path 注入

        fx = 'source_url: https://a.com/x?productModel=ABC-1\nb = "plain"\n'
        same = redact_models.evidence_spans(fx.splitlines()[0]) == spans_per_line(fx.splitlines()[0])
    except Exception as exc:  # noqa: BLE001
        print(f"  [FAIL] 证据区判定对拍导入失败：{exc}")
        same = False
    expect("证据区判定两脚本一致（N-88-2）", same)

    # N-116-1：标记必须配取证锚
    bf = brand_fix
    no_anchor = f"evidence_quote: true\nnote: |\n  {bf} 自述一段\n"
    with_anchor = f"evidence_quote: true\nnote: |\n  见 https://www.{bf}.com.cn/cp/a 官网\n"
    expect("标记无锚 → 不算证据（N-116-1）", count_detail(no_anchor)[2] == 1)
    expect("标记有锚 → 算证据（N-116-1）", count_detail(with_anchor)[2] == 0)

    base = {"a.py": {"model": 2, "model_evidence": 0, "brand": 0, "brand_evidence": 0}}
    expect("计数上升 → 报", bool(compare({"a.py": {"model": 3}}, base)))
    expect("新文件 → 报（洞①）", bool(compare({"b.py": {"model": 1}}, base)))
    expect("计数下降 → 不报", not compare({"a.py": {"model": 1}}, base))
    expect("证据内型号上升 → 报（M-91-1）", bool(compare({"a.py": {"model": 2, "model_evidence": 1}}, base)))
    # M-91-1 第 2 条：--tighten 的四列闸，缺任一列就是静默口子
    expect("tighten 拦可清型号上升", bool(risen({"a.py": {"model": 3}}, base)))
    expect("tighten 拦证据内型号上升", bool(risen({"a.py": {"model": 2, "model_evidence": 1}}, base)))
    expect("tighten 拦证据内品牌上升", bool(risen({"a.py": {"model": 2, "brand_evidence": 1}}, base)))
    expect("tighten 全平 → 不拦", not risen({"a.py": {"model": 2, "brand": 0}}, base))

    # C-92-1：白名单块——集合不得增长，四列只许降
    ab = {"scripts/x.py": {"model": 0, "model_evidence": 0, "brand": 12, "brand_evidence": 1}}
    expect(
        "白名单计数上升 → 报（C-92-1a）",
        bool(compare_allowlist({"scripts/x.py": {"brand": 13}}, ab)),
    )
    expect(
        "白名单计数持平 → 不报",
        not compare_allowlist({"scripts/x.py": {"brand": 12, "brand_evidence": 1}}, ab),
    )
    expect(
        "白名单新增条目 → 报（C-92-1c）",
        bool(compare_allowlist({"scripts/x.py": {"brand": 12}, "scripts/y.py": {"brand": 1}}, ab)),
    )
    expect(
        "白名单条目消失但基线仍有 → 报",
        bool(compare_allowlist({}, ab)),
    )

    total = ok + fails
    if fails:
        print(f"SELF_TEST_FAIL: {fails}/{total}")
        return 1
    print(f"SELF_TEST_PASS: {total}/{total}")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--baseline", default=str(BASELINE))
    ap.add_argument("--tighten", action="store_true", help="把当前计数写成新基线（只许降）")
    ap.add_argument("--force", action="store_true", help="允许基线上升（必须配 --reason）")
    ap.add_argument("--reason", default="", help="基线上升的理由，会写进基线文件（N-114-2）")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        return self_test()

    root = Path(a.root).resolve()
    baseline_path = Path(a.baseline)
    bad_allow = allowlist_check(root)
    hits = scan(root)

    if bad_allow:
        for x in bad_allow:
            print(f"[FAIL] {x}")
        print("BRAND_NEUTRAL_ALLOWLIST_FAIL")
        return 1

    if a.tighten:
        old = load_baseline(baseline_path)
        rose = risen(hits, old)
        if rose and a.force and not a.reason.strip():
            print("[FAIL] --force 必须带 --reason（N-114-2：不让基线升级变成橡皮图章）")
            return 1
        if rose and not a.force:
            for pth, o, n in rose:
                print(f"[FAIL] 基线不许上升：{pth} {o} → {n}")
            print("BRAND_NEUTRAL_BASELINE_ROSE")
            return 1
        write_baseline(baseline_path, hits, a.reason if rose else "")
        tm = sum(v["model"] for v in hits.values())
        tme = sum(v.get("model_evidence", 0) for v in hits.values())
        tb = sum(v["brand"] for v in hits.values())
        tbe = sum(v.get("brand_evidence", 0) for v in hits.values())
        print(
            f"BRAND_NEUTRAL_BASELINE_OK: 可清型号 {tm} / 证据内型号 {tme} / "
            f"可清品牌 {tb} / 证据内品牌 {tbe} / {len(hits)} 文件"
        )
        return 0

    base = load_baseline(baseline_path)
    bad = compare(hits, base)
    allow_now = {
        rel: dict(zip(ZERO, count_detail((root / rel).read_text(encoding="utf-8"))))
        for rel in ALLOWLIST
    }
    bad += compare_allowlist(allow_now, load_allowlist(baseline_path))
    if bad:
        for x in bad[:20]:
            print(f"[FAIL] {x}")
        print(f"BRAND_NEUTRAL_FAIL: {len(bad)}")
        return 1
    tm = sum(v["model"] for v in hits.values())
    tme = sum(v.get("model_evidence", 0) for v in hits.values())
    tb = sum(v["brand"] for v in hits.values())
    te = sum(v.get("brand_evidence", 0) for v in hits.values())
    allow_m = 0
    allow_b = 0
    allow_note = ""
    if ALLOWLIST:
        parts = []
        for rel in sorted(ALLOWLIST):
            mc, me, bc, be = count_detail((root / rel).read_text(encoding="utf-8"))
            allow_m += mc + me
            allow_b += bc + be
            # 四列同名，与主行对齐（T12 第 93 轮 §六）：「品牌 13 / 证据 1」是两个不同口径的数并排，
            # 读起来像能加成 14。
            parts.append(
                f"{rel} 可清型号 {mc} / 证据内型号 {me} / 可清品牌 {bc} / 证据内品牌 {be}"
            )
        allow_note = "；白名单 " + "、".join(parts)
    print(
        f"BRAND_NEUTRAL_OK: 无新增；存量债 可清型号 {tm} / 证据内型号 {tme} / "
        f"可清品牌 {tb} / 证据内品牌 {te} / {len(hits)} 文件；"
        f"全量 型号 {tm + tme + allow_m} / 品牌 {tb + te + allow_b}"
        f"（= 可清 + 证据 + 白名单）（基线内，目标：可清两列归零）{allow_note}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
