#!/usr/bin/env python3
"""结果页关键句型基线（round 447，收 review 446 P3-446-2）。

起因：round 446 把结果页那行从「− 光电复用 8」改成「− 千兆复用 8」，这是有意改的，
**但没有任何基线在盯**——探针的九个计数只数「复用」出现几次，条数没变、指纹没变，
改措辞可以一路绿灯过去。文案是客户唯一能读到的东西，不该比代码更没有守卫。

做法不是「把整段输出存下来比」（那会因为换了台机器、金额末位而天天红），
而是只抓**关键句型**（端口账 / 偏离 / 光模块 / 端口合计 / 不可交付），把数字和型号
抹成占位符，留一个「骨架」的指纹：

  · 数字 → `N`：金额、口数换了不算文案变；
  · 型号 → `<型号>`：换机型不算文案变；
  · 骨架变了 = 有人改了措辞 → 必须人工确认是「改对了」还是「说漏了」。

`--update` 才重写基线；直接跑只比对，不一致就 exit 1 并打印新旧骨架。
没有库或没有二进制时跳过（干净 clone 不拦人），与 port_ledger 同一套口径。
"""
from __future__ import annotations

import hashlib
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BASELINE = ROOT / "fixtures" / "prompt-lines.txt"
BIN = ROOT / "target" / "debug" / "plan_network"
DB = ROOT / ".local" / "ictwb.db"
CLASS = ROOT / ".local" / "device-class.tsv"
# 挑三条覆盖面不同的单：有复用口被选中（打端口账行）、有端口不够（打合计与归因）、
# 有一条能出「不可交付」或「不含模块」的合计行。
PROBES = (
    "t444_combo_selected",  # 有复用口被选中 → 端口账行
    "t355_coded_fiber",     # 端口不够 → 合计与归因
    "t368_acc_module",      # 光模块未计价 → 免责句 + 金额句
    "t447_ap_fiber",        # AP 要光口 → 否定句（「确实不支持」这条归因）
    # round 449（review 448 P3-448-1）：448 的基线只护「未计入」一种免责，
    # 「不含」（16 条探针有）、「另行采购」（5 条）、「需客户明确同意才可交付」全是 0 命中；
    # 更糟的是带括注的金额句——`合计单价 N / 合计成本 N（**不含** …模块价）`，
    # 骨架只护了不带括注的前半句，括注丢了不红，而「看起来含了」正是要防的事。
    "t357_10ge_bom",        # 金额句带「（**不含** N 个 NG/NG/NG 光口的模块价）」括注
    "t297_noclass",         # 「属于要另行采购的物料」+「需客户明确同意才可交付」
    "t365_total_sfp",       # 同上两条在另一条路径上再各打一次
    # round 452（review 451 P3-451-4）：451 新加的层名「AP（按端口写的）」没进基线——
    # 层名是客户判断"这层算的是什么"的第一句话，改一个字没人红过。
    "t451_ap_portonly",     # 只写端口没写台数的 AP 层，层名要带"按端口写的"
)
# round 448（review 447 Q1）：原来只护 5 条「我最常看」的句子，漏了三类**客户会拿去做决定**的：
#   ① 金额句（合计单价/合计成本）——排版改一个字，客户看到的价就可能是另一个意思；
#   ② 免责句（不含 / 未计入 / 另行采购 / 库外）——丢了就变成「看起来含在价里」；
#   ③ 否定句（不支持 / 不可交付 / 不能同时用）——丢了就变成「能做」。
KEEP = ("[端口账]", "[偏离]", "[光模块]", "端口合计")
MONEY = ("合计单价", "合计成本", "元/台")
NEG = ("不含", "未计入", "另行采购", "不支持", "不可交付", "不能同时用", "不允许", "库外")
# round 449（review 448 P3-448-1）：光有「逐条骨架一致」不够——某一句**整段消失**时，
# 旧骨架匹配不上任何输出，但集合里剩下的还是全对，看起来照样 OK（只是少一条，报「没了」也算红）。
# 真正要防的是「这一类免责句再也没人写」：所以按类做覆盖率断言，一类零命中即 FAIL。
# 「需客户明确同意才可交付」是 review 448 Q2 点出的**有条件交付句**——能卖但要客户点头，
# 既不是免责也不是否定，最容易被销售当成已通过。
# 「库外」不进 COVER：它只出现在代码注释与 demand 字段里，结果页渲染成「另行采购」那一句，
# 按词断言会永远红——门槛要卡在客户能读到的那层，不卡内部词。
COVER = {
    "未计入": "光模块未计价的总括免责",
    "另行采购": "库外物料 / 库里没有的品类",
    "不支持": "能力确实不支持（不是型号池筛错）",
    "不可交付": "整层没选出机型的否定结论",
    "不含": "金额句的括注（模块价不含在合计里）",
    "不能同时用": "复用口二选一的约束",
    "需客户明确同意才可交付": "形态不符的**有条件交付**（能卖但要点头）",
}


