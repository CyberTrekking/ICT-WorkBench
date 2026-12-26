#!/usr/bin/env python3
"""核心 / 框式需求回归（D-787 / R-30 复核 B1-B5）。

盯住用户截图复现的「24 口核心框式交换机」以及独立复核给过的反例：
B1 否定框式不判机框；B2 非接入核心不降成接入机；B4 千兆电口不误报无法核实；
B5 默认框式提示不冒充「数据缺口」，加容量要求能选更高档机框。
D-787 终局口径（R-30 §7 B3 选项②）：核心 / 汇聚层一律按已验证三层配，客户写二层也强抬
三层并输出成本增量+需人工确认偏离；案例9 新基线由 check_all_cases.py 兜底。
没有二进制或库时跳过（干净 clone 不拦人）。
"""
from __future__ import annotations

import json
import sqlite3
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


def row_models(out: str) -> list[str]:
    """从三档输出里抽机型列（`  层名,型号,1,...`），用来断言核心层确实选了已验证三层机。"""
    res = []
    for ln in out.splitlines():
        if not ln.startswith("  ") or ln.startswith("   "):
            continue
        parts = ln.strip().split(",")
        if len(parts) >= 4 and parts[2] == "1":
            # 框式整机在「型号」列带「（单台含子件：…）」说明，和库内裸型号比对前先剥掉
            res.append(parts[1].split("（单台含子件")[0].strip())
    return res


def tier_rows(out: str) -> dict[str, list[str]]:
    """按 `--- 经济档 ---` 切段，取每档「本层第一行」的型号。

    三档是否真的不同，只能按档看——整段输出里混着三档，抓第一台会把经济档当成全部。
    """
    res: dict[str, list[str]] = {}
    cur: str | None = None
    for ln in out.splitlines():
        if ln.startswith("--- ") and ln.rstrip().endswith(" ---"):
            cur = ln.strip().strip("- ").replace("档", "").strip()
            res.setdefault(cur, [])
            continue
        if cur is None:
            continue
        s = ln.strip()
        if s.startswith("核心层（框式）,"):
            res[cur].append(s.split(",")[1])
    return res


