"""把 AGENTS.md 里的每条决策，自动找出它在代码/文档里的落点，输出对照表。

背景（2026-12-06）：用户追问「之前沟通的内容是不是都没落档，还是落档了但引擎没用」。
实际查出三类问题同时存在：
  ① 编号空洞（D-031~D-100、D-128~D-200 共 143 条查不到）；
  ② 落档了但代码没执行（D-257 成本价，一轮里被违反）；
  ③ 口头原则从没落档（「爱马仕配地摊鞋」，补成 D-336）。
本脚本解决第 ②、③ 类的自动发现：每条决策都去代码里找落点，找不到就报出来。

用法：python3 spikes/pick/build_decision_map.py
输出：spikes/pick/out/决策落点对照表.xlsx + decisions-map.json
"""
import json
import os
import re
from collections import Counter

import openpyxl
from openpyxl.styles import Font, PatternFill

ROOT = "/Users/CyberTrek/Coding/WorkBench"
CODE_DIRS = ["core", "contracts", "scripts", "spikes/pick", "prototype", "docs", "plans"]
EXT = (".py", ".rs", ".ts", ".js", ".svelte", ".json", ".toml", ".md", ".html", ".yaml", ".yml")
SKIP = ("node_modules", "/target/", ".build", "/out/", "/.git/", "package-lock")

# 业务术语 -> 代码里的实际符号。纯中文的决策（如「金额按成本价」）没有反引号锚点，
# 靠这张表才能找到落点，否则会被误报成「应落未落」。
TERMS = {
    "成本价": ["cost"], "工程商参考价": ["cost"], "售价": ["price"], "用户参考价": ["price"],
    "PoE": ["poe", "PoE"], "端口数": ["ports"], "口数": ["ports"],
    "交换容量": ["gbps", "Gbps"], "包转发": ["pps", "Mpps"],
    "光模块": ["sfp", "SFP", "光模块"], "模块": ["sfp"],
    "机箱": ["chassis"], "板卡": ["board", "板卡"], "槽位": ["slot", "槽"],
    "套包": ["bundle", "套包"], "授权": ["license", "授权"],
    "未识别": ["未识别"], "缺口": ["缺口"], "对账": ["check_vs_expert"],
    "带机量": ["clients"], "带机": ["clients"], "吞吐": ["throughput", "吞吐"],
    "中位档": ["mid"], "档次": ["TIER"], "高配": ["high"], "低配": ["low"],
    "非POE": ["非POE"], "非 PoE": ["非POE"], "规格": ["spec"],
    "子件": ["槽位", "slot", "build_chassis"], "组合项": ["chassis", "板卡"],
    "功率": ["watt", "W"], "冗余": ["冗余"], "双主控": ["主控"],
    "分包": ["分包"], "外购": ["外购", "库外"], "安装件": ["支架", "立杆"],
    "拓扑": ["拓扑"], "报价单": ["xlsx"],
}

BIZ = (r"配单|选型|报价|成本|售价|单价|金额|型号|端口|交换容量|包转发|光模块|"
       r"机箱|板卡|套包|PoE|AP|交换机|路由器|防火墙|授权|导出|表格|对账")

# 产品功能尚在建设、当前引擎（spikes/pick 的配单脚本）按设计还不该有落点的条目。
# 这些不是「忘了做」，是功能边界还没走到；等对应模块建好就从这里移除，
# 移除后若仍无落点，会重新落回「应落未落」被报出来。
PENDING = {
    "D-011": "参数补录：属导入/补全子系统（core/spec_job），当前只做了 spike 级别的抓取脚本",
    "D-014": "单型号补录：同上，UI 入口「官网补参」尚未接线",
    "D-025": "意图路由：pick_any 逐行配单本身不出整网方案，行为符合；正式判定在 core/match，尚未实现",
    "D-104": "两阶段补缺：当前是单遍筛选 + 缺口标注，第二阶段的补缺建议未建",
    "D-115": "API Key 本地加密：决策本身写明「首版无凭据存储，上云时才适用」，条件未触发",
    "D-126": "人工改型号记经验：属前端交互，UI 未接",
}


def parse_decisions():
    """解析决策表。表有两种列数：4 列（编号/决策/来源/状态）和 3 列（编号/决策/状态）。"""
    text = open(os.path.join(ROOT, "AGENTS.md"), encoding="utf-8").read()
    out = []
    for line in text.split("\n"):
        if not line.startswith("| D-"):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if not re.fullmatch(r"D-\d+", cells[0]):
            continue
        out.append({"id": cells[0], "body": cells[1] if len(cells) > 1 else "",
                    "rest": cells[2:]})
    return out


def tokens_of(body):
    """从决策正文抽可检索锚点：反引号内容、型号、文件名、函数名。"""
    toks = set()
    for t in re.findall(r"`([^`\n]{2,60})`", body):
        t = t.strip().rstrip("()")
        if t and not re.search(r"[\u4e00-\u9fff]", t):
            toks.add(t)
    for t in re.findall(r"(MODEL-[A-Z0-9][A-Za-z0-9\-/\.]{2,32})", body):
        toks.add(t)
    for t in re.findall(r"([A-Za-z_][A-Za-z0-9_]{3,32}\.py)", body):
        toks.add(t)
    for t in re.findall(r"\b([a-z_][a-z0-9_]{4,28})\(\)", body):
        toks.add(t)
    return sorted(t for t in toks if len(t) >= 3)


