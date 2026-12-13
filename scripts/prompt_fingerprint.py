#!/usr/bin/env python3
"""round 441/442：提示指纹——按「档位分段、段内整行去重」计数。

440 数裸词（措辞一改假红、一处增一处减互抵假绿）；441 改成整行去重，但全文去重又留了个洞：
把某一档（经济/均衡/性能）的提示整段删掉，指纹一位不变。442 补上分段：

1. 先按 `--- 经济档 / 均衡档 / 性能档 ---` 切段（切不出段就整段当一段）；
2. **段内**按行去重，再按九类计数；
3. 各段相加——某档整块没提示，数字立刻掉。

`--self-test`：① 同一句重复只算一次；② 措辞微调不改计数；③ 删掉一档整段必须变。
"""
from __future__ import annotations

import re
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
TIER = re.compile(r"^---\s*.+?档\s*---$")


def _segments(text: str) -> list[list[str]]:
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


def counts(text: str) -> list[int]:
    total = [0] * len(CATS)
    for seg in _segments(text):
        uniq = set(seg)
        for i, (_name, hit) in enumerate(CATS):
            total[i] += len({l for l in uniq if hit(l)})
    return total


def main() -> int:
    if "--self-test" in sys.argv:
        body = "\n".join(
            [
                "--- 经济档 ---",
                "  [偏离] A 能力富余：约 1.2 倍",
                "  [偏离] A 能力富余：约 1.2 倍",  # 段内重复：只算一次
                "  [偏离] B 能力富余：约 1.5 倍",
                "  不可交付：某层没选出机型",
                "--- 均衡档 ---",
                "  不可交付：某层没选出机型",  # 与上一档同句，但属于另一档：另算
                "  ⚠ 需人工确认",
                "--- 性能档 ---",
                "  [降速] 4 个靠万兆口承担",
                "  合计单价 100.00（不含 40G 模块价）",
            ]
        )
        want = [0, 1, 2, 1, 2, 0, 1, 0, 0]
        tuned = body.replace("1.2 倍", "1.3 倍")
        # 删掉性能档整段：降速与「不含」必须掉到 0
        cut = body.split("--- 性能档 ---")[0]
        c_cut = counts(cut)
        if counts(body) != want or counts(tuned) != want:
            print(f"PROMPT_FP_FAIL：{counts(body)} != {want}（或措辞微调后变了）")
            return 1
        if c_cut[6] != 0 or c_cut[3] != 0:
            print(f"PROMPT_FP_FAIL：删掉性能档后指纹没掉（降速 {c_cut[6]} / 不含 {c_cut[3]}）")
            return 1
        print("PROMPT_FP_SELFTEST_OK：段内去重、措辞微调不改、删一档会掉")
        return 0
    print("h:" + "/".join(str(x) for x in counts(sys.stdin.read())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
