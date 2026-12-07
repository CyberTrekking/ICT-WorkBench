"""决策落点体检：定期比对「决策表」和「代码现状」，把三类问题报出来。

  ① 编号空洞：D-000~最大编号之间，AGENTS.md 里查不到的编号
  ② 落点消失：上次还找得到落点，这次找不到了（代码被删/被改名/被重写）
  ③ 应落未落：讲配单/价格/选型的决策，代码里一个落点也找不到

用法：
  python3 spikes/pick/audit_decisions.py           # 体检，有告警退出码 1
  python3 spikes/pick/audit_decisions.py --bless   # 体检并把本次结果存为新基线

建议节奏：每次改完 pick_any.py 等引擎代码，或每次往 AGENTS.md 追加决策后跑一次。
"""
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import build_decision_map as B  # noqa: E402

SNAP = os.path.join(B.ROOT, "spikes/pick/decisions-map.json")

# 已确认的编号空档：不是内容丢失，是编号体系换过，不再当告警报。
# 依据（2026-12-06 溯源）：D-101~D-127 的来源列写的是旧档 ADR-0xx，说明早先用 ADR 编号，
# 转成 D 编号时只给有实质内容的条目发了号，D-031~D-100 是那次转号留下的空档；
# D-128~D-200 则是 2026-12-03 新一批决策直接从 D-201 起编时主动留空的。
KNOWN_GAPS = [
    (31, 100, "旧档 ADR 转 D 编号时的空档，内容已并入 D-102~D-117 等条目"),
    (128, 200, "2026-12-03 新决策从 D-201 起编，此段主动留空"),
    (241, 241, "docx 内已注明保留给「门禁审查员资格」，尚未复活"),
    (224, 225, "未启用的预留号，档内无任何引用"),
    (276, 283, "预留段，档内无条目引用"),
    (215, 215, "T9 审查先例：插入该行会移动冻结三锚点，故保留不用"),
]


def in_known(n):
    for a, b, why in KNOWN_GAPS:
        if a <= n <= b:
            return why
    return None


def main():
    rows = B.build()
    now = {r["id"]: r for r in rows}
    old = {}
    if os.path.exists(SNAP):
        old = json.load(open(SNAP, encoding="utf-8"))

    # ① 编号空洞，分「已确认空档」和「异常空号」
    nums = sorted(int(re.sub(r"\D", "", i)) for i in now)
    lo, hi = (nums[0], nums[-1]) if nums else (0, 0)
    holes = [n for n in range(lo, hi + 1) if n not in set(nums)]
    known = [n for n in holes if in_known(n)]
    unknown = [n for n in holes if not in_known(n)]

    # ② 落点消失
    lost = []
    for did, snap in old.items():
        cur = now.get(did)
        if snap.get("file") and (not cur or not cur.get("file")):
            lost.append(did)

    # ③ 应落未落
    missing = [r for r in rows if r["verdict"].startswith("应落未落")]

    print(f"决策 {len(rows)} 条；编号区间 D-{lo:03d}~D-{hi:03d}")
    print(f"  ① 编号空洞：{len(holes)} 个（已确认空档 {len(known)} / 异常空号 {len(unknown)}）")
    for a, b, why in KNOWN_GAPS:
        print(f"     已确认 D-{a:03d}" + (f"~D-{b:03d}" if b > a else "") + f"：{why}")
    if unknown:
        print("     ⚠ 异常空号：" + "、".join(f"D-{n:03d}" for n in unknown))
    print(f"  ② 落点消失（对比上次基线）：{len(lost)}")
    for d in lost:
        print(f"     {d}  之前落点 {old[d].get('file')}")
    print(f"  ③ 应落未落（讲配单/价格/选型但代码无落点）：{len(missing)}")
    for r in missing:
        print(f"     {r['id']}  {r['title'][:44]}")

    if "--bless" in sys.argv:
        json.dump({r["id"]: {"file": r["file"], "hits": r["hits"], "verdict": r["verdict"]}
                   for r in rows}, open(SNAP, "w", encoding="utf-8"),
                  ensure_ascii=False, indent=1)
        print("\n已把本次结果存为新基线。")
        return 0

    bad = bool(lost or missing or unknown)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
