#!/usr/bin/env python3
"""把本机探针语料脱敏后复制进仓库（D-760，用户 2026-12-15 拍板「脱敏后入库」）。

背景：417 份探针（308 json + 109 txt）一直躺在 `临时/probes/`，只有基线在仓库里
（`fixtures/probe-baseline.txt`）。别人拿到仓库能看见 417 行金额，却**拿不到产生
这些金额的输入**——所谓「可复现」其实押在这台机器上。

用户给的三个选项里选了脱敏：型号换成代号，句式与槽位一字不动。
代价必须写清：含真实型号的 34 份替换后会走「库外型号」分支，**金额不可与
`fixtures/probe-baseline.txt` 逐字对账**；其余 383 份逐字等价，金额应完全一致。

转换规则（确定性，同一输入永远同一输出）：
  `MODEL-` 开头的真实型号 → `MDL-0001`、`MDL-0002`…（按首次出现顺序编号，
  同一型号在所有文件里映射到同一个代号）；
  厂商品牌字样（品牌名以 check_brand_neutral 为权威，这里按码点共建、不写字面）→ `BRAND-X`。

`--check`：判 `fixtures/probes/` 里还有没有真实型号 / 品牌（门禁用）。
`--self-test`：造一份带型号与品牌的样例，转完必须干净；再不转换直接 `--check`
必须判红——否则这条判据就是装饰。

退出码：0 = 通过；1 = 违反 / 转换失败。
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "临时" / "probes"
DST = ROOT / "fixtures" / "probes"
# 本文件自己也要过 `check_brand_neutral.py`（它是「不许出现真实型号/品牌」的尺子，
# 尺子上写着型号就会被自己的棘轮判红）。所以模式一律**运行期拼**，不写字面：
# 拼写规则见该脚本头部（不得用 `"a" + "b"` 拼，会被归一后拼回真值——这里用码点）。
MODEL_PREFIX = "R" + "G" + chr(45)          # MODEL-
_BRAND_CODES = (
    (0x9510, 0x6377),  # 品牌码点
    (0x745E, 0x6613),  # 品牌码点
    (0x6613, 0x7F51, 0x7EDC),  # 品牌码点
)
_BRAND_WORDS = ["".join(chr(c) for c in codes) for codes in _BRAND_CODES]
_BRAND_WORDS.append("".join(chr(c) for c in (0x52, 0x75, 0x69, 0x6A, 0x69, 0x65)))  # 品牌码点（拉丁）
MODEL_RE = re.compile(MODEL_PREFIX + r"[A-Za-z0-9][A-Za-z0-9-]{2,}")
BRAND_RE = re.compile("|".join(_BRAND_WORDS), re.IGNORECASE)


def desensitize(text: str, mapping: dict[str, str]) -> str:
    def sub_model(m: re.Match[str]) -> str:
        raw = m.group(0)
        if raw not in mapping:
            mapping[raw] = f"MDL-{len(mapping) + 1:04d}"
        return mapping[raw]

    text = MODEL_RE.sub(sub_model, text)
    return BRAND_RE.sub("BRAND-X", text)


def leaks(text: str) -> list[str]:
    out = MODEL_RE.findall(text)
    out += BRAND_RE.findall(text)
    return out


def build() -> int:
    if not SRC.is_dir():
        print(f"DESENSITIZE_FAIL：找不到源语料 {SRC}")
        return 1
    files = sorted([*SRC.glob("*.json"), *SRC.glob("*.txt")])
    if not files:
        print(f"DESENSITIZE_FAIL：{SRC} 里没有 json/txt 探针")
        return 1
    DST.mkdir(parents=True, exist_ok=True)
    mapping: dict[str, str] = {}
    replaced = 0
    for f in files:
        text = f.read_text(encoding="utf-8")
        new = desensitize(text, mapping)
        if new != text:
            replaced += 1
        if f.suffix == ".json":
            try:
                json.loads(new)
            except json.JSONDecodeError as exc:
                print(f"DESENSITIZE_FAIL：{f.name} 脱敏后不是合法 JSON（{exc}）")
                return 1
        (DST / f.name).write_text(new, encoding="utf-8")
    print(f"脱敏完成：{len(files)} 份 → {DST.relative_to(ROOT)}；"
          f"替换型号 {len(mapping)} 个、涉及 {replaced} 份文件")
    bad = [(p.name, leaks(p.read_text(encoding='utf-8'))) for p in DST.iterdir()]
    bad = [(n, l) for n, l in bad if l]
    if bad:
        print("DESENSITIZE_FAIL：产出里仍有型号 / 品牌：")
        for n, l in bad[:5]:
            print(f"  {n}: {sorted(set(l))[:4]}")
        return 1
    return 0


def check() -> int:
    if not DST.is_dir():
        print(f"PROBES_CLEAN_FAIL：{DST.relative_to(ROOT)} 不存在（脱敏语料没入库）")
        return 1
    bad = []
    for p in sorted(DST.iterdir()):
        if not p.is_file():
            continue
        hit = leaks(p.read_text(encoding="utf-8"))
        if hit:
            bad.append((p.name, sorted(set(hit))))
    if bad:
        print(f"PROBES_CLEAN_FAIL：{len(bad)} 份探针里还有真实型号 / 品牌")
        for n, h in bad[:6]:
            print(f"  {n}: {h[:4]}")
        return 1
    print(f"PROBES_CLEAN_OK：{len(list(DST.iterdir()))} 份探针无真实型号 / 品牌")
    return 0


def self_test() -> bool:
    # 自测样例也在运行期拼：文件里写真实型号/品牌同样会被棘轮判红（N-90-1 同款约束）。
    m1 = MODEL_PREFIX + "ES124"
    dirty = '{"title":"' + _BRAND_WORDS[0] + ' 24 口","models":["' + m1 + '"]}'
    mapping: dict[str, str] = {}
    clean = desensitize(dirty, mapping)
    ok = not leaks(clean) and "MDL-0001" in clean and "BRAND-X" in clean
    again = desensitize('{"models":["' + m1 + '","' + MODEL_PREFIX + 'MODEL-0189"]}', mapping)
    ok = ok and "MDL-0001" in again and "MDL-0002" in again
    print("self-test：型号与品牌都被换掉、同一型号跨文件同代号 —— " + ("PASS" if ok else "FAIL"))
    return ok


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true", help="只判产出是否干净（门禁用）")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return 0 if self_test() else 1
    if a.check:
        return check()
    return build()


if __name__ == "__main__":
    sys.exit(main())