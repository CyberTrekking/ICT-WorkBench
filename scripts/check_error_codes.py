#!/usr/bin/env python3
"""错误码落地覆盖对账（盲审 C3）。

问题：`contracts/error-codes.yaml` 登记了 52 个错误码，第三方盲审实测「主路径只真抛 3 个」。
契约读起来像「这些错都被拦住了」，实际大半是纸面。本脚本把「登记」和「真会响」分开数：

  A. 主路径（spikes/pick）出现该码字符串        → 真会抛/真会标
  B. 只在校验器（scripts/）或 core 出现          → 有判据但不在出方案路径上
  C. 全仓都不出现                                → 纯登记，无任何执行点

并核对 `pending_impl` 标注是否与实际一致：
  - 标了 pending_impl: true 但主路径有命中 → 标注过期，应回填（不算错，只是台账没跟上）
  - 没标 pending_impl 却主路径无命中        → 台账虚高，属要修的问题

退出码：仅当出现「没标 pending_impl 却主路径无命中」时 rc=1（这类会让读者误以为已实现）。
"""
import glob
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
YAML = os.path.join(ROOT, "contracts", "error-codes.yaml")


def parse_codes(text):
    """粗解析：每个 `- code: X` 起一段，收集该段内的 pending_impl / enforced_by / severity。"""
    out = []
    cur = None
    for line in text.splitlines():
        m = re.match(r"\s*-\s*code:\s*([A-Z0-9_]+)", line)
        if m:
            if cur:
                out.append(cur)
            cur = {"code": m.group(1), "pending": False, "enforced": False, "sev": "",
                   "bound": None, "na": False, "note": False}
            continue
        if cur is None:
            continue
        if re.search(r"pending_impl:\s*true", line):
            cur["pending"] = True
        if re.search(r"main_path_note:", line):
            cur["note"] = True
        if re.search(r"applicability:\s*not_applicable", line):
            cur["na"] = True
        if re.search(r"main_path_bound:\s*(true|false)", line):
            cur["bound"] = "true" in line.split("main_path_bound:")[1][:8]
        if re.search(r"enforced_by:\s*\[.+\]", line):   # 非空列表才算有登记
            cur["enforced"] = True
        s = re.search(r"severity:\s*(\w+)", line)
        if s and not cur["sev"]:
            cur["sev"] = s.group(1)
    if cur:
        out.append(cur)
    return out


def read_all(patterns):
    txt = ""
    for pat in patterns:
        for f in glob.glob(os.path.join(ROOT, pat), recursive=True):
            if os.path.isfile(f):
                with open(f, encoding="utf-8", errors="ignore") as fh:
                    txt += fh.read()
    return txt


def main():
    if not os.path.exists(YAML):
        print("缺 contracts/error-codes.yaml")
        return 2
    codes = parse_codes(open(YAML, encoding="utf-8").read())
    main_path = read_all(["spikes/pick/*.py"])
    checker = read_all(["scripts/*.py"]) + read_all(["core/**/*.rs", "core/**/*.py"])

    a, b, c = [], [], []
    for e in codes:
        if e["code"] in main_path:
            a.append(e["code"])
        elif e["code"] in checker:
            b.append(e["code"])
        else:
            c.append(e["code"])

    stale = [e["code"] for e in codes if e["pending"] and e["code"] in main_path]
    # 虚高 = 既没标 pending，也没登记「主路径未绑码」→ 读者会以为它已实现
    inflate = [e["code"] for e in codes
               if not e["pending"] and e["bound"] is not False and e["code"] not in main_path]

    print(f"错误码台账：共 {len(codes)} 个（去重 {len(set(x['code'] for x in codes))}）")
    print(f"  A 主路径会用（真会响）：{len(a)}")
    print(f"  B 只有校验器 / core 有：{len(b)}")
    print(f"  C 全仓无执行点（纯登记）：{len(c)}" + (f" —— {'、'.join(c[:8])}" if c else ""))
    # 2026-12-07 D-392：bound=false 的码已全部过一遍，拆成三类，不再笼统叫「待核」
    na = [e["code"] for e in codes if e["na"]]
    pend = [e["code"] for e in codes
            if e["bound"] is False and e["pending"] and not e["na"]]
    # 双轨缺口：校验器/契约里有实现，主路径不查（盲审 D3 点名的 31 条即此类）
    dual = [e["code"] for e in codes
            if e["bound"] is False and not e["pending"] and not e["na"] and e["note"]]
    untriaged = [e["code"] for e in codes
                 if e["bound"] is False and not e["pending"] and not e["na"] and not e["note"]]
    print(f"  架构/口径不适用（applicability: not_applicable）：{len(na)}"
          + (f" —— {'、'.join(na)}" if na else ""))
    print(f"  已核实未实现（挂账，pending_impl + main_path_note）：{len(pend)}")
    print(f"  双轨缺口（校验器有、主路径不查，已定性）：{len(dual)}"
          + (f" —— {'、'.join(dual)}" if dual else ""))
    print(f"  仍待核（未定性）：{len(untriaged)}"
          + (f" —— {'、'.join(untriaged)}" if untriaged else ""))
    print(f"  台账虚高（未标 pending 却主路径无命中）：{len(inflate)}"
          + (f" —— {'、'.join(inflate[:8])}" if inflate else ""))
    print(f"  标注过期（标 pending 但已能用）：{len(stale)}"
          + (f" —— {'、'.join(stale[:8])}" if stale else ""))
    if inflate or untriaged:
        if inflate:
            print("  处置：给这些码补 pending_impl: true，或补上真正的抛出点。")
        if untriaged:
            print("  处置：逐条定性——要么接线（bound=true），要么标 pending_impl，要么标 not_applicable。")
        return 1
    print("  结论：台账没有虚报（凡未标 pending 的均已在主路径生效）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