def load_corpus():
    files = {}
    for d in CODE_DIRS:
        for cur, _, names in os.walk(os.path.join(ROOT, d)):
            if any(s in cur + "/" for s in SKIP):
                continue
            for n in names:
                if not n.endswith(EXT):
                    continue
                p = os.path.join(cur, n)
                if any(s in p for s in SKIP):
                    continue
                try:
                    if os.path.getsize(p) > 2_000_000:
                        continue
                    files[os.path.relpath(p, ROOT)] = open(p, encoding="utf-8", errors="ignore").read()
                except OSError:
                    continue
    return files


def term_hits(body, corpus):
    """按业务术语找代码符号命中，返回 (最佳文件, 命中符号)。"""
    scored = {}
    for zh, syms in TERMS.items():
        if zh not in body:
            continue
        for sym in syms:
            for rel, content in corpus.items():
                if sym in content:
                    scored.setdefault(rel, [])
                    if sym not in scored[rel]:
                        scored[rel].append(sym)
    if not scored:
        return None, []
    rel = max(scored, key=lambda k: len(scored[k]))
    return rel, scored[rel]


def build():
    decs = parse_decisions()
    corpus = load_corpus()
    rows = []
    for d in decs:
        body = d["body"]
        toks = tokens_of(body)
        best, hits, best_file, how = 0, [], None, ""
        for rel, content in corpus.items():
            if not toks:
                break
            h = [t for t in toks if t in content]
            if len(h) > best:
                best, hits, best_file = len(h), h, rel
        # 决策正文直接点名了代码符号（函数名/文件名），命中一个就算落点找到，
        # 不必要求全部锚点都命中（正文常同时写型号和函数，型号不该出现在代码里）。
        strong = [t for t in toks if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_\.]{5,}", t)]
        strong_hit = any(t in c for c in [corpus.get(best_file, "")] for t in strong) and hits
        if best >= 1 and (best / max(len(toks), 1) >= 0.34 or best >= 2 or strong_hit):
            verdict, how = "有代码落点", "符号锚点"
        else:
            tf, th = term_hits(body, corpus)
            if tf:
                best_file, hits, verdict, how = tf, th, "有代码落点", "业务术语"
            elif d["id"] in PENDING:
                verdict, how = "待建功能（非违规）", ""
            elif re.search(BIZ, body):
                verdict, how = "应落未落（高风险）", ""
            else:
                verdict, how = "无代码落点（产品类）", ""
        rows.append({"id": d["id"], "title": re.sub(r"\*\*", "", body)[:60],
                     "status": d["rest"][-1] if d["rest"] else "",
                     "tokens": toks, "file": best_file, "hits": hits,
                     "how": PENDING.get(d["id"], "") if verdict.startswith("待建") else how,
                     "verdict": verdict})
    return rows


def write_xlsx(rows):
    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "决策落点"
    ws.append(["编号", "决策（摘要）", "状态", "判定", "找到方式", "落点文件", "命中符号"])
    fills = {"有代码落点": PatternFill("solid", fgColor="E2EFDA"),
             "应落未落（高风险）": PatternFill("solid", fgColor="F8CBAD"),
             "无代码落点（产品类）": PatternFill("solid", fgColor="FCE4D6"),
             "待建功能（非违规）": PatternFill("solid", fgColor="EDEDED")}
    for r in rows:
        ws.append([r["id"], r["title"], r["status"], r["verdict"], r["how"],
                   r["file"] or "", "、".join(r["hits"][:5])])
        ws.cell(ws.max_row, 4).fill = fills.get(r["verdict"], PatternFill())
    for c in range(1, 8):
        ws.cell(1, c).font = Font(bold=True)
        ws.cell(1, c).fill = PatternFill("solid", fgColor="DDEBF7")
    for col, w in zip("ABCDEFG", (9, 52, 16, 20, 46, 34, 30)):
        ws.column_dimensions[col].width = w
    ws.freeze_panes = "A2"
    ws.auto_filter.ref = f"A1:G{ws.max_row}"

    s2 = wb.create_sheet("汇总")
    s2.append(["判定", "条数"])
    for k, v in Counter(x["verdict"] for x in rows).most_common():
        s2.append([k, v])
    s2.append(["合计", len(rows)])
    for c in s2[1]:
        c.font = Font(bold=True)

    os.makedirs(os.path.join(ROOT, "spikes/pick/out"), exist_ok=True)
    out = os.path.join(ROOT, "spikes/pick/out/决策落点对照表.xlsx")
    wb.save(out)
    return out


if __name__ == "__main__":
    rows = build()
    out = write_xlsx(rows)
    json.dump({r["id"]: {"file": r["file"], "hits": r["hits"], "verdict": r["verdict"]}
               for r in rows},
              open(os.path.join(ROOT, "spikes/pick/decisions-map.json"), "w", encoding="utf-8"),
              ensure_ascii=False, indent=1)
    print(f"决策 {len(rows)} 条 -> {out}")
    for k, v in Counter(r["verdict"] for r in rows).most_common():
        print(f"  {k}: {v}")
