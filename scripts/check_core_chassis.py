#!/usr/bin/env python3
"""核心 / 框式需求回归（D-787 / R-30 复核 B1-B5）。

盯住用户截图复现的「24 口核心框式交换机」以及独立复核给过的反例：
B1 否定框式不判机框；B2 非接入核心不降成接入机；B4 千兆电口不误报无法核实；
B5 默认框式提示不冒充「数据缺口」，加容量要求能选更高档机框。
案例9 二层不抬三层由 check_all_cases.py 对基线兜底。
没有二进制或库时跳过（干净 clone 不拦人）。
"""
from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PARSE = ROOT / "target" / "debug" / "parse_demand_text"
PLAN = ROOT / "target" / "debug" / "plan_network"
DB = ROOT / ".local" / "ictwb.db"


def run(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, cwd=ROOT, text=True, capture_output=True)


def demand(text: str, path: Path) -> dict:
    r = run([str(PARSE), "--text", text, "--out", str(path)])
    if r.returncode != 0:
        raise AssertionError(f"parse 失败: {text}\n{r.stdout}\n{r.stderr}")
    return json.loads(path.read_text())


def plan(d: dict, path: Path) -> str:
    r = run([str(PLAN), "--db", str(DB), "--demand", str(path)])
    if r.returncode != 0:
        raise AssertionError(f"plan 失败:\n{r.stdout}\n{r.stderr}")
    return r.stdout + r.stderr


def main() -> int:
    if not (PARSE.exists() and PLAN.exists() and DB.exists()):
        print("SKIP: 缺二进制或本地库")
        return 0
    with tempfile.TemporaryDirectory(prefix="core-chassis-") as td:
        tmp = Path(td)
        # B1 否定框式不判机框
        for i, text in enumerate([
            "24口核心交换机 不需要机框",
            "24口核心交换机 不需要主机箱",
            "24口核心交换机 取消机框",
            "24口核心交换机 不要用机框",
            "24口交换机 不需要框式",
        ]):
            l = demand(text, tmp / f"b1_{i}.json")["lines"][0]
            assert l["class"] != "chassis", f"B1 否定句仍判机框: {text} -> {l}"
        # B2 非接入核心保留核心层且不选二层接入机
        for i, text in enumerate(["24口非接入核心交换机", "24口核心交换机 不是接入"]):
            p = tmp / f"b2_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert l["label"] == "核心层", f"B2 层名丢失: {text} -> {l}"
            out = plan(d, p)
            assert "核心层," in out and "有线接入," not in out, \
                f"B2 核心需求仍按接入层出方案: {text}"
        # B4 千兆电口不误报电口数无法核实
        p4 = tmp / "b4.json"
        out4 = plan(demand("24个千兆电口 核心框式交换机", p4), p4)
        assert "无法核实" not in out4 or "电口数" not in out4, "B4 千兆电口误报 [无法核实] 电口数"
        # B5 默认框式提示 + 提容量选更高档机框
        p5 = tmp / "b5.json"
        d5 = demand("24 口核心框式交换机", p5)
        out5 = plan(d5, p5)
        assert "核心层（框式）," in out5, "B5 默认未出框式整机行"
        assert "每一层都只有 ≤1 台合规型号，这是**数据缺口**" not in out5, \
            "B5 框式默认仍冒充数据缺口"
        assert "框式层默认只展示成本最低的可装配机框" in out5, "B5 缺框式归因提示"
        def row_model(out: str) -> str:
            for line in out.splitlines():
                if line.strip().startswith("核心层（框式）,"):
                    return line.strip().split(",")[1]
            return ""
        m_default = row_model(out5)
        d5["lines"][0].setdefault("hard", []).append(
            {"slot": "switch_capacity_gbps", "at_least": 1000.0}
        )
        p5b = tmp / "b5b.json"
        p5b.write_text(json.dumps(d5, ensure_ascii=False))
        out5b = plan(d5, p5b)
        m_high = row_model(out5b)
        assert m_high and m_default and m_high != m_default, \
            f"B5 容量>=1000 未换更高档机框: {m_default} -> {m_high}"
    print("CORE_CHASSIS_OK")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except AssertionError as e:
        print(f"CORE_CHASSIS_FAIL: {e}")
        sys.exit(1)
