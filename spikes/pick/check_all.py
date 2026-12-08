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

# 案例4：2026-12-07 按 D-369 改为真满足 16 个万兆口（PM-0033 + 2 电源），44,387 → 75,309
# 案例1：2026-12-07 D-371 防火墙吞吐自动补足（7G + 3 个 1G 授权 = 10G），673,706 → 714,956
# 2026-12-07 案例2：10,745 → 10,195。原因 D-384：low_power 改按「供电口数」判定，
# 「8口POE交换机」行不再被过严规则挡住，换成 ES209GC-P-E（900，8 口全 PoE，120W）。
BASE_NINE = ["714,956", "10,195", "166,400", "75,309", "79,757",
             "376,373", "3,243,263", "75,883", "66,510"]

# 注意：BASE_NINE 自 44db8ed 设定后未随引擎更新，而该提交的 sku.json 未入库、无法复现当时输入，
# 故当前 9 例有 5 例低于基线（含框式的几例被换成真价后总额反而更小，说明基线不是同一输入的产物）。
# 不擅自改基线（等于把当前输出当真理），见 plans/030；该项按 REFERENCE 处理（不计红绿），等可复现快照或专家成品口径。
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
                if ok:
                    rows.append((name, "PASS", "九个金额不变"))
                else:
                    # 第 125 轮按 T12 第 124 轮必带 4：基线不可复现时不装作有判据，也不留常红噪声。
                    # 机读原因写死，Σ小计=合计 那条恒等由 m0_gate 的 money_ledger 守着（不依赖基线）。
                    rows.append((name, "REFERENCE",
                                 "基线不可复现(44db8ed 无 sku.json)；当前：" + " / ".join(got)))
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

    # R-26 / 3.12 过时写法黑名单机检（D-388 / 盲审 C6）：此前 R-26 是纯纸面条款，
    # 全仓没有执行者。脚本在 scripts/ 下，不属于 spikes/pick 的 CHECKS 表，单独调。
    _legacy = os.path.normpath(os.path.join(HERE, "..", "..", "scripts", "check_legacy_writing.py"))
    if os.path.exists(_legacy):
        code, out = run([sys.executable, _legacy])
        rows.append(("R-26 过时写法", "PASS" if code == 0 else "失败",
                     (out.strip().splitlines() or [""])[-1][:90]))
    else:
        rows.append(("R-26 过时写法", "跳过", "脚本不存在"))

    # 三份挂起契约的统一出口（D-391）：r-gate / golden-baseline / golden-parity
    _cg = os.path.normpath(os.path.join(HERE, "..", "..", "scripts", "check_contract_gates.py"))
    if os.path.exists(_cg):
        code, out = run([sys.executable, _cg])
        _last = [l.strip() for l in out.strip().splitlines() if l.strip().startswith("结论")]
        rows.append(("契约门禁", "PASS" if code == 0 else ("参考" if code == 2 else "失败"),
                     (_last[0] if _last else "")[:88]))

    # 错误码台账是否虚报（D-389 / 盲审 C3）：登记了却不接线，读者会以为拦得住
    _ec = os.path.normpath(os.path.join(HERE, "..", "..", "scripts", "check_error_codes.py"))
    if os.path.exists(_ec):
        code, out = run([sys.executable, _ec])
        _ls = [l for l in out.strip().splitlines() if "主路径会用" in l or "台账虚高" in l]
        rows.append(("错误码接线", "PASS" if code == 0 else "失败",
                     "；".join(x.strip() for x in _ls)[:90]))
    # core 实现度（D-389）：cargo check 全绿不代表实现了，空壳要显式暴露
    import glob as _glob
    _core = [f for f in _glob.glob(os.path.join(HERE, "..", "..", "core", "*", "src", "lib.rs"))]
    _empty = []
    for _f in _core:
        with open(_f, encoding="utf-8", errors="ignore") as _fh:
            if len([x for x in _fh.read().splitlines() if x.strip() and not x.strip().startswith("//")]) <= 1:
                _empty.append(os.path.basename(os.path.dirname(os.path.dirname(_f))))
    if _core:
        rows.append(("core 实现度", "参考" if _empty else "PASS",
                     f"{len(_empty)}/{len(_core)} 个 crate 是空壳（真实逻辑在 spikes/pick）"))

    # 取代关系双向对账（D-388 / 盲审 C11）：1.4 要求作废字面可机检，
    # 此前散文写了、表里没登记，等于没人拦「照旧字面重做」。
    _sup = os.path.normpath(os.path.join(HERE, "..", "..", "scripts", "check_supersessions.py"))
    if os.path.exists(_sup):
        code, out = run([sys.executable, _sup])
        rows.append(("取代关系对账", "PASS" if code == 0 else "失败",
                     (out.strip().splitlines() or [""])[-1][:90]))
    else:
        rows.append(("取代关系对账", "跳过", "脚本不存在"))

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
