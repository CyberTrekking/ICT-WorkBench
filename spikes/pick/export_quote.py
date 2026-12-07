#!/usr/bin/env python3
"""对外报价单导出（D-318 / D-319）。

与 export_any.py（内部核价表）的区别：
  - 内部版：成本价、售价参考、与专家对比、估算与准价分层 —— 给自己看
  - 对外版：只给 型号 / 数量 / 单位 / 单价 / 小计 / 备注，单价按厂家用户参考价（用户 2026-12-06 拍板）
  - 不出现成本、毛利、专家配单、库内型号池等内部信息

D-319（用户 2026-12-06 要求）：**报价单以客户原清单为骨架，逐行、按原序输出。**
客户拿到后可以在留空的行里直接填其他供应商的产品，不用另起一张表。
  - 原清单有一行，这里就有一行，序号沿用原单序号
  - 能配的：填型号 / 单价 / 小计，数量一律用原单数量（原单要多少就报多少）
  - 不能配的：型号与单价留空，备注写清楚不属本报价范围、由谁提供
  - 方案补充的子件（授权、光模块、电源、分光器）挂在紧邻的主行下面，名称前加「└ 」

用法：python3 spikes/pick/export_quote.py <案例号>
"""
import os
import re
import sys
from collections import defaultdict

ROOT = "/Users/CyberTrek/Coding/WorkBench"
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes/pick"))

import openpyxl
from openpyxl.styles import Alignment, Font, PatternFill
from openpyxl.utils import get_column_letter

import pick_any as P


def sanitize(t):
    """对外文案清洗：内部说明里含成本、库内库存、内部比价口径的句子一律不外发。

    - 含「成本 / 毛利 / 进价 / 工程商」的整句直接删掉（不能只换词，数字本身就不能出现）
    - 「库内 / 报价单内」换成「本方案」
    - 「按较大值 N 口核价」这类内部算法描述改成人话
    """
    kept = []
    for seg in re.split(r"[；;]", str(t or "")):
        seg = seg.strip()
        if not seg:
            continue
        if re.search(r"成本|毛利|进价|工程商|售价", seg):
            continue
        seg = re.sub(r"库内无|库内最高|库内最大|库内仅|库内|报价单内", "本方案", seg)
        seg = re.sub(r"当前按较大值\s*\d+\s*口核价（宁多不少）；?", "按 ", seg)
        seg = re.sub(r"已按\s*(MODEL-[\w\-]+)\s*推定", r"按 \1 配置", seg)
        seg = seg.replace("需人工确认", "需确认").replace("需人工", "需确认")
        seg = seg.replace("概算", "估算")
        seg = re.sub(r"[（(]\s*本方案[^）)]*[）)]", "", seg)
        seg = re.sub(r"[（(]\s*BRAND[^）)]*[）)]", "", seg)
        seg = seg.replace("BRAND机框", "本方案机框").replace("BRAND体系", "本方案")
        seg = re.sub(r"库外物料[，,]?\s*", "", seg)
        seg = re.sub(r"[，,]\s*[，,]", "，", seg)
        kept.append(seg)
    return "；".join(kept)


import json

_SKU_LIST = json.load(open(os.path.join(ROOT, "spikes/pick/sku.json"), encoding="utf-8"))
SKU_BY_MODEL = {x["model"]: x for x in _SKU_LIST}


def prod_desc(model, limit=110):
    """产品描述：取自报价单自带的产品说明，客户要能看懂这型号是什么。"""
    base, _ = split_model(model)
    for k in (base, str(model), str(model).split("（")[0].split("(")[0].strip()):
        s = SKU_BY_MODEL.get(k)
        if s and s.get("desc"):
            d = re.sub(r"\s+", " ", str(s["desc"])).strip()
            return d[:limit] + ("…" if len(d) > limit else "")
    return ""


def split_note(note):
    """把配单说明拆成「需求摘要」与「偏离条目」。"""
    t = str(note or "")
    devs = re.findall(r"\[负偏离\]\s*([^；;]*)", t)
    rest = re.sub(r"\[负偏离\][^；;]*", "", t)
    rest = re.sub(r"\[[^\]]*\]", "", rest).strip("；; ，,")
    return rest, [d.strip() for d in devs if d.strip()]


