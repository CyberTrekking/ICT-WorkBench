#!/usr/bin/env python3
"""三份挂起契约的执行入口（golden-baseline / golden-parity / r-gate）。

背景：这三份契约在 `contracts/` 里长期挂着 `status: SUSPENDED`，各自其实**已有脚本能跑**
（`measure_r.py` / `check_golden_adjudication.py` / `eval_top1.py`），但没有任何门禁调用它们，
等于三把锁挂在墙上没装到门上。本脚本把三者接成一个统一出口，输出三态：

  PASS      判据满足（有明确数字且过阈值）
  FAIL      判据不满足（有数字但没过）
  BLOCKED   缺前置（基线/裁定/数据没到位，不是「不达标」而是「判不了」）

**本脚本只报事实，不构成放行**：放行仍须 1.8 第三方审查 + 1.3 落档（见各 yaml 的 note）。
退出码：含 FAIL → 1；含 BLOCKED → 2；全 PASS → 0。
"""
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PY = sys.executable


def run(script, *args):
    try:
        r = subprocess.run([PY, os.path.join(ROOT, "scripts", script), *args],
                           capture_output=True, text=True, timeout=600, cwd=ROOT)
        return r.returncode, (r.stdout or "") + (r.stderr or "")
    except Exception as e:  # noqa: BLE001
        return 99, f"执行失败：{e}"


def num(pat, text, cast=float, default=None):
    m = re.search(pat, text)
    if not m:
        return default
    try:
        return cast(m.group(1))
    except (TypeError, ValueError):
        return default


def gate_r():
    """r-gate：门禁口径 R = qualified_finished / denominator_finished ≥ 80%（D-213）。"""
    _rc, out = run("measure_r.py")
    r = num(r"R（正式口径）\s*:\s*([\d.]+)%", out)
    den = num(r"分母\(role=finished\)\s*:\s*(\d+)", out, int)
    ok = num(r"合格成品型号数\s*:\s*(\d+)", out, int)
    thr = 80.0
    if r is None:
        return "BLOCKED", "取不到正式口径 R（measure_r.py 未输出该行）"
    state = "PASS" if r >= thr else "FAIL"
    return state, f"R={r:.2f}%（{ok}/{den}）阈值 {thr:.0f}% → {state}"


def gate_baseline():
    """golden-baseline：200 行逐行裁定是否完成 + 引擎预测侧是否可对。"""
    _rc, out = run("check_golden_adjudication.py")
    got = num(r"完成裁定样本:\s*(\d+)\s*/\s*期望\s*(\d+)", out, int)
    want = num(r"完成裁定样本:\s*\d+\s*/\s*期望\s*(\d+)", out, int)
    m = re.search(r"verdict:\s*(\w+)", out)
    verdict = m.group(1) if m else ""
    if got is None:
        return "BLOCKED", "裁定表不可读（.local/golden-adjudication-form.csv 缺失或格式变）"
    if want and got < want:
        return "BLOCKED", f"裁定只完成 {got}/{want}，未判完不能当基线"
    if verdict in ("READY_FOR_REVIEW", "ADJUDICATED"):
        return "PASS", f"裁定 {got}/{want} 全部有结论（{verdict}），但**不等于放行**（须 1.8 审查）"
    return "BLOCKED", f"裁定 {got}/{want}，verdict={verdict or '未知'}"


def gate_parity():
    """golden-parity：模型版本升级时的 Top1 对拍。

    **必须用引擎预测**：`eval_top1` 不传 `--predictions` 时输出的「观测命中」是拿裁定表里的
    expected_top1 去对「型号系列登记表」，那只是**表内自洽检查**，不是引擎答题成绩。
    把它当对拍结果等于自己给自己打分（2026-12-07 一度差点这么写在 gate_status 里）。
    所以：没有 .local/predictions.csv 就判 BLOCKED ——「考生缺席」，不是「考过了」。
    """
    pred = os.path.join(ROOT, ".local", "predictions.csv")
    form = os.path.join(ROOT, ".local", "golden-adjudication-form.csv")
    if not os.path.exists(pred):
        _rc0, out0 = run("eval_top1.py")
        tot = num(r"总行数\s*(\d+)", out0, int)
        return "BLOCKED", (f"考生缺席：无引擎 Top1 预测（.local/predictions.csv 不存在；"
                           f"裁定表 {tot or 200} 行已备好，但没有任何实现能对它们答题）")
    # 2026-12-07 D-392：此前这里不传 --predictions，取的是「表内自洽」的命中数，
    # 有 predictions.csv 时会把自洽值当成考生成绩报出来——又踩一次自证。
    # 现在有预测文件就必须走真评测，并从「漂移诊断」行取 hit。
    _rc2, out = run("eval_top1.py", "--form", form, "--predictions", pred)
    hit = num(r"漂移诊断：.*?hit=(\d+)", out, int)
    tot = num(r"漂移诊断：.*?rows_total=(\d+)", out, int)
    cfg = os.path.join(ROOT, "contracts", "golden-parity.yaml")
    reg = "<未登记>"
    if os.path.exists(cfg):
        with open(cfg, encoding="utf-8") as f:
            m = re.search(r"^expected_top1_baseline:\s*(.+)$", f.read(), re.M)
            if m:
                reg = m.group(1).strip()
    if hit is None:
        return "BLOCKED", "eval_top1 未产出命中数"
    if reg.startswith("<未登记>"):
        return "BLOCKED", f"基线未登记（实测 {hit}/{tot}），对拍无参照"
    # PASS 只表示「考生到场、基线有参照、能对拍」，不代表命中率达阈值（D-222 已移除命中率门槛）。
    rate = (hit / tot) if (hit is not None and tot) else 0.0
    return "PASS", (f"基线 {reg}，引擎实测 {hit}/{tot}（诊断命中率 {rate:.1%}，"
                    f"不构成放行依据；PASS=能对拍，不是考得好）")


def main():
    rows = [("r-gate", *gate_r()),
            ("golden-baseline", *gate_baseline()),
            ("golden-parity", *gate_parity())]
    print("三份挂起契约的执行结果（只报事实，不构成放行）")
    for name, st, msg in rows:
        print(f"  {name:16} {st:8} {msg}")
    states = [r[1] for r in rows]
    if "FAIL" in states:
        print("结论：存在 FAIL —— 契约已能判、且当前不达标")
        return 1
    if "BLOCKED" in states:
        print("结论：存在 BLOCKED —— 契约已能判，但前置未齐（不是不达标，是判不了）")
        return 2
    print("结论：三份均可判（放行仍须 1.8 审查 + 1.3 落档）")
    print("  注意：golden-parity 的 PASS 只说「考生到场、能对拍」；"
          "它的诊断命中率不是达标线，也不参与放行（D-222）。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
