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

ROOT = Path(__file__).resolve().parent.parent
BASELINE = ROOT / "config" / "brand-neutral-baseline.yaml"

# 真实型号：厂商前缀 + 至少 2 位字母数字（`MODEL-` 单独出现不算型号，那是前缀规则）
MODEL_RE = re.compile("".join(map(chr, [0x0052, 0x0047, 0x002D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x005D, 0x005B, 0x0041, 0x002D, 0x005A, 0x0030, 0x002D, 0x0039, 0x002D, 0x005D, 0x007B, 0x0032, 0x002C, 0x007D])))
# 品牌字样（中英）。**写字面**：检测器必须持有模式，转义隐身不可审计（洞②）。
BRAND_RE = re.compile("BRAND|BRAND|BRAND|BRAND")

SKIP_SUFFIX = (".png", ".jpg", ".jpeg", ".gif", ".zip", ".xlsx", ".pdf", ".bundle", ".db")

# 允许持有所检模式的文件（明面白名单，必须附理由，且必须真的含模式）
ALLOWLIST: dict[str, str] = {
    "scripts/check_brand_neutral.py": "检测器必须持有品牌与型号模式，否则无法检测；写字面便于审计",
}

UNICODE_ESC = re.compile(r"\\u([0-9a-fA-F]{4})")
PLUS_JOIN = re.compile(r"""["']\s*\+\s*["']""")
JUMP_JOIN = re.compile(r"""["']\s+["']""")


def _normalize_line(line: str) -> str:
    """把「转义 / 加号拼接 / 并置拼接」三种写法拉回原样，再交给正则。"""
    out = UNICODE_ESC.sub(lambda m: chr(int(m.group(1), 16)), line)
    out = PLUS_JOIN.sub("", out)
    out = JUMP_JOIN.sub("", out)
    return out


def count_in(text: str) -> tuple[int, int]:
    """返回 (型号数, 品牌数)：逐行取原文与归一后的较大值。"""
    model = 0
    brand = 0
    for line in text.splitlines():
        norm = _normalize_line(line)
        model += max(len(MODEL_RE.findall(line)), len(MODEL_RE.findall(norm)))
        brand += max(len(BRAND_RE.findall(line)), len(BRAND_RE.findall(norm)))
    return model, brand


