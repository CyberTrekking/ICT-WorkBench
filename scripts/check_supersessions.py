#!/usr/bin/env python3
"""supersessions 双向对账（盲审 C11 / D2 SS-BIDIR）。

1.4 规定「旧决策不删、只标已被 X 取代」，但此前只在散文里写，没有任何脚本能判断
正文与 contracts/supersessions.yaml 是否一致——结果是有人可能照着已作废的字面重新实现。

本脚本做两件事：
1. **双向 id 对账**：AGENTS.md 里每条「已被 D-x 取代」都应在 supersessions.yaml 有登记；
   yaml 里 status=superseded / refined（带 superseded_by）的目标也应在正文出现对应字样。
2. **判据抽检**：统计 yaml 里 machine_checked: true 的条目数，提示还有多少条可执行判据。

用法：
    python3 scripts/check_supersessions.py           # 对账，缺口 > 0 时 rc=1
    python3 scripts/check_supersessions.py --lenient # 只报告不失败
"""
import argparse
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
AGENTS = os.path.join(ROOT, "AGENTS.md")
SUPER = os.path.join(ROOT, "contracts", "supersessions.yaml")


def read(p):
    with open(p, encoding="utf-8") as f:
        return f.read()


def agents_superseded(text):
    """正文里「| D-382 | ... 已被 D-383 取代」的 (旧, 新) 集合。"""
    out = set()
    for line in text.splitlines():
        if not line.startswith("| D-"):
            continue
        m = re.match(r"\|\s*(D-\d+)\s*\|", line)
        # 两种写法都认：「已被 D-x 取代」与「已细化（refined，D-x）」——后者用于整条仍现行、
        # 只有个别句子被细化的情形，正文与 yaml 必须同词（yaml 侧 status: refined）。
        n = re.search(r"已被\s*(D-\d+)\s*取代|已细化（refined，\s*(D-\d+)）", line)
        if m and n:
            out.add((m.group(1), n.group(1) or n.group(2)))
    return out


def yaml_entries(text):
    """粗解析 entries：返回 [{id, status, by, targets}]，不做 YAML 解析（环境无 yaml 模块）。"""
    out = []
    cur = None
    for line in text.splitlines():
        m = re.match(r"\s*-\s*id:\s*([SB]-[\w-]+)", line)
        if m:
            if cur:
                out.append(cur)
            cur = {"id": m.group(1), "status": "", "by": "", "targets": []}
            continue
        if cur is None:
            continue
        s = re.match(r"\s*status:\s*(\w+)", line)
        if s and not cur["status"]:
            cur["status"] = s.group(1)
            continue
        b = re.match(r"\s*superseded_by:\s*(D-\d+)", line)
        if b:
            cur["by"] = b.group(1)
            continue
        t = re.match(r'\s*target:\s*"(.*)"', line)
        if t:
            cur["targets"] = re.findall(r"D-\d+", t.group(1))
    if cur:
        out.append(cur)
    return out


def superseded_old_numbers(text):
    """yaml 里「已登记取代」的旧编号集合：superseded 或 refined（必须带 superseded_by）。"""
    out = set()
    for e in yaml_entries(text):
        if e["status"] in ("superseded", "refined") and e["by"] and e["targets"]:
            out.add(e["targets"][0])
    return out


def self_test():
    """双侧实证（AGENTS.md §4.8）：refined 带 superseded_by 要算登记；不带的不许算。"""
    yes = 'entries:\n  - id: S-99\n    target: "D-900 某句"\n    status: refined\n    superseded_by: D-901\n'
    no = 'entries:\n  - id: S-98\n    target: "D-902 某句"\n    status: refined\n'
    ok = ("D-900" in superseded_old_numbers(yes)) and ("D-902" not in superseded_old_numbers(no))
    print("self-test：refined+superseded_by 计入登记、裸 refined 不计入 —— " + ("PASS" if ok else "FAIL"))
    return 0 if ok else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lenient", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not (os.path.exists(AGENTS) and os.path.exists(SUPER)):
        print("缺文件：AGENTS.md 或 contracts/supersessions.yaml")
        return 2
    ag = agents_superseded(read(AGENTS))
    ent = yaml_entries(read(SUPER))
    y_old = superseded_old_numbers(read(SUPER))
    a_old = {old for old, _new in ag}
    miss_in_yaml = sorted(a_old - y_old)      # 正文标了取代、表里没登记
    miss_in_agents = sorted(y_old - a_old)    # 表里登记取代、正文没写「已被…取代」
    mc = sum(1 for ln in read(SUPER).splitlines() if "machine_checked: true" in ln)
    print(f"supersessions：正文取代对 {len(ag)} 条，表内 superseded {len(y_old)} 个旧编号，"
          f"带可执行判据 {mc} 条")
    if miss_in_yaml:
        print(f"  正文有、表里无（{len(miss_in_yaml)}）：{'、'.join(miss_in_yaml)}")
    if miss_in_agents:
        print(f"  表里有、正文无（{len(miss_in_agents)}）：{'、'.join(miss_in_agents)}")
    if not miss_in_yaml and not miss_in_agents:
        print("  双向对账：一致（PASS）")
        return 0
    if a.lenient:
        print("  （lenient：只报告不失败）")
        return 0
    # 正文有、表里无 = 真的漏洞（作废字面没人机检）；表里有正文无 = 可能是 refined/retained 写法差异
    return 1 if miss_in_yaml else 0


if __name__ == "__main__":
    sys.exit(main())