def main() -> int:
    if not (PARSE.exists() and PLAN.exists() and DB.exists()):
        print("SKIP: 缺二进制或本地库")
        return 0
    with sqlite3.connect(DB) as con:
        layer3 = {
            r[0] for r in con.execute(
                "select sku_model from sku_param_live "
                "where slot_id='layer3' and norm_value='true' and verified=1 and manual_entry=0"
            )
        }
        copper = {}
        for sku, val in con.execute(
            "select sku_model, cast(norm_value as real) from sku_param_live "
            "where slot_id='copper_ports' and verified=1 and manual_entry=0"
        ):
            copper[sku] = max(copper.get(sku, 0.0), float(val or 0.0))
    with tempfile.TemporaryDirectory(prefix="core-chassis-") as td:
        tmp = Path(td)
        # B1 否定框式不判机框
        for i, text in enumerate([
            "24口核心交换机 不需要机框",
            "24口核心交换机 不需要主机箱",
            "24口核心交换机 取消机框",
            "24口核心交换机 不要用机框",
            "24口交换机 不需要框式",
            "24口核心交换机 不想要机框",
            "24口核心交换机 不要求框式",
            "24口核心交换机 拒绝机框",
            "24口核心交换机 不能配框式",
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
        # B6：否定二层与「支持二层交换/转发」能力描述都不算只要二层，核心需求只出三层机
        for i, text in enumerate([
            "24口非二层核心交换机",
            "24口不是二层核心交换机",
            "24口不需要二层核心交换机",
            "24口核心交换机 1台 支持二层交换",
            "24口核心交换机 1台 支持二层网络",
            "24口核心交换机 1台 二层转发",
            "支持二层交换的24口核心交换机",
            "24口用于二层网络的核心交换机",
            "用于二层网络的核心交换机 24口",
            "24口核心交换机 1台 用于二层网络的交换机",
            "24口核心交换机 不要求支持二层交换机",
            "24口核心交换机 没有二层交换机",
            "24口核心交换机 禁止使用二层交换机",
            "24口核心交换机 不打算用二层交换机",
            "24口核心交换机 不能使用二层交换机",
            "24口核心交换机 不建议用二层交换机",
            "24口核心交换机 不准备采用二层交换机",
            "24口核心交换机 避免使用二层交换机",
            "24口核心交换机 反对使用二层交换机",
            "支持二层交换机功能的24口核心交换机",
            # R-30 第五轮 §15.4：带「的」的否定仍是否定
            "24口核心交换机 不需要额外的二层交换机",
            "24口核心交换机 不需要额外部署的二层交换机",
            "24口核心交换机 无需额外采购的二层交换机",
            "24口核心交换机 不需要单独采购的二层交换机",
            "24口核心交换机 不需要多余的二层交换机",
            "24口核心交换机 不需要额外的二层网管交换机",
            # 连接 / 管理 / 兼容 / 功能描述不是二层设备规格
            "24口核心交换机 用于连接二层交换机",
            "24口核心交换机 连接二层交换机",
            "24口核心交换机 下挂二层交换机",
            "24口核心交换机 管理二层交换机",
            "24口核心交换机 兼容二层交换机",
            "24口核心交换机 支持二层交换机的功能",
            "24口核心交换机 支持二层交换机转发功能",
            "24口核心交换机 支持二层交换机 功能",
        ]):
            p = tmp / f"b6_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert not l.get("layer2_only"), f"B6 否定/能力描述误标 layer2_only: {text} -> {l}"
            out = plan(d, p)
            assert "有线接入," not in out, f"B6 核心需求被配成接入层: {text}"
            ms = row_models(out)
            assert ms and all(m in layer3 for m in ms), \
                f"B6 核心需求选到非三层机型: {text} -> {ms}"
        # B7：设备定语里的「非」不得让核心/汇聚层三层准入失效
        for i, text in enumerate([
            "核心层 24口非网管交换机 1台",
            "汇聚层 24口非PoE交换机 1台",
            "汇聚层 24口非网管二层交换机 1台",
        ]):
            p = tmp / f"b7_{i}.json"
            d = demand(text, p)
            out = plan(d, p)
            ms = row_models(out)
            assert ms and all(m in layer3 for m in ms), \
                f"B7 非网管/非PoE 旁路了核心/汇聚三层准入: {text} -> {ms}"
        # B6 / B3-R2 明写二层规格要识别；接入层照原话直配二层，核心 / 汇聚层一律抬三层并出偏离
        for i, text in enumerate([
            "24口二层网管交换机",
            "二层网管交换机，24口",
            "24口二层千兆PoE网管交换机",
            "二层24口千兆网管交换机",
            "不需要冗余的二层交换机 24口",
            "24口无风扇二层交换机",
            "24口非网管二层交换机",
            "24口全千兆无阻塞二层交换机",
            "24口特别版二层交换机",
        ]):
            p = tmp / f"b6p_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert l.get("layer2_only"), f"明写二层规格未识别: {text} -> {l}"
            out = plan(d, p)
            ms = row_models(out)
            assert ms and all(m not in layer3 for m in ms), \
                f"接入层明写二层规格不应被强抬三层: {text} -> {ms}"
        import re
        for i, text in enumerate([
            "24口二层核心交换机",
            "汇聚层 二层24口千兆网管交换机 1台",
            "汇聚层 24口无风扇二层网管交换机 1台",
            "汇聚层 24口无阻塞二层网管交换机 1台",
        ]):
            p = tmp / f"b6core_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert l.get("layer2_only"), f"明写二层规格未识别: {text} -> {l}"
            out = plan(d, p)
            ms = row_models(out)
            assert ms and all(m in layer3 for m in ms), \
                f"核心/汇聚层写二层也必须按三层配: {text} -> {ms}"
            assert "客户写的是二层" in out and "需人工确认" in out and "成本增加" in out, \
                f"强抬三层缺成本增量+人工确认偏离: {text}"
            # 第六轮复核 B：偏离成本要按同一过滤后的候选池算，不许固定写 245。
            m = re.search(r"成本增加 约 (\d+) 元", out)
            assert m, f"偏离成本缺具体金额: {text}"
            if text == "24口二层核心交换机":
                assert m.group(1) == "741", \
                    f"24口二层核心偏离成本应为 741（1090-349），实际 {m.group(1)}: {text}"
        # 第六轮复核 A：单行无台数路径，拓扑动词「接入 / 下联」不能把核心层偷成有线接入。
        for i, text in enumerate([
            "24口核心交换机 接入现有网络",
            "24口核心交换机 接入二层交换机",
            "24口核心交换机 下联接入交换机",
            "24口核心交换机 接入汇聚交换机",
        ]):
            p = tmp / f"a_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert l["label"] == "核心层", f"A 单行核心层被拓扑动词偷走: {text} -> {l}"
            out = plan(d, p)
            ms = row_models(out)
            assert ms and all(m in layer3 for m in ms), f"A 核心需求选到非三层机: {text} -> {ms}"
            assert "有线接入," not in out, f"A 核心需求仍被配成接入层: {text}"
        p = tmp / "a_chassis.json"
        d = demand("24口核心框式交换机 接入现有网络", p)
        l = d["lines"][0]
        assert l["label"] == "核心层（框式）" and l["class"] == "chassis", \
            f"A 核心框式层名/形态丢失: {l}"
        out = plan(d, p)
        assert "核心层（框式）," in out, f"A 核心框式需求未出框式整机行: {out[:400]}"
        ms = row_models(out)
        assert ms and all(m in layer3 for m in ms), f"A 框式核心选到非三层机: {ms}"
        # 第六轮复核 C：场景动词变体与「layer2_only=false 但 label 含二层」不得误报偏离。
        for i, text in enumerate([
            "24口核心交换机 连接到二层交换机",
            "24口核心交换机 下联二层交换机",
            "24口核心交换机 上连二层交换机",
            "24口核心交换机 级联二层交换机",
            "24口核心交换机 带二层交换机",
            "24口核心交换机 作为二层交换机",
            "核心层 24口 不需要二层交换机 1台",
            "核心层 24口 支持二层交换的交换机 1台",
        ]):
            p = tmp / f"c_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert not l.get("layer2_only"), f"C 场景/否定句误标 layer2_only: {text} -> {l}"
            out = plan(d, p)
            assert "客户写的是二层" not in out, f"C 未写二层规格却误报偏离: {text}"
        # 第六轮复核 D：否定 PoE / 光口是局部定语，不能把「二层网管交换机」判成否定二层。
        for i, text in enumerate([
            "汇聚层 24口 不需要PoE的二层网管交换机 1台",
            "汇聚层 24口 不需要光口的二层网管交换机 1台",
        ]):
            p = tmp / f"d_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert l.get("layer2_only"), f"D 否定 PoE/光口误伤二层规格: {text} -> {l}"
            out = plan(d, p)
            ms = row_models(out)
            assert ms and all(m in layer3 for m in ms), f"D 汇聚层仍须三层: {text} -> {ms}"
            assert "客户写的是二层" in out, f"D 明写二层强抬三层缺偏离提示: {text}"
        # 第七轮复核 §19.3-A：框式分支必须带 layer2_only，且多行 / 单行框式只出 1 条偏离。
        for i, text in enumerate([
            "汇聚层 24口二层框式交换机 1台",
            "24口二层核心框式交换机",
        ]):
            p = tmp / f"a2_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert l["class"] == "chassis", f"A2 框式形态丢失: {text} -> {l}"
            assert l.get("layer2_only"), f"A2 框式行漏写 layer2_only: {text} -> {l}"
            out = plan(d, p)
            ms = row_models(out)
            assert ms and all(m in layer3 for m in ms), f"A2 框式三层准入失败: {text} -> {ms}"
            assert out.count("客户写的是二层") == 1, \
                f"A2 框式写二层应恰有 1 条偏离（实际 {out.count('客户写的是二层')}）: {text}"
            assert "需人工确认" in out, f"A2 框式偏离缺人工确认: {text}"
        # 第七轮复核 §19.3-C：场景动词 + 数量词 / 同义动词仍是场景描述，不误报偏离。
        for i, text in enumerate([
            "24口核心交换机 带一台二层交换机",
            "24口核心交换机 下挂一台二层交换机",
            "24口核心交换机 作为一台二层交换机",
            "24口核心交换机 管理一台二层交换机",
            "24口核心交换机 连接到一台二层交换机",
            "24口核心交换机 接入到二层交换机",
            "24口核心交换机 连接至二层交换机",
            "24口核心交换机 上联至二层交换机",
        ]):
            p = tmp / f"c2_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert not l.get("layer2_only"), f"C2 场景+数量词误标 layer2_only: {text} -> {l}"
            out = plan(d, p)
            assert "客户写的是二层" not in out, f"C2 场景描述误报偏离: {text}"
        # 第八轮复核 §21.3-A-R：上一行其它设备的二层不得污染下一行核心框式；真标题仍继承。
        p = tmp / "ar_multi.json"
        d = demand("24口二层交换机 1台\n核心框式交换机 24口 1台", p)
        ls = d["lines"]
        assert len(ls) >= 2, f"A-R 多行解析缺行: {d}"
        assert ls[0].get("layer2_only"), f"A-R 第一行二层未识别: {ls}"
        assert ls[1]["class"] == "chassis" and not ls[1].get("layer2_only"), \
            f"A-R 上一行二层污染下一行核心框式: {ls[1]}"
        out = plan(d, p)
        assert "客户写的是二层" not in out, f"A-R 下一行核心框式被误报二层偏离: {out[:400]}"
        for ti, title in enumerate([
            "框式核心交换机 二层：",
            "框式核心交换机（二层）：",
            "框式核心交换机(二层)：",
            "框式核心交换机：二层",
        ]):
            p = tmp / f"ar_title_{ti}.json"
            d = demand(title + "\n24口 1台", p)
            lt = d["lines"][-1]
            assert lt["class"] == "chassis" and lt.get("layer2_only"), \
                f"A-R 框式无台数标题的二层应继承到明细行: {title} -> {lt}"
            out = plan(d, p)
            assert out.count("客户写的是二层") == 1 and "需人工确认" in out, \
                f"A-R 框式标题继承后应恰 1 条偏离: {title} -> {out.count('客户写的是二层')}"
        p = tmp / "ar_title_single.json"
        d = demand("24口核心交换机（二层）：", p)
        assert d["lines"][0].get("layer2_only"), f"T-R2 单行括号二层标题未识别: {d['lines'][0]}"
        # 第八轮复核 §21.3-C-R：连至 / 下联至 / 这2台 等场景描述不误报偏离。
        for i, text in enumerate([
            "24口核心交换机 连至二层交换机",
            "24口核心交换机 下联至二层交换机",
            "24口核心交换机 管理这两台二层交换机",
            "24口核心交换机 带这两台二层交换机",
            # 第十轮复核 T-R：能力 / 用途描述不得误报「客户写的是二层」。
            "24口核心交换机 支持二层",
            "24口核心交换机 具备二层",
            "24口核心交换机 用于二层",
            "24口核心交换机 使用二层",
            "24口核心交换机 支持二层：",
        ]):
            p = tmp / f"cr_{i}.json"
            d = demand(text, p)
            l = d["lines"][0]
            assert not l.get("layer2_only"), f"C-R 场景描述误标 layer2_only: {text} -> {l}"
            out = plan(d, p)
            assert "客户写的是二层" not in out, f"C-R 场景描述误报偏离: {text}"
        # 第七轮复核 §19.3-D + 第八轮 §21.3-D-R：否定光口等属性不得反向生成 fiber_ports 硬约束。
        for i, text in enumerate([
            "汇聚层 24口 不需要光口的二层网管交换机 1台",
            "24口不需要光口的交换机 1台",
            "24口非光口交换机 1台",
            "24口无光口交换机 1台",
            "24口不需要24个光口的交换机 1台",
            "24口交换机 不需要万兆光口 1台",
            "24口交换机 不需要额外采购光口 1台",
            "24口交换机 无需另配光口 1台",
        ]):
            p = tmp / f"d2_{i}.json"
            d = demand(text, p)
            hard = d["lines"][0].get("hard", [])
            assert not any(h.get("slot") == "fiber_ports" for h in hard), \
                f"D2 否定光口仍生成 fiber_ports 硬约束: {text} -> {hard}"
            if i == 0:
                out = plan(d, p)
                ms = row_models(out)
                assert ms and all(m in layer3 for m in ms), f"D2 汇聚层仍须三层: {text} -> {ms}"
                assert ms and all(copper.get(m, 0.0) >= 24 for m in ms), \
                    f"D2 不需要光口却选出光口为主 / 电口不足的机型: {text} -> {ms}"
                m = re.search(r"成本增加 约 (\d+) 元", out)
                assert m, f"D2 否定光口场景偏离成本应给出数字: {text}"
            if i in (4, 5, 6, 7):
                out = plan(d, p)
                ms = row_models(out)
                assert ms and all(copper.get(m, 0.0) >= 24 for m in ms), \
                    f"D-R 否定光口却选出光口为主 / 电口不足的机型: {text} -> {ms}"
        # 同名两行：核心/汇聚层两行都按三层配（layer2_only 只是提示标记，不再是豁免开关）
        dup = {
            "title": "t",
            "lines": [
                {"label": "汇聚交换机", "class": "switch", "qty": 1, "layer2_only": True,
                 "hard": [{"slot": "copper_ports", "at_least": 24}]},
                {"label": "汇聚交换机", "class": "switch", "qty": 1,
                 "hard": [{"slot": "copper_ports", "at_least": 24}]},
            ],
        }
        pdup = tmp / "b6dup.json"
        pdup.write_text(json.dumps(dup, ensure_ascii=False))
        outdup = plan(dup, pdup)
        rows = []
        for ln in outdup.splitlines():
            if ln.startswith("  ") and not ln.startswith("   "):
                parts = ln.strip().split(",")
                if len(parts) >= 4 and parts[0] == "汇聚交换机" and parts[2] == "1":
                    rows.append(parts[1])
        assert len(rows) >= 2, f"同名两行缺行: {rows[:2]}"
        assert rows[0] in layer3 and rows[1] in layer3, \
            f"核心/汇聚同名两行应都按三层配: {rows[:2]}"
        assert outdup.count("客户写的是二层") == 1, "只有明写二层的行出偏离提示，第二行不应重复"
        # B4 千兆电口不误报电口数无法核实
        p4 = tmp / "b4.json"
        out4 = plan(demand("24个千兆电口 核心框式交换机", p4), p4)
        assert "无法核实" not in out4 or "电口数" not in out4, "B4 千兆电口误报 [无法核实] 电口数"
        # B5 默认框式提示 + 三档机框档差（D-798：经济/均衡最低成本机框、性能档升一档）
        p5 = tmp / "b5.json"
        d5 = demand("24 口核心框式交换机", p5)
        out5 = plan(d5, p5)
        assert "核心层（框式）," in out5, "B5 默认未出框式整机行"
        assert "每一层都只有 ≤1 台合规型号，这是**数据缺口**" not in out5, \
            "B5 框式默认仍冒充数据缺口"
        assert "框式层按口径取档（D-798）" in out5, "B5 缺框式取档归因提示"
        tiers5 = tier_rows(out5)
        econ5, bal5, perf5 = tiers5.get("经济"), tiers5.get("均衡"), tiers5.get("性能")
        assert econ5 and bal5 and perf5 and econ5 == bal5 and perf5 != econ5, \
            f"B5 三档机框档差不对（经济/均衡应同、性能应升一档）: {econ5} / {bal5} / {perf5}"
        assert "机框升一档" in out5, "B5 性能档升档未写偏离（不得静默价差）"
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
        # B5 反例（门禁双侧实证）：库内只剩一台可装配机框时，不得仍宣称「性能档升一档」。
        # 容量 60000 只有最高档机框够，三档必然同机型——这时应如实说「没有第二台、无档可升」。
        p5c = tmp / "b5c.json"
        d5c = json.loads(p5.read_text())
        d5c["lines"][0].setdefault("hard", []).append(
            {"slot": "switch_capacity_gbps", "at_least": 60000.0}
        )
        p5c.write_text(json.dumps(d5c, ensure_ascii=False))
        out5c = plan(d5c, p5c)
        assert "库内没有第二台可装配机框，性能档也无档可升" in out5c, \
            "B5 单台机框反例缺如实归因"
        assert "机框升一档（D-798）" not in out5c, \
            "B5 单台机框反例仍宣称升档（不该命中却命中）"
        # R-30 第十四轮：工作目录不得影响机框免主控名单等 .local 数据读取。
        # 从临时目录（模拟 App 被 Finder/open 启动时 cwd 非仓库根）跑同一需求，
        # 必须与仓库根目录跑出的三档机型完全一致，且不得把免主控机框误报成「新缺口」。
        p30 = tmp / "r30_chassis.json"
        d30 = demand("24口框式交换机", p30)
        out30_root = plan(d30, p30)
        r30 = subprocess.run(
            [
                str(PLAN),
                "--db", str(DB),
                "--class-file", str(ROOT / ".local" / "device-class.tsv"),
                "--config", str(ROOT / "config" / "weights.json"),
                "--demand", str(p30),
            ],
            cwd=tmp,
            text=True,
            capture_output=True,
        )
        if r30.returncode != 0:
            raise AssertionError(f"R-30 cwd 场景 plan 失败:\n{r30.stdout}\n{r30.stderr}")
        out30_cwd = r30.stdout + r30.stderr
        m_root, m_cwd = row_models(out30_root), row_models(out30_cwd)
        assert m_root and m_root == m_cwd, (
            f"R-30 工作目录变化导致机框选型漂移: 仓库根 {m_root} vs 其他目录 {m_cwd}"
        )
        assert "新缺口" not in out30_cwd, "R-30 非仓库 cwd 把已有免主控机框误报成新缺口"
    print("CORE_CHASSIS_OK")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except AssertionError as e:
        print(f"CORE_CHASSIS_FAIL: {e}")
        sys.exit(1)
