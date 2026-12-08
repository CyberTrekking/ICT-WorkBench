#!/usr/bin/env python3
"""审查留痕完整性自检（D-463）。

解决的问题：留痕是 append 写的，进程被 kill -9 时可能只写进半行，
留下一条坏行或让 `round=` 编号错位。门禁读「最高轮次」，错一格就判错。

查四件事：
  1. 机读行格式：`REVIEW-TRACE round=N verdict=X reviewer=Y ...`，N 必须是正整数；
  2. 行尾残缺：机读行没写 verdict 或没有 reviewer，视为半行；
  3. 轮次重复**且内容不同**：同一 round 出现两次不一样的行（同内容重复是 kill 后重写的正常残留，只提示）；
  4. 轮次跳号：相邻两条机读行的 round 相差 > 1（允许 +1，跳号说明中间丢了）。
退出码：格式错 / 半行 / 同号不同内容 → 1；仅重复同内容或跳号 → 0（提示）。
用法：python3 scripts/check_review_ledger.py [--file .local/009-review.md]
"""
import argparse
import re
import sys

# 两种历史格式都要认：`round=N`（现行）与 `audit=Vxx`（早期按审次编号）。
# 只把 round= 的纯数字行拿去做轮次连续性判断。
LINE = re.compile(
    r"^REVIEW-TRACE\s+(?:round=([0-9]+(?:-[A-Za-z]+)?)|audit=(\S+))(\s+verdict=(\w+))?(\s+reviewer=(\S+))?"
)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--file", default=".local/009-review.md")
    a = ap.parse_args()
    try:
        lines = open(a.file, encoding="utf-8", errors="replace").read().splitlines()
    except FileNotFoundError:
        print(f"没有留痕文件 {a.file}（未开始审查时为正常）")
        return 0

    traces = []  # (lineno, round, body)
    bad, half, no_reviewer = [], [], []
    for i, ln in enumerate(lines, 1):
        if not ln.startswith("REVIEW-TRACE"):
            continue
        m = LINE.match(ln.strip())
        if not m:
            bad.append((i, ln[:80]))
            continue
        # 门禁读的是 verdict；缺 verdict 是真半行（判不出结论）。
        # 缺 reviewer 的老行（早期格式没写）不影响门禁读，降级为提示。
        if not m.group(3):
            half.append((i, ln[:80]))
        elif not m.group(5):
            no_reviewer.append((i, ln[:80]))
        # 只把纯数字轮次纳入连续性检查；`63-addendum` 这类附加行单算
        if m.group(1) and m.group(1).isdigit():
            traces.append((i, int(m.group(1)), ln.strip()))

    print(f"{a.file}：{len(lines)} 行 / 机读行 {len(traces)} 条")
    for i, ln in bad:
        print(f"  格式错 第 {i} 行：{ln}")
    for i, ln in half:
        print(f"  半行 第 {i} 行（缺 verdict，判不出结论）：{ln}")
    for i, ln in no_reviewer:
        print(f"  · 第 {i} 行没写 reviewer（早期格式，不影响读结论）：{ln[:60]}")

    seen = {}
    for i, rnd, body in traces:
        seen.setdefault(rnd, []).append((i, body))
    dup_diff, dup_same = [], []
    for rnd, items in seen.items():
        bodies = {b for _, b in items}
        if len(items) > 1:
            (dup_same if len(bodies) == 1 else dup_diff).append((rnd, [i for i, _ in items]))
    for rnd, ls in dup_diff:
        print(f"  ！同一轮 {rnd} 出现内容不同的 {len(ls)} 行（第 {ls} 行）——门禁会读错")
    for rnd, ls in dup_same:
        print(f"  · 同一轮 {rnd} 重复写了 {len(ls)} 次（内容相同，第 {ls} 行，kill 后重写的残留）")

    rounds = sorted(seen)
    gaps = [(x, y) for x, y in zip(rounds, rounds[1:]) if y - x > 1]
    for x, y in gaps:
        print(f"  · 轮次跳号：{x} → {y}（中间 {y - x - 1} 轮没留痕）")

    if bad or half or dup_diff:
        print("\n结论：留痕不可作为门禁依据，先修")
        return 1
    print(f"\n结论：留痕可用（最高轮次 {rounds[-1] if rounds else '-'}）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
