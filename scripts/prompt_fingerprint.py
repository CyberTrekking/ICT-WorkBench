#!/usr/bin/env python3
"""round 441（P3-440-1）：提示指纹——按「整行去重后计数」，不数词频。

440 的九类是裸词出现次数，审查方点出两个后果：措辞微调数字就变（假红）、
同一提示增一处减一处会互抵（假绿）。本脚本改成：先把输出行按行首/关键标记归到九类，
**同一行只算一次**（多档报价区会重复打印同一句），再数「不同的行有几条」。

`--self-test`：喂一组构造行，断言「重复行只算一次」「换措辞但行不变时计数不变」。
"""
from __future__ import annotations

import sys

# 顺序固定：探针行里的 h: 段就按这个顺序输出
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
)


def counts(text: str) -> list[int]:
    lines = [l.strip() for l in text.splitlines() if l.strip()]
    out: list[int] = []
    for _name, hit in CATS:
        out.append(len({l for l in lines if hit(l)}))
    return out


def main() -> int:
    if "--self-test" in sys.argv:
        sample = "\n".join(
            [
                "  [偏离] A 能力富余：约 1.2 倍",
                "  [偏离] A 能力富余：约 1.2 倍",  # 同句重复打印：只算一次
                "  [偏离] B 能力富余：约 1.5 倍",
                "  ⚠ 需人工确认",
                "  不可交付：某层没选出机型",
                "  合计单价 100.00（不含 40G 模块价）",
                "  上联已占满：已无富余",
                "  [降速] 4 个靠万兆口承担",
                "  写了主备，但只写了 1 台",
            ]
        )
        got = counts(sample)
        want = [0, 1, 1, 1, 2, 1, 1, 1, 0]
        # 措辞微调（行数不变）计数不该变：把 1.2 倍改成 1.3 倍
        tuned = sample.replace("1.2 倍", "1.3 倍")
        if got != want or counts(tuned) != want:
            print(f"PROMPT_FP_FAIL：{got} != {want}（或措辞微调后变了）")
            return 1
        print("PROMPT_FP_SELFTEST_OK：重复行只算一次、措辞微调不改计数")
        return 0
    c = counts(sys.stdin.read())
    print("h:" + "/".join(str(x) for x in c))
    return 0


if __name__ == "__main__":
    sys.exit(main())
