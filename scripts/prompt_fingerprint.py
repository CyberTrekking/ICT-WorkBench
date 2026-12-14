#!/usr/bin/env python3
"""提示指纹（round 441→443）：按档分段、段内整行去重、**每段单独出九个计数**，再加一个全文短哈希。

演进：
- 440 数裸词：措辞一改数字变（假红）、一处增一处减互抵（假绿）。
- 441 全文按行去重：能抓「整类提示被删」，但删掉一整档、或把一条从 A 档挪到 B 档，数字不变。
- 443 每段单独出一组 `a/b/c/...`（九类，顺序固定），段与段之间用 `|` 隔开；
  末尾 `@hash` 是全文（去空白、排序后）的短哈希——措辞微调会让它变，提醒「数没变但话变了」，
  但**不把它当断言**（改文案本就该允许）。

格式示例：`h:0/0/0/0/1/0/0/0/0|0/0/0/0/1/0/0/0/0@3f2a1c`
"""
from __future__ import annotations

import hashlib
import re
import sys

CATS = (
    ("端口富余", lambda l: "端口富余" in l),
    ("⚠", lambda l: l.startswith("⚠")),
    ("不可交付", lambda l: l.startswith("不可交付")),
    ("不含", lambda l: "不含" in l),
    ("偏离", lambda l: l.startswith("[偏离]")),
    ("上联已占满", lambda l: l.startswith("上联已占满")),
    ("降速", lambda l: l.startswith("[降速]")),
    ("主备", lambda l: "主备" in l),
    ("向上取整", lambda l: "向上取整" in l),
    # round 525（D-661）：AP 层没写无线指标时那句披露。原来九类全不覆盖它——
    # 加一句、删一句探针一条不红（和历史 P3-438-3 同一类盲区）。
    ("无线指标", lambda l: "没写无线制式或速率" in l),
    # round 526（D-663）：有线层一条要求都没写时的披露，与「无线指标」同一类盲区。
    ("无要求层", lambda l: "没写端口数也没写规格" in l),
    # round 538：`【连接】` 这一族（没写层位 / 并列核心 / 多网关 / 上联）原来十类一条都不盖。
    # round 528 那句「接在谁下面」改完后零变化、round 537 新加的「并列最上层」也看不见——
    # 两轮都是同一个盲区。这里给连接族单独一类。
    ("连接", lambda l: "【连接】" in l),
)
TIER = re.compile(r"^---\s*.+?档\s*---$")


def segments(text: str) -> list[list[str]]:
    segs: list[list[str]] = [[]]
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        if TIER.match(line):
            segs.append([])
            continue
        segs[-1].append(line)
    return [s for s in segs if s]


def seg_counts(seg: list[str]) -> list[int]:
    uniq = set(seg)
    return [len({l for l in uniq if hit(l)}) for _n, hit in CATS]


def fingerprint(text: str) -> str:
    segs = segments(text)
    groups = ["/".join(str(x) for x in seg_counts(s)) for s in segs]
    all_lines = sorted({l for s in segs for l in s})
    digest = hashlib.sha256("\n".join(all_lines).encode("utf-8")).hexdigest()[:6]
    return "h:" + "|".join(groups) + "@" + digest


def main() -> int:
    if "--self-test" in sys.argv:
        a = "\n".join(
            [
                "--- 经济档 ---",
                "  [偏离] A 能力富余：约 1.2 倍",
                "  [偏离] A 能力富余：约 1.2 倍",  # 段内重复：只算一次
                "--- 均衡档 ---",
                "  不可交付：某层没选出机型",
                "--- 性能档 ---",
                "  [降速] 4 个靠万兆口承担",
            ]
        )
        # 同一条提示从均衡档挪到经济档：段数不变、总数不变，但分档必须变
        b = a.replace("--- 均衡档 ---\n  不可交付：某层没选出机型", "--- 均衡档 ---").replace(
            "--- 性能档 ---", "  [偏离] A 能力富余：约 1.2 倍\n--- 性能档 ---"
        )
        # 删掉性能档整段
        c = a.split("--- 性能档 ---")[0]
        fa, fb, fc = fingerprint(a), fingerprint(b), fingerprint(c)
        if fa.split("@")[0].count("|") != 2:
            print(f"PROMPT_FP_FAIL：应切成 3 段：{fa}")
            return 1
        if fa == fb:
            print(f"PROMPT_FP_FAIL：把提示从一档挪到另一档，指纹没变：{fa}")
            return 1
        if fa == fc:
            print(f"PROMPT_FP_FAIL：删掉一档整段，指纹没变：{fa}")
            return 1
        if fingerprint(a.replace("1.2 倍", "1.3 倍")).split("@")[1] == fa.split("@")[1]:
            print("PROMPT_FP_FAIL：措辞变了哈希却没动（哈希失去提示作用）")
            return 1
        # round 538：连接族那句删掉，计数必须掉
        d = a.replace("--- 均衡档 ---", "--- 均衡档 ---\n  【连接】这几层没写层位：接入机——按现有顺序排的")
        fd = fingerprint(d)
        if fa == fd:
            print(f"PROMPT_FP_FAIL：加一条【连接】提示，指纹没变（连接族又瞎了）：{fa}")
            return 1
        dd = fingerprint(d.replace("【连接】这几层没写层位：接入机——按现有顺序排的\n", ""))
        if dd.split("@")[0] == fd.split("@")[0]:
            print("PROMPT_FP_FAIL：删掉【连接】提示，计数没掉")
            return 1
        print("PROMPT_FP_SELFTEST_OK：段内去重、跨档挪动会变、删一档会变、措辞变哈希变")
        return 0
    text = sys.stdin.read()
    fp = fingerprint(text)
    if "--no-hash" in sys.argv:
        # round 444（P3-443-2）：哈希进了探针基线就等于断言（逐字节 diff）。
        # 比对时用 `--no-hash` 只比计数；哈希单独看，变了要人工确认是「措辞改了」而不是「提示丢了」。
        fp = fp.split("@")[0]
    print(fp)
    return 0


if __name__ == "__main__":
    sys.exit(main())