def status_word(note):
    """只给状态词：满足 / 偏离 / 待确认。具体差多少放另一列。"""
    t = str(note or "")
    if "偏离：" in t or "负偏离" in t:
        return "偏离"
    if "需确认" in t or "待确认" in t:
        return "待确认"
    return "满足"


def status_detail(note):
    """偏离的具体内容：要什么、给了什么、差多少。无偏离则为空。

    另带「配置依据」：清单名称与规格自相矛盾时（案例1「12口接入层交换机POE」名称 12 口、
    规格 24 电口），行的结论仍是「满足」，但必须把"按规格配"写出来，否则客户对着名称
    看会以为配多了、贵了。这类依据句此前被整条丢弃。
    """
    t = str(note or "")
    ds = re.findall(r"偏离：([^；;]*)", t)
    if not ds:
        rest, devs = split_note(t)
        ds = devs
    base = "；".join(x.strip() for x in ds if x.strip())
    m = re.search(r"(清单名称写[^；;]*)", t)
    basis = m.group(1).strip() if m else ""
    out = "；".join(x for x in (base, basis) if x)
    return out[:180]


def match_status(note):
    """是否满足：满足 / 偏离：… / 待确认。"""
    t = str(note or "")
    if "偏离：" in t:
        ds = re.findall(r"偏离：([^；;]*)", t)
        d = "；".join(x.strip() for x in ds if x.strip())
        return "偏离：" + d[:110]
    rest, devs = split_note(note)
    if devs:
        d = "；".join(sanitize(x) for x in devs[:2])
        return "偏离：" + d[:110]
    if "需确认" in str(note) or "待确认" in str(note):
        return "待确认（详见说明）"
    return "满足"


# 对外话术：内部分类说的是「这是什么」，客户要听的是「我该找谁」
CLIENT_WORDING = [
    (r"^\s*机柜与综合布线[^；;]*", "布线材料（配线架、桥架、信息点），由弱电施工方按图纸提供"),
    (r"^\s*机房设施[^；;]*", "机房配套（机柜、布线、供配电、空调），另行采购"),
    (r"^\s*软件平台/服务器类[^；;]*", "服务器 / 软件平台，另行采购或由甲方提供"),
    (r"^\s*非网络子系统设备[^；;]*", "所属子系统的设备，由该系统供应商提供"),
    (r"^\s*安防监控子系统[^；;]*", "摄像机、录像、报警等，由安防供应商提供"),
    (r"^\s*门禁一卡通子系统[^；;]*", "读卡器、电控锁等，由门禁供应商提供"),
    (r"^\s*广播与信息发布子系统[^；;]*", "功放、音柱、显示屏等，由广播系统供应商提供"),
    (r"^\s*供配电与暖通[^；;]*", "UPS、电池、空调、配电，由机电分包提供"),
    (r"^\s*语音通信子系统[^；;]*", "程控交换机属语音通信设备，由语音分包提供"),
    (r"^\s*网管平台与[^；;]*", "网管软件随设备免费提供，本行无需单独采购；如另需独立网管服务器，另行采购"),
]


def clientize(t):
    """把内部口径的「不属本报价范围」说明，翻成客户能直接执行的话。"""
    t = str(t or "").strip()
    if not t:
        return t
    for pat, rep in CLIENT_WORDING:
        if re.match(pat, t):
            return rep
    return t


def clean_name(n):
    """去掉工程量清单里的编号尾巴：「无线AP 2.安装方式:…」→「无线AP」。"""
    n = str(n or "").strip()
    n = re.split(r"\s+\(?[2-9]\)?[.、]|\s+\d{1,2}[.、]", n)[0]
    return n.strip() or "—"


def split_model(m):
    """组合机型号「MODEL-0540(MODEL-0130*1, ...)」→ 主机型号 + 配置构成。

    型号列塞一长串配置，客户没法照着下单，也没法比价。
    """
    m = str(m or "")
    mm = re.split(r"[（(]", m, maxsplit=1)
    if len(mm) == 2:
        conf = mm[1].replace(")", "").replace("）", "").strip()
        # 只有括号里是「板卡×数量」这种配置构成才拆；
        # MODEL-0300(E) 的 (E) 是型号本身的一部分，拆了会查不到参数
        if "*" in conf or "×" in conf or "," in conf or "，" in conf:
            conf = re.sub(r"\s*组合\s*$", "", conf)
            return mm[0].strip(), conf
    return m.strip(), ""