def keep(line: str) -> bool:
    return any(m in line for m in KEEP + MONEY + NEG)

NUM = re.compile(r"\d[\d,\.]*")
# 型号：大写字母开头、含至少一个连字符的长串（如「前缀-编号123」这类写法）→ 占位符。
MODEL = re.compile(r"\b[A-Z][A-Z0-9]{1,}(?:[-/][A-Z0-9]+)+\b")


def skeleton(line: str) -> str:
    s = MODEL.sub("<型号>", line.strip())
    s = NUM.sub("N", s)
    return re.sub(r"\s+", " ", s)


def key_lines(text: str) -> list[str]:
    out: list[str] = []
    for raw in text.splitlines():
        line = raw.strip()
        if not line or not keep(line):
            continue
        # 只留句子本体（去掉 `[端口账] 接入层：` 这种前缀里的层名差异，层名不进骨架主体）
        sk = skeleton(line)
        if sk not in out:
            out.append(sk)
    return out


def collect() -> tuple[list[str], str]:
    if not BIN.exists() or not DB.exists() or not CLASS.exists():
        return [], "SKIP"
    found: list[str] = []
    for name in PROBES:
        f = ROOT / "临时" / "probes" / f"{name}.json"
        if not f.exists():
            continue
        r = subprocess.run(
            [str(BIN), "--demand", str(f), "--db", str(DB), "--class-file", str(CLASS)],
            capture_output=True,
            text=True,
            check=False,
        )
        for sk in key_lines(r.stdout + "\n" + r.stderr):
            if sk not in found:
                found.append(sk)
    return found, "OK"


def digest(s: str) -> str:
    return hashlib.sha256(s.encode("utf-8")).hexdigest()[:16]


def load_baseline() -> dict[str, str]:
    if not BASELINE.exists():
        return {}
    out: dict[str, str] = {}
    for line in BASELINE.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        h, _, sk = line.partition("\t")
        out[h] = sk
    return out


def main() -> int:
    found, why = collect()
    if why == "SKIP":
        print("PROMPT_LINES_SKIP：没有库或二进制，跳过（干净 clone 不拦人）")
        return 0
    if not found:
        print("PROMPT_LINES_FAIL：一条关键句型都没抓到——装配器的输出格式可能整体变了，先查这个")
        return 1
    now = {digest(sk): sk for sk in found}
    if "--update" in sys.argv:
        BASELINE.parent.mkdir(parents=True, exist_ok=True)
        body = "# 结果页关键句型骨架（数字→N、型号→<型号>）。改文案必须 --update 并说明理由。\n"
        body += "\n".join(f"{h}\t{now[h]}" for h in sorted(now)) + "\n"
        BASELINE.write_text(body, encoding="utf-8")
        print(f"PROMPT_LINES_UPDATED：{len(now)} 条骨架写入 {BASELINE.relative_to(ROOT)}")
        return 0
    # round 449：类覆盖率断言（见 COVER）。缺一整类 = 客户再也看不到那句话，必须红。
    missing = [f"{k}（{COVER[k]}）" for k in COVER if not any(k in sk for sk in found)]
    old = load_baseline()
    if not old:
        print("PROMPT_LINES_FAIL：还没有基线，先跑 --update 并确认每条骨架是对的")
        return 1
    gone = [h for h in old if h not in now]
    new = [h for h in now if h not in old]
    # round 450（review 449 P3-449-2/449-3）：①文案别再说「所有探针」——这里只跑 len(PROBES) 条，
    # 说成全量会让人以为 305 条都被这张网罩住了；②两层都跑完再退：COVER 先红时不再 return，
    # 否则修的人得跑两遍才知道「哪一类缺了」和「具体哪句没了」。
    if missing:
        print(f"PROMPT_COVER_FAIL：这几类句子在这 {len(PROBES)} 条探针里一句都没有了——客户会以为「都合规、都含在价里」")
        for m in missing:
            print(f"  缺：{m}")
        print("  先查是不是改文案时把整句删了；确实要删 → 同时改 COVER 并在 AGENTS 写清为什么客户不再需要这句话。")
    if gone or new:
        print(f"PROMPT_LINES_FAIL：骨架变了（旧 {len(old)} 条 / 新 {len(now)} 条）")
        for h in gone:
            print(f"  没了：{old[h]}")
        for h in new:
            print(f"  新增：{now[h]}")
        print("  文案是有意改的 → 跑 --update，并在 AGENTS 本轮段写清改了哪句、为什么；不是 → 改回去。")
    if missing or gone or new:
        return 1
    print(f"PROMPT_LINES_OK：{len(now)} 条关键句型骨架逐条一致，八类免责/否定/有条件交付句都在")
    return 0


if __name__ == "__main__":
    sys.exit(main())