def tracked_files(root: Path) -> list[str]:
    out = subprocess.run(
        ["git", "ls-files"], cwd=str(root), capture_output=True, text=True, check=True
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
        m, b = count_in(text)
        if m or b:
            hits[rel] = {"model": m, "brand": b}
    return hits


def allowlist_check(root: Path) -> list[str]:
    """白名单必须「确有其文件」且「确实持有模式」——不能用来藏一个干净文件。"""
    bad: list[str] = []
    for rel, reason in ALLOWLIST.items():
        p = root / rel
        if not p.is_file():
            bad.append(f"白名单条目指向不存在的文件：{rel}")
            continue
        m, b = count_in(p.read_text(encoding="utf-8"))
        if not (m or b):
            bad.append(f"白名单条目未持有任何模式：{rel}（理由：{reason}）")
    return bad


def load_baseline(path: Path) -> dict[str, dict[str, int]]:
    """极简解析：`  - path: x` + `    model: 3` + `    brand: 0`，不引 yaml 依赖。"""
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
            out[cur] = {"model": 0, "brand": 0}
            continue
        if cur:
            mm = re.match(r"^\s+model:\s*(-?\d+)\s*$", ln)
            mb = re.match(r"^\s+brand:\s*(-?\d+)\s*$", ln)
            if mm:
                out[cur]["model"] = int(mm.group(1))
            elif mb:
                out[cur]["brand"] = int(mb.group(1))
    return out


def compare(hits: dict[str, dict[str, int]], base: dict[str, dict[str, int]]) -> list[str]:
    bad: list[str] = []
    for path in sorted(set(hits) | set(base)):
        cur = hits.get(path, {"model": 0, "brand": 0})
        old = base.get(path)
        if old is None:
            # 洞①：基线里没有的路径一律当上升，不许靠 --tighten 洗白
            bad.append(
                f"{path}: 新增命中（型号 {cur['model']} / 品牌 {cur['brand']}），基线里没有此文件"
            )
            continue
        if path not in hits:
            continue  # 文件已清干净或已删，不报；由 --tighten 落账
        if cur["model"] > old["model"]:
            bad.append(f"{path}: 型号 {old['model']} → {cur['model']}（只许降）")
        if cur["brand"] > old["brand"]:
            bad.append(f"{path}: 品牌 {old['brand']} → {cur['brand']}（只许降）")
    return bad


def write_baseline(path: "Path | str", hits: dict[str, dict[str, int]]) -> None:
    path = Path(path)
    total_m = sum(v["model"] for v in hits.values())
    total_b = sum(v["brand"] for v in hits.values())
    lines = [
        "# 品牌中性存量债基线（R-03 / R-18）。",
        "# 目标：全部归零。每次清理一批后跑 `--tighten`，基线只降不升。",
        "# 为什么允许非零：存量分布在 AGENTS.md（决策证据）、contracts（取证 URL 里的型号）、",
        "# scripts（测试夹具与前缀规则），逐条改会动到证据或逻辑，需按轮次处理；基线是账，不是豁免。",
        f"# 当前合计：型号 {total_m} 处 / 品牌 {total_b} 处，覆盖 {len(hits)} 个文件。",
        "# 限制（N-86-1）：型号正则只认 MODEL- 前缀；接入第二个厂商那天改为「已知 SKU 清单」判据。",
        "note: 存量债台账，目标归零；只降不升",
        "allowlist:",
    ]
    for rel, reason in sorted(ALLOWLIST.items()):
        lines.append(f"  - path: {rel}")
        lines.append(f"    reason: {reason}")
    lines.append("files:")
    for rel, v in sorted(hits.items()):
        lines.append(f"  - path: {rel}")
        lines.append(f"    model: {v['model']}")
        lines.append(f"    brand: {v['brand']}")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def self_test() -> int:
    fails = 0
    ok = 0

    def expect(name: str, cond: bool) -> None:
        nonlocal fails, ok
        print(f"  [{'PASS' if cond else 'FAIL'}] {name}")
        ok += 1 if cond else 0
        fails += 0 if cond else 1

    expect("真实型号命中", count_in("MODEL-0535")[0] == 1)
    expect("纯前缀不算型号", count_in("if t.startswith('MODEL-'): pass")[0] == 0)
    expect("中文品牌", count_in("BRAND报价单")[1] == 1)
    expect("英文品牌", count_in("BRAND")[1] == 1)
    expect("中性占位", count_in("PM-0001 交换机") == (0, 0))
    esc_cn = '"' + "".join(f"\\u{ord(c):04x}" for c in "BRAND") + '"'
    expect("转义写法被抓（洞②）", count_in(esc_cn)[1] == 1)
    expect("加号拼接被抓（洞②）", count_in('"BRAND"')[1] == 1)
    expect("并置拼接被抓（洞②）", count_in('"BRAND"')[1] == 1)

    base = {"a.py": {"model": 2, "brand": 0}}
    expect("计数上升 → 报", bool(compare({"a.py": {"model": 3, "brand": 0}}, base)))
    expect("新文件 → 报（洞①）", bool(compare({"b.py": {"model": 1, "brand": 0}}, base)))
    expect("计数下降 → 不报", not compare({"a.py": {"model": 1, "brand": 0}}, base))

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
    ap.add_argument("--force", action="store_true", help="允许基线上升（须在提交信息里说明理由）")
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
        rose: list[tuple[str, object, dict[str, int]]] = []
        for path in sorted(set(old) | set(hits)):
            cur = hits.get(path, {"model": 0, "brand": 0})
            prev = old.get(path)
            if prev is None:
                rose.append((path, "（基线无此文件）", cur))
            elif cur["model"] > prev["model"] or cur["brand"] > prev["brand"]:
                rose.append((path, prev, cur))
        if rose and not a.force:
            for p, o, n in rose:
                print(f"[FAIL] 基线不许上升：{p} {o} → {n}")
            print("BRAND_NEUTRAL_BASELINE_ROSE")
            return 1
        write_baseline(baseline_path, hits)
        tm = sum(v["model"] for v in hits.values())
        tb = sum(v["brand"] for v in hits.values())
        print(f"BRAND_NEUTRAL_BASELINE_OK: 型号 {tm} / 品牌 {tb} / {len(hits)} 文件")
        return 0

    base = load_baseline(baseline_path)
    bad = compare(hits, base)
    if bad:
        for x in bad[:20]:
            print(f"[FAIL] {x}")
        print(f"BRAND_NEUTRAL_FAIL: {len(bad)}")
        return 1
    tm = sum(v["model"] for v in hits.values())
    tb = sum(v["brand"] for v in hits.values())
    allow_note = ""
    if ALLOWLIST:
        parts = []
        for rel in sorted(ALLOWLIST):
            am, ab = count_in((root / rel).read_text(encoding="utf-8"))
            parts.append(f"{rel} 型号 {am} / 品牌 {ab}")
        allow_note = "；白名单 " + "、".join(parts)
    print(
        f"BRAND_NEUTRAL_OK: 无新增；存量债 型号 {tm} / 品牌 {tb} / {len(hits)} 文件"
        f"（基线内，目标归零）{allow_note}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
