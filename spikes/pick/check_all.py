"""一键体检：把九个检查串起来，一条命令看总账。

以前要挨个跑 audit_gap / audit_cross / audit_cover / audit_quote / audit_cost /
audit_frame / doctor / 九案例回归 / NL 自检，漏跑一个就可能带着问题交付。
本脚本按顺序全跑一遍，末尾给总表：PASS / 有警告 / 失败。

用法：
    python3 spikes/pick/check_all.py          # 全跑
    python3 spikes/pick/check_all.py --fast   # 跳过 NL 自检（省 1 分钟）
"""
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)

# 案例4：2026-12-07 按 D-369 改为真满足 16 个万兆口（MODEL-0536 + 2 电源），44,387 → 75,309
# 案例1：2026-12-07 D-371 防火墙吞吐自动补足（7G + 3 个 1G 授权 = 10G），673,706 → 714,956
# 2026-12-07 案例2：10,745 → 10,195。原因 D-384：low_power 改按「供电口数」判定，
# 「8口POE交换机」行不再被过严规则挡住，换成 ES209GC-P-E（900，8 口全 PoE，120W）。
BASE_NINE = ["714,956", "10,195", "166,400", "75,309", "79,757",
             "376,373", "3,243,263", "75,883", "66,510"]

# (名称, 脚本, 判定为通过的输出特征)
CHECKS = [
    ("九案例金额回归", None, None),
    ("清单覆盖核对", "audit_cover.py", "问题 0 处"),
    ("交叉自洽", "audit_cross.py", "不自洽 0 处"),
    ("缺口标注", "audit_gap.py", "未标注 0 行"),
    ("对外泄露", "audit_quote.py", "泄露 0 处"),
    ("成本比价", "audit_cost.py", "[OK]"),
    ("框式缺件", "audit_frame.py", "0 个存在框式缺件"),
    ("数据体检", "doctor.py", "权重 0"),
]


def run(cmd):
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=1800)
    return p.returncode, (p.stdout or "") + (p.stderr or "")


def main():
    fast = "--fast" in sys.argv
    rows = []
    for name, script, ok_kw in CHECKS:
        if script is None:
            try:
                import pick_any as P
                got = [f"{P.compute(c)['tp']:,.0f}" for c in "123456789"]
                ok = got == BASE_NINE
                rows.append((name, "PASS" if ok else "失败",
                             "九个金额不变" if ok else "变了：" + " / ".join(got)))
            except Exception as e:  # noqa: BLE001
                rows.append((name, "失败", str(e)[:80]))
            continue
        path = os.path.join(HERE, script)
        if not os.path.exists(path):
            rows.append((name, "跳过", "脚本不存在"))
            continue
        code, out = run([sys.executable, path])
        tail = [ln for ln in out.strip().splitlines() if ln.strip()]
        last = tail[-1] if tail else ""
        if code != 0:
            rows.append((name, "失败", last[:90]))
        elif ok_kw and ok_kw in out:
            rows.append((name, "PASS", last[:90]))
        else:
            rows.append((name, "需关注", last[:90]))

    if not fast:
        code, out = run([sys.executable, os.path.join(HERE, "nl_selftest.py")])
        rows.append(("自然语言三档自检", "PASS" if code == 0 else "失败",
                     (out.strip().splitlines() or [""])[-1][:90]))

    print("\n" + "=" * 78)
    print(f"{'检查项':28} {'结果':6} 说明")
    print("-" * 78)
    bad = 0
    for name, st, msg in rows:
        if st in ("失败", "警告", "需关注"):
            bad += 1
        print(f"{name:28} {st:6} {msg[:38]}")
    print("-" * 78)
    print(f"{len(rows)} 项：通过 {sum(1 for r in rows if r[1] == 'PASS')}，"
          f"需关注 {bad}")
    return 1 if any(r[1] == "失败" for r in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