def build_skeleton(r):
    """把配单结果挂回客户原清单，返回按原单序的行列表。

    每项：(原单序号, 名称, 数量, 单位, 型号, 单价, 小计, 备注, 是否子行)
    """
    lines, rows, gaps = r["lines"], r["rows"], r["gaps"]

    line_keys = [clean_name(P.real_name(ln)) for ln in lines]
    key_set = set(line_keys)

    main_of = {}               # 主行键 -> [配单行...]（按出现顺序）
    subs = defaultdict(list)   # 主行键 -> [补充件...]
    last = None
    for x in rows:
        k = clean_name(x[0])
        if k in key_set:
            main_of.setdefault(k, []).append(x)
            last = (k, len(main_of[k]) - 1)   # 绑到「第几次出现」，同名多行各认各的子件
        elif last:
            subs[last].append(x)
        else:
            subs["__head__"].append(x)

    gap_of = defaultdict(list)
    for g in gaps:
        gap_of[clean_name(g[0])].append(g)

    used = defaultdict(int)
    out = []

    for x in subs.get("__head__", []):
        rn, q, model, price, cost, spr, scost, note = x
        out.append((None, "　└ " + clean_name(rn), q, "台", model, price,
                    (price or 0) * (q or 0), "", True))

    def emit_sub(k, idx):
        for x in subs.get((k, idx), []):
            rn, q, model, price, cost, spr, scost, note = x
            note_t = sanitize(re.sub(r"\[概算\]\s*", "", str(note or ""))).replace("[负偏离]", "；偏离：")
            keep = []
            for seg in re.split(r"[；;]", note_t):
                if re.search(r"偏离|负偏离|实配|含.*授权|室外型|上联|冗余|分光|清单名称写|按规格", seg):
                    t = re.sub(r"（MODEL-[^）]*）", "", seg.replace("[负偏离]", "")).strip()
                    if t and t not in keep:
                        keep.append(t)
            u = "套" if re.search(r"LIS|授权|许可", str(rn) + str(model)) else "台"
            out.append((None, "　└ " + clean_name(rn), q, u, model, price,
                        (price or 0) * (q or 0), "；".join(keep)[:200], True))

    for no, ln in enumerate(lines, 1):
        name = clean_name(P.real_name(ln))
        qty = ln.get("qty")
        unit = ln.get("unit") or "台"

        pool = main_of.get(name, [])
        if used[name] < len(pool):
            cur = used[name]
            x = pool[cur]
            used[name] += 1
            rn, q, model, price, cost, spr, scost, note = x
            note_t = str(note or "").replace("[概算] ", "").replace("[负偏离]", "；偏离：")
            keep = []
            if "组合：" in note_t:
                keep.append(note_t.split("组合：", 1)[1].split("；")[0])
            for seg in re.split(r"[；;]", note_t):
                if re.search(r"偏离|负偏离|清单要求.*实配|按较大值|含.*授权|室外型|清单名称写|按规格", seg):
                    t = sanitize(seg.replace("[负偏离]", ""))
                    t = re.sub(r"（MODEL-[^）]*）", "", t)
                    if t and t not in keep:
                        keep.append(t)
            u = "套" if re.search(r"LIS|授权|许可", str(rn) + str(model)) else unit
            amt = (price or 0) * (qty or 0)   # 数量一律用原单数量
            base, conf = split_model(model)
            note_final = "；".join(keep)
            # 备注里若又整段复述了型号+配置，删掉，型号列已经有了
            note_final = re.sub(re.escape(base) + r"[（(][^）)]*[）)]", "", note_final)
            note_final = re.sub(r"^[A-Za-z]{1,8}\s*[；;，,]\s*", "", note_final)
            note_final = re.sub(r"^[；;，,\s]+", "", note_final)
            note_final = re.sub(r"[；;]\s*[；;]", "；", note_final)
            if conf and "*" in conf:
                note_final = (note_final + "；配置：" + conf).strip("；")
            out.append((no, name, qty, u, base, price, amt, note_final[:200], False))
            emit_sub(name, cur)
        else:
            gs = gap_of.get(name, [])
            tags = []
            for g in gs:
                t = str(g[2])
                body = sanitize(re.sub(r"^\[[^\]]+\]\s*", "", t))
                body = re.sub(r"^库外物料[，,]?\s*", "", body)
                if body:
                    tags.append(body)
            note = "；".join(dict.fromkeys(tags))[:200] if tags else "不属本报价范围，另行采购"
            note = clientize(note)
            if not re.search(r"另行采购|另行|自购|分包|提供|供应商", note):
                note = "不属本报价范围，" + note
            out.append((no, name, qty, unit, "", None, None, note, False))

    return out


def main(case):
    r = P.compute(case)
    lines = r["lines"]
    recs = build_skeleton(r)
    tp = sum((x[6] or 0) for x in recs)

    wb = openpyxl.Workbook()
    ws = wb.active
    ws.title = "报价单"

    ws.append(["序号", "设备名称", "型号", "数量", "单位", "单价(元)", "小计(元)", "备注"])
    grey = PatternFill("solid", fgColor="F2F2F2")
    for no, name, qty, unit, model, price, amt, note, is_sub in recs:
        ws.append([no if no else "", name, model, qty, unit,
                   price if price else None, amt, note])
        if not model:
            for c in ws[ws.max_row]:
                c.fill = grey

    n_q = sum(1 for x in recs if x[4])
    ws.append(["", "合计（本报价范围）", "", "", "", "", tp,
               f"原单 {len(lines)} 行，本报价覆盖 {n_q} 行"])
    ws.append([])
    ws.append(["说明", "1. 本表按客户原清单行序排列，序号与原清单一致；"
                       "留空行为不属本报价范围的设备，可直接填写其他供应商产品。"])
    ws.append(["", "2. 本报价为设备价，按厂家建议零售价计，不含税、不含安装施工及辅材。"])
    ws.append(["", "3. 光模块按清单要求的链路数量配置，具体数量以现场实际接线为准。"])
    ws.append(["", "4. 清单中未列型号或未给参数的设备，价格以合同签订前的最终确认清单为准。"])
    est = sum((x[6] or 0) for x in recs if "[概算]" in str(x[7] or ""))
    if est:
        ws.append(["", f"5. 其中约 {est:,.0f} 元的设备清单未给具体参数，按同类常规档位估算，"
                       "定标前须按图纸复核，最终价可能调整。"])

    widths = [6, 34, 32, 7, 6, 12, 13, 44]
    for i, w in enumerate(widths, 1):
        ws.column_dimensions[get_column_letter(i)].width = w
    for c in ws[1]:
        c.font = Font(bold=True)
        c.alignment = Alignment(horizontal="center")
    for row in ws.iter_rows(min_row=2):
        for c in row[5:7]:
            c.number_format = "#,##0.00"
        for c in row[2:4]:
            c.alignment = Alignment(horizontal="center")
    ws.freeze_panes = "A2"

    # 第二页：未报价设备（方便整页转给分包）
    ws2 = wb.create_sheet("未报价设备")
    ws2.append(["序号", "设备名称", "数量", "单位", "说明"])
    unq = [x for x in recs if not x[4]]
    for no, name, qty, unit, model, price, amt, note, is_sub in unq:
        ws2.append([no if no else "", name, qty, unit, note])
    if not unq:
        ws2.append(["—", "无", "", "", ""])
    for w, col in ((6, "A"), (34, "B"), (9, "C"), (7, "D"), (80, "E")):
        ws2.column_dimensions[col].width = w
    for c in ws2[1]:
        c.font = Font(bold=True)

    # 第三页：需确认事项
    ws3 = wb.create_sheet("需确认事项")
    ws3.append(["设备名称", "数量", "待确认内容"])
    ask = [g for g in r["gaps"] if not str(g[2]).startswith("[库外自购]")]
    for g in ask:
        t = re.sub(r"^\[[^\]]+\]\s*", "", str(g[2]))
        ws3.append([clean_name(g[0]), g[1], sanitize(t)])
    if not ask:
        ws3.append(["—", "", "无"])
    ws3.column_dimensions["A"].width = 32
    ws3.column_dimensions["C"].width = 90
    for c in ws3[1]:
        c.font = Font(bold=True)

    os.makedirs("spikes/pick/out", exist_ok=True)
    path = f"spikes/pick/out/案例{case}-对外报价.xlsx"
    wb.save(path)
    n_sub = sum(1 for x in recs if x[8])
    print(f"已生成: {path}")
    print(f"  原单 {len(lines)} 行 → 报价单 {len(recs)} 行"
          f"（报价 {n_q} 行，其中补充件 {n_sub} 行；留空 {len(unq)} 行）")
    print(f"  合计 {tp:,.0f}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "1")
