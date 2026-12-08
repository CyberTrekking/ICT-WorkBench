"""通用照单核价：按表头名称读取任意案例清单（R-05 不按列号硬编码）。

用法: python3 spikes/pick/pick_any.py 6
"""
import json
import os
import re
import sys
from pathlib import Path

import openpyxl

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
sys.path.insert(0, os.path.join(ROOT, "spikes", "pick"))

import pick_bom as B
import pick_engine as E

BASE = "/Users/CyberTrek/Desktop/真实需求案例及人工配单成品"

NAME_KEYS = ("项目名称", "设备名称", "子目名称", "名称")
FEAT_KEYS = ("项目特征描述", "项目特征", "特征描述", "规格型号")
UNIT_KEYS = ("计量单位", "单位")
QTY_KEYS = ("工程量", "合同数量", "数量")


IMG_CASES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cases_img.json")


def read_lines(case):
    # 图片案例（3/4/8）：需求是 PNG/JPG，清单已按图片原文录入 cases_img.json
    if os.path.exists(IMG_CASES):
        import json as _json
        _d = _json.load(open(IMG_CASES, encoding="utf-8"))
        if str(case) in _d:
            return [{"name": x["name"], "feat": x["feat"], "qty": x["qty"]} for x in _d[str(case)]]
    f = os.path.join(BASE, f"案例{case}、真实需求.xlsx")
    ws = openpyxl.load_workbook(f, data_only=True).active
    hdr, col = None, {}
    for r in range(1, 7):
        row = {}
        for c in range(1, min(ws.max_column, 12) + 1):
            v = str(ws.cell(r, c).value or "").replace("\n", "").strip()
            if v:
                row.setdefault(v, c)
        # 表头判定不再强制要求「序号」列：工程量清单（子目编码/子目名称/合同数量）
        # 是弱电、建筑行业最标准的清单格式，没有序号列。只要找到名称列 + 数量列即认。
        if any(k in row for k in NAME_KEYS) and any(k in row for k in QTY_KEYS):
            hdr, col = r, row
            break
    if hdr is None:
        col = {"项目名称": 3, "项目特征描述": 4, "计量单位": 5, "工程量": 6}
        hdr = 0

    def pick(keys, default):
        for k in keys:
            if k in col:
                return col[k]
        return default

    cn, cf = pick(NAME_KEYS, 3), pick(FEAT_KEYS, 4)
    cu, cq = pick(UNIT_KEYS, 5), pick(QTY_KEYS, 6)
    out = []
    for r in range(hdr + 1, ws.max_row + 1):
        name = ws.cell(r, cn).value
        qty = ws.cell(r, cq).value
        if not name:
            continue
        if not isinstance(qty, (int, float)) or qty <= 0:
            continue  # 分部标题行
        out.append({
            "row": r, "name": str(name).strip(),
            "feat": str(ws.cell(r, cf).value or "").replace("\n", " "),
            "unit": str(ws.cell(r, cu).value or ""),
            "qty": qty,
        })
    return out


def read_expert(case):
    """读专家人工配单成品。列一律按表头名定位（R-05：禁止硬编码列序号）。

    案例间表结构差异极大：案例3/6/8/9 是「方案」表（型号在第4列），
    案例1 是工程量清单（「弱电」表，型号在第9列、数量在第5列）。
    按列号写死会整表错位且不报错——这是最危险的一类 bug（静默取错数）。
    """
    f = os.path.join(BASE, f"案例{case}、配单成品.xlsx")
    if not os.path.exists(f):
        return {}
    wb = openpyxl.load_workbook(f, data_only=True)
    # 案例1 的「配单成品.xlsx」实为工程量清单（子目编码/项目特征/合同数量），
    # 不是专家的人工配单结果，拿来算「差额」没有业务意义，直接判为无专家答案。
    if "方案" not in wb.sheetnames:
        return {}
    ws = None
    for nm in ("方案", "弱电", "配单", "清单"):
        if nm in wb.sheetnames:
            ws = wb[nm]
            break
    if ws is None:
        ws = wb[wb.sheetnames[0]]

    def find_col(names, max_scan=12):
        for r in range(1, 12):
            for c in range(1, ws.max_column + 1):
                v = str(ws.cell(r, c).value or "")
                if any(n in v for n in names) and len(v) <= 12:
                    return c, r
        return None, None

    c_model, hdr = find_col(("型号", "设备型号", "产品型号"))
    if c_model is None:
        c_model, hdr = 4, 1
    c_qty, _ = find_col(("数量", "合同数量", "台数", "用量"))
    c_cost, _ = find_col(("成本", "成本价", "工程商"))
    c_price, _ = find_col(("单价", "用户参考价", "售价"))
    if c_qty is None:
        c_qty = 7
    if c_price is None:
        c_price = 9
    out = {}
    for r in range((hdr or 1) + 1, 2000):
        m = ws.cell(r, c_model).value
        if not m:
            continue
        m = str(m).strip()
        # 只认成品整机与光模块。板卡 / 电源 / 引擎（M6/M7/M8/PA*/PAF*）不得单独成行：
        # 专家表里机箱整机行和拆开的板卡电源会同时出现，两头都算就是重复计价
        # （案例7 曾因此虚高 34,094）。组合已聚合进整机行，与 D-112 一致。
        if not (m.startswith("MODEL-") or m.startswith("SFP")):
            continue
        qty = ws.cell(r, c_qty).value
        price = ws.cell(r, c_price).value
        cost = ws.cell(r, c_cost).value if c_cost else None
        try:
            qty = float(qty) if qty not in (None, "") else None
        except Exception:
            qty = None
        def _f(x):
            try:
                return float(x) if x not in (None, "") else None
            except Exception:
                return None
        out[m] = {"qty": qty, "price": _f(price), "cost": _f(cost)}
    # 专家表若没有成本列（案例1 是工程量清单，只有单价），成本按报价单口径补，
    # 不因为专家表缺列就当作 0 —— 那会让「差额」看起来完美对齐（静默假对齐）。
    if not c_cost:
        try:
            raw = {r["model"]: r for r in json.load(open(os.path.join(
                os.path.dirname(os.path.abspath(__file__)), "sku.json"), encoding="utf-8"))}
        except Exception:
            raw = {}
        for m, v in out.items():
            r = raw.get(m)
            if r and r.get("cost") is not None:
                v["cost"] = float(r["cost"])
            elif r and r.get("price") is not None:
                v["cost"] = float(r["price"])
                v["cost_src"] = "报价单缺成本价，按售价代入"
    return out


_PORT_RE = re.compile(r"(\d+)\s*(?:个|口|[×xX])\s*([^，。;；,、]{0,32})")



def ports_from_feat(d):
    """从清单规格里解析端口数量，返回 dict(ge=千兆电口, sfp=千兆光口, xs=万兆光口, combo=复用电口)。

    清单写法五花八门：「24个千兆光口」「16×千兆电口」「48×10/100/1000BASE-T」「2×10G BASE-X SFP+」。
    只认「N 个 XX」会全部读成 0，案例4 五行因此全配错。
    判定顺序必须先光后电：SFP+ / 万兆 → xs；SFP / 千兆光 → sfp；其余电口 → ge。
    """
    d = (d or "").replace("SFP+", "SFP@").replace("＋", "+")
    out = {"ge": 0, "sfp": 0, "xs": 0, "combo": 0}
    # 按「+」切段后再逐段数：不分段时贪婪匹配会把「24个千兆电口+4个万兆SFP+光口」
    # 整串吃进第一段，后面的 4 个万兆口就丢了。
    # 半角句点同样是断句符：「24个千兆电口.4个万兆SFP+光口」必须切成两句，
    # 否则 tail 会跨过去把 24 记成万兆口。数字间的小数点先保护（2.5G 不能被切开）。
    d = re.sub(r"(?<=\d)\.(?=\d)", "·", d)
    _bare = 0
    for _sent in re.split(r"[。.；;\n]", d):
      for seg in re.split(r"[+]", _sent.replace("·", ".")):
        _before = dict(out)
        for m in _PORT_RE.finditer(seg):
            n = int(m.group(1))
            tail = m.group(2) or ""
            # 端口数不可能超过 512，超出说明把型号数字当端口了（如 1000BASE-T 的 1000）
            if n <= 0 or n > 512:
                continue
            if re.search(r"1G/10G|1G/2\.5G/10G", tail):
                out["xs"] += n
            elif re.match(r"\s*复用", tail):
                # 「4个复用SFP光口」= 电口复用的光口，不是独立千兆光口。
                # 必须在 SFP 判定之前拦下：否则案例9 序号3 会读成 need_sfp=4，
                # 把 0 个 SFP 的 MODEL-0209 整批筛掉，只剩「24光+8电」的机型。
                out["combo"] += n
            elif re.search(r"万兆|10G|SFP@|SFP\+|XS", tail):
                out["xs"] += n
            elif re.search(r"千兆[^，,]{0,6}光口|SFP|1000BASE-X", tail):
                out["sfp"] += n
            elif re.search(r"千兆电|10/100/1000|1000BASE-T", tail):
                out["ge"] += n
            elif re.search(r"复用", tail):
                # 复用口是「电口+光口二选一」，按电口计不虚增端口总数；
                # 必须排在电口之后判，否则「…千兆电口（含2个复用Uplink口）」
                # 会因括号里的「复用」二字被整行误判。
                out["combo"] += n
            elif re.search(r"千兆", tail):
                out["ge"] += n
        # 段内「N口」后面没有类型词 → 记为电口候选，最后统一兜底。
        # 排除「4口堆叠 / 2口风扇 / 1口扩展」这类不是面板端口的说法。
        # 必须等全句跑完再决定：案例1「名称写24口、规格又写24个电口」立即兜会加成 48。
        # 同一段里「24口交换机 + 4个千兆光口和24个千兆电口」：段内数出了光口，
        # 旧条件 out==_before 就不记裸 N 口，电口地板整块丢掉（ge=0 属欠配）。
        # 改为「本段还没数出电口就记」——只有光口贡献时仍要保住电口地板。
        if not out["ge"] and not _bare:
            _mb = re.search(r"(\d+)\s*口(?!\s*(?:堆叠|槽位|风扇|电源|扩展|模块|管理(?:口|网口|端口|$)|console)(?!型|式|化))", seg or "")
            if _mb:
                _bare = int(_mb.group(1))
    # 电口一个都没数出来时才兜底——不能要求「全句零端口」：
    # 「24口.2个千兆SFP光口」另一句数出了光口，电口地板会整块丢掉（第 48 轮实测 24 口交 8 口）。
    if _bare and not out["ge"]:
        out["ge"] += _bare
    # 口语/自然语言写法：数字在量词之后（「千兆电口至少24个」「电口总数不少于8个」）。
    # _PORT_RE 只认「24个XX」这种数字在前的写法，整句读不出来 → 单点需求退化成功
    # 「没有任何端口约束」，最后 min(cost) 恒取最便宜的机型（实测 45 对里 38 对都是
    # 同一台 8 口机 PM-0011，被拿去顶 48 口、PoE、万兆光口）。
    # 只在前面的清单式解析全空时才启用，避免干扰结构化清单。
    if not any(out.values()):
        _t = d or ""
        # 顺序要紧：先认「正向门槛」，再认「上限」，最后才是「否定」。
        # 同一个词在不同句式里方向相反：「少于8个」是上限（≤7），
        # 但「少于8个不行」是正说（必须 ≥8）；「不到8个」是上限，「电口不到8个」不能按否定丢掉。
        # 必须限定在「端口语境」：不带端口词时，「不低于200台 / 不低于108Mpps / 不低于70W」
        # 是带机量、包转发率、PoE 功率，不是口数（实测被误读成端口≥200 令候选全清）。
        _pos_ge = 0
        _m = (re.search(r"(?:电口|接口|端口|光口)[^，。；;,.]{0,8}?(?:不(?:要|能|得|可)?少于|不低于|不小于|不少于)\s*(\d+)", _t)
              or re.search(r"(?:不(?:要|能|得|可)?少于|不低于|不小于|不少于)\s*(\d+)\s*个?\s*(?:千兆|以太网|GE)?\s*(?:电口|端口|接口)", _t))
        if _m:
            _pos_ge = int(_m.group(1))
        # 八个同义词必须与上限族**同一张词表**：第 44 轮实测「不足/不够/没到 + 不行」
        # 只在上限族里，就仍被读成 ≤N-1、方向反了（要求 ≥8 却配 6 口）。
        # 标点必须能当间隔：「电口不足8个，不行」(全角) 与「…8个,不行」(半角) 都要读成 ≥8；
        # 但「电口不足8个,PoE不行」是两句，跨小句不得粘连——所以标点后必须紧跟否定词。
        _SUF = r"(?:不行|不可以|没法用|不够用|不能用|不合格|不满足|不合适|不行用|不够)"
        # 语气在前的写法：「不行，电口不足8个」同样是「必须 ≥8」。
        _m0 = re.search(rf"(?:^|[，,。；;、]\s*)(?:不行|不够用|不能用|不可以)[，,、。；;]?\s*"
                        rf"(?:电口|接口|端口)[^，。；;,.]{{0,8}}?"
                        rf"(?:少于|低于|小于|不到|不足|不够|达不到|没到|只有)\s*(\d+)\s*个?", _t)
        if _m0:
            _pos_ge = int(_m0.group(1))
        _m = (re.search(rf"(?:电口|接口|端口)[^，。；;,.]{{0,8}}?"
                        rf"(?:低于|少于|小于|不到|不足|不够|达不到|没到)\s*(\d+)\s*个?\s*[，。；;,.]?\s*{_SUF}", _t)
              or re.search(rf"(?:电口|接口|端口)[^，。；;,.]{{0,8}}?"
                           rf"(?:低于|少于|小于|不到|不足|不够|达不到|没到)\s*(\d+)\s*个?[^，。；;,.]{{1,6}}?{_SUF}", _t))
        if _m:
            _pos_ge = int(_m.group(1))
        if _pos_ge:
            out["ge"] = _pos_ge

        # 光口上限与电口正向门槛是两件事：「电口不少于8个，光口不超过2个」两者都必须成立。
        # 第 45 轮实测：把整段上限塞进 `if not _pos_ge` 会让光口上限被静默丢掉，
        # 交付 4 光口机型且无披露（R-07 / R-12）。
        _m = re.search(r"(?:千兆|万兆)?\s*光口[^，。；;,.]{0,6}?(?:不要超过|不能超过|不得超过|不超过|最多|至多)\s*(\d+)\s*个?", _t)
        if _m:
            out["le_sfp"] = int(_m.group(1))
        # 上限族一：显式「不超过 / 最多 / 至多 / 不得超过」。
        # 与正向门槛可共存：「电口不少于8个，电口不超过10个」是区间，ge 与 le 都要留。
        _m = re.search(r"(?:电口|接口|端口)[^，。；;,.]{0,6}?(?:不要超过|不能超过|不得超过|不超过|最多|至多)\s*(\d+)\s*个?", _t)
        if _m:
            out["le"] = int(_m.group(1))
        if not _pos_ge:
            # 上限族二：「少于 / 低于 / 小于 / 不到 / 不足 / 不够 / 达不到 / 没到 N 个」= ≤N-1。
            # 第 43 轮实测：后七种原先一个都不认，返回无约束、直接配 8 口机且无缺口。
            _m = re.search(r"(?:电口|接口|端口)[^，。；;,.]{0,6}?(?<!不)(?:少于|低于|小于|不到|不足|不够|达不到|没到)\s*(\d+)\s*个", _t)
            if _m:
                out["le"] = max(1, int(_m.group(1)) - 1)
            else:
                _m = re.search(r"(?<!不)(?:少于|低于|小于|不到|不足|不够|达不到|没到)\s*(\d+)\s*个?\s*(?:千兆|以太网)?(?:电口|端口|接口)", _t)
                if _m:
                    out["le"] = max(1, int(_m.group(1)) - 1)

        # 否定句不得当需求：「电口没有8个那么多」是排除 ≥8，不是要求 8。
        # 只在没有正向门槛时判；「没有」不在上限族里，不会与上面冲突。
        if (not _pos_ge) and re.search(r"(?:电口|接口|端口)[^，。；;,.]{0,6}?没有\s*\d+", _t):
            out["ge"] = 0
            out["le"] = 0
            return out
        # 光口下限（本轮重排时被误删，061/102「万兆SFP+光口至少2/4个」因此读不出）
        _m = (re.search(r"(?:万兆|10G)\s*SFP[@+]?\s*光口[^，。；;,.]{0,10}?(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥|大于等于)\s*(\d+)", _t, re.I)
              or re.search(r"(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥|大于等于)\s*(\d+)\s*个?\s*(?:万兆|10G)\s*SFP[@+]?\s*光口", _t, re.I)
              or re.search(r"SFP[@+]\s*(?:端口)?\s*(?:至少|不少于|不低于|不小于|≥)\s*(\d+)", _t, re.I))
        if _m:
            out["xs"] = int(_m.group(1))
        _m = (re.search(r"(?:千兆)?\s*SFP\s*光口[^，。；;,.]{0,10}?(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥|大于等于)\s*(\d+)", _t, re.I)
              or re.search(r"(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥|大于等于)\s*(\d+)\s*个?\s*(?:千兆)?\s*SFP\s*光口", _t, re.I))
        if _m and not out["xs"] and not out["sfp"]:
            out["sfp"] = int(_m.group(1))
        _m = (re.search(r"电口[^，。；;,.]{0,8}?(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥|大于等于|最少)\s*(?:要|得要|能接|保证)?\s*(\d+)\s*个?", _t, re.I)
              or re.search(r"电口(?:总数|数量|一共)?[^，。；;,.]{0,4}?(?:有|共)\s*(\d+)\s*个", _t, re.I)
              or re.search(r"(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥|大于等于)\s*(\d+)\s*个?\s*(?:千兆)?(?:以太网)?电口", _t, re.I))
        if _m:
            out["ge"] = int(_m.group(1))
        if not out["ge"]:
            # 「PoE 供电接口至少5个」「接入接口至少4个」：不写「电口」也要能读出端口数，
            # 否则整句退回默认 8 口（088/094/158/163/167/199 实测）。
            _m = (re.search(r"(?:PoE\s*)?(?:供电|接入|以太网|电)?\s*接口(?:数量|总数)?[^，。；;,.]{0,8}?(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥|大于等于)\s*(\d+)\s*个?", _t, re.I)
                  or re.search(r"(?:至少|不少于|不低于|不小于|不(?:要|能|得|可)?少于|≥)\s*(\d+)\s*个?\s*(?:PoE\s*)?(?:供电|接入)?\s*接口", _t, re.I))
            if _m:
                out["ge"] = int(_m.group(1))
    # 「整机带 N 个 <电口类>」说的是整机总数，不是再追加一遍：名称写 8 口 + 规格写
    # 「整机带 8 个千兆以太网口」，旧写法相加成 16（第 53 轮实测），8 口小机会被挡在门外。
    # 单位必须是电口类（电口/以太网口/网口/端口）：「整机带 4 个千兆光口」不是电口总数，
    # 否则 24 电口 + 4 光口的正常规格会被砍成 4（第 53 轮 T12 抓到的回归）。
    # 带「扩展 / 插槽」的不算整机口数。
    _tot = re.search(r"整机(?:带|共|配|含|支持)?\s*(\d+)\s*个\s*"
                     r"(?:(?:千兆|百兆|10/100/1000|GE)\s*)?(?:以太网口|以太网|电口|网口|端口)", d, re.I)
    if _tot and not re.search(r"整机[^。；;,，]{0,12}?(?:扩展|插槽|可插)", d):
        _n = int(_tot.group(1))
        # 只做两件事：把「同一台机器被数两遍」折回去；整机数更大时抬上来。
        # 绝不把电口地板往下砍（`24口，整机带4个百兆电口` 保持不欠配）。
        if _n > 0 and out["ge"] == 2 * _n:
            out["ge"] = _n
        elif _n > 0 and out["ge"] < _n:
            out["ge"] = _n
    return out


_GW_RF = re.compile(r"Wi-?Fi|802\.11|无线网关|无线路由器|无线\s*一体", re.I)
_GW_AC_ONLY = re.compile(r"无线控制器|集成AC", re.I)


def _gw_has_wifi(s):
    """网关是否真有 Wi-Fi 射频。

    不能看 s.wifi>0：它取描述里最大的 Mbps 数字，对有线路由器那是**宽带带宽**
    （EG310XS-E「最大支持4000Mbps宽带」会被当成 4000M 无线）。也不能只看「无线」二字，
    NBR6120-E 写「集成AC（无线控制器）」，它是 AC，本身没有射频。
    """
    d = s.desc or ""
    if not _GW_RF.search(d):
        return False
    if _GW_AC_ONLY.search(d) and not re.search(r"Wi-?Fi|802\.11", d, re.I):
        return False
    return True


# ---------------------------------------------------------------- 无线需求判定（矩阵）
# 连着四轮回合同一种漏法：52 轮形容词族、53 轮电口、54 轮反向族、55 轮词序族——
# 规则按句子写、断言按句子补，缺陷却按族出现。这里改成「否定前缀 × 对象」「语序」「正向动词 × 对象」三张矩阵，
# 断言也按矩阵跑，避免再靠单句打补丁。
_WIFI_OBJ = r"(?:无线|Wi-?Fi)"
# 否定：前缀族（不 / 没 / 没带 / 没有带 / 未带 / 未自带 / 无需 / 无 / 去掉）+ 反向语气 + 责任在 AP
# 否定：前缀族（不 / 没 / 没带 / 没有带 / 未带 / 未自带 / 无需 / 无 / 去掉）+ 反向语气 + 责任在 AP
# ── 无线需求判定（第 59 轮按 T12「谓词锚 + 分句边界」重写，不再靠词表枚举）──
# 否定：前缀族（不 / 没 / 没带 / 没有带 / 未带 / 未自带 / 无需 / 无 / 去掉）+ 反向语气
_WIFI_NEG = re.compile(
    r"(?:不|别)\s*(?:要|需|带|用|支持|需要|用带)?\s*" + _WIFI_OBJ
    + r"|(?:没(?:有)?|未)\s*(?:自带|带)?\s*" + _WIFI_OBJ
    + r"|无需\s*" + _WIFI_OBJ + r"|无\s*" + _WIFI_OBJ + r"|去掉\s*" + _WIFI_OBJ
    + r"|" + _WIFI_OBJ + r"\s*(?:不是|非)\s*(?:必须|必需|强制)"
    + r"|" + _WIFI_OBJ + r"\s*(?:可选|非必要|不强制)"
    + r"|(?:不|没|未|无)\s*(?:要|需|带|支持|需要|自带)?\s*(?:2\.4\s*G\s*/\s*)?(?<![\d.])5\s*G\s*(?:Hz|频段|双频|无线)"
    + r"|(?:不|非)\s*(?:考虑|要求|需要|必须|强求)\s*(?:2\.4\s*G\s*/\s*)?(?<![\d.])5\s*G"
    + r"|(?<![\d.])5\s*G[^，。；;,]{0,6}?(?:可选|非必要|不强制|非必须|不做要求)", re.I)
# 正向：需求动词 / 具备 / 带 / 有（排除「没有 / 所有」）/ 无线网关类 / 无线速率类
_WIFI_POS = re.compile(
    r"带\s*" + _WIFI_OBJ + r"|(?:需要|需|要|支持|具有|含有|含)\s*" + _WIFI_OBJ
    + r"|(?<![没所])有\s*" + _WIFI_OBJ  # gate-ignore: regex
    + r"|无线网关|无线\s*一体|Wi-?Fi\s*[456]|无线速率|无线接入(?=[，。；;,、]|$|(?:速率|功能|能力|带宽))|无线上网"
    # 只认「5GHz / 5G无线 / 双频 / 三频」：裸「支持5G」不是射频（可能是 5G 上行/模组/专网），
    # 第 63 轮 B-63-1 实测四句被判真，且绕过披露。
    + r"|(?:支持|具备|内置)\s*(?:双频|三频|(?<![\d.])5\s*G(?:Hz|频)?\s*(?:无线|Wi-?Fi|WLAN))"
    # 第 65 轮 B-65-1：频段写法不再单列正向分支，改由「对象集 + 支持/具备 谓词」或
    # `_wifi_band_need`（须有需求谓词、且不接受第三方主体分句）承接。
    , re.I)
_WIFI_COVER = re.compile(r"无线覆盖|Wi-?Fi覆盖", re.I)
# 责任方代称：只用 本机/整机/本网关。裸「网关」会把「出口网关负责办公区无线覆盖」
# 「网关下挂AP做覆盖」算成本机承担（第 56 轮 6 例实测）。
_WIFI_SELF = re.compile(r"本机|整机|本网关")
# 谓词集（= T12 给的封闭集）。「做」排除 只做路由/转发/NAT/三层/出口 —— 那是明说不承担。
_WIFI_PRED_RE = re.compile(
    r"提供|负责|承担|覆盖|自带|内置|支持|具备|配有|带(?!机)"
    r"|做(?!\s*(?:路由|转发|NAT|三层|出口))"
    # 第 153 轮 E-153-1：「无线由本机发射」「射频模块集成在本机」是同义谓词，
    # 不进谓词集就被静默判成「不需要」。
    r"|发射|集成出|集成在|集成于|焊接"
    r"|作(?=\s*(?:应急|备份|冗余|备用|补充|补盲))")
_WIFI_NEG_CH = re.compile(r"[不非没未无别勿]")
# 翻转词：这些词里的「不/非」属于内容，不是对责任方的否定（未来/不仅/不但/不影响/不限于/不低于）。
_WIFI_FLIP_ANY = re.compile(r"不仅|不但|不只|而是|改由|未来|后续|不影响|不限于|不低于|不妨")
# 分句边界：极性只在分句内扫，跨分句不复用（否则「本机不负责，AP负责」两个分句互相污染）。
_WIFI_CLAUSE = re.compile(r"[，。；;,、]")
# 归属短语：覆盖交给「本机以外的主体」。不能只认 AP/AC——'覆盖由甲方负责'
# '由总包提供''第三方承担' 在旧版里完全不可见，拦不住「本机提供无线AP + 覆盖由甲方」。
_WIFI_AP_PHRASE = re.compile(
    r"(?:由|交给|给)\s*(?:无线)?(?:AP|AC|甲方|业主|总包|第三方|施工单位|用户|厂家|运营商)", re.I)
# 不确定标记：待定/未定/另议…；但**紧邻型号/价格类**时不降级（待定的是型号不是需求）。
_WIFI_TBD = re.compile(r"待定|未定|尚未确定|待确认|待核实|另议|另定|另行确认|TBD", re.I)
_WIFI_TBD_SPEC = re.compile(
    r"(?:待定|未定|尚未确定|待确认|待核实|另议|另定|另行确认|TBD)[^，。；;,]{0,4}?"
    r"(?:型号|品牌|数量|价格|费用|点位|清单)"
    r"|(?:型号|品牌|数量|价格|费用|点位|清单)[^，。；;,]{0,4}?"
    r"(?:待定|未定|尚未确定|待确认|待核实|另议|另定|另行确认|TBD)", re.I)
# 比较句：本机覆盖不如 AP → 结论是不要本机射频
_WIFI_COMPARE = re.compile(r"不如|比不上|弱于|差于|没有\s*(?:无线)?AP\s*好", re.I)
# 共同承担：判不出主责，按不带射频 + 披露
_WIFI_SHARED = re.compile(
    r"分担|共同承担|共同负责|各承担一半|各管一半|一半|半数|分别|各自"
    r"|(?:本机|整机)[^，。；;,]{0,6}?(?:和|与|及)[^，。；;,]{0,4}?(?:AP|AC)", re.I)
# 括号内容（全角/半角）：不参与主句绑定，避免「（由本机提供电源）」把主句判成本机承担
_WIFI_PAREN = re.compile(r"[（(][^（）()]{0,40}?[）)]")
# 绑定对象：**能力白名单**（第 62 轮 T12 判定：黑名单是开放集，摄像头/门锁/传感器列不完；
# 能力是封闭小集）。未知的「无线X」一律不算能力 → 走披露，默认方向从过配变成可见的待确认。
# 允许 0~2 字间隔：无线终端接入 / 无线信号 属能力；无线摄像头接入（3 字）不算。
# 右边界 = 正向枚举（第 65 轮 B-65-2）：分句收尾/标点，或能力后缀。
# 不再用 `(?!点)` 这种「想到一个排除一个」——那和 61 轮设备黑名单、63 轮 (?<!AP) 是同一种动作。
_WIFI_CAP_SUFFIX = r"(?:覆盖|信号|接入|速率|功能|能力|带宽)"
_WIFI_BAND = re.compile(r"2\.4\s*G\s*/\s*(?<![\d.])5\s*G|(?<![\d.])5\s*G\s*(?:Hz|频段|双频)", re.I)
_WIFI_OBJ_RE = re.compile(
    # 能力 = 封闭短语集（第 64 轮 B-64-2：WLAN / 射频 逐条枚举，不用可选组）
    r"无线覆盖|无线信号|无线速率|无线功能|无线模块|无线漫游|无线上网"
    r"|无线终端接入|无线用户接入|无线移动接入"
    r"|无线双频|无线三频|双频无线|三频无线|无线Wi-?Fi"
    r"|Wi-?Fi\s*(?:覆盖|信号|[456])"
    r"|WLAN\s*(?:覆盖|信号|模块|功能|速率|漫游)"
    r"|射频\s*(?:覆盖|信号|模块|功能|速率|接入)"
    # 载体词（无线网络/无线接入/…）：后面必须是收尾或能力后缀，「无线接入点」「无线网络摄像机」不算
    r"|(?:无线网络|无线局域网|无线接入|Wi-?Fi\s*接入|WLAN\s*接入)\s*(?=[，。；;,、]|$|" + _WIFI_CAP_SUFFIX + r")"
    # 裸能力词：后面必须是收尾或能力后缀（不含「接入」，否则「无线接入点」会被「无线+接入」命中）
    r"|(?:无线|Wi-?Fi|WLAN|射频)\s*(?=[，。；;,、]|$|(?:覆盖|信号|速率|功能|能力|带宽))"
    # 频段写法本身就是无线能力（第 65 轮 B-65-1：纳入对象集，必须过三元组，不再裸判真）
    r"|2\.4\s*G\s*/\s*(?<![\d.])5\s*G|(?<![\d.])5\s*G\s*(?:Hz|频段|双频)", re.I)
# 技术制式歧义：只有「5G 后面不接 Hz/频/无线/WiFi/WLAN」才算蜂窝；
# 「信号」前面带 无线/WiFi/WLAN 时就是射频本身，不算歧义（第 62 轮：
# '无线信号覆盖由本机提供' 被误判成不要射频）。
# 5G 三态（第 64 轮 B-64-1）：频段语境 / 蜂窝语境 / 判不了。
_WIFI_5G_CELL = re.compile(
    r"(?<![\d.])5\s*G\s*(?:频段)?\s*(?:专网|上行|回传|模块|模组|基站|核心网|SA|NSA)", re.I)
_WIFI_5G_BAND = re.compile(
    r"2\.4\s*G\s*/\s*(?<![\d.])5\s*G"
    r"|(?<![\d.])5\s*G\s*(?:Hz|频段|双频|无线|Wi-?Fi|WLAN)", re.I)


def _wifi_5g_state(t: str) -> str:
    """'band' = 5GHz 频段（要射频）；'cell' = 5G 蜂窝（不是 WiFi）；'unk' = 判不了。"""
    if not re.search(r"(?<![\d.])5\s*G", t or "", re.I):
        return "none"
    if _WIFI_5G_CELL.search(t):
        return "cell"
    if _WIFI_5G_BAND.search(t):
        return "band"
    return "unk"


_WIFI_COVER_BARE = re.compile(r"^\s*覆盖|(?:负责|提供|承担|做|管)\s*覆盖")


def _wifi_obj_start(clause: str) -> int:
    """**唯一**的对象判定，返回首个对象命中的下标（没有则 -1）。
    第 64 轮 R-64-2 收敛成一份；第 66 轮 R-66-2 把 `_obj_global` 和 `obj_neg` 两处也接到这里，
    之前它们各自直连 `_WIFI_OBJ_RE`，是第二/第三份入口。"""
    c = clause or ""
    m = _WIFI_OBJ_RE.search(c)
    if m:
        return m.start()
    m2 = _WIFI_COVER_BARE.search(c)
    return m2.start() if m2 else -1


def _wifi_obj_hit(clause: str) -> bool:
    return _wifi_obj_start(clause) >= 0


# 第 153 轮 E-153-1：射频类同义对象。原对象集只有「无线/Wi-Fi」，
# 「自带双频射频」「射频模块集成在网关里」整句无对象可绑 ⇒ 静默判否。
_WIFI_RF_OBJ = re.compile(r"射频(?!识别|标签|ID)|无线\s*模块|Wi-?Fi\s*模块", re.I)
# 射频落在网关自己身上（无「本机」主语时的能力陈述）：
# 只认与「网关/整机/机箱」同分句共现的 集成/内置/自带，不泛化到裸「网关负责…」
_WIFI_RF_SELF = re.compile(
    r"(?:整机|本网关|网关|机箱|设备)[^，。；;,]{0,6}?(?:集成|内置|自带|配有|焊有)"
    r"|(?:集成|内置|自带|配有)[^，。；;,]{0,8}?(?:网关|整机|机箱)(?![^，。；;,]{0,4}(?:以外|之外|外部))"
    r"|(?:自带|内置|配有|集成)\s*(?:双频|三频)?\s*射频(?!识别|标签|ID)", re.I)
_WIFI_RF_ANY = re.compile(r"射频|无线|Wi-?Fi|WLAN", re.I)
# 第 153 轮 E-153-1：语序倒装 / 弱谓词的显式能力陈述。
# 「无线由本机发射」「本机无线仅作应急备份」的对象词后面跟的是「由」「仅」，
# 不满足对象白名单的右边界，三元组绑不上 ⇒ 这两类走独立入口，但仍逐分句过否定极性。
_WIFI_SELF_RF_EXPLICIT = re.compile(
    r"(?:无线|Wi-?Fi|WLAN|射频)[^，。；;,]{0,4}?(?:由|经)\s*(?:本机|整机|本网关)[^，。；;,]{0,6}?(?:发射|发出|提供|承担|实现|输出|产生)"
    r"|(?:本机|整机|本网关)\s*(?:的)?\s*(?:无线|Wi-?Fi|WLAN|射频)[^，。；;,]{0,6}?(?:作为|充当|作|做)[^，。；;,]{0,4}?(?:应急|备份|备用|冗余|补充|补盲)"
    r"|(?:本机|整机|本网关)\s*(?:的)?\s*(?:无线|Wi-?Fi|WLAN|射频)[^，。；;,]{0,6}?(?:供|用于|用来|专供|用于)",
    re.I)


# 射频口径的否定/正向（第 153 轮，别复用 _WIFI_NEG：它只认「无线」，
# 「含射频模块，不用射频识别」会被它判成否定）
_WIFI_RF_NEG = re.compile(
    r"(?:不|没|未|无|非|无需|不含|不带)\s*(?:需要|需|含|带|用|配|支持|具备|自带|内置|集成|要求)?\s*"
    r"(?:射频(?!识别|标签|ID)|无线\s*模块|Wi-?Fi\s*模块)", re.I)
_WIFI_WEAK_RF = re.compile(
    r"(?:无线|Wi-?Fi|WLAN|射频)[^，。；;,]{0,4}?(?:由|经|作为|用作|当作|仅供|专供|仅用于|专门用于)", re.I)
_WIFI_RF_POS = re.compile(
    r"(?:含|带|有|支持|具备|内置|自带|集成|配有|焊有)\s*"
    r"(?:射频(?!识别|标签|ID)|无线\s*模块|Wi-?Fi\s*模块)", re.I)


# 第 154 轮 E-154-1：射频侧的「内置/集成在/焊接」族镜像到无线对象上。
# 原实现只有「本机/整机/出厂」当主语才中，客户写「无线模块内置」会静默判否。
_WIFI_WL_BUILTIN = re.compile(
    r"(?:无线|Wi-?Fi|WLAN)(?:\s*(?:模块|功能|单元|芯片|板卡|射频))?\s*(?:已)?"
    r"(?:用|采用|使用|要|配|带|选)?\s*"
    r"(?:内置|集成在|集成于|焊接|焊在|焊有|作(?:为)?(?:应急|备份|冗余|备用|补充|补盲))"
    r"|(?:内置|集成|自带|配有|焊有|已内置|出厂自带)\s*(?:了)?\s*(?:无线|Wi-?Fi|WLAN)"
    r"(?!\s*(?:AP|接入点|控制器|网卡|摄像头|终端|面板|探针))", re.I)


# 第 155 轮 E-155-1：否定作用域——「不要外置/不外挂/别外接」否定的是外置那个选项，
# 不是「内置」这项能力。做等长遮盖后再判极性，下标不变。
_WIFI_EXT_NEG = re.compile(
    r"(?:不|别|无|勿|不需要|不用|不做|不含)\s*(?:要|用|做|配|带|再)?\s*"
    r"(?:外置|外挂|外接|另配|外加|外挂式)", re.I)


def _wifi_polarity_scoped(c: str, idx: int) -> bool:
    if not _wifi_polarity(c, idx):
        return False
    masked = _WIFI_EXT_NEG.sub(lambda m: " " * len(m.group()), c)
    return _wifi_polarity(masked, idx)


# 第 156 轮 E-156-1：结构/出厂语义词族（「一体化 / 做在 / 做进 / 随整机出厂」）。
# 与内置族同义：说的是「射频在网关本体里」，不是外置。
# 第 157 轮 E-157-1：动词后面接的**必须**是本体部件/本体方位，否则不判真。
# 「无线装在机柜里 / 装在天花板 / 装在弱电间」不是网关自带射频（过配），
# 以前只匹配动词不看宾语，14 个场所词全被判真。
# 第 158 轮 E-158-1：本体词必须带右边界，且删掉裸单字「内/里/中」——
# 「装在机柜中」「装在中控室」曾被单字「中」放行，变成无披露的过配。
_WIFI_BODY_PART = (
    r"(?:主板|背板|底板|侧板|机箱|机壳|机身|外壳|本机|整机|主机|插槽|板载"
    r"|网关本体|设备本体|中框|内部|里面)")
_WIFI_BODY_TAIL = r"(?=[里内中上面部侧端底处的，。；;、\s]|$)"
_WIFI_WL_MADE_IN = re.compile(
    r"(?:无线|Wi-?Fi|WLAN|射频)(?:\s*(?:模块|功能|单元|芯片|板卡))?[^，。；;,]{0,6}?"
    r"(?:(?:装在|做在|装进|做进|装到|做到|集成进|放入)\s*(?:了)?\s*(?:" + _WIFI_BODY_PART + r")" + _WIFI_BODY_TAIL + r""
    r"|(?:是|属于|作为)\s*(?:本机|整机|主机|网关)?\s*(?:的)?\s*(?:" + _WIFI_BODY_PART + r")" + _WIFI_BODY_TAIL + r"\s*的?\s*(?:标配|标准配置|标配项)"
    r"|走\s*(?:的)?\s*(?:集成|内置|一体化)\s*(?:路线|方案|方式|实现)?"
    r"|一体化|一体|随[^，。；;,]{0,4}?出厂|跟[^，。；;,]{0,4}?一体)", re.I)


# 无对象分句里的谓词样词（承接上一分句的对象）：
# 「无线不做外挂，用内置模块」第二句不重复「无线」，但说的是同一件事。
# 第 155 轮 §六 结构性兜底：出现对象词 + 任一谓词样词，而规则最终没判真
# ⇒ 一律披露。纯名词枚举（「监控、WiFi、广播」）没有谓词样词，仍是 (False, False)。
_WIFI_PRED_HINT = re.compile(
    r"内置|集成|焊接|焊在|焊有|自带|外置|外挂|外接|发射|提供|配有|另配|板载|实现|作(?:为)?"
    r"|由|经|一体|做在|做进|装在|装进|出厂", re.I)


_WIFI_BUILTIN_VERB = re.compile(r"内置|集成在|集成于|焊接|焊在|焊有|自带|配有|已内置")


def _wifi_wl_builtin(text: str) -> bool:
    """无线侧「内置/集成/焊接」能力陈述：逐分句过极性，第三方主体分句不绑。
    第 155 轮 E-155-1：对象可跨分句承接——「无线不做外挂，用内置模块」。"""
    obj_seen = False
    for c in _WIFI_CLAUSE.split(text or ""):
        if _WIFI_THIRD.search(c):
            obj_seen = False          # 第三方主体的分句不向后承接
            continue
        if re.search(r"无线|Wi-?Fi|WLAN|射频", c):
            obj_seen = True
            for m in _WIFI_WL_BUILTIN.finditer(c):
                if not _wifi_polarity_scoped(c, m.start()):
                    return True
            for m in _WIFI_WL_MADE_IN.finditer(c):
                if not _wifi_polarity_scoped(c, m.start()):
                    return True
            continue
        if obj_seen:
            for m in _WIFI_BUILTIN_VERB.finditer(c):
                if not _wifi_polarity_scoped(c, m.start()):
                    return True
    return False


def _wifi_rf_polarity(text: str) -> tuple[bool, bool]:
    """返回 (有正向射频陈述, 有明确射频否定)，逐分句过极性。"""
    pos = neg = False
    for c in _WIFI_CLAUSE.split(text or ""):
        for m in _WIFI_RF_POS.finditer(c):
            if _wifi_polarity(c, m.start()):
                neg = True
            else:
                pos = True
        if _WIFI_RF_NEG.search(c):
            neg = True
    return pos, neg


def _wifi_self_rf_explicit(text: str) -> bool:
    """显式能力陈述的**唯一**入口：命中且分句内无否定 → True。"""
    for c in _WIFI_CLAUSE.split(text or ""):
        for m in _WIFI_SELF_RF_EXPLICIT.finditer(c):
            if not _wifi_polarity_scoped(c, m.start()):
                return True
    return False


_WIFI_THIRD = re.compile(r"(?:AP|AC|甲方|业主|总包|第三方|施工|运营商|交换机|路由器|防火墙|服务器)", re.I)


def _wifi_band_need(t: str) -> bool:
    """频段句兜底：必须有需求谓词，且该分句不能是第三方主体（AP/AC/甲方…）在说。
    第 65 轮 B-65-1：`AP支持2.4G/5G双频，网关只做路由` 不许被判真。"""
    for c in _WIFI_CLAUSE.split(t or ""):
        if not _WIFI_BAND.search(c):
            continue
        if _WIFI_THIRD.search(c):
            continue
        if re.search(r"支持|具备|内置|配有|带|需要|需|要|提供", c):
            return True
    return False


def _wifi_obj_hit_any(t: str) -> bool:
    """整句任一有对象的分句。"""
    return any(_wifi_obj_hit(c) for c in _WIFI_CLAUSE.split(t or ""))


def _wifi_cover_need(t: str) -> bool:
    """整句是否在说「覆盖/无线能力」这件事。"""
    t = t or ""
    return bool(_WIFI_COVER.search(t)) or _wifi_obj_hit_any(t)


def _wifi_tech_ambig(t: str) -> bool:
    """制式歧义：裸 5G（非 5GHz/5G无线）= 蜂窝；「信号」左侧 ≤6 字内没有能力词 = 可能是运营商信号。
    第 63 轮 B-63-3：定宽后顾只挡紧邻形态，隔一个「网络/局域网」就失效。"""
    if _wifi_5g_state(t) == "unk":
        return True
    if _wifi_5g_state(t) in ("band", "cell"):
        # 已经知道是频段还是蜂窝，不再走「信号」那一支的兜底
        return False
    for m in re.finditer(r"信号", t or ""):
        if re.search(r"无线|Wi-?Fi|Wi-Fi|WLAN|局域网|网络|射频", t[max(0, m.start() - 6):m.start()], re.I):
            continue
        return True
    return False
# 只认「显式绑定」三种（无通配）：自带/内置/自 结构、「网关的无线覆盖」、「无线覆盖由本机提供」
_WIFI_COVER_DEV = re.compile(
    r"(?:本机|整机|本网关|网关)\s*(?:自带|内置|自)\s*(?:的)?\s*" + _WIFI_OBJ + r"覆盖"
    + r"|网关的" + _WIFI_OBJ + r"覆盖"
    + r"|" + _WIFI_OBJ + r"覆盖[^，。；;,]{0,4}?由\s*本机(?:提供|负责|承担)?", re.I)


_WIFI_SELF_BIND_ANY = re.compile(
    r"(?:本机|整机|本网关)[^，。；;,]{0,6}?(?:提供|负责|承担|覆盖|自带|内置)[^，。；;,]{0,6}?(?:无线|Wi-?Fi|覆盖|射频)")


def _wifi_polarity(clause: str, idx: int) -> bool:
    """分句内、位置 idx 左侧的极性：命中否定字 = True。翻转词之后重新起算。
    以谓词为锚向两侧扫，而不是在整句里找否定字——这样「不需要本机提供」
    「本机参与但不负责」「未来由本机提供」用同一条规则判，不用枚举情态词。"""
    pre = clause[:idx]
    ms = list(_WIFI_FLIP_ANY.finditer(pre))
    if ms:
        pre = pre[ms[-1].end():]
    # 「无线」自身的「无」不是否定：先剔掉对象词再找否定字，否则
    # 「无线覆盖由本机提供」会被自己的「无」判成否定（本轮实测 3 条）。
    pre = re.sub(r"无线|Wi-?Fi", "", pre, flags=re.I)
    return bool(_WIFI_NEG_CH.search(pre))


def _wifi_clause_flags(text: str):
    """逐分句抽「（责任方, 极性, 谓词, 对象）」，返回 (self_pos, self_neg, ap_owner, obj_neg)。

    第 60 轮 T12：谓词离开宾语没有语义——「本机提供电源」「整机内置风扇」都是谓词，
    都不等于「提供覆盖」。故绑定的单位是「责任方–谓词–对象」三元组，对象须同分句共现。
    含对象分句里的否定（不支持无线 / 不负责无线覆盖）义务压过不含对象分句的正向。
    """
    self_pos = self_neg = ap_owner = obj_neg = False
    # 括号内容不参与主句绑定：「无线覆盖由AP提供（由本机提供电源）」的括号里是补充说明
    _t = _WIFI_PAREN.sub(" ", text or "")
    _obj_global = _wifi_obj_hit_any(_t)
    for c in _WIFI_CLAUSE.split(_t):
        if not c:
            continue
        # 第 153 轮 E-153-1：射频类同义对象也参与「责任方–谓词–对象」绑定
        _has_obj = _wifi_obj_hit(c)
        # 宾语可跨分句继承：仅限「而是由本机… / 改由本机… / 由本机…」这类回指分句
        # （「无线覆盖不是由AP负责，而是由本机提供」）。其余分句（如「本机提供电源」）不继承。
        if not _has_obj and _obj_global and re.match(
                r"^\s*(?:而是|改由)?\s*(?:由\s*)?(?:本机|整机|本网关)", c):
            # 只给「回指本机」的分句继承宾语；「由甲方负责布线」不继承（第 62 轮 B-62-1）
            _has_obj = True
        _sends = [m.end() for m in _WIFI_SELF.finditer(c)]
        if _sends and not _has_obj:
            # 无对象分句：不做正向绑定，但「本机不负责维护」这类否定仍是否定（G1 要求 negated=True）
            for pm in _WIFI_PRED_RE.finditer(c):
                if pm.start() >= _sends[0] and _wifi_polarity(c, pm.start()):
                    self_neg = True
                    break
        if _sends and _has_obj:          # 宾语约束：本分句须同时出现对象
            _s_end = _sends[0]
            for pm in _WIFI_PRED_RE.finditer(c):
                if pm.start() < _s_end:
                    continue
                # 切片从责任方**之后**开始，否则「本机」自身会被当成「另一个责任方」而漏判
                if _WIFI_SELF.search(c[_s_end:pm.start()]):
                    continue
                if _wifi_polarity(c, pm.start()):
                    self_neg = True
                else:
                    self_pos = True
                break                            # 只认本机之后第一个谓词
            # 翻转词 + 本机、但后面没有谓词（不限于本机 / 不低于本机配置）→ 本机可做
            if not self_pos and not self_neg and re.search(r"不限于|不低于|不妨", c):
                self_pos = True
        # 第 153 轮 E-153-1：无「本机」主语的射频能力陈述（「射频模块集成在网关里」
        # 「要求自带双频射频」）——绑定靠 网关/整机 与 集成/内置 的同分句共现，
        # 且必须过否定极性，避免「射频模块不在网关里」被判真。
        if (_WIFI_RF_OBJ.search(c) or re.search(r"双频\s*射频|射频", c)) and not _WIFI_THIRD.search(c):
            for _rm in _WIFI_RF_SELF.finditer(c):
                if not _wifi_polarity_scoped(c, _rm.start()):
                    self_pos = True
                    break
        # 「本机是/即/作为 AP」：网关本身就是无线 AP，属射频能力（第 62 轮 B-62-3 风险 3）。
        # 这条自身就是能力陈述，不受「对象词共现」约束（"无线AP" 里的无线是设备定语）。
        if re.search(r"(?:本机|整机|本网关|网关)\s*(?:本身)?\s*(?:是|即|作为|充当)"
                     r"\s*(?:一台)?\s*(?:无线)?\s*(?:AP|接入点)", c, re.I):
            self_pos = True
        # 含对象分句的否定：对象（或其前谓词）左侧有否定字 → 该句否定义务成立
        if _has_obj:
            _os = _wifi_obj_start(c)
            if _os >= 0 and _wifi_polarity(c, _os):
                obj_neg = True
        for am in _WIFI_AP_PHRASE.finditer(c):
            if not _has_obj:
                # 归属短语自己也要绑到覆盖：'由甲方负责布线/供电/施工' 不是覆盖归属
                # （第 62 轮 T12 承认上一轮处方漏了这一半）
                continue
            if _wifi_polarity(c, am.start()):
                continue
            # 「覆盖由AP补盲 / 由AP配合」是辅助，不是归属他人（第 61 轮 holdout：
            # '本机自带无线，覆盖由AP补盲' 期望 True）
            if re.search(r"补盲|补点|辅助|补充|配合|协同|旁挂", c[am.end():]):
                continue
            ap_owner = True
    return self_pos, self_neg, ap_owner, obj_neg


# 第 68 轮（用户拍板 D-401 ⑦）：裸对象——整格只有「无线覆盖」「无线网络覆盖」这类写法，
# 没有主语也没有谓语。一个格子只写这四个字，就是本机要提供覆盖，判否属静默漏配（R-64-4）。
# 判据：整格 = 对象短语 + 至多两个能力后缀，锚 ^...$，不用任何黑名单——
# 第 60 轮才把「覆盖」一词拆成对象与谓词，任何「该格无谓词」的实现都会被对象自带的「覆盖」判掉。
# 「不含：监控、无线覆盖」这类**列头否定**：否定词带冒号/逗号，作用到后面整串清单。
# 只在列头出现且其后没有任何正向动词时生效（「不含：监控，另需无线覆盖」不算），
# 否则「不含：监控、无线覆盖」会被拆段后当成裸对象判真（B-68-1 的同族）。
_WIFI_NEG_WORD = r"(?:不含|不包括|不包含|不支持|不需要|无需|不涉及|不负责)"
_WIFI_POS_VERB = r"(?:需要|需|要|支持|提供|负责|承担|配有|自带|内置)"


def _wifi_neg_domain(text: str):
    """切出「列头否定」的作用域，返回 (剩余文本, 被否定的条目数, 是否还留着正向分句)。

    第 69 轮 B-69-1 的根因是作用域锚在字符串首，而真实路径传进来的是「行名 + 规格描述」拼串，
    用户写在功能/备注列的「不含：…」永远不在首位，规则一次都不触发（死代码）。
    现在不锚首：负词前允许最多 6 个字（`备注：` 这类栏头）和任意分隔符；负词后的分隔符可有可无。
    作用域到第一个句子级分隔符（，。；;）为止，域内 `、`/`：` 继续算被否定；
    域内出现正向动词的条目不算被否定，留在剩余文本里单独判。
    """
    t = text or ""
    m = re.search(r"(?:^|[，。；;,、\s])[^，。；;]{0,6}?" + _WIFI_NEG_WORD
                  + r"\s*[：:]?\s*([^，。；;]*)", t)
    if not m:
        return t, 0, False
    body = m.group(1)
    items = [x for x in re.split(r"[、：:\s]+", body) if x]
    neg_items = [x for x in items if not re.search(_WIFI_POS_VERB, x)]
    pos_items = [x for x in items if re.search(_WIFI_POS_VERB, x)]
    rest = (t[:m.start()] + " " + t[m.end():] + " " + "、".join(pos_items)).strip()
    return rest, len(neg_items), bool(pos_items)


_WIFI_BARE_OBJ = re.compile(
    # 至少一个、至多三个载体词：裸「WiFi」「无线」两字本身不是需求短语（语料「要监控、WiFi、广播」实测会翻正，见材料）
    r"^(?:无线|(?:Wi-?Fi)|WLAN)\s*(?:网络|局域网|覆盖|信号|接入|速率|功能|能力|带宽){1,3}$", re.I)


def _wifi_bare_obj(text: str) -> bool:
    # 空格也算分隔：端到端传进来的串是「型号名 + 规格描述」，不按空格切开的话整条永不等于裸对象。
    s = (text or "").strip()
    for _seg in re.split(r"[，。；;,、:：\s]+", s):
        if _seg and _WIFI_BARE_OBJ.match(_seg):
            return True
    return False


def gw_wifi_need(text: str):
    """判「这行需求要不要网关自带射频」，返回 (need, negated)。

    判定顺序（第 59 轮按 T12 口径固定）：
      1. TBD 作用域：待定/未定/另议… 且**不紧邻型号/价格类** → 不要 + 披露
      2. 共同承担 / 比较句 → 不要（共同承担另出披露）
      3. 极性（本机 + 谓词，分句内两侧扫）
      4. 归属（本机明确承担 > AP 承担/本机否定）；极性先于归属
      5. 兜底：正向动词族 / 显式绑定
    """
    t = text or ""
    if _WIFI_TBD.search(t) and not _WIFI_TBD_SPEC.search(t):
        return False, True
    if _WIFI_SHARED.search(t) and _WIFI_SELF.search(t):
        return False, True
    if _WIFI_COMPARE.search(t):
        return False, True
    _t_rest, _neg_n, _neg_pos = _wifi_neg_domain(t)
    _partial_neg = False
    if _neg_n:
        # 列头否定：域内条目全部判不要；域外还留着正向分句（「另需无线覆盖」）则按正向单独判
        if not _neg_pos and not re.search(r"无线|Wi-?Fi|WLAN", _t_rest):
            return False, True
        t = _t_rest
        _partial_neg = True
    # 第 66 轮 B-66-1：对象集（5G频段）与蜂窝集（5G频段专网/上行…）交集非空时，**蜂窝优先**。
    # 做法是先把这个 token 整段换成中性词，而不是整句早退——否则「支持5G专网，另需无线覆盖」
    # 会被一起否掉。早退那条（原 L615-617）已删除。
    if _wifi_5g_state(t) == "cell":
        t = _WIFI_5G_CELL.sub("蜂窝业务", t)
    if _wifi_5g_state(t) == "unk" and not _wifi_obj_hit_any(t):
        # 只写了「5G」，判不出是频段还是蜂窝：不判真，但必须让人看见
        return False, True
    if _wifi_tech_ambig(t) and _wifi_cover_need(t):
        # 信号：可能是运营商信号，判不了就不判真，出披露
        return False, True
    self_pos, self_neg, ap_owner, obj_neg = _wifi_clause_flags(t)
    if not self_pos and not self_neg and _wifi_wl_builtin(t):
        # 第 154 轮 E-154-1：「无线模块内置」「内置WLAN」等无线侧内置族
        self_pos = True
    if not self_pos and not self_neg and _wifi_self_rf_explicit(t):
        # 第 153 轮 E-153-1：倒装/弱谓词的显式能力陈述（「无线由本机发射」）
        self_pos = True
    if ap_owner and self_pos:
        # 归属方（AP/AC/甲方/总包…）优先于本机正向：同句两头都写时按他人承担 + 披露
        return False, True
    if self_pos and not obj_neg:
        return True, False
    if obj_neg or self_neg or ap_owner:
        return False, True
    if _WIFI_NEG.search(t):
        # 兜底前先过否定：否则「本机不带无线」会被 _WIFI_POS 的 `带\s*无线` 反向命中
        return False, True
    if _partial_neg and _WIFI_POS.search(t) and not ap_owner:
        # 否定清单之外另有正向需求（「不含：监控，另需无线覆盖」）：判真，但要出原因，不许静默
        return True, False
    if _wifi_bare_obj(t):
        # 第 68 轮 D-401 ⑦：裸对象 = 本机要提供覆盖（否定/归属已在上面拦过）
        return True, False
    # 兜底：「需 + 无线」不能命中「需要无线覆盖」的前缀，先把「无线覆盖」换成无「无线」的占位词
    t_no_cover = _WIFI_COVER.sub("覆盖需求", t)
    need = bool(_WIFI_POS.search(t_no_cover)) or _wifi_band_need(t)
    if _WIFI_COVER.search(t) and _WIFI_COVER_DEV.search(t):
        need = True
    # 第 153 轮 E-153-1 兜底（T12 口径：宁可不配、也要让人看见）：
    # 全文提到射频/无线/WLAN，但所有规则都没判出「要」——这是「我没看懂」，
    # 不是「客户不需要」。必须走披露，绝不许 (False, False) 静默放过。
    # 兜底只对「射频」开：裸「无线」「WiFi」在既有矩阵里是明确的「不是需求」，
    # 对它开披露会把这批既有口径整体翻面（第 153 轮实测 5 条静态用例翻红）。
    _rf_pos, _rf_neg = _wifi_rf_polarity(t)
    if _rf_pos:
        return True, False
    if not need and re.search(r"射频(?!识别|标签|ID)", t) and not _rf_neg:
        # 提到射频但规则都没判出「要」：这是「我没看懂」，走披露，不许静默判否
        return False, True
    # 「无线由底座提供」「本机无线作为管理通道」：对象词后接来源/角色词，
    # 三元组绑不上，但也不能当作「不需要」——走披露（第 153 轮 E-153-1 同类）。
    if not need and not _WIFI_NEG.search(t) and _WIFI_WEAK_RF.search(t):
        return False, True
    # 第 155 轮 §六：结构性止损——对象词 + 谓词样词却没判真，一律「去看一眼」。
    # 判据只认「有谓词」，纯名词枚举不触发，所以既有 (False, False) 口径不动。
    if not need and _WIFI_RF_ANY.search(t) and _WIFI_PRED_HINT.search(t):
        return False, True
    return need, False


# 披露原因码 → 给人看的一句话。第 67 轮 B-67-2：原来的文案是硬编码两分支，
# 会在「2.5G电口」这种句子里说出「同时出现本机与提供/负责」并替客户决定「覆盖由 AP 承担」——
# 两句都是凭空断言。现在由判定给出原因，文案按原因取，不再有兜底式的臆测。
_WIFI_WHY = {
    "tbd": "该行无线需求尚未确定（待定/未定/另议/待确认）",
    "shared": "无线覆盖由本机与他方共同承担，未划清主责",
    "tech": "该行只写了「5G」或「信号」，判不出是 5GHz 频段、5G 蜂窝还是运营商信号",
    "medium": "该行只写了「覆盖」，未写明是无线还是有线",
    "owner": "覆盖责任写在 AP/甲方等他人名下，未确认为本机",
    "unbound": "句中同时出现本机与提供/负责/承担，未识别为明确绑定",
    "bare": "该行只写了「无线覆盖」，未写清由谁提供，按「本机提供无线覆盖」这一口径处理",
    "partial_neg": "该行同时写了「不含…」清单和新的无线需求，已按新的需求处理",
}


def gw_wifi_ambiguous_reason(text: str) -> str:
    """返回披露原因码（空串 = 不需要披露）。

    顺序即优先级：待定 > 共同承担 > 技术歧义 > 介质未写 > 归属他人 > 未绑定。
    """
    t = text or ""
    _rest, _neg_n, _neg_pos = _wifi_neg_domain(t)
    if _neg_n and gw_wifi_need(t)[0]:
        # 否定清单之外的「另需无线覆盖」：判定为真要给原因，不许静默
        return "partial_neg"
    if _WIFI_TBD.search(t) and not _WIFI_TBD_SPEC.search(t):
        return "tbd"
    if _WIFI_SHARED.search(t) and _WIFI_SELF.search(t):
        return "shared"
    if _wifi_tech_ambig(t):
        # 第 64 轮 R-64-4 不变式：技术歧义命中且判不出 ⇒ 必须披露（不许静默）
        return "tech"
    # 「只写覆盖、不写介质」：网关语境默认指无线，判真要成立，但必须让人看见（R-65-4）
    if (re.search(r"(?:负责|提供|承担|做|管)\s*覆盖", t)
            and not re.search(r"无线|Wi-?Fi|WLAN|(?<![\d.])5\s*G", t, re.I)):
        return "medium"
    # 归属披露复用 _wifi_clause_flags 的结论，不再写第二份正则
    # （第 63 轮 B-63-4：裸搜会对「由甲方负责供电」凭空造出「覆盖由 AP 承担」）
    if _wifi_clause_flags(t)[2]:
        return "owner"
    if not _WIFI_COVER.search(t) and not _wifi_bare_obj(t):
        return ""
    if _WIFI_NEG.search(t) or _WIFI_COVER_DEV.search(t) or _WIFI_SELF_BIND_ANY.search(t):
        return ""
    if _wifi_bare_obj(t) and gw_wifi_need(t)[0]:
        # 裸对象：先让归属/否定前面的分支拦掉；且理由必须与判定同向——
        # 「不含：无线覆盖」判 False 时若还给 bare，文案会说「已按本机提供」，与事实相反（B-68-1）。
        # gw_wifi_need 不调用本函数，这里不构成递归。
        return "bare"
    if _WIFI_POS.search(_WIFI_COVER.sub("覆盖需求", t)):
        return ""
    if not _WIFI_SELF.search(t):
        return ""
    return "unbound" if re.search(r"(?:由|提供|负责|承担)", t) else ""


def gw_wifi_ambiguous(text: str) -> bool:
    """兼容布尔调用方：有原因即需披露。"""
    return bool(gw_wifi_ambiguous_reason(text))


def _gw_wifi_rate(s):
    """网关的无线速率（Mbps），只从无线语境里取，取不到返回 0。"""
    d = s.desc or ""
    m = (re.search(r"无线接入速率\s*(\d{3,5})\s*M", d, re.I)
         or re.search(r"(\d{3,5})\s*M[^，。；;,]{0,8}?(?:Wi-?Fi|无线)", d, re.I)
         or re.search(r"(?:Wi-?Fi|无线)[^，。；;,]{0,12}?(\d{3,5})\s*M", d, re.I))
    if not m:
        return 0
    v = int(m.group(1))
    return v if 100 <= v <= 20000 else 0


def spec_int(v):
    """规格值取整数：只认开头那段数字。

    「24（含8个光电复用口）」必须读成 24。老写法把「非数字字符全删」
    再转整数，会把括号里的「8」也拼进去得到 248，24 口的机器被算成 248 口
    （第 129 轮 C-129-1 实测：导出表把 24 口印成 248）。
    """
    m = re.match(r"\s*(\d+)", str(v if v is not None else ""))
    return int(m.group(1)) if m else 0


def _count_ports(desc, kind):
    """从描述里数某类端口个数：XS=万兆SFP+，SFP=千兆光。仅作筛选线索。"""
    d = desc or ""
    if kind == "XS":   # 万兆 SFP+
        m = re.search(r"(\d+)\s*(?:个|口)\s*(?:万兆|10G|XS)", d)
        if m:
            return int(m.group(1))
        m = re.search(r"(\d+)\s*个?\s*SFP\+", d)
        return int(m.group(1)) if m else 0
    if kind == "SFP":  # 千兆光口
        m = re.search(r"(\d+)\s*(?:个|口)\s*千兆光口", d)
        if m:
            return int(m.group(1))
        m = re.search(r"(\d+)个千兆(?:SFP|光口)", d)
        if m:
            return int(m.group(1))
        # 「固化4个SFP千兆光口」这种把 SFP 夹在中间的写法，上面两条都读不出来，
        # 案例9 序号9 的 MODEL-0195 V2 因此被当成 0 个光口筛掉。SFP+ 要排除。
        m = re.search(r"(\d+)\s*个?\s*SFP(?!\s*[+@+])(?!\+)\s*千兆", d)
        if m:
            return int(m.group(1))
        m = re.search(r"(\d+)\s*个?\s*SFP(?!\+)(?!@)", d)
        return int(m.group(1)) if m else 0
    if kind == "COMBO":
        m = re.search(r"(\d+)\s*个\s*(?:10/100/1000\w*)?\s*(?:自适应)?复用电口", d)
        return int(m.group(1)) if m else 0
    return 0


def real_name(ln):
    """清单名称列常只写「交换机」，真正的设备名在规格里（1、名称:核心交换机）。"""
    m = re.search(r"名称\s*[:：]\s*([^,，;；|\n]{2,28})", ln["feat"])
    return (m.group(1).strip() if m else ln["name"])


# OLT 机箱配套电源模块（每台按 1+1 冗余配 2 个）
# 与 CHASSIS 的 psu 必须一致（单一真相源）。原 MODEL-0180 这里写 PAF460-FS(432W/8,176)，
# CHASSIS 写 PAF300-FS(300W/6,953)——同一台机框两条路径配两种电源，属登记漂移。
# 按 power-gate.yaml 第 2 步「Σ额定升序取第一个满足者」：7003M 满配 341W，PAF300×2=600W 已满足，
# 不该上 460W（贵 1,223 元/只）。2026-12-07 统一为 PAF300-FS。
OLT_PSU = {
    "PM-0018": "PM-0055",
    "PM-0020": "PM-0056",
    "PM-0021": "PM-0057",
}

# D-246 企业级项目档次准入：SMB 系列（BRAND ES / 无线 EAP / 网关 EG / 小易 YS）
SMB_PREFIX = ("MODEL-0326", "PM-0004", "MODEL-0304", "MODEL-0623")


def spec_missing(feat):
    """清单是否只写「按设计图纸配置」而没给任何可核参数。

    弱电工程清单常见：去掉 (1)(2)(3) 序号后，既无端口数也无速率/功率/容量，
    选型只能退化到「最便宜满足」，必须标缺口让业务确认档次，不得静默出价。
    """
    core = re.sub(r"\(\d+\)", "", feat or "")
    # 有任意数量/规格数字（含「≥8」「60个AP」「300终端」）即视为给了可核参数；
    # 只有通篇无数字、纯「按设计图纸/按系统配置」才算缺。
    if re.search(r"[≥>]\s*\d+|\d+", core):
        return False
    return True


def is_enterprise(lines):
    """项目是否为企业级（D-246 触发判据，任一命中）。

    判据只看清单原文，不做推断：
      ① 要求网关/路由器带机量 ≥800 台
      ② 要求防火墙吞吐量 ≥4Gbps
      ③ 要求 802.1X / ERPS / OSPF / BGP / Telemetry / IP40 / 双电源 / 双主控 等企业特性
    """
    txt = " ".join(f"{l.get('name') or ''} {l.get('feat') or ''}" for l in lines)
    # 判据（用户 2026-12-06 拍板）：规模达标 AND 企业特性 ≥2 项同时出现，两条都要占。
    # 2026-12-06 补充：判据只认参数，**「企业级」三个字不作任何触发依据**（D-347）。
    scale = bool(
        re.search(r"带机[量数]?\s*[≥>不低于]*\s*(?:800|8\d{2}|[1-9]\d{3,})\s*台", txt)
        or re.search(r"吞吐[量率]?\s*[≥>不低于]*\s*(?:[4-9]|\d{2,})(?:\.\d+)?\s*G", txt, re.I)
    )
    if not scale:
        return False
    feats = set(x.lower() for x in re.findall(
        r"802\.1X|ERPS|OSPF|BGP|Telemetry|IP\s*40|双电源|双主控", txt, re.I))
    return len(feats) >= 2


def direct_model(feat):
    """清单规格里若写明了型号（如「PM-0014 5KM…」），直接按该型号配，不再重新选型。

    只认报价单里真实存在的型号，先精确匹配再前缀匹配；匹配不到返回 None。
    """
    txt = feat or ""
    hits = re.findall(r"MODEL-[A-Za-z0-9][A-Za-z0-9\-/\.\+]{2,40}", txt)
    norm = {k.replace(" ", "").lower(): k for k in RAW}
    for h in hits:
        key = h.replace(" ", "").lower()
        if key in norm:
            return norm[key]
    for h in hits:
        key = h.replace(" ", "").lower()
        for nk, orig in norm.items():
            if nk.startswith(key) or key.startswith(nk):
                if abs(len(nk) - len(key)) <= 4:
                    return orig
    return None


# 机箱组合登记：业务槽 / 主控 / 电源型号 / 电源个数（1+1 冗余）/ 板卡系列
# 官网「电源与功耗 / 电源输入」逐字写明「无配套电源，需自行购买」的机型（当前 4 台工业 MODEL-0244）。
# 必配性来自官网 E1 原文 → 缺电源判**阻断**（EXTERNAL_PSU_REQUIRED）；
# 具体型号指名来自报价单「适用于」清单，属 E1-s 线索 → 只影响选哪个型号，不影响「必须有」。
# 两层分开，是 composition-edges.csv 里同一行 E1s 边混着两种证据造成的口径缺口。
EXTERNAL_PSU_MODELS = {
    "PM-0043", "PM-0045",
    "PM-0044", "PM-0046",
}

CHASSIS = {
    "PM-0031": {"slots": 2, "cm": None, "psu": "PM-0049", "psu_n": 2, "fam": "MODEL-0115",
                   "note": "1U 双槽，线卡兼管理，容量 758G/7.58T"},
    "PM-0034": {"slots": 6, "cm": None, "psu": "PM-0051", "psu_n": 2, "fam": "MODEL-0121",
                   "note": "3U，6 业务槽 + 1 固化槽（8 万兆），容量 38.4T/168T"},
    "PM-0036": {"slots": 3, "cm": None, "psu": "PM-0052", "psu_n": 2, "fam": "MODEL-0128",
                   "note": "4U，3 业务槽，1 槽兼管理（必须装业务模块），容量 38.4T/168T"},
    "PM-0037": {"slots": 6, "cm": "MODEL-0138", "psu": "PM-0053", "psu_n": 2, "fam": "MODEL-0128",
                   "note": "9U，6 业务槽 + 2 管理槽，容量 76.8T/336T"},
    # MODEL-0232：报价单描述为空、无配套电源型号，无法配成整机，只能标「需询价」
    # 8003 描述列为空（原始 xlsx 即空）。配套电源用户 2026-12-06 两次确认：
    # 「一定有电源，还不止一个」「MODEL-0264 也是 8003 的电源」→ 至少 MODEL-0264(300W) 与
    # MODEL-0251(1000W) 两种可选，配置时取成本最低者，按双电源冗余（1+1）配。
    "PM-0038": {"slots": 3, "cm": None,
                   "psu": ["PM-0052", "PM-0047"], "psu_n": 2, "fam": "MODEL-0139",
                   "note": "报价单内无配套电源与容量描述，无法确认能否配成整机"},
    # 以下 5 台为「报价单描述里直接写明配套电源」的机型，电源型号可机检，不得靠人工猜：
    # 「电源型号：PM-0048」「电源模块需要另外购买(电源型号：PM-0050)」
    "PM-0032": {"slots": 1, "cm": None, "psu": "PM-0048",
                                 "psu_n": 2, "fam": None, "cap": 2560},
    "PM-0033": {"slots": 1, "cm": None, "psu": "PM-0050",
                               "psu_n": 2, "fam": None, "cap": 2560},
    # NBF 三个是「光网融合交换机（OLT）」机框：容量/槽位/电源均在描述中逐年写明
    # NBF 是光网融合 OLT 机框，业务板与主控是 MF 系列（不是 M 系列）——
    # 见 contracts/composition-graph.yaml 边表与 .local/composition-edges.csv:40-53。
    # 原写 fam=MODEL-0115 会拿 MODEL-0115 板卡配 OLT，属配错件（2026-12-07 核查发现）。
    "PM-0018": {"slots": 2, "cm": None, "psu": "PM-0055",
                    "psu_n": 2, "fam": "MODEL-0148", "cap": 758, "olt": True},
    "PM-0020": {"slots": 3, "cm": None, "psu": "PM-0056",
                    "psu_n": 2, "fam": "MODEL-0154", "cap": 51200, "olt": True},
    # 主控 MODEL-0162（不是 MODEL-0138）：边表 composition-edges.csv:53 登记 engine_for，
    # 且 MODEL-0162 在报价单内可售。改前会把 OLT 机框配成 M 系列主控，适配与价格都错。
    "PM-0021": {"slots": 6, "cm": "MODEL-0162", "psu": "PM-0057",
                    "psu_n": 4, "fam": "MODEL-0154", "cap": 102400, "olt": True},
}
# 报价单内的机箱成套包（**仅销售口径，不参与配单**，D-295）：机箱 -> [(套包名, 含线卡数, 线卡型号)]
KITS = {
    "PM-0036": [("PM-0036套包3", 1, "MODEL-0131"),
                   ("PM-0036套包4", 2, None),
                   ("PM-0036套包5", 1, "MODEL-0131"),
                   ("PM-0036套包6", 2, "MODEL-0131")],
    "PM-0037": [("PM-0037套包4", 1, "MODEL-0131"),
                   ("PM-0037套包5", 2, "MODEL-0133"),
                   ("PM-0037套包6", 2, "MODEL-0133")],
}
# 各系列业务板：(型号, 千兆光, 千兆电, 万兆)
MODEL_0115_BOARDS = [   # 端口数取自厂家官网参数（spikes/pick/specs.json），禁止按型号名推测
    ("MODEL-0117", 8, 16, 0, 2),
    ("MODEL-0118", 16, 8, 0, 2),
    ("MODEL-0119", 0, 24, 0, 2),
    ("MODEL-0120", 24, 0, 0, 2),
]
MODEL_0121_BOARDS = [   # 端口数取自厂家官网参数（spikes/pick/specs.json），禁止按型号名推测
    ("MODEL-0123", 4, 0, 0, 0),
    ("MODEL-0124", 0, 0, 0, 4),
    ("MODEL-0125", 0, 8, 0, 0),
    ("MODEL-0126", 0, 0, 8, 0),
    ("MODEL-0127", 8, 0, 0, 0),
]
MODEL_0139_BOARDS = [   # 端口数取自厂家官网参数（spikes/pick/specs.json），禁止按型号名推测
    ("MODEL-0141", 24, 24, 0, 4),
    ("MODEL-0142", 0, 24, 0, 4),
    ("MODEL-0143", 24, 0, 0, 4),
    ("MODEL-0144", 0, 48, 0, 4),
    ("MODEL-0145", 48, 0, 0, 4),
    ("MODEL-0146", 0, 0, 0, 50),
    ("MODEL-0147", 0, 0, 8, 24),
]
MODEL_0149_BOARDS = [  # OLT 机框 PM-0018 专用业务板，端口数取自 specs.json
    ("MODEL-0153", 0, 24, 0, 2),
    ("MODEL-0152", 8, 16, 0, 2),
    ("MODEL-0151", 16, 8, 0, 2),
]
MODEL_0155_BOARDS = [  # OLT 机框 PM-0020 / PM-0021 专用业务板
    ("MODEL-0160", 0, 48, 0, 2),
    ("MODEL-0161", 48, 0, 0, 2),
    ("MODEL-0159", 24, 24, 0, 2),
    ("MODEL-0158", 0, 0, 0, 16),
    ("MODEL-0157", 16, 8, 0, 2),
]
MODEL_0128_BOARDS = [   # 端口数取自厂家官网参数（spikes/pick/specs.json），禁止按型号名推测
    ("MODEL-0130", 0, 0, 0, 16),
    ("MODEL-0131", 24, 24, 0, 2),
    ("MODEL-0132", 0, 24, 0, 2),
    ("MODEL-0133", 24, 0, 0, 2),
    ("MODEL-0134", 0, 48, 0, 2),
    ("MODEL-0135", 48, 0, 0, 2),
    ("MODEL-0136", 0, 0, 0, 8),
]


def cfg_note(model):
    return CHASSIS.get(model, {}).get("note", "")


def parse_board_reqs(feat):
    """从清单解析「配置 N 块 XX 板卡」，返回 [(块数, 描述)]。

    案例1 核心交换机就是这么写的：
      「配置3块48万兆以太网光口板卡，1块24端口千兆以太网电接口+4端口万兆以太网光接口板卡，
        1块8端口40G以太网光口+4端口100G以太网光口板卡」
    这类清单已经把板卡配到块数，必须照单配，不能按「端口总数最低价」自由凑。
    """
    out = []
    feat = feat or ""
    # 写法一：「配置 3 块 48 万兆以太网光口板卡」——块数写在前面
    for m in re.finditer(r"(\d+)\s*块\s*([^，,；;。]{4,80}?板\s*卡)", feat):
        n, d = int(m.group(1)), m.group(2)
        if 0 < n <= 16:
            out.append((n, d))
    # 写法二：「≥24 端口万兆光 板卡和 ≥24 千兆以太网光接口板 *1」——案例7 核心这种，
    # 只给每块板的规格、不给块数，按 1 块；带 *N 的按 N 块
    pat2 = (r"[≥>]?\s*(\d+)\s*(?:端口)?\s*"
            r"([^，,；;。]{0,16}?(?:万兆光|千兆以太网光|千兆以太网电|十兆/百兆/千兆以太网电|千兆光|千兆电))"
            r"[^，,；;。]{0,8}?(?:板卡|接口板)\s*(?:[*×x]\s*(\d+))?")
    for m in re.finditer(pat2, feat):
        n = int(m.group(3)) if m.group(3) else 1
        d = m.group(1) + m.group(2)
        if 0 < n <= 16 and not any(d[:6] == x[1][:6] for x in out):
            out.append((n, d))
    return out


def _board_caps(model):
    """取登记表里某块板的 (千兆光, 千兆电, 2.5G电, 万兆) 四元组。"""
    for tab in (MODEL_0115_BOARDS, MODEL_0121_BOARDS, MODEL_0128_BOARDS, MODEL_0139_BOARDS):
        for b in tab:
            if b[0] == model:
                return b[1], b[2], b[3], b[4]
    return 0, 0, 0, 0


def pick_board_by_req(desc, fam_boards, nblk=1):
    """按一段板卡描述选库内最接近的一块，返回 (型号, 缺口说明)。

    判定顺序：40G/100G 专板 → 万兆光口数 → 千兆电口数 → 千兆光口数。
    库内完全没有同类（如 8×40G+4×100G）就返回 (None, 缺口)，不硬凑。
    """
    if re.search(r"\b(?:40G|100G)\b|40G|100G", desc):
        return None, f"库内无「{desc[:26]}」同类板卡（40G/100G 板未在报价单内），需向厂家单独询价"
    # 「48十兆/百兆/千兆以太网电接口板」这类写法，数字与「千兆电」之间夹着速率档，
    # 不归一化会三个口数全解析成 0，score 退化成「选能力最小的板」——直接配错。
    desc = re.sub(r"十兆/百兆/千兆|10/100/1000|10/100", "千兆", desc)
    desc = re.sub(r"百兆/千兆|十兆/千兆", "千兆", desc)
    xs = 0
    m = re.search(r"(\d+)\s*(?:端口)?\s*万兆", desc)
    if m:
        xs = int(m.group(1))
    ge = 0
    m = re.search(r"(\d+)\s*(?:端口)?\s*千兆[^+，,；;]{0,10}?电", desc)
    if m:
        ge = int(m.group(1))
    sfp = 0
    m = re.search(r"(\d+)\s*(?:端口)?\s*千兆[^+，,；;]{0,10}?光", desc)
    if m:
        sfp = int(m.group(1))

    def score(b):
        _, b_sfp, b_ge, _, b_xs = b
        miss = (max(0, xs - b_xs) * 3 + max(0, ge - b_ge) * 2 + max(0, sfp - b_sfp))
        over = (max(0, b_xs - xs) + max(0, b_ge - ge) + max(0, b_sfp - sfp)) * 0.1
        return miss + over, (RAW.get(b[0], {}).get("cost") or 9e9)

    best = min(fam_boards, key=score)
    _, b_sfp, b_ge, _, b_xs = best
    # 缺口要按「块 × 每块能力」算总量：清单要 48 个万兆口，配 3 块 16 口板正好够，
    # 按单块比会误报「实配 16 个，缺 32 个」。
    tot_xs, tot_ge, tot_sfp = b_xs * nblk, b_ge * nblk, b_sfp * nblk
    # 清单写的「配置 3 块 48 万兆以太网光口板卡」是「每块 48 口 × 3 块 = 144 口」，
    # 不是「总共 48 口」。旧写法只拿单块口数比，把 3 块 16 口板（48 口）判成刚好够，
    # 案例1 两台核心因此被标"满足"——实际各缺 96 / 64 个万兆口。需求必须乘块数。
    req_xs, req_ge, req_sfp = xs * nblk, ge * nblk, sfp * nblk
    gap = []
    if tot_xs < req_xs:
        gap.append(f"万兆光口实配 {tot_xs} 个（每块{b_xs}×{nblk}块），清单要求 {req_xs} 个（每块{xs}×{nblk}块）")
    if req_ge and tot_ge < req_ge:
        gap.append(f"千兆电口实配 {tot_ge} 个（每块{b_ge}×{nblk}块），清单要求 {req_ge} 个（每块{ge}×{nblk}块）")
    if req_sfp and tot_sfp < req_sfp:
        gap.append(f"千兆光口实配 {tot_sfp} 个（每块{b_sfp}×{nblk}块），清单要求 {req_sfp} 个（每块{sfp}×{nblk}块）")
    return best[0], ("[负偏离] " + "；".join(gap) if gap else "")


def _missing_parts(parts) -> list:
    """子件不在报价单 / 价格为 0 → 必须出缺口（第 122 轮 T12 C-122-2，D-024 同向）。

    PM-0053 这类电源在配置表里登记了、但当前报价单没有它的价格行，过去会静默按 0 元出价，
    客户看不出要另买。规则：取不到价就报，不许白送。
    """
    out = []
    for m, n in parts or []:
        d = RAW.get(m)
        if d is None:
            out.append(f"[待确认] 子件 {m} ×{n} 不在当前报价单（库外物料），需另行采购报价，本行暂按 0 元计")
        elif not (d.get("price") or d.get("cost")):
            out.append(f"[待确认] 子件 {m} ×{n} 报价单内无有效价格，需另行确认，本行暂按 0 元计")
    return out


def _with_power_gate(box, parts, gapstr):
    """机框成整机后按 contracts/power-gate.yaml 判电源负载（Σ额定 ≥ L）。

    FAIL（POWER_UNKNOWN / PSU_OVERFLOW）→ 该行不出价，按「不放行」处理；
    FLAG（电源额定为派生值）→ 出价但写进缺口，不阻断（R-11 边界段）；
    PASS → 不写缺口，避免方案里塞噪声。
    """
    _miss = _missing_parts(parts)
    if _miss:
        gapstr = "；".join(_miss + ([gapstr] if gapstr else []))
    verdict, code, msg = E.power_gate(box, parts)
    if verdict == "FAIL":
        return None, ((gapstr + "；") if gapstr else "") + f"[电源] {msg}；本行不放行"
    if verdict == "FLAG":
        # FLAG（PSU_RATING_DERIVED 等派生值）：只标记不阻断（R-11），与 FAIL 必须用不同词，
        # 否则同一串既说「不阻断」又被判阻断（第 120 轮 T12 C-120-1）。
        return parts, ((gapstr + "；") if gapstr else "") + f"[电源提示] {msg}"
    return parts, gapstr


def build_chassis(box_model, need_sfp, need_ge, need_xs, board_reqs=None):
    """按清单需求把机箱配成可交付整机：业务板 + 主控 + 电源，返回 (明细, 缺口说明)。

    board_reqs 非空时（清单直接写了「配置 N 块 XX 板卡」）按清单块数照配：
    每段描述配库内最接近的一块板，块数不变，能力差距如实标负偏离。
    这与专家人工配单的写法一致（案例1：清单 3 块万兆板 → MODEL-0130×3）。

    否则退回端口需求穷举：机箱绝不能只报空壳（R-07）；板卡组合取总价最低——
    「电光合一板」看着省槽，实际常比两块单板贵，必须比总价而不是拍脑袋。
    """
    # 配置表按占位名登记（PM-0037），而选型拿到的是报价单真名（MODEL-0540）——
    # 两个键都要能命中，否则机箱整行解析成「未登记」（第 122 轮 C-122-1 的连带坑）。
    cfg = CHASSIS.get(box_model) or CHASSIS.get(PSEUDO_OF.get(str(box_model), ""))
    if not cfg:
        return None, f"[SLOT_MODEL_UNKNOWN] 机箱 {box_model} 未登记配套板卡/电源，无法配成整机"
    # 配置表用占位名登记子件（源码不写品牌），撞库/计价必须换真名——
    # 否则 RAW 里查不到，电源静默按 0 元出价（第 122 轮 T12 C-122-2）。
    cfg = dict(cfg)
    _psu = cfg.get("psu")
    if isinstance(_psu, str):
        cfg["psu"] = real_of(_psu)
    elif isinstance(_psu, list):
        cfg["psu"] = [real_of(x) for x in _psu]
    if not cfg.get("psu"):
        return None, f"报价单内无 {box_model} 配套电源型号，无法配成整机"
    # 同一机箱可能有多种电源可选（如 MODEL-0232 的 MODEL-0264 与 MODEL-0251），取成本最低的一种
    if isinstance(cfg["psu"], list):
        opts_p = [x for x in cfg["psu"] if x in RAW]
        if not opts_p:
            return None, f"报价单内无 {box_model} 配套电源型号，无法配成整机"
        cfg["psu"] = min(opts_p, key=lambda m: (RAW.get(m, {}).get("cost") or 9e9))
    slots = cfg["slots"]
    if not cfg.get("fam"):
        # 端口固化机型（如 MODEL-0223 系列）：无需业务板，只补电源。
        return _with_power_gate(box_model, [(cfg["psu"], cfg["psu_n"])], "")
    boards = {"MODEL-0115": MODEL_0115_BOARDS, "MODEL-0121": MODEL_0121_BOARDS,
              "MODEL-0128": MODEL_0128_BOARDS, "MODEL-0139": MODEL_0139_BOARDS,
              "MODEL-0148": MODEL_0149_BOARDS, "MODEL-0154": MODEL_0155_BOARDS}[cfg["fam"]]
    # 端口数取不到的板卡不能当 0 口用（按 0 计会把缺口算成「刚好够」，也可能把够用算成不够）：
    # 直接剔出候选并登记，出口报 PORT_UNKNOWN（D-394）。当前 33 块在用板卡均可取值，0 例。
    _unknown = [b[0] for b in boards if not any(b[1:5])]
    if _unknown:
        E._PORT_UNKNOWN_BOARDS.update(_unknown)
        boards = [b for b in boards if any(b[1:5])]

    # ===== 清单已把板卡配到块数：照单配（与专家人工配单写法一致）=====
    if board_reqs:
        parts, gap = [], []
        total_b = 0
        # 按库内最宽带卡把清单口数折算成「物理板数」：清单写「3 块 48 万兆板」，
        # 库内最宽只有 16 口板，实际要 9 块。单台槽位装不下时，引擎必须自己算出
        # 需要几台机箱，而不是只报「缺 96 个口」把判断丢给人工。
        _mx_xs = max((b[4] for b in boards), default=0) or 1
        _mx_ge = max((b[2] for b in boards), default=0) or 1
        _mx_sfp = max((b[1] for b in boards), default=0) or 1

        def _seg_ports(desc):
            d = re.sub(r"十兆/百兆/千兆|10/100/1000|10/100", "千兆", desc or "")
            mx = re.search(r"(\d+)\s*(?:端口)?\s*万兆", d)
            mg = re.search(r"(\d+)\s*(?:端口)?\s*千兆[^+，,；;]{0,10}?电", d)
            ms = re.search(r"(\d+)\s*(?:端口)?\s*千兆[^+，,；;]{0,10}?光", d)
            return (int(mx.group(1)) if mx else 0,
                    int(mg.group(1)) if mg else 0,
                    int(ms.group(1)) if ms else 0)

        phys_b = 0
        _xs_b = 0          # 实配的万兆板块数（用于把缺口写成「多少口」，不只写块数）
        for n, desc in board_reqs:
            _x, _g, _s2 = _seg_ports(desc)
            _per = 0
            if _x:
                _per += -(-_x // _mx_xs)
            if _g:
                _per += -(-_g // _mx_ge)
            if _s2:
                _per += -(-_s2 // _mx_sfp)
            phys_b += max(_per, 1) * n
            mdl, g = pick_board_by_req(desc, boards, n)
            if mdl is None:
                gap.append(g)
                continue
            parts.append((mdl, n))
            total_b += n
            if _x:
                _xs_b += n
            if g:
                gap.append(g)
        if not parts:
            return None, "；".join(gap) or "清单指定的板卡库内均无对应型号"
        if total_b > slots:
            gap.insert(0, f"[负偏离] 清单指定 {total_b} 块业务板，该机箱仅 {slots} 个业务板槽位")
        elif phys_b > slots:
            # 清单块数没超槽位，但按库内最宽带卡折算后装不下：单台不够，得几台
            _boxes = -(-phys_b // slots)
            # 文案必须写「实际配了几块」而不是只说「需要几台」：案例1 清单写「3 块 48 口万兆板」
            # （144 个万兆口），库内最宽只有 16 口板，实配 3 块共 48 口，缺 96 口。
            # 早先只写「需 2 台机箱；本行按 1 台报价」，客户看不出端口根本不够。
            gap.insert(0, f"[负偏离] 清单该组板卡按库内最宽带卡折算需 {phys_b} 块"
                          f"（万兆板最宽 {_mx_xs} 口、电口板最宽 {_mx_ge} 口），"
                          f"本行按清单块数实配 {total_b} 块"
                          + (f"（其中万兆板 {_xs_b} 块 = {_xs_b * _mx_xs} 口）" if _xs_b else "")
                          + "，端口数不足；"
                          f"若要按折算全满足需 {phys_b} 块、{_boxes} 台机箱（单台仅 {slots} 槽），需另行确认加配")
        if cfg["cm"]:
            parts.append((cfg["cm"], 2))
        parts.append((cfg["psu"], cfg["psu_n"]))
        return _with_power_gate(box_model, parts, "；".join(gap))

    best = {"cost": None, "combo": None}

    def dfs(i, used, sfp, ge, xs, combo):
        if used > slots:
            return
        if sfp <= 0 and ge <= 0 and xs <= 0:
            c = sum((RAW.get(m, {}).get("price") or 0) * n for m, n in combo.items())
            if best["cost"] is None or c < best["cost"]:
                best["cost"], best["combo"] = c, dict(combo)
            return
        if i >= len(boards):
            return
        model, b_sfp, b_ge, b_ge25, b_xs = boards[i]
        for n in range(min(slots - used, 8), -1, -1):
            if n:
                combo[model] = n
            dfs(i + 1, used + n, sfp - b_sfp * n, ge - b_ge * n, xs - b_xs * n, combo)
            combo.pop(model, None)

    dfs(0, 0, need_sfp, need_ge, need_xs, {})
    _zero_port = False
    if not best["combo"] and need_sfp <= 0 and need_ge <= 0 and need_xs <= 0:
        # 清单只给了「容量 + 槽位数 + 双主控 + 双电源」，没给端口数（案例7 核心交换机就是这种）。
        # DFS 的终止条件是「端口需求全部满足」，需求全 0 时第一步就返回、组合为空，
        # 于是整行被判成「库内无机型能满足」不出价——其实机箱本身完全对得上。
        # 按 D-253 处理：配 1 块成本最低业务板凑成可交付整机（不用空壳），并标缺口待确认。
        _m0 = min(boards, key=lambda b: RAW.get(b[0], {}).get("cost") or 9e9)
        best["combo"] = {_m0[0]: 1}
        _zero_port = True
    if not best["combo"]:
        return None, "库内板卡无法满足该端口组合"

    parts = list(best["combo"].items())
    covered = {k: sum(b[i] * n for b in boards if b[0] in best["combo"]
                      for n in [best["combo"][b[0]]])
               for i, k in ((1, "sfp"), (2, "ge"), (3, "ge25"), (4, "xs"))}
    covered["ge"] += covered.pop("ge25", 0)   # 2.5G 电口向下兼容千兆电口
    gap = []
    if _zero_port:
        gap.append("[待确认] 清单未给端口数量，暂配 1 块最低价业务板凑成整机，"
                   "实际业务板类型与数量须按现场接线确认")
    for k, label in (("sfp", "千兆光口"), ("ge", "千兆电口"), ("xs", "万兆光口")):
        need = {"sfp": need_sfp, "ge": need_ge, "xs": need_xs}[k]
        if covered[k] < need:
            gap.append(f"[负偏离] {label}：实配 {covered[k]} 个，缺 {need - covered[k]} 个")
    if cfg["cm"]:
        parts.append((cfg["cm"], 2))               # 双主控
    parts.append((cfg["psu"], cfg["psu_n"]))       # 1+1 电源
    return _with_power_gate(box_model, parts, "；".join(gap))


def parse_kits():
    """从报价单描述自动解析机箱套包构成：[{kit, box, ships, price, cost, sfp, ge, xs}]。

    套包描述有三种写法：「组合包含：1台X主机箱，2个Y电源，1个Z线卡」
    「1*X机箱+2*Y引擎卡+2*Z电源+1*W线卡」「组合包含1*A线卡+1*B线卡」。
    统一做法：在描述里找出本次出现的已知型号，取它前面最近的数字作为数量。
    """
    out = []
    names = sorted(list(RAW.keys()), key=len, reverse=True)   # 长型号优先，避免前缀误配
    for m, r in RAW.items():
        if "套包" not in m:
            continue
        d = r["desc"] or ""
        ships = {}
        # 每个型号独立在全文里找：不能共用游标，否则先匹配到文本靠后的板卡后，
        # 靠前的机箱/电源就再也搜不到（首版即因此全部解析失败，返回 0 个套包）。
        for nm in names:
            if nm == m or nm in ships:
                continue
            i = d.find(nm)
            if i < 0:
                continue
            pre = d[max(0, i - 12):i]
            q = re.search(r"(\d+)\s*[台个\*×x]?\s*$", pre)
            ships[nm] = int(q.group(1)) if q else 1
        if not ships:
            continue
        # 机箱必须能认出来（其中一个是 CHASSIS 里的机型）
        box = next((k for k in ships if k in CHASSIS), None)
        if not box:
            continue
        sfp = ge = xs = 0
        for nm, n in ships.items():
            fam = CHASSIS[box]["fam"]
            tbl = {"MODEL-0115": MODEL_0115_BOARDS, "MODEL-0121": MODEL_0121_BOARDS,
                   "MODEL-0128": MODEL_0128_BOARDS, "MODEL-0139": MODEL_0139_BOARDS}[fam]
            b = [x for x in tbl if x[0] == nm]
            if b:
                sfp += b[0][1] * n
                ge += (b[0][2] + b[0][3]) * n   # 千兆电口 + 2.5G 电口（向下兼容）
                xs += b[0][4] * n
        out.append({"kit": m, "box": box, "ships": ships,
                    "price": r["price"] or 0, "cost": r["cost"] or 0,
                    "sfp": sfp, "ge": ge, "xs": xs})
    return out


ALL_KITS = None


def kits_for(box_model):
    """返回该机箱可用的成套包：[{model, price, cost, ships:[(型号,数量)], sfp, ge, xs}]。

    **不参与配单**（D-295）：套包是销售打包口径，配单一律按分件配。
    本函数仅保留给人工比价 / 销售参考，compute() 不得调用。
    """
    global ALL_KITS
    if ALL_KITS is None:
        ALL_KITS = parse_kits()
    auto = [dict(x) for x in ALL_KITS if x["box"] == box_model]
    if auto:
        return [{"model": x["kit"], "price": x["price"], "cost": x["cost"],
                 "ships": {k: v for k, v in x["ships"].items()},
                 "sfp": x["sfp"], "ge": x["ge"], "xs": x["xs"]} for x in auto]
    out = []
    for kit, n_line, line_model in KITS.get(box_model, []):
        if kit not in RAW:
            continue
        ships = {}
        cfg = CHASSIS[box_model]
        ships[box_model] = 1
        if cfg["cm"]:
            ships[cfg["cm"]] = 2
        ships[cfg["psu"]] = cfg["psu_n"]
        sfp = ge = xs = 0
        if n_line:
            lm = line_model or "MODEL-0131"
            ships[lm] = n_line
            b = [x for x in MODEL_0128_BOARDS if x[0] == lm]
            if b:
                sfp, ge, xs = b[0][1] * n_line, b[0][2] * n_line, b[0][3] * n_line
        out.append({"model": kit, "price": RAW[kit]["price"] or 0,
                    "cost": RAW[kit]["cost"] or 0, "ships": ships,
                    "sfp": sfp, "ge": ge, "xs": xs})
    return out


def gpon_of(desc):
    """OLT 单机可接入的光终端数（描述写「整机最大接入 N 台光交换机/光AP」）。"""
    m = re.search(r"整机最大接入\s*(\d+)\s*台", desc or "")
    return float(m.group(1)) if m else 0.0


def _board_fam(mdl):
    """板卡型号 -> 系列。MF 前缀必须先判，否则 MODEL_0156xx 会被当成 MODEL-0128（D-386 同源坑）。"""
    m = str(mdl or "")
    if m.startswith("MODEL-0150"):
        return "MODEL-0148"
    if m.startswith("MODEL-0156"):
        return "MODEL-0154"
    for p in ("MODEL-0116", "MODEL-0122", "MODEL-0129", "MODEL-0140"):
        if m.startswith(p):
            return p[:-1]
    return None


def _qty(v):
    try:
        return int(float(str(v)))
    except (TypeError, ValueError):
        return 0



def drop_underspec(rows, gaps):
    """D-390（用户 2026-12-07 拍板「判死」）：端口/供电实配不够的行不进方案。

    判据只认「全库都凑不够」的两种写法：`实配最多`（电口/光口全库最高也不够）与
    `库内最大仅`（PoE 功率库内最高也不够）。
    **不判死**「差 N 个但存在更贴近机型」的降档——那是用户此前确认过的正确行为
    （案例9 序号3：28 电配 24 电，缺口 4 在 25% 内），一刀切会推翻已确认口径。

    返回被剔除的行数；剔除后合计由调用方重算，缺口升级为 [阻断] 以便顶到方案首页。
    """
    dead_kw = ("实配最多", "库内最大仅")
    dead = [r for r in rows if any(k in str(r[7] if len(r) > 7 else "") for k in dead_kw)]
    for r in dead:
        rows.remove(r)
        why = str(r[7] if len(r) > 7 else "")
        gaps.append((r[0], 0, f"[阻断][HARD_CONSTRAINT_MISS] {r[2]} 因端口/供电实配不足已从方案中剔除"
                                f"（原判定：{why[:60]}），本类设备须另配满足档位"))
    return len(dead)

def _psu_list(bx):
    """某机框允许的电源型号（统一成 list）。"""
    ok = CHASSIS.get(bx, {}).get("psu")
    return ok if isinstance(ok, list) else [ok]


# 缺口严重度词表（N-118-3 / contracts/gap-severity.yaml）：三个前缀，两类消费者共用同一判据，
# 不许再写 `"阻断" in text` 这种子串匹配——同一行会在两条路径上得到相反待遇。
# 全部已知前缀（N-119-1：与 contracts/gap-severity.yaml 的 levels 必须逐字相等，门禁有断言）
GAP_PREFIX_BLOCKING = ("[阻断]", "[待核]", "[准入]", "[配套]", "[电源]", "[待确认]", "[缺口]")
GAP_PREFIX_ADVISORY = ("[负偏离]", "[概算]", "[告警]", "[说明]", "[子件]", "[电源提示]")
# 第 120 轮 T12 C-120-1：[子件] 是 E1-s 软边专用标记（本函数上方注释即写「只提示不阻断」），
# R-11 明写 E1-s 只 flag、无淘汰权 → 归 ADVISORY。[电源] 一词拆两半：FAIL 用 [电源]，
# FLAG（派生值 PSU_RATING_DERIVED）改用 [电源提示]，否则同一串同时宣称「不阻断」和「阻断」。

# 标签统一识别（门禁 _check_gate_severity 用同一套规则，不许两边再各写一份正则）：
# 取全部 [...]，丢掉正则字符类等噪声，只留「全汉字」或「全大写字母/下划线/空格」两种形态，
# 这样 5 个汉字以上（[待人工确认]）与 ASCII（[POWER]）都逃不掉。
_TAG_RE = re.compile(r"\[([^\[\]]{1,16})\]")
_TAG_CJK = re.compile(r"^[\u4e00-\u9fff]+$")
_TAG_ASCII = re.compile(r"^[A-Z][A-Z0-9_ ]*$")


def _load_error_code_tags() -> frozenset:
    """[CODE] 形态的伴随标签：契约里登记过的错误码不算缺口严重度（如 [SLOT_MODEL_UNKNOWN]）。"""
    fp = Path(__file__).resolve().parents[2] / "contracts" / "error-codes.yaml"
    try:
        txt = fp.read_text(encoding="utf-8")
    except OSError:
        return frozenset()
    return frozenset("[" + c + "]" for c in re.findall(r"^\s*- code: (\S+)\s*$", txt, re.M))


ERROR_CODE_TAGS = _load_error_code_tags()


def _load_real_of() -> dict:
    """占位名 → 真名（.local/pseudo-model-map.csv）。生产代码只写占位符（R-03），
    但选型必须拿真名去撞库——第 122 轮 T12 C-122-1 的根因就是把占位符当 feat 文本。"""
    fp = Path(__file__).resolve().parents[2] / ".local" / "pseudo-model-map.csv"
    try:
        rows = fp.read_text(encoding="utf-8").splitlines()[1:]
    except OSError:
        return {}
    out = {}
    for ln in rows:
        f = ln.split(",")
        if len(f) >= 2 and f[0].strip() and f[1].strip():
            out[f[1].strip()] = f[0].strip()
    return out


REAL_OF = _load_real_of()


PSEUDO_OF = {v: k for k, v in REAL_OF.items()}


def real_of(model) -> str:
    """占位名换成报价单里的真型号；真名原样返回。"""
    m = str(model or "")
    return REAL_OF.get(m, m)


def gap_tags(text) -> list:
    """从一段缺口文本里取出全部标签 token（含 error-codes 里的伴随标签，由调用方决定怎么处理）。"""
    out = []
    for raw in _TAG_RE.findall(str(text)):
        for tok in (raw, raw.replace(" ", "").replace("\u3000", "")):
            if _TAG_CJK.match(tok) or _TAG_ASCII.match(tok):
                out.append("[" + tok + "]")
                break
    return out
GAP_PREFIX_RESERVED = ("[告警]",)   # 契约标 reserved：语义保留、当前无发射点


def gap_is_blocking(g) -> bool:
    """这条缺口是否阻断交付：`[阻断]`（硬约束不满足）与 `[待核]`（证据不足、须人工签字）都阻断。"""
    if isinstance(g, dict):
        text = str(g.get("note") or g.get("why") or g.get("detail") or "")
    elif isinstance(g, (list, tuple)):
        text = str(g[2]) if len(g) > 2 else (str(g[-1]) if g else "")
    else:
        text = str(g)
    # N-119-2：默认拒绝——只放行 ADVISORY 白名单，未知前缀一律阻断。
    # （原来按 BLOCKING 白名单匹配 = 未知前缀静默放行，新代码照抄就多一片 fail-open）
    #
    # 第 120 轮改：不能只看开头那一个前缀。_with_power_gate 等处会把多条带标签的缺口
    # 用「；」拼成一整串（gapstr + "；" + "[电源] …"），只看开头的话，
    # 串首是 [说明]/[负偏离] 就会把串尾的「本行不放行」吞掉——这就是新的 fail-open。
    # 规则：扫出串内所有「[2~4 汉字]」标签，只要有一个不在 ADVISORY 里（含完全没标签）→ 阻断。
    tags = [t for t in gap_tags(text) if t not in ERROR_CODE_TAGS]
    if not tags:
        return True
    return any(t not in GAP_PREFIX_ADVISORY for t in tags)


def chassis_selfcheck(rows):
    """机框自洽独立断言（D-389）：空机箱 / 超槽位 / 板卡族属不符 / 缺主控 / 缺电源 / 电源混型。

    为什么要独立成函数：build_chassis 只保证「它自己拼出来的那台是完整的」，
    但方案里的机箱有可能来自清单指定型号、来自 frame_fill 补件、或来自别处拼装，
    这些路径互相不认识。盲审实测：10 条机框自洽规则只有 1 条在跑（超槽位）。
    本函数只看最终 rows，与来源无关，所以任何路径漏配都能抓到。

    证据分级的处理同 R-11：机箱型号与槽位/电源是报价单描述直读（E1），缺件判阻断；
    组合行只能从说明文本判断「有没有」，判不到数量，因此数量类检查只对独立成行的件生效，
    不做猜测，避免把「已聚合的完整整机」误报成缺件。
    """
    # 1) 逐个机箱收集：本机能看到的板卡/主控/电源
    boxes = {}
    present = set()
    for r in rows:
        mdl = str(r[2])
        base = mdl.replace(" 组合", "").strip()
        present.add(base)
        note = str(r[7] if len(r) > 7 else "")
        # 说明里点到的型号也算「在」（组合型整机把子件写进说明，D-112）
        for m in re.findall(r"(?:MODEL-)?[A-Z]{1,3}-?\d{3,4}[A-Z0-9-]*", note):
            present.add(m)
        if base in CHASSIS:
            b = boxes.setdefault(base, {"qty": 0, "boards": {}, "cm": {}, "psu": {}})
            b["qty"] += _qty(r[1])
    if not boxes:
        return []
    for r in rows:
        mdl = str(r[2]).strip()
        base = mdl.replace(" 组合", "").strip()   # 本循环自己算，不能复用上一循环的残留变量
        fam = _board_fam(mdl)
        if fam:
            # 先按族属找归属机箱；一块板找不到同族机箱时归给现有全部机箱，
            # 否则错配的板卡会「谁都不收」，族属检查永远看不见它（负例实测踩到过）。
            tgt = [bx for bx in boxes if CHASSIS[bx].get("fam") == fam] or list(boxes)
            for bx in tgt:
                b = boxes[bx]
                b["boards"][mdl] = b["boards"].get(mdl, 0) + _qty(r[1])
        elif mdl.endswith("-CM"):
            for bx, b in boxes.items():
                b["cm"][mdl] = b["cm"].get(mdl, 0) + _qty(r[1])
        elif re.match(r"PM-\d{4}", mdl) and base not in CHASSIS:
            # 电源按型号收，不按型号前缀猜（第 115 轮 T12 实测：原正则 PM-0054?\d 漏掉 PM-0047，
            # 「电源混型」这条负例因此永远静默）。
            # 归属（N-116-3）：型号落在某机框 psu 白名单里 → 只归它；落不进任何白名单 → 归全部机框，
            # 由下面的「型号不符」逐框报。这样「两台机框各带各的电源」不会被误判成同一机框混装。
            owner = [bx for bx in boxes if mdl in _psu_list(bx)]
            for bx in owner or list(boxes):
                b = boxes[bx]
                b["psu"][mdl] = b["psu"].get(mdl, 0) + _qty(r[1])

    out = []
    for bx, cfg in CHASSIS.items():
        if bx not in present:
            continue
        b = boxes.get(bx, {"qty": 0, "boards": {}, "cm": {}, "psu": {}})
        qty = max(b["qty"], 1)
        fam = cfg.get("fam")
        # 2) 空机箱：一台铁盒，任何业务板都没有
        got_board = {m: n for m, n in b["boards"].items()}
        if not got_board:
            # 组合行会把板卡写在说明里，用文本兜底
            has_any = any(_board_fam(x) for x in present if _board_fam(x))
            if not has_any:
                out.append((bx, 0, f"[阻断] {bx} 只有机箱、无任何业务板，属空机箱，不得作为可交付整机"))
                continue
        # 3) 族属不符：插不进去的板卡（NBF 机框配 M 系列板是最典型的一种）
        wrong = [m for m in b["boards"] if _board_fam(m) != fam]
        if wrong:
            out.append((bx, 0, f"[阻断] {bx}（{fam} 系列）配了 {' / '.join(wrong)}，"
                              f"板卡族属不符、物理插不进，须换同系列板卡"))
        # 4) 超槽位
        tot = sum(b["boards"].values())
        if tot > cfg["slots"] * qty:
            out.append((bx, 0, f"[阻断] {bx} 业务板 {tot} 块 > 槽位 {cfg['slots']}×{qty}={cfg['slots']*qty}，装不下"))
        # 5) 缺主控
        cm = cfg.get("cm")
        if cm and not any(x in present for x in ([cm] if isinstance(cm, str) else cm)):
            out.append((bx, 0, f"[阻断] {bx} 需主控 {cm}，方案内未配，机框无法启动"))
        # 6) 缺电源 / 7) 电源混型
        oks = cfg.get("psu")
        oks = oks if isinstance(oks, list) else [oks]
        if not oks or not oks[0]:
            # N-117-1（T12 第 117 轮）：电源白名单缺失不能静默通过——与 R-11 的 POWER_UNKNOWN = FAIL 同向，
            # 但按「证据不足 → 待核」措辞输出，不冒充「已配齐」。
            out.append((bx, 0, f"[待核] {bx} 电源取证缺失（POWER_UNKNOWN），需人工确认后方可交付"))
        if oks and oks[0]:
            mine = [m for m in b["psu"]]
            if not mine:
                intext = [x for x in oks if x in present]
                if not intext:
                    out.append((bx, 0, f"[阻断] {bx} 未配电源（应为 {' / '.join(oks)}），机框无法上电"))
            elif len(set(mine)) > 1:
                out.append((bx, 0, f"[阻断] {bx} 电源混型：{' / '.join(sorted(set(mine)))}，"
                                  f"同一机框不得混装不同型号电源"))
            elif mine[0] not in oks:
                out.append((bx, 0, f"[阻断] {bx} 电源型号不符：{mine[0]}，本机框可用 "
                                  f"{' / '.join(oks)}"))
    return out


def slots_of(desc):
    """业务板槽位数。"""
    m = re.search(r"(\d+)\s*个?业务(?:模块)?槽位", desc or "")
    return float(m.group(1)) if m else 0.0


def bridge_km(desc):
    """无线网桥覆盖距离（公里）。描述写「5KM」「3KM」；未写按 1 公里保守估。"""
    d = desc or ""
    m = re.search(r"([\d.]+)\s*(?:KM|km|公里)", d)
    if m:
        return float(m.group(1))
    m = re.search(r"(\d+)\s*米内", d)
    if m:
        return float(m.group(1)) / 1000
    return 1.0


def _tot_price(v):
    """对外报价展示用：原价直出，不参与任何选型比较（D-343）。"""
    return v or 0


def pps_of(desc):
    """从描述抽包转发率（Mpps），抽不到返回 0 表示未登记。"""
    vals = [float(x) for x in re.findall(r"([\d.]+)\s*Mpps", desc or "")]
    return max(vals) if vals else 0.0


FULL = {"on": False}   # 清单是否要求「满配光模块」（光口全插，不是每台一个上联）
# 第 126 轮（C-125-1 必带 4）：「备件」从「算出来多了就改叫备件」改成显式常量。
# 依据：专家成品里常见「链路×2 + 1 个备件」（案例1：14 台接入 ×4 口 = 56，专家下 57）。
# 只给每速率 1 个口子，多出 2 个以上一律判插不进去——余量到两位数就不是备件而是漏算。
# 契约：contracts/optics-ledger.yaml（改这个数必须同批改契约，门禁核对）。
OPTIC_SPARE = {"1g": 1, "10g": 1}
MON = {"on": False}   # 本单是否监控/安防场景（用户 2026-12-06：监控小单允许小易 YS 线）

# 整案档次（用户 2026-12-06 反复强调的「爱马仕配地摊鞋」原则）：
# 单个设备「缺规格」时按品类中位档配，会把整案档次拉垮——案例1 核心是 MODEL-0230 双主控机箱 +
# 3 块 48 口万兆板卡，路由器却配了 21,000 的 NBR6215-E，专家配 76,600 的 N7820-EA。
# 缺规格设备必须跟整案同档次，不能按品类自己的中位数走。
TIER = {"level": "mid"}


def case_tier(lines):
    """从清单本身判断整案档次：高端标志命中 ≥2 项即判 high。"""
    t = " ".join(((l.get("feat") or "") + " " + (l.get("name") or "")) for l in lines)
    score = 0
    if re.search(r"双主控|主控板槽位|交换网板", t):
        score += 1
    if re.search(r"48\s*个?\s*(?:万兆|10G)|48口万兆|100G|40G", t):
        score += 1
    if re.search(r"业务板.{0,6}槽位\s*[≥>]?\s*[3-9]|槽位数\s*[≥>]?\s*[6-9]", t):
        score += 1
    if re.search(r"机箱|机框|整机冗余|电源冗余|1\+1\s*冗余", t):
        score += 1
    return "high" if score >= 2 else "mid"


def is_mon_line(ln):
    """这一行本身是不是监控/安防设备（用户 2026-12-06：放宽必须按行判，不能按整案）。

    原实现用整案开关 MON["on"]：项目里只要出现一台摄像头，全案所有 PoE 交换机
    都放开低功率机型。案例5 有 NVR + 22 台摄像机，办公区的 PoE 交换机因此也失去保护，
    将来「办公 + 监控混合」项目会用 8 口 80W 顶掉 24 口 370W。
    现在改为逐行看名称+规格里有没有监控字样；整案开关只用于缺口说明，不再决定选型。
    """
    t = (ln.get("name") or "") + " " + (ln.get("feat") or "")
    return bool(re.search(r"监控|安防|摄像头|摄像机|NVR|录像|门禁|人脸抓拍", t))


def phys_cap_g(ge=0, sfp=0, xs=0):
    """按端口线速全双工折算的交换容量物理上限（G）。

    用途：判断清单里的「交换容量」是不是标称口径。24 口千兆机的物理上限只有
    24×1×2 = 48G（加 4 个千兆光口 56G），清单若写 672G，是该档机型永远达不到的
    12 倍——那不是这台设备要跑的流量，而是厂家整机/堆叠标称值。
    用户 2026-12-06 口径：这类指标只当参考，按端口与上联要求配，差额写偏离。
    """
    return (ge or 0) * 2 + (sfp or 0) * 2 + (xs or 0) * 20


def phys_pps_m(ge=0, sfp=0, xs=0):
    """按端口线速（64 字节包）折算的包转发率物理上限（Mpps）。千兆 1.488、万兆 14.88。"""
    return (ge or 0) * 1.488 + (sfp or 0) * 1.488 + (xs or 0) * 14.88


INDUSTRIAL_PREFIX = ("PM-0039",)


def wants_industrial(txt):
    """清单是否明确要工业级设备。NIS 是工业线（宽温 / 导轨 / 冗余电源），
    清单没写就不许进商业 / 企业项目，哪怕它更便宜。"""
    return bool(re.search(r"工业级|工业以太网|工业交换机|宽温|导轨|IP40|-40\s*℃|三冗余", txt or ""))


def case_ent(ls):
    """整案是否属企业级骨架：清单任一行要求 1.36T 级交换容量 / SFP+ ≥ 4 / 万兆上联 ≥ 4，
    即核心汇聚这一层已经是企业级机，接入层不该再用 SMB 非网管 / 弱网管机。
    与 is_enterprise（看规模 + 特性条数）互补：那个判「整案规模」，这个判「骨架档次」。"""
    for l in ls:
        t = (l.get("feat") or "") + " " + (l.get("name") or "")
        if re.search(r"1\.36T|1\.2T|交换容量\s*≥\s*[5-9]\d{2}G|交换容量\s*≥\s*[1-9]\d*(\.\d+)?T", t):
            return True
        if re.search(r"SFP\+\s*(光口)?\s*≥\s*[4-9]", t):
            return True
        if re.search(r"万兆[^。；，]{0,6}≥\s*[4-9]\s*个", t):
            return True
    return False


def is_smb_explicit(ln):
    """本行明确要求非网管 / 傻瓜式（如案例4「标准交换、端口隔离、汇聚上联、网络克隆」）。"""
    t = (ln.get("feat") or "") + " " + (ln.get("name") or "")
    return bool(re.search(r"非网管|免管理|傻瓜|标准交换|网络克隆|端口隔离", t))


def line_ent_feat(ln):
    """本行是否带「真正的企业级硬指标」（不是「企业级」三个字）。
    小微企业招标里写「企业级千兆交换机，电口≥8」很常见，实际就是台普通接入机，
    光看字面提档会把 1,470 的机器报到 2,628。判据只认参数。"""
    t = (ln.get("name") or "") + " " + (ln.get("feat") or "")
    if re.search(r"带机量?\s*[≥>]?\s*8\d{2}|[≥>]\s*8\d{2}\s*台", t):
        return True                      # 带机量 ≥800
    if re.search(r"吞吐(量)?\s*[≥>]\s*[4-9](\.\d+)?\s*G", t):
        return True                      # 吞吐 ≥4Gbps
    if re.search(r"双电源|双主控|OSPF|BGP|ERPS|802\.1X|Telemetry|IP40|三冗余", t):
        return True                      # 企业协议 / 冗余能力
    return False


def line_lent(ln, ent, ls):
    """本行是否按企业级口径排除 SMB。三条任一成立：① 整案规模达企业级（带机量≥800 /
    吞吐≥4G / 企业特性≥2）；② 整案骨架已企业级（1.36T / 500G / SFP+≥4）；③ 本行自带
    企业级硬指标。**不再看「企业级」三个字**——那只是品类名（用户 2026-12-06 指出）。
    本行明确要求非网管时豁免（案例4 行4 专家也用 MODEL-0664）。"""
    if is_smb_explicit(ln):
        return False
    return bool(ent or case_ent(ls) or line_ent_feat(ln))


def lic_years(feat):
    """特征库 / IPS / AV / URL 授权的年限（用户 2026-12-07 拍板）：
    默认 1 年；清单明确要求几年就按几年，如「3年IPS、AV、URL特征库升级授权」→ 3。
    只认授权相关上下文里的年限，避免把「保修3年」「3年内免费升级」当成授权年限。"""
    t = feat or ""
    m = (re.search(r"(?:授权|特征库|升级|License|许可)[^。；，]{0,14}?(\d+)\s*年", t)
         or re.search(r"(\d+)\s*年[^。；，]{0,10}?(?:授权|特征库|升级|许可)", t))
    if m:
        return int(m.group(1))
    cn = {"一": 1, "二": 2, "两": 2, "三": 3, "四": 4, "五": 5, "六": 6, "七": 7, "八": 8, "九": 9, "十": 10}
    m2 = (re.search(r"(?:授权|特征库|升级|License|许可)[^。；，]{0,14}?([一二两三四五六七八九十])\s*年", t)
          or re.search(r"([一二两三四五六七八九十])\s*年[^。；，]{0,10}?(?:授权|特征库|升级|许可)", t))
    if m2:
        return cn.get(m2.group(1), 1)
    return 1


def is_managed(desc):
    """是否网管型交换机（用于「清单要求授权 / 云管 / VLAN」时排除非网管机）。"""
    d = desc or ""
    if re.search(r"非网管|弱网管|免管理|傻瓜", d):
        return False
    return "网管" in d


def wants_management(feat):
    """清单是否隐含要求网管：写了授权 / 数据对接 / 云管 / 网管 / VLAN / ACL，
    且没有明写「非网管」。案例5「24口网络交换机…含设备调试测试、授权、数据对接平台」
    ——非网管机没有授权可配、也接不了平台，配 1,190 的 YS 属漏配。"""
    f = feat or ""
    if re.search(r"非网管|免管理|傻瓜式", f, re.I):
        return False
    return bool(re.search(r"授权|数据对接|云管|网管|VLAN|ACL|MACC|集中管理", f, re.I))


# D-395（用户 2026-12-07 当场确认）：单点选型按需求线索定产品线。
# 强线索 → 睿网络（企业线）；弱线索 → BRAND/小易（入门线）；
# 无线索 → BRAND优先、睿网络兜底，并在结果里注明可升级。
# 否定说法（非关键 / 不重要 / 非生产）不算强线索。
_LINE_STRONG = re.compile(
    r"等保|不能断|不容中断|不中断|不宕机|关键业务|7×24|7x24|双机|冗余|高可靠|生产网|"
    r"医院|门诊|学校|校园|政府|政务|金融|银行|证券|电力|公安|应急")
_LINE_WEAK = re.compile(r"小店|门店|家用|家庭|预算有限|经济型|临时|出租|宿舍|小办公|工作室")
_LINE_NEG = re.compile(r"非关键|不关键|不重要|非生产|无需高可靠|不需要冗余")


def line_hint(text):
    """从需求原文推产品线偏好：睿网络 / BRAND / None（无线索）。"""
    t = text or ""
    if _LINE_NEG.search(t):
        return None
    if _LINE_STRONG.search(t):
        return "睿网络"
    if _LINE_WEAK.search(t):
        return "BRAND"
    return None


def line_filter(cand, feat, want_hint=None):
    """按产品线收窄候选（D-357：经济档BRAND+小易、性能档睿网络；D-395：单点按线索）。

    feat 里写明「小易 / BRAND / 睿网络 / 易光」时以写明的为准；
    没写时才用 want_hint（单点路径由 line_hint 推出来，整网路径为 None，行为不变）。
    `__auto__` = 无线索时的默认：BRAND优先、睿网络兜底。
    收窄后为空则回退原候选——宁可配得上、备注说明，也不能因为口径过严配不出来。
    """
    f = feat or ""
    want = {L for L in ("小易", "BRAND", "睿网络", "易光") if L in f}
    if not want:
        if want_hint == "睿网络":
            want = {"睿网络"}
        elif want_hint == "BRAND":
            want = {"BRAND", "小易", "家用"}
        elif want_hint == "__auto__":
            want = {"BRAND", "小易", "家用", "睿网络"}
    if not want:
        return cand
    sub = [s for s in cand if s.line in want]
    if sub:
        # 「BRAND为主，可混少量睿网络」：只要BRAND/小易有满足口径的，就先用它们，
        # 睿网络只在口径不够时兜底——否则按成本最低会反客为主，全变成睿网络。
        if "睿网络" in want and ({"BRAND", "小易"} & want):
            prim = [x for x in sub if x.line in ("BRAND", "小易")]
            if prim:
                return prim
    return sub or cand


def wifi_gen(desc):
    """无线制式：7 / 6 / 5 / None。按描述里的 Wi-Fi N、802.11be/ax/ac 判，
    不看速率——3600M 有 Wi-Fi 6 也有 Wi-Fi 7，只看数字会判错。"""
    d = (desc or "").lower()
    if "wi-fi 7" in d or "wi-fi7" in d or "802.11be" in d:
        return 7
    if "wi-fi 6" in d or "wi-fi6" in d or "802.11ax" in d:
        return 6
    if "wi-fi 5" in d or "wi-fi5" in d or "802.11ac" in d:
        return 5
    return None


def line_ok(sku, ent):
    """企业级项目排除 SMB 系列；非企业级项目全池可选（D-246）。
    例外（用户 2026-12-06）：监控/安防单允许 MODEL-0623 小易线。"""
    if not ent:
        return True
    return not sku.model.startswith(SMB_PREFIX)


def name_feat_port_conflict(name, feat):
    """清单项名称与规格描述里的端口数互相矛盾时返回 (名称数, 规格数)，否则 None。

    案例9 实测：「24+2口POE交换机」的规格写的是「370W POE供电全千兆交换机8+2口」，
    名称说 24+2、规格说 8+2，差 3 倍。这种矛盾不标注，等于把选择权甩给客户，
    而且选错了金额差好几千。历史口径：按名称核价 + 必须标注（不得静默选一边）。
    """
    def first_port(txt):
        t = txt or ""
        # 先剔除速率表述，否则「10/100/1000Mbps自适应电口」会把 1000 当成端口数
        # 三段式速率（10/100/1000BASE-T、10/100/1000Mbps）整段剔除，不限定单位写法
        t = re.sub(r"\d+\s*/\s*\d+\s*/\s*\d+\s*(?:BASE-?T|BASE-?X|Mbps|M|Gbps|G)?", " ", t, flags=re.I)
        t = re.sub(r"\d+\s*M(?:bps)?", " ", t, flags=re.I)
        t = re.sub(r"\d+\s*G(?:bps)?", " ", t, flags=re.I)
        # 优先「X+Y口」写法（8+2口、24+2口）
        m = re.search(r"(\d+)\s*\+\s*\d+\s*口", t)
        if m:
            return int(m.group(1))
        # 其次「X 个 … 电口 / X 口 … 电口」
        m = re.search(r"(\d+)\s*个?[^，。;；]{0,10}?电口", t)
        if m:
            return int(m.group(1))
        m = re.search(r"(\d+)\s*口", t)
        return int(m.group(1)) if m else None

    a = first_port(name)
    b = first_port(feat)
    if a and b and a != b:
        return a, b
    return None


# 型号前缀 → 设备类别。清单经常直接写型号（案例4 通篇是竞品型号；本品牌清单也常直接写
# PM-0028 这种），此时名称列里既没有「交换机」也没有「防火墙」二字，
# 只靠中文关键词必然认不出。前缀是最确定的判据，放在最前。
MODEL_PREFIX = [
    (r"^MODEL-0326\d|^MODEL-0623\d", "switch"),      # ES/YS 非网管、弱网管交换机
    (r"^PM-0026", "switch"),
    (r"^PM-0023", "router"),
    (r"^PM-0017|^PM-0022", "onu"),            # 光接入（ONU/OLT 由后续规则细分）
    (r"^MODEL-0304\d", "router"),                # 网关（自带 AC，见 D-277）
    (r"^PM-0063", "firewall"),
    (r"^PM-0016\b|^PM-0016\s", "ac"),
    (r"^PM-0039\d|^PM-0027\d{3}-.*IP40", "industrial"),
    (r"^PM-0062", "uac"),
    (r"^PM-0003", "log_audit"),
    (r"^PM-0002|^MODEL-.*线径", "cable"),
]


def _despace(txt):
    """还原 OCR 把词拆成单字的情况：「24口P O E 交 换 机」→「24口POE交换机」。

    只在「单个字符 + 单空格 + 单个字符」出现 3 次以上时才整体去空格，
    避免误伤正常名称里的词间空格和型号里的分隔符。
    """
    if not txt:
        return txt
    if len(re.findall(r"(?<=\S) (?=\S)", txt)) >= 3 and \
       len(re.findall(r"(?<=[^ ]) (?=[^ ])", txt)) >= 3:
        compact = txt.replace(" ", "")
        # 仅当压缩后长度不短于原长度的一半才采用，防极端情况
        if len(compact) * 2 >= len(txt):
            return compact
    return txt


def kind_of(name, feat):
    n, t = _despace(name), _despace(feat or "")
    # 程控交换机是电话交换设备（PBX），不是网络交换机：案例5 名称写「程控交换机」、
    # 规格写「按系统配置」，曾被当成普通交换机配了台 219 元的 8 口网络交换机。
    # BRAND报价单内没有 PBX，必须归到非网络设备、由弱电/语音分包提供。
    if re.search(r"程控交换机|电话交换机|PBX|语音交换机|集团电话|语音网关|语音接入|IPPBX", n, re.I):
        return None
    # NBF 前缀既有 OLT（MODEL-0181 / MODEL-0175…，型号带 M）又有 ONU（MODEL-0168），
    # 必须先按「数字段后紧跟 M」分出 OLT，否则机框式 OLT 会被当成光接入单元。
    if re.search(r"光线路|\bOLT\b|局端设备", n, re.I) or re.match(r"PM-0017\d+M", n, re.I):
        return "olt"
    for pat, k in MODEL_PREFIX:
        if re.search(pat, n, re.I):
            return k
    if re.search(r"核心|汇聚", n):
        return "core"
    if re.search(r"工业", n):
        return "industrial"
    if re.search(r"^MODEL-(?:EST|YST)\d|无线网桥|网桥", n, re.I):
        return "bridge"
    if re.search(r"^PM-0061|分光器|光分路器", n, re.I):
        return "spl"
    if re.search(r"^MODEL-0399\d|光电转换|光纤收发", n, re.I):
        return "fiber_conv"
    if re.search(r"^MODEL-0390\d", n, re.I):
        return "cpe"          # 家用/消费级路由器：不得进入企业方案（档次不匹配）
    if re.search(r"光线路|OLT|局端设备", n, re.I):
        return "olt"
    if re.search(r"光单元|光接入单元|ONU", n, re.I):
        return "onu"
    if re.search(r"\bOLT\b|光线路设备", n + (feat or ""), re.I):
        return "olt"
    if re.search(r"网桥|桥接", n):
        return "bridge"
    if re.search(r"网络控制器|无线控制器|无线\s*AC\s*控制器|AC\s*控制器|接入控制器|AC\s*管理器", n, re.I):
        return "ac"
    # 「非POE」是排除条件，不是 PoE 需求：案例5 第39行写「24口网络交换机 24口(非POE)」，
    # 名称解析把规格并进名称后含 POE 字样，被判成 poe 分支，结果配了台 24 口百兆 PoE 机
    # （MODEL-0666，180W），既非千兆也不该带 PoE。此类必须归 switch 分支（该分支排除 PoE 机且要求千兆）。
    if re.search(r"POE|PoE|poe", n) and not re.search(r"非\s*POE|不带\s*POE|无\s*POE", n, re.I) and "交换机" in n:
        return "poe"
    # 「出口交换机」重点在交换机，不是出口网关：案例8 明写「企业级千兆交换机，电口≥8，
    # 用于出口带宽与防火墙冗余线路连通」，被「出口」二字抢先判成 router，配了台 EG310XS-E。
    if re.search(r"出口|边界网关|互联网出口", n) and "交换机" not in n:
        return "router"
    if "交换机" in n:
        return "switch"
    if re.search(r"防火墙", n):
        return "firewall"
    # 上网行为管理 / 上网审计（UAC）：清单案例7 明写「12GE+12SFP、上网行为审计」，
    # 此前没有该分类，整行落到 router 或被跳过，导致 0 元漏配。
    if re.search(r"行为管理|行为审计|上网行为|上网审计|^PM-0062|\bUAC\b", n, re.I):
        return "uac"
    # 日志审计 / 数据库审计（PM-0003 / PM-0003 系列）：等保合规专用硬件，
    # 既不是交换机也不是防火墙。清单写「日志审计」时要能配上，否则整行未识别。
    if re.search(r"日志审计|数据库审计|安全审计|^PM-0003|\bBDS\b", n, re.I):
        return "log_audit"
    # 楼宇 / 机电自控类「网关」（照明、配电、消防、门禁、广播、空调、电梯、能源）
    # 不是网络设备，不得配成核心路由器。案例1 曾把「照明控制系统网关」配成 2 台核心路由器。
    if re.search(r"照明|配电|楼宇|消防|门禁|广播|空调|电梯|能源|BA系统|弱电控制", n) and re.search(r"网关|控制|主机", n):
        return "scene"
    if re.search(r"路由器|网关", n):
        return "router"
    if re.search(r"AP|无线", n):
        return "ap"
    return None


RAW = {r["model"]: r for r in json.load(
    open(os.path.join(ROOT, "spikes/pick/sku.json"), encoding="utf-8"))}


def alt_smaller(ge_need, feat, base_cost):
    """名称口数小于规格口数时，核实「按名称口数配」到底能不能省钱（D-316）。

    案例1 两行提示「若实际只需 8/12 口可降档」——实测：8 电口 + 4 万兆 + 336G 库内无货；
    12 电口只有 MODEL-0177（8,400），比 24 口的 1,216 贵 7 倍。
    回 None 表示降不了（无货或不便宜），返回 (型号, 成本) 表示确实能省。
    """
    sp = E.load_specs()
    spec = B.parse_spec(feat or "")
    xs_need = ports_from_feat(feat or "")["xs"]
    # 降档不能丢掉清单本身的硬要求：要 PoE 就只能给 PoE 机（PM-0064 省 763 元但是非 PoE，
    # 挂上去等于把供电功能砍了）；要千兆就不能给百兆机。
    _need_poe = bool(re.search(r"POE|PoE|poe|供电", feat or ""))
    _need_gbps = bool(re.search(r"千兆|10/100/1000|1G", feat or "", re.I))
    best = None
    for s in E.load():
        if s.fam != "交换机":
            continue
        if _need_poe != bool(s.poe):
            continue
        if _need_gbps and not E.is_gbps_access(s.desc):
            continue
        v = sp.get(s.model) or {}
        _n = lambda k: spec_int(v.get(k))
        if _n("ge") != ge_need:
            continue
        cap = v.get("cap_g") or s.sw_cap or 0
        if spec.get("sw_cap") and cap < spec["sw_cap"]:
            continue
        if xs_need and _n("xs") < xs_need:
            continue
        c = s.cost or s.price or 0
        if c and (best is None or c < best[1]):
            best = (s.model, c)
    if not best or best[1] >= (base_cost or 0):
        return None
    return best


def compute(case):
    """按案例号跑（读清单 + 读专家答案）。"""
    return compute_lines(read_lines(case), case=case, exp=read_expert(case))


_EDGE_CACHE = {}


_ROLES_CACHE = {}


def _roles_models():
    """角色表（报价单 537 型号）里的整机型号集合；读不到就返回空集，不阻断主流程。"""
    if _ROLES_CACHE:
        return _ROLES_CACHE.get("models") or set()
    models = set()
    for r in E._load_kv_csv(".local/roles-266.csv"):
        for k in ("产品型号", "model"):
            v = (r.get(k) or "").strip()
            if v:
                models.add(v)
                break
    _ROLES_CACHE["models"] = models
    return models


def required_children_map():
    """读 .local/composition-edges.csv 的 requires 边：父 -> {req_group: [子件]}。

    req_group 相同 = 任选其一（如 MODEL-0229 的 MODEL-0262 / MODEL-0266 二选一）；
    不同 group 必须各自满足。这是 R-07「缺必要子件不得放行」的机检来源，
    此前主路径完全不读边表（盲审 D3 风险 1）。
    """
    if _EDGE_CACHE:
        return _EDGE_CACHE
    m = {}
    # 整机侧型号必须在角色表（报价单范围）内，否则该边不参与配单（D-102 / D-394）。
    # 与「方向建反」症状相同成因不同，必须分开报：混报会让人去改方向表，改错地方。
    roles = _roles_models()
    for e in E._load_kv_csv(".local/composition-edges.csv"):
        if (e.get("relation") or "").strip() != "requires":
            continue
        _p = (e.get("parent_sku") or "").strip()
        if roles and _p and _p not in roles:
            E._EDGES_OUT_OF_QUOTE.add(_p)
            continue
        if (e.get("required") or "").strip() not in ("1", "true", "True"):
            continue
        par = (e.get("parent_sku") or "").strip()
        if not par:
            continue
        g = (e.get("req_group") or "g0").strip() or "g0"
        m.setdefault(par, {}).setdefault(g, []).append(
            ((e.get("child_sku") or "").strip(), (e.get("evidence_grade") or "").strip()))
    _EDGE_CACHE.update(m)
    return m


def check_required_children(rows):
    """按边表核对每行的必配子件，返回 [(行名, 缺口说明)]。

    只看「父型号在方案里当整机出现」的行；子件既可能单独成行（电源模块、授权），
    也可能被聚合进组合行的说明文本里（机框 + 板卡 + 电源），所以两处都要找。
    """
    req = required_children_map()
    if not req:
        return []
    present = set()
    for r in rows:
        present.add(str(r[2]))
        note = str(r[7] if len(r) > 7 else "")
        for mdl in req:
            if mdl and mdl in note:
                present.add(mdl)
        # 组合行型号列写成「XXX 组合」，去掉后缀还原父型号
        base = str(r[2]).replace(" 组合", "").strip()
        if base:
            present.add(base)
    blob = " ".join(str(x[2]) + " " + str(x[7] if len(x) > 7 else "") for x in rows)
    out = []
    for parent in present:
        groups = req.get(parent)
        if not groups:
            continue
        for g, children in groups.items():
            if any(c and c in blob for c, _g in children):
                continue
            names = [c for c, _g in children]
            # 证据分级决定能不能拦（R-11）：E1s 线索级只提示、不阻断（该边 note 明写
            # 「阻断权在 psu-builtin 台账」）；E1 / E0 直读边缺件才判阻断。
            _grades = {(g2 or "").upper() for _c, g2 in children}
            hard = bool(_grades - {"E1S", "E1-s", ""}) and not _grades <= {"E1S", "E1-s"}
            # 必配性来自官网 E1 原文的机型（无内置电源）：缺件直接阻断，不受边表 E1s 降级影响
            if parent in EXTERNAL_PSU_MODELS:
                out.append((parent, f"[阻断][EXTERNAL_PSU_REQUIRED] {parent} 官网写明「无配套电源、需自行购买」，"
                                      f"方案内未配电源（候选 {' / '.join(names)}），设备无法上电"))
                continue
            tag = "[阻断]" if hard else "[子件]"
            tail = ("该行不得作为可交付整机，需补齐后再报价" if hard
                    else "该件在报价单内可售，建议按整机台数补配后再出正式报价")
            out.append((parent, f"{tag} {parent} 缺必配子件 {' / '.join(names)}（边表 requires），{tail}"))
    return out


def compute_lines(lines, case=None, exp=None, line_want=None, uplink_multi=None):
    """按「已解析的清单行」跑——自然语言需求推算出的虚拟清单也从这里进（nl2plan.py）。
    传 exp 才有专家对账；case 只用于日志，不参与选型。
    line_want 只由单点路径传（D-395）；None 时整网行为与原来完全一致。"""
    def _lf(c, f, _w=line_want):
        return line_filter(c, f, _w)

    if exp is None:
        exp = {}
    skus = E.load()
    # 报价单里部分机型（MODEL-0232、8003 套包、MODEL-0139 板卡）描述列为空，
    # 容量只能从 CHASSIS 登记表补；不补则这些机型永远进不了容量比选。
    for _b, _c in CHASSIS.items():
        if _c.get("cap"):
            for _s in skus:
                if _s.model == _b and not _s.sw_cap:
                    _s.sw_cap = _c["cap"]
    # lines / exp 由调用方传入（compute 传文件读取结果，nl2plan 传虚拟清单）

    ent = is_enterprise(lines)
    _alltxt = " ".join(f"{l.get('name') or ''} {l.get('feat') or ''}" for l in lines)
    MON["on"] = bool(re.search(r"监控|安防|摄像头|摄像机", _alltxt))
    if not wants_industrial(_alltxt):
        skus = [x for x in skus if not x.model.startswith(INDUSTRIAL_PREFIX)]
    TIER["level"] = case_tier(lines)
    FULL["on"] = bool(re.search(r"满配", _alltxt))

    ap_total = sum(int(l["qty"]) for l in lines if "AP" in real_name(l))
    est_clients = ap_total * 30   # 每 AP 按 30 终端估算，用于网关带机量

    rows, gaps = [], []
    for ln in lines:
        rn = real_name(ln)
        k = kind_of(rn, ln["feat"])
        mon = is_mon_line(ln)   # 按行判定放宽，见 is_mon_line 注释
        spec = B.parse_spec(ln["feat"])
        q = int(ln["qty"])
        combo = []          # 机箱组合整机（仅 core 分支填充）
        # 光模块独立成行：按「千兆/万兆 + 单模/多模」直接映射
        if re.search(r"光模块|模块", rn) and not re.search(r"交换机|路由器|网关", rn):
            if re.search(r"万兆|10G", rn + (ln["feat"] or "")) and re.search(r"多模", rn + (ln["feat"] or "")):
                _m = "SFP+MM850"
            elif re.search(r"万兆|10G", rn + (ln["feat"] or "")):
                _m = "SFP+SM1310"
            elif re.search(r"千兆|1G", rn + (ln["feat"] or "")) and re.search(r"多模", rn + (ln["feat"] or "")):
                # 千兆多模不能落到单模上：之前只判了「万兆+多模」，千兆多模被当成 SFP-SM1310（单模），
                # 模块型号和现场光纤对不上，装上去不通。
                _m = "SFP-MM850"
            elif re.search(r"千兆|1G", rn + (ln["feat"] or "")):
                _m = "SFP-SM1310"
            else:
                _m = None
            if _m and _m in RAW:
                _r = RAW[_m]
                rows.append([rn, q, _m, _r["price"], _r["cost"] or 0,
                             _r["price"] * q, (_r["cost"] or 0) * q, "清单单列的光模块"])
                continue

        if k is None:
            # 「未识别」对客户毫无信息量：机柜、跳线、摄像机不是网络设备，属于库外物料；
            # 网管平台、服务器属于软件/主机；剩下的才是真的没认出来。三类必须分开说。
            _t = rn + " " + (ln["feat"] or "")
            # 设备配套电源模块：清单指定某个系列（如 PM-0060 的 70W 电源），
            # 库内若没有该系列整机，这个电源也没有意义，必须说清而不是笼统「未识别」
            if re.search(r"电源模块", rn) and not re.search(r"机柜|配电|UPS", _t):
                _m = re.search(r"MODEL-[A-Z0-9\-]+", _t)
                gaps.append((rn, q,
                             f"设备配套电源模块（清单指定 {_m.group(0) if _m else '某系列'} 系列），"
                             f"报价单内无该系列整机与配套电源，需确认替代方案或另行采购")); continue
            # 案例7 名称写「系统软件」、规格实为「入侵防御系统」：这是专业 IPS 硬件，
            # 不是软件。报价单只有防火墙与 IPS 特征库授权，没有 IPS 整机。
            if re.search(r"入侵防御|入侵检测|\bIPS\b|\bIDS\b", _t, re.I):
                _tp = re.search(r"(\d+(?:\.\d+)?)\s*G(?:bit/s|bps)", _t)
                gaps.append((rn, q,
                             f"清单要求专业机架式入侵防御设备（IPS）"
                             f"{'，检测吞吐 ≥' + _tp.group(1) + 'G' if _tp else ''}，"
                             f"报价单内无 IPS 整机型号（仅有防火墙与特征库授权）；"
                             f"建议单列为外购项，按检测吞吐 ≥8Gbit/s、并发 ≥1000 万、"
                             f"2×GE WAN+8×GE Combo+2×10GE SFP+ 的接口要求向厂家询价，"
                             f"本表不列价；不得用防火墙自带 IPS 功能冒充")); continue
            # 网管平台 + PON/AP 管理许可：BRAND体系由 MACC（诺客云）+ PM-0016 控制器覆盖，
            # 官方口径「免 License 授权，无需单独授权，无二次消费」，报价单内也没有对应授权 SKU。
            # 不能按「库外软件需采购」处理——那样会让客户以为还要另买一套网管。
            # 多链路负载均衡设备：库内无专业负载均衡（MODEL-0325 系列不在报价单），
            # 但 NBR/EG 路由器支持多链路负载功能，存在替代可能，必须说清而不是「未识别」。
            if re.search(r"多链路负载|链路负载|负载均衡", _t):
                gaps.append((rn, q,
                             "清单要求多链路负载均衡设备，报价单内无专业负载均衡型号，"
                             "NBR/EG 系列路由器支持多链路负载功能，需确认能否以路由器替代")) ; continue
            if re.search(r"网络管理|网管|PON管理|AP管理|管理许可", _t):
                gaps.append((rn, q,
                             "网管平台与 PON/AP 管理许可：BRAND体系由 MACC（诺客云）+ PM-0016 控制器覆盖，"
                             "官方为免 License 授权、无二次消费，报价单内亦无对应授权型号，本行不计硬件与许可费；"
                             "若客户要求独立网管服务器实体，需另行采购")); continue
            if re.search(r"程控交换机|电话交换机|PBX|语音交换机|集团电话", _t, re.I):
                _why = ("语音通信子系统（程控交换机/PBX），由弱电或语音分包提供，"
                        "不在网络设备报价范围")
            elif re.search(r"服务器|系统软件|管理平台|工作站|客户端|软件|许可|License|授权", _t, re.I):
                _why = "软件平台/服务器类，非交换机设备，库外物料，需另行采购或由甲方提供"
            # 库外物料按分包方向说清「找谁要」：同样的「需另行采购」写 18 遍，
            # 客户仍然不知道该找施工方、供配电专业还是安防供应商。
            elif re.search(r"UPS|不间断电源|电池|空调|新风|配电|防雷|接地|冷通道", _t):
                _why = ("供配电与暖通（UPS/电池/空调/配电），由相应专业分包提供，"
                        "不在网络设备报价范围")
            elif re.search(r"机柜|机架|配线架|跳线|理线|PDU|桥架|线槽|面板|模块化插座|"
                           r"弱电箱|插座|信息点|分纤箱|融合机柜|ODF", _t):
                _why = ("机柜与综合布线（机柜/配线架/桥架/信息点），由弱电施工方按图纸提供，"
                        "不在网络设备报价范围")
            elif re.search(r"光缆|光纤|尾纤|配线|配管|双绞|UTP|CAT6|"
                           r"线缆测试|光纤测试|HDMI|视频线|数据线|屏蔽线|信号线", _t):
                _why = ("线材与辅材（光缆/尾纤/网线/穿管），由施工方按实结算，"
                        "不在网络设备报价范围")
                _why = "机房设施（机柜/布线/供配电/空调），非网络设备，库外物料，需另行采购"
            elif re.search(r"摄像|录象|录像|硬盘|门禁|广播|喇叭|音柱|信号放大|信号分配|"
                           r"显示屏|电视|会议|中控|报警|对讲|停车场|信息发布|"
                           r"读卡器|电控锁|开门按钮|发卡器|一卡通|控制器|NVR|解码器|"
                           r"功放|音频|功率切换|防区|扩展模块|采集器|键盘|开关模块|系统电源|"
                           r"出入口|背景音乐|调试|联调|试运行", _t):
                if re.search(r"摄像|录象|录像|硬盘|NVR|解码器|报警|对讲|停车场|出入口", _t):
                    _why = ("安防监控子系统（摄像机/硬盘/NVR/报警），由安防供应商提供，"
                            "不在网络设备报价范围")
                elif re.search(r"门禁|读卡器|电控锁|开门按钮|发卡器|一卡通", _t):
                    _why = ("门禁一卡通子系统（读卡器/电控锁/控制器），由门禁供应商提供，"
                            "不在网络设备报价范围")
                elif re.search(r"广播|功放|音频|喇叭|音柱|背景音乐|信息发布|显示屏", _t):
                    _why = ("广播与信息发布子系统（功放/音柱/显示屏），由相应供应商提供，"
                            "不在网络设备报价范围")
                else:
                    _why = ("非网络子系统设备（安防/广播/门禁等），由相应子系统供应商提供，"
                            "不在网络设备报价范围")
            else:
                # 语音网关/IPPBX 与程控交换机同性质：属语音通信子系统，不是网络设备。
                # 旧逻辑落到 router 分支，案例7「语音网关」被配了台 7,030 的路由器。
                if re.search(r"语音|电话|PBX|集团电话", rn, re.I):
                    _why = "语音通信设备（语音网关/电话交换），由语音分包提供，不在网络设备报价范围"
                else:
                    _why = "未识别类别，需人工确认应配什么或是否库外"
            gaps.append((rn, q, _why)); continue

        # 安装件/支架类不是设备本体；非本报价单品牌的外购件也标库外
        if (rn.endswith(("立杆", "支架", "抱箍"))
                or re.search(r"^(立杆|支架|抱箍|固定件|安装件)", rn)):
            gaps.append((rn, q, "安装件/支架，非设备本体，库外物料")); continue
        if re.search(r"TP-?LINK|华为|H3C|华三|中兴", ln["feat"] or "", re.I):
            gaps.append((rn, q, "清单指定非本报价单品牌，需另行采购")); continue

        dm = direct_model(ln["feat"])
        if dm:
            row = RAW[dm]
            if row.get("price"):
                rows.append([rn, q, dm, row["price"], row["cost"] or 0,
                             row["price"] * q, (row["cost"] or 0) * q,
                             "清单已指定型号，按指定配置"])
                continue

        if k == "onu":
            # 光单元设备（ONU）：按清单写的端口数与是否带 PoE 选，PON 上行口数按「≥1个GPON端口」核
            mp = (re.search(r"(\d+)\s*口数据", ln["feat"])
                  or re.search(r"(\d+)\s*[个*]\s*GE", ln["feat"], re.I))
            need = int(mp.group(1)) if mp else 4
            poe = bool(re.search(r"带\s*POE|POE\s*版", rn, re.I))
            cand = [s for s in skus if s.model.startswith("PM-0017")
                    and "OLT" not in (s.desc or "") and "LIS" not in s.model]
            cand = [s for s in cand if (s.ports or 0) >= need]
            poe_ok = [s for s in cand if "PoE" in (s.desc or "")]
            non_poe = [s for s in cand if "PoE" not in (s.desc or "")]
            cand = poe_ok if poe else non_poe
            # 清单项自己写明「非网管」时，不得套用企业级门槛：
            # 案例4 第 4/5 行就是「非网管全千兆接入」，整单被核心交换机判成企业级后，
            # 365 元的 16 口非网管机被全部排除，错配成 6,400 元的三层网管机（过配 16 倍）。
            _row_nonmg = bool(re.search(r"非网管|不可管理|傻瓜", f"{rn} {ln['feat'] or ''}"))
            cand = [s for s in cand if line_ok(s, ent and not _row_nonmg)]
            # 整案档次对齐（D-336 / D-338）：ONU 是清单里数量最大的一类，
            # 高档项目按最便宜配会整批低配（案例7 是 266 AP + 4 台 OLT 的 GPON 全光项目，
            # 8 类光单元共 154 台，原按最低档配 3000E，专家配 2100S/3300S）。
            if cand:
                # 先锁定「端口数最接近需求」的那一档，再比档次。
                # 否则 high 取最贵会把 4 口需求配成 24 口机型（案例7 实测：38 台 × 13,875，
                # 多花 50 万以上），这是过配不是提档。
                nmin = min((s.ports or 0) for s in cand)
                cand = [s for s in cand if (s.ports or 0) == nmin]
                if TIER["level"] == "high":
                    best = max(cand, key=lambda s: (s.cost or s.price or 0))
                else:
                    best = min(cand, key=lambda s: (s.cost or s.price or 0))
            else:
                best = None
            note = f"{need} 口 GE" + ("、带 PoE" if poe else "") + "、PON 上行"
        elif k == "olt":
            # 光线路设备（OLT）：机框式，主机箱 + 电源模块，板卡按需另配（缺则标缺口）
            need_gpon = spec.get("gpon", 0)
            need_slots = spec.get("slots_biz", 0)
            need_cap = spec.get("sw_cap", 0)
            cand = [s for s in skus if "OLT" in (s.desc or "")]
            if need_cap:
                ok = [s for s in cand if (s.sw_cap or 0) >= need_cap]
                cand = ok or cand
            if need_gpon:
                ok = [s for s in cand if gpon_of(s.desc) >= need_gpon]
                cand = ok or cand
            if need_slots:
                ok = [s for s in cand if slots_of(s.desc) >= need_slots]
                if ok:
                    cand = ok
                else:
                    # 库内没有满足槽位数的机框时，取槽位最多的，而不是最便宜的。
                    # 案例7 清单要「业务板槽位 7 个」，库内最大 6 槽（MODEL-0181），
                    # 原逻辑回退全池按价格取，配成 3 槽的 MODEL-0180，比专家少一半槽位。
                    _mx = max((slots_of(s.desc) for s in cand), default=0)
                    cand = [s for s in cand if slots_of(s.desc) == _mx]
            best = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
            note = (f"OLT 主机箱，GPON≥{need_gpon:.0f}"
                    if need_gpon else "OLT 主机箱") if best else "OLT"
            # 机框式 OLT（MODEL-0180/7006M）：主机箱本身没有 PON 口，
            # 官网写「根据实际业务卡类型和数量确定」。报价单里确实有 PON 业务板
            # （MODEL-0159 / MODEL-0157），型号名里不含「PON」三个字母，
            # 旧判断只认型号名，误报「报价单内无 PON 业务板」——这是事实层错误，已纠正。
            need_up = spec.get("uplink_xs", 0)
            pon_cards = []
            for _m, _v in RAW.items():
                _d = _v.get("desc") or ""
                if not re.search(r"业务接口板|业务线卡|线卡", _d):
                    continue
                # 板必须写明适配这台机箱（7003M 只能插 MODEL-0155 系列，不能插 MODEL-0115 的板）
                if best.model not in _d:
                    continue
                _mp = re.search(r"(\d+)\s*个[^，。；]{0,26}?PON", _d)
                if not _mp:
                    continue
                _mx = re.search(r"固化\s*(\d+)\s*个\s*SFP\+", _d)
                pon_cards.append((_m, int(_mp.group(1)), int(_mx.group(1)) if _mx else 0,
                                  _v.get("cost") or 9e9))
            if best and pon_cards and (need_gpon or need_up):
                # 按「每块板能给多少 PON 口 / 多少万兆上行」算块数，取能覆盖需求的最便宜方案
                import math
                slots = CHASSIS.get(best.model, {}).get("slots") or 3
                _bd, _bn, _bu, _bc = min(
                    pon_cards,
                    key=lambda c: ((max(math.ceil((need_gpon or 1) / c[1]),
                                        math.ceil((need_up or 0) / c[2]) if c[2] else 99)
                                    * c[3]), c[3]))
                _nb = max(math.ceil((need_gpon or 1) / _bn),
                          math.ceil((need_up or 0) / _bu) if _bu else 0)
                _nb = max(1, _nb)
                _cut = _nb > slots
                _nb = min(_nb, slots)
                _gv, _uv = _bn * _nb, _bu * _nb
                _p = RAW[_bd]["price"] or 0
                _c = RAW[_bd]["cost"] or 0
                _tot = (best.price or 0) + _p * _nb
                _ctot = (best.cost or 0) + _c * _nb
                _note = f"OLT {best.model}（{_bd}×{_nb}）"
                _gp = []
                if need_gpon and _gv < need_gpon:
                    _gp.append(f"GPON 实配 {_gv} 个，清单要求 {need_gpon}")
                if need_up and _uv < need_up:
                    _gp.append(f"上行万兆实配 {_uv} 个，清单要求 {need_up}")
                if _cut:
                    _gp.append(f"机箱仅 {slots} 个业务槽，每块板 {_bu} 个万兆，"
                               f"插满也只有 {_uv} 个上行")
                # 单槽带宽：清单写「单槽位最大带宽 100G」。7003M 官方规格表只有整机交换容量
                # （51.2Tbps/201.6Tbps），**从未公布单槽带宽**；而能插的板卡最大只有
                # 「24 千兆 + 2 万兆」≈44G，推不出 100G。查不到就不算满足，如实标缺口。
                _msw = re.search(r"单槽位?\s*(?:最大)?带宽\s*[≥>]?\s*(\d+)\s*G", ln["feat"] or "")
                if _msw:
                    _need_slot = int(_msw.group(1))
                    _phys = _bn * 1 + _bu * 10   # 每块板千兆口按 1G、万兆口按 10G 折
                    _gp.append(f"清单要求单槽带宽 ≥{_need_slot}G，官方规格未公布该指标，"
                               f"无法证实；按可插板卡实算单板带宽约 {_phys}G，需向厂家确认")
                # 主控 1+1：7003M 三个槽里没有独立主控槽，1 号槽由业务板兼作主控，
                # 主控本身不具备冗余能力。清单写「主控板、交换板、电源板 1+1 冗余」时不满足。
                if re.search(r"主控板?[、,和及].{0,12}1\s*\+\s*1|主控.{0,6}1\s*\+\s*1", ln["feat"] or ""):
                    if not CHASSIS.get(best.model, {}).get("cm"):
                        _gp.append("清单要求主控板 1+1 冗余，本机框无独立主控槽（1 号槽业务板兼作主控），"
                                   "主控不具备冗余能力")
                # 直流供电 + 交流转直流模块：报价单内该机框只有交流电源型号
                if re.search(r"直流供电|直流电源|交流转直流", ln["feat"] or ""):
                    _gp.append("清单要求设备支持直流供电并配交流转直流模块，报价单内该机框仅交流电源型号，"
                               "直流方案需向厂家确认")
                if spec.get("slots_biz") and slots < spec["slots_biz"]:
                    _gp.append(f"[负偏离] 清单要求业务板槽位 {spec['slots_biz']} 个，"
                               f"实配 {slots} 个（BRAND机框最大 7006M 为 6 槽）")
                if _gp:
                    _note += "；" + "；".join(_gp)
                # 型号列只放型号，缺口说明放说明列：此前型号列被塞进整段说明，
                # Excel 里既读不出型号，也没法拿型号去和报价单对账。
                _mdl = f"{best.model}（{_bd}×{_nb}）"
                rows.append([rn, q, _mdl, _tot, _ctot, _tot * q, _ctot * q,
                             "组合：" + _note])
                psu = OLT_PSU.get(best.model)
                if psu and psu in RAW:
                    _pp, _pc = RAW[psu]["price"] or 0, RAW[psu]["cost"] or 0
                    rows.append(["OLT 电源模块(1+1 冗余)", q * 2, psu, _pp, _pc,
                                 _pp * q * 2, _pc * q * 2,
                                 f"{best.model} 每台配 2 个电源"])
                continue
            if best and need_gpon and gpon_of(best.desc or "") < need_gpon:
                gaps.append((rn, q, f"OLT {best.model} 为机框式，清单要求 GPON≥{need_gpon:.0f}，"
                                    "报价单内无可配 PON 业务板，实配 PON 口为 0，须另配业务板报价"))
        elif k == "fiber_conv":
            # 光电转换器（光纤收发器）：按电口数选，1 口机与 4 口机不能混。
            # 之前没有这条分支，清单里的「千兆单模光纤收发器」掉进 AP 分支，
            # 被配成 789 元的无线 AP（应为 80 元的光电转换器），属设备类型级错配。
            mp = re.search(r"(\d+)\s*[个口]\s*(?:10/100/1000|千兆)", ln["feat"] or "")
            need = int(mp.group(1)) if mp else 1
            cand = [x for x in skus if re.match(r"^MODEL-0399\d", x.model)]
            ok = [x for x in cand if (x.ports or 0) >= need]
            cand = ok or cand
            best = min(cand, key=lambda x: (x.cost or x.price or 0)) if cand else None
            note = f"{need} 电口 + 1 光口的光电转换器（成对使用：两端各 1 台）"
        elif k == "spl":
            # 分光器作为清单行出现时：按需要的下联路数选均分型
            mn = re.search(r"(\d+)\s*(?:路|出|分光)", ln["feat"] or "")
            need = int(mn.group(1)) if mn else 32
            cand = [x for x in skus if re.match(r"^PM-0061\d+-SC$", x.model)]
            best = None
            if cand:
                ok = [x for x in cand
                      if int(re.search(r"SPL(\d)(\d{2,3})", x.model).group(2)) >= need]
                best = min(ok or cand, key=lambda x: (x.cost or x.price or 0))
            note = f"下联 ≥{need} 路的均分型分光器"
        elif k == "bridge":
            txt = ln["feat"]
            short = bool(re.search(r"电梯|100\s*米|短距", txt))
            km = re.search(r"([\d.]+)\s*(?:KM|km|公里)", txt)
            dist = float(km.group(1)) * 1000 if km else (100 if short else 1000)
            cand = [x for x in skus if x.model.startswith(("PM-0013", "PM-0069"))]
            if short:
                cand = [x for x in cand if x.model.startswith("PM-0069")] or cand
            ok = [x for x in cand if bridge_km(x.desc) * 1000 >= dist]
            cand = ok or cand
            best = min(cand, key=lambda x: (x.cost or x.price or 0)) if cand else None
            note = f"无线网桥，覆盖距离≥{dist:.0f}米"
        elif k == "ac":
            cand = [s for s in skus if s.model.startswith("PM-0016") and line_ok(s, ent)]
            # 控制器必须管得下本方案的 AP 总数（D-276）。原先只取最便宜的，
            # AP 一多就管不下，现场加不进去。容量未知的按最保守处理，不入选。
            need_ap = max(1, ap_total)
            okc = [s for s in cand if (s.ac_cap or 0) >= need_ap]
            if okc:
                best = min(okc, key=lambda s: (s.cost or s.price or 0))
                note = f"无线控制器，可管 {best.ac_cap} 台 ≥ 本方案 AP {need_ap} 台"
            elif cand:
                big = max(cand, key=lambda s: (s.ac_cap or 0))
                best = big
                note = (f"[负偏离]本方案 AP {need_ap} 台，库内控制器最大可管 {big.ac_cap} 台，"
                        f"需多台堆叠或改用云管理")
            else:
                best = None
                note = ""
        elif k == "core":
            need = spec.get("sw_cap", 0)
            # 两种写法都要认：「≥24 个千兆 SFP」与「千兆SFP光口≥24」
            _f8 = ln["feat"] or ""
            # 三种写法都要认：「千兆SFP光口≥24」「≥24 个千兆 SFP」「4个SFP+光口 / 4 个复用 SFP 光口」
            m_sfp = (re.search(r"千兆\s*SFP\s*光?口?\s*[≥>]?\s*(\d+)", _f8, re.I)
                     or re.search(r"[≥>]?\s*(\d+)\s*个\s*千兆\s*SFP", _f8, re.I)
                     or re.search(r"(\d+)\s*个\s*(?:复用\s*)?(?:千兆\s*)?SFP\s*光?口", _f8, re.I))
            m_xs = (re.search(r"SFP\+\s*光?口\s*[≥>]?\s*(\d+)", _f8, re.I)
                    or re.search(r"[≥>]?\s*(\d+)\s*个\s*万兆\s*SFP\+", _f8, re.I)
                    or re.search(r"(\d+)\s*个\s*SFP\+", _f8, re.I))
            m_ge = (re.search(r"电口\s*[≥>]?\s*(\d+)", _f8, re.I)
                    or re.search(r"[≥>]?\s*(\d+)\s*个\s*千兆\s*电口", _f8, re.I)
                    or re.search(r"(\d+)\s*个\s*10/100/1000M", _f8, re.I))
            # 先用通用端口解析（认「24×10/100/1000BASE-T」「16×千兆电口」等写法），
            # 读不出来再退回上面的「口≥N」倒装写法。案例4 五行全靠这一步才读出端口。
            _pf = ports_from_feat(_f8)
            # 通用解析只要读出任何一个数，就以它为准，不得再回退正则。
            # 否则「4个复用SFP光口」会被 m_sfp 读成 4 个独立千兆光口（_pf["sfp"]=0 是有效值，
            # 用 or 回退就把它覆盖掉了），案例9 序号3 因此把 0 个 SFP 的 MODEL-0209 整批筛掉。
            _has_pf = any(_pf.values())
            need_sfp = _pf["sfp"] if _has_pf else (int(m_sfp.group(1)) if m_sfp else 0)
            need_xs = _pf["xs"] if _has_pf else (int(m_xs.group(1)) if m_xs else 0)
            need_ge = _pf["ge"] if _has_pf else (int(m_ge.group(1)) if m_ge else 0)
            deficit = ""
            combo = []
            _need_slots, _need_cm = 0, False
            _soft = ""
            # 先算槽位/主控要求：只有机箱式需求才谈得上「大容量」，盒式按端口物理上限判。
            _fx0 = ln["feat"] or ""
            _sr0 = (re.search(r"业务板[卡]?槽位?\s*数?\s*[：:≥>]?\s*(\d+)", _fx0)
                    or re.search(r"槽位?\s*数?\s*[≥>]\s*(\d+)", _fx0))
            _need_slots = int(_sr0.group(1)) if _sr0 else 0
            _need_cm = bool(re.search(r"主控\s*(?:引擎)?\s*[≥>]?\s*(?:2|二)|配置\s*双主控", _fx0))
            # 容量/包转发率超出该端口配置的物理上限 → 属标称口径，只当参考（用户 2026-12-06）。
            # 例：案例8 核心要 1.36T，而 24 千兆光 + 4 电 + 4 万兆的物理上限仅约 136G。
            if not (_need_slots or _need_cm):
                _phys = phys_cap_g(need_ge, need_sfp, need_xs)
                _physp = phys_pps_m(need_ge, need_sfp, need_xs)
                if need and _phys and need > _phys * 8:
                    _soft += (f"[负偏离] 交换容量：清单要求 ≥{need:.0f}G，"
                              f"超出该端口配置的物理上限（约 {_phys:.0f}G），按端口与上联要求配置")
                    need = 0
                if spec.get("pps") and _physp and spec["pps"] > _physp * 2.5:
                    _soft += (("；" if _soft else "") +
                              f"[负偏离] 包转发率：清单要求 ≥{spec['pps']:.0f}Mpps，"
                              f"超出线速上限（约 {_physp:.0f}Mpps），按端口与上联要求配置")
                    spec["pps"] = 0
            # 裸机箱不得作为成品（R-07）：只从盒式交换机里选
            # 机箱（CHASSIS 登记机型）不能混进盒式候选池：MODEL-0223 带 8 个 2.5G 口，
            # 会被当成「端口>0 的盒式机」参与比价，而它的成本远低于售价，
            # 比价时永远胜出，客户就被塞了一台 37,200 的机箱（案例4 AP 汇聚）。
            # 1U 需外配电源的机型（MODEL-0223 系列）不是机箱：它只是不带电源模块，本身是完整盒式交换机。
            # 早先一律排除，导致「要 16 个万兆口」时无候选，被迫降到 4 万兆 + 24 千兆（案例4 AP 汇聚），
            # 客户以为买到 16 个万兆口、实际插不上。真机箱（有主控或槽位≥2）仍排除。
            _TRUE_BOX = {m for m, _c in CHASSIS.items()
                         if _c.get("cm") or (_c.get("slots") or 0) >= 2}
            cand = [s for s in skus if s.fam == "交换机" and s.sw_cap and (s.ports or 0) > 0
                    and s.model not in _TRUE_BOX]

            def _tot(x):
                return max(x.ports or 0,
                           _count_ports(x.desc, "SFP") + _count_ports(x.desc, "XS"),
                           _count_ports(x.desc, "SFP"))

            cand = [s for s in cand if _tot(s) >= 20]
            cand = _lf(cand, ln["feat"])

            # 顺序：端口形态（光口）优先 → 容量 → 包转发率。形态不符机型直接不可用（如 48 电口机顶替 24 光口）。
            if need_sfp:
                sfp = [s for s in cand if _count_ports(s.desc, "SFP") >= need_sfp]
                if not sfp:
                    top = sorted(cand, key=lambda x: _count_ports(x.desc, "SFP"), reverse=True)[:5]
                    deficit += (f"[负偏离] 千兆光口：需求 ≥{need_sfp} 个，"
                                f"实配最多 {_count_ports(top[0].desc, 'SFP')} 个")
                    cand = top
                else:
                    cand = sfp
            if need_xs:
                xs = [s for s in cand if _count_ports(s.desc, "XS") >= need_xs]
                if not xs:
                    # 万兆口凑不够时，要按「光口形态」找最接近的，不能只数万兆口：
                    # 案例4 AP 汇聚要 16 个 SFP+ 光口，只比万兆数会把 48 个 2.5G 电口的
                    # MODEL-0214（6 万兆、零光口）选上来，形状完全不对。
                    # 千兆光口能插千兆模块接满 16 条链路，只是跑不到万兆，属可用的降配。
                    _fo = lambda x: _count_ports(x.desc, "XS") * 2 + _count_ports(x.desc, "SFP")
                    # 光口总数得先够：48 个 2.5G 电口的机型光口只有 6 个，接了 16 条上联，
                    # 形状不对就不该进候选（案例4 因此配成 5300-48MG6XS）。
                    _ft = [x for x in cand
                           if _count_ports(x.desc, "XS") + _count_ports(x.desc, "SFP") >= need_xs]
                    if _ft:
                        cand = _ft
                    top = sorted(cand, key=_fo, reverse=True)[:5]
                    # 文案里的数字必须取「最终候选里的最大值」，不能取排序第一名——
                    # 排序按光口数、最终按成本取，两者常不是同一台，会写出与型号对不上的数。
                    _mx_xs = max(_count_ports(x.desc, "XS") for x in cand)
                    _mx_sfp = max(_count_ports(x.desc, "SFP") for x in cand)
                    deficit += (f"[负偏离] SFP+ 万兆光口：需求 ≥{need_xs} 个，"
                                f"库内该端口档最多 {_mx_xs} 个万兆"
                                + (f" + {_mx_sfp} 个千兆光口" if _mx_sfp else "")
                                + "（无 16 口级盒式机；若必须全万兆，机箱可达但价高，"
                                  "现按端口与上联要求配置）")
                    cand = top
                else:
                    cand = xs
            if need_ge:
                _gt = lambda x: max(x.ports or 0, _count_ports(x.desc, "GT"))
                okg = [x for x in cand if _gt(x) >= need_ge]
                if okg:
                    # 满足档里取「电口最少」的那一档，避免 28 口需求被配成 48 口（过配+贵一倍）。
                    _mn = min(_gt(x) for x in okg)
                    # 若满足档明显过配、而库内存在缺口 ≤25% 的更贴近机型，允许降一档并如实标偏离。
                    # 案例9 序号3 要 28 个电口，库内只有 24 和 48：缺口 4（≤25%）比过配 20 更贴近，
                    # 用户当场确认该行应为 24 电的 MODEL-0209。
                    _near = sorted(cand, key=lambda x: abs(_gt(x) - need_ge))
                    _n = _near[0]
                    _gap = need_ge - _gt(_n)
                    if _gap > 0 and _gap <= need_ge * 0.25 and _gt(_n) < _mn:
                        cand = [x for x in cand if _gt(x) == _gt(_n)]
                        deficit += (f"[负偏离] 千兆电口：需求 ≥{need_ge} 个，实配 {_gt(_n)} 个"
                                    f"（差 {_gap} 个，再上一档为 {_mn} 口，过配且价高）")
                    else:
                        cand = [x for x in okg if _gt(x) == _mn]
                else:
                    # 电口凑不够时，必须收窄到「电口最多的那一档」再比价。
                    # 旧写法只记负偏离、不收窄，cand 原样留给后面的容量/包转发去筛，
                    # 案例9 序号3 因此把 24 电的 MODEL-0209 丢掉、选成 8 电的 5220。
                    _mx = max(_gt(x) for x in cand)
                    cand = [x for x in cand if _gt(x) == _mx]
                    deficit += (f"[负偏离] 千兆电口：需求 ≥{need_ge} 个，实配最多 {_mx} 个")
            if need and not [x for x in cand if (x.sw_cap or 0) >= need]:
                # 机箱池要认 CHASSIS 登记机型——它们自身常带少量电口（MODEL-0223 有 8 个 2.5G），
                # 只按「ports 为空」找会把唯一能满足大容量的机箱漏掉。
                chassis = [s2 for s2 in skus
                           if s2.fam == "交换机" and (s2.sw_cap or 0) >= need
                           and (not s2.ports or s2.model in CHASSIS)]
                # 清单若写明槽位数 / 主控数，机箱必须对得上：
                # 案例7 写「主控引擎≥2；整机业务板槽位数≥6」，3 槽无主控的 MODEL-0232
                # 因容量更便宜被选中，配出来跟清单对不上。
                # 三种写法都要认：「整机业务板槽位数≥6」「业务板卡槽位数：6」「≥6 个业务板槽位」
                _fx = ln["feat"] or ""
                _sreq = (re.search(r"业务板[卡]?槽位?\s*数?\s*[：:≥>]?\s*(\d+)", _fx)
                         or re.search(r"槽位?\s*数?\s*[≥>]\s*(\d+)", _fx))
                _need_slots = int(_sreq.group(1)) if _sreq else 0
                _need_cm = bool(re.search(r"主控\s*(?:引擎)?\s*[≥>]?\s*(?:2|二)|配置\s*双主控",
                                          ln["feat"] or ""))
                if _need_slots or _need_cm:
                    chassis = [c for c in chassis
                               if (_need_slots == 0
                                   or (CHASSIS.get(c.model) or {}).get("slots", 0) >= _need_slots)
                               and (not _need_cm
                                    or bool((CHASSIS.get(c.model) or {}).get("cm")))]
                if chassis:
                    # 容量只有机箱能达到：必须配成整机（机箱+业务板+主控+电源），严禁只报空壳。
                    # 同时比较「分件配置」与「厂家成套包」，取总价最低且端口满足的一套。
                    opts = []
                    for box in chassis:
                        parts, cgap = build_chassis(box.model, need_sfp, need_ge, need_xs,
                                                   parse_board_reqs(ln["feat"]))
                        if parts:
                            tot = (box.price or 0) + sum(
                                (RAW.get(m, {}).get("price") or 0) * n for m, n in parts)
                            ctot = (box.cost or 0) + sum(
                                (RAW.get(m, {}).get("cost") or 0) * n for m, n in parts)
                            # 明细按专家写法：PM-0037(MODEL-0132*1, MODEL-0138*2, …)
                            detail = f"{box.model}(" + ", ".join(
                                f"{m}*{n}" for m, n in parts) + ")"
                            opts.append((tot, ctot, detail, cgap))
                        # 套包不参与配单（D-295，用户 2026-12-06 当场确认）：
                        # 套包只是厂家的销售打包口径，配单必须按「机箱 + 业务板 + 主控 + 电源」分件配，
                        # 这样每一件的型号与数量都能对得上清单，也能过自洽校验。
                        # 之前把套包当候选按总价取低，会出现「套包4 组合」这种清单里根本对不上的交付行。
                    if opts:
                        tot, ctot, detail, cgap = min(opts, key=lambda x: x[1])
                        # 清单里的机箱级要求，报价单内没有对应型号的一律报缺口，不得默认「随机箱附带」
                        _extra = []
                        if re.search(r"监控板|独立监控", ln["feat"] or ""):
                            _extra.append("清单要求独立硬件监控板（1+1 备份），报价单内无该型号，"
                                          "需确认是否随机箱标配")
                        if re.search(r"风扇框\s*[≥>]?\s*\d|独立风扇框", ln["feat"] or ""):
                            _extra.append("清单要求独立风扇框 ≥2，报价单内无该型号，需确认是否随机箱标配")
                        if re.search(r"电源槽\s*位?\s*数?\s*[≥>]\s*(\d+)", ln["feat"] or ""):
                            _extra.append("清单要求电源槽位 >2（颗粒化电源），当前按 2 个电源核价，"
                                          "第三路电源与槽位费需确认")
                        if _extra:
                            cgap = "；".join([x for x in [cgap] + _extra if x])
                        combo.append((detail, tot, ctot, 0, cgap))
                        note = f"交换容量≥{need:.0f}G（机箱组合整机）"
                    else:
                        # 配不成整机就不出机箱：宁可标「无满足机型」，也绝不交付空壳
                        gaps.append((rn, q, f"库内无机型能满足该核心规格（需 ≥{need:.0f}G、"
                                            f"{need_sfp} 千兆光口/{need_ge} 电口/{need_xs} 万兆口）；"
                                            f"需向厂家单独询价，本行不出价"))
                        continue
            # 盒式机型路径（机箱能配整机时也保留，两者取低在下面统一比较）
            # 必须先按容量卡一道：上面只在「盒式全都不满足容量」时才走机箱分支，
            # 走完分支回来这里若不再筛，432G 的二层机就会以低价顶掉 598G 的三层机
            # （案例4 第 1 行清单明写「三层网管 598Gbps/222Mpps」，被配成 432G/108Mpps）。
            if need:
                _cap_ok = [x for x in cand if (x.sw_cap or 0) >= need]
                if _cap_ok:
                    cand = _cap_ok
                elif cand:
                    deficit += (("；" if deficit else "") + f"[负偏离] 交换容量：需求 ≥{need:.0f}G，"
                                f"实配最高 {max((x.sw_cap or 0) for x in cand):.0f}G")
            _pps_need = spec.get("pps") or 0
            # 官网包转发率常写成「148Mpps/222Mpps」（整机/满配两档），只取第一个值会把
            # 实际能达 222 的机型判成不满足。案例9 序号3 要 162Mpps，MODEL-0209
            # 首值 148 被误杀，只剩 5220-24SFP/8GT4XS（171Mpps、8 电口）。
            _spm = E.load_specs()
            _pps = lambda x: max(((_spm.get(x.model) or {}).get("pps_m") or 0),
                                 ((_spm.get(x.model) or {}).get("pps_m_full") or 0),
                                 pps_of(x.desc) or 0)
            if _pps_need:
                _pps_ok = [x for x in cand if _pps(x) >= _pps_need]
                if _pps_ok:
                    cand = _pps_ok
                elif cand:
                    deficit += (("；" if deficit else "") + f"[负偏离] 包转发率：需求 ≥{_pps_need:.0f}Mpps，"
                                f"实配最高 {max(_pps(x) for x in cand):.0f}Mpps")
            cand = [s for s in cand if line_ok(s, ent)]
            best = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
            # 复用口（光电二选一）也要如实比对：清单写「4 个复用 SFP 光口」而机型没有复用口时，
            # 用户要的这 4 个口就落空了，必须标偏离，不能只写字数好看的交换容量。
            if _pf["combo"]:
                _cb = _count_ports(best.desc, "COMBO") if best else 0
                if _cb < _pf["combo"]:
                    deficit += (f"[负偏离] 复用 SFP 光口：需求 {_pf['combo']} 个，实配 {_cb} 个")
            note = ((f"交换容量≥{need:.0f}G" if need else "")
                    + (f"、万兆光口≥{need_xs}" if need_xs else "")).strip("、")
            if _soft:
                note = (note + "；" + _soft) if note else _soft
            if deficit:
                note += "；" + deficit
            # 盒式与机箱组合取低。
            # 用户 2026-12-06：「交换容量/包转发率只当参考，差多少写偏离」。
            # 清单没有要求业务槽位/双主控时，机箱不是必须的——盒式更便宜就取盒式，
            # 容量差额如实写进偏离说明。案例8 核心要 1.36T，盒式最高 672G，
            # 按旧逻辑强行上 MODEL-0226 机箱（26,010/台），比 MODEL-0210/8GT4XS（14,380）多花一倍。
            if best and combo:
                # 比价一律用成本价（用户 2026-12-06 第三次重申，严厉禁止用售价）：
                # 选型、方案、内部比价的唯一口径是成本价；售价只出现在对外报价单上。
                # 机箱与盒式的取舍同样按成本比，不得改看售价。
                _cmin = min(c[2] for c in combo)
                _boxc = best.cost or best.price or 0
                _slot_locked = bool(_need_slots or _need_cm)
                if _boxc < _cmin and ((best.sw_cap or 0) >= need or not _slot_locked):
                    if (best.sw_cap or 0) < need:
                        _d = (f"[负偏离] 交换容量：需求 ≥{need:.0f}G，实配 {best.sw_cap:.0f}G"
                              f"（机箱可达，但单台贵 {_cmin - _boxc:,.0f} 元；"
                              f"按清单端口与上联要求配置）")
                        deficit += "；" + _d
                        note = (note + "；" + _d) if note else _d
                    combo = []
        elif k == "industrial":
            need = spec.get("sw_cap", 0)
            cand = [s for s in skus if s.fam == "交换机" and s.poe and s.ports and s.ports <= 8
                    and (mon or not E.is_low_power(s.model, s.desc, s.ports, s.poe_w))]
            cap_ok = [s for s in cand if (s.sw_cap or 0) >= need]
            ind = [s for s in cand if re.search(r"工业级|工业交换机|IP\s*[3-6]\d|PM-0039|导轨安装", s.model + s.desc)]
            both = [s for s in ind if s in cap_ok]
            if both:
                cand = both
            elif ind:
                cand = ind
                gaps.append((rn, q, f"库内无同时满足「工业级 + 交换容量≥{need:.0f}G」的机型；"
                                    f"已按工业级优先（实配容量的确是库内该口径最高档）；"
                                    f"4 口工业机标 128G 交换容量不符合产品常识（同系列 24 口机才 336G），"
                                    f"疑为清单笔误或套用了非工业机指标，建议按实际接入量确认后重核"))
            elif cap_ok:
                cand = cap_ok
                gaps.append((rn, q, "库内无工业级机型，暂按商用机配，需人工确认"))
            cand = [s for s in cand if line_ok(s, ent)]
            best = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
            # 工业机容量达不到时，缺口清单里虽有说明，但行内仍写「交换容量≥128G」= 假满足。
            # 案例6 要 128G、库内工业 PoE 最高只有 20G，看表的人根本发现不了。
            if best and need and (best.sw_cap or 0) < need:
                note = (f"工业 PoE；[负偏离] 交换容量：清单要求 ≥{need:.0f}G，"
                        f"实配 {best.sw_cap or 0:.0f}G（库内工业 PoE 机型最高 20G）")
            else:
                note = f"工业 PoE，交换容量≥{need:.0f}G"
        elif k == "poe":
            need = spec.get("sw_cap", 0)
            # 端口数从清单名称抽：「8+2口」「24+2口」「8口」都取第一个数（下行电口数）
            mp = re.search(r"(\d+)\s*(?:\+\s*\d+)?\s*口", rn)
            need_p = int(mp.group(1)) if mp else 24
            # 名称与规格口数冲突时以规格为准（取大者），并在备注里写明——
            # 案例1 名称写「12口接入层交换机POE」，规格却写「支持24个电口」；只按名称配 12 口，
            # 客户看规格会说配少了；只按 24 口配又不说明，客户看名称会说配多了、贵了。
            _name_p, _spec_p = need_p, ports_from_feat(ln["feat"])["ge"] or 0
            _p_conflict = ""
            if _name_p and _spec_p and _name_p != _spec_p:
                need_p = max(_name_p, _spec_p)
                _p_conflict = (f"清单名称写 {_name_p} 口、规格写 {_spec_p} 个电口，"
                               f"按规格 {_spec_p} 口配置")
            # 清单写明的「最大 PoE 功率 XXXW」是硬约束：整机供电预算不够就带不动摄像头
            # 写法有两类：带「功率」二字（PoE 功率 370W），或直接「最大支持 370W」。案例5
            # 第50行写「24口，最大支持370W」，只认前者时约束彻底丢失，180W 的机器也判成满足。
            mw = re.search(r"PoE.{0,6}?功率.{0,3}?(\d+)\s*W", ln["feat"] or "", re.I) \
                 or re.search(r"(?:最大)?支持\s*(\d+)\s*W", ln["feat"] or "", re.I)
            need_w = int(mw.group(1)) if mw else 0
            # 容量/包转发率超出该端口配置的物理上限 → 标称口径，只当参考（用户 2026-12-06）
            _soft3 = ""
            _spl3 = ports_from_feat(ln["feat"])["sfp"] or 0
            _p3 = phys_cap_g(need_p, _spl3, 0)
            _q3 = phys_pps_m(need_p, _spl3, 0)
            if need and _p3 and need > _p3 * 8:
                _soft3 += (f"[负偏离] 交换容量：清单要求 ≥{need:.0f}G，"
                           f"超出该端口配置的物理上限（约 {_p3:.0f}G），按端口与功率要求配置")
                need = 0
            # 包转发率同样超出该端口配置的线速上限 → 标称口径，只当参考。
            # 案例8 24 口千兆机要 126Mpps，线速上限约 42Mpps；不降级会挑到标称 144Mpps 的
            # 三层机 MODEL-0218（7,800），而 5,100 的 3000 端口功率都够，属过配。
            # 案例6 虽同样超线速，但清单要求 OSPF/静态路由，三层机是唯一解，不受此影响。
            if spec.get("pps") and _q3 and spec["pps"] > _q3 * 2.5:
                _soft3 += (("；" if _soft3 else "") +
                           f"[负偏离] 包转发率：清单要求 ≥{spec['pps']:.0f}Mpps，"
                           f"超出线速上限（约 {_q3:.0f}Mpps），按端口与功率要求配置")
                spec["pps"] = 0
            # 清单写明「全千兆」「千兆电口」时不能拿百兆机顶（MODEL-0666 24 口百兆 1,480 会误选）
            # 「千兆」的写法比想象中多：清单写「4 个千兆POE电口」时旧判据不认，
            # 于是百兆机（MODEL-0654 180 元）被选中——客户清单写千兆、拿到百兆，属硬错配。
            gb = bool(re.search(r"全千兆|千兆\s*(?:POE|PoE|poe)?\s*电口|千兆\s*(?:POE|PoE|poe)\s*(?:端口|口)"
                                r"|10/100/1000|\d+\s*个?\s*千兆", ln["feat"] or "", re.I))
            # 监控/安防单放宽低功率排除（用户 2026-12-06：8 口 80W 带 8 个摄像头够用）
            base = [s for s in skus if s.fam == "交换机" and s.poe and s.ports
                    and s.ports >= need_p
                    and (not gb or E.is_gbps_access(s.desc))
                    and (mon or not E.is_low_power(s.model, s.desc, s.ports, s.poe_w))]
            # D-234 准入（用户 2026-12-03）：上联只有固定光口、没有电口上联的机型，
            # 需求没写「走光纤上联」时不得进候选——现场没铺光纤就接不上，属拓扑不可搭建，
            # 不是扣分项。MODEL-0653 / MODEL-0659（内置 3km SC 单模、对端须反波长 BIDI）即此类。
            _ftxt = (ln["feat"] or "") + (rn or "")
            # D-234：MODEL-0651 只能给摄像头供电、不能带 AP。非监控场景直接不进候选——
            # 这是准入（能不能出现），不是偏离（差多少），不得以「已注明」代替排除。
            if not mon:
                _nc = [x for x in base if not E.camera_only_poe(x.model)]
                base = _nc
            if not re.search(r"光纤|光上联|光口上联|SC\s*上联|上联\s*SC|远距离", _ftxt, re.I):
                _nf = [x for x in base if not E.fiber_only_uplink(x)]
                if _nf:
                    base = _nf
            # 名称写「8+2 口」= 8 个下联 + 2 个上联：上联口数也是需求，不能只数下联。
            # 案例9 第一行 16 台「8+2 口 POE」曾被配成单上联机（1 个上联口），客户拿去接不了双上行。
            _mu = re.search(r"(\d+)\s*\+\s*(\d+)\s*口", rn or "")
            _need_up = int(_mu.group(2)) if _mu else 0
            if not _need_up:
                _mu2 = re.search(r"(\d+)\s*个[^。；]{0,6}?(?:千兆|万兆|2\.5G)?\s*上联", ln["feat"] or "")
                _need_up = int(_mu2.group(1)) if _mu2 else 0
            if _need_up:
                def _up_count(x):
                    _sfp = re.search(r"(\d+)\s*个?\s*(?:千兆|万兆|2\.5G|1G|10G)?\s*SFP", x.desc or "", re.I)
                    return max((x.ports or 0) - (E.poe_ports_of(x.desc, x.ports) or 0), 0) + (int(_sfp.group(1)) if _sfp else 0)
                _uk = [x for x in base if _up_count(x) >= _need_up]
                if _uk:
                    base = _uk
            if wants_management(ln["feat"]):
                _mg3 = [x for x in base if is_managed(x.desc)]
                if _mg3:
                    base = _mg3
            # 端口速率形态不过配：清单只写到千兆时，不该顺手配 2.5G / 万兆口的机型。
            # 案例8 8 口 POE 清单写「8 个千兆 POE + 2 个 1G SFP，包转发率≥100Mpps」——
            # 8 口千兆机的物理包转发率上限只有约 15Mpps（8×1.488 + 2×1.488），
            # 100Mpps 是标称口径，硬卡只会把 2.5G 的 3300（7,857）选上来，而 2,250 的千兆机够用。
            # 只排「2.5G 电口」这种真正的端口速率过配。带万兆上联的千兆接入机不能排：
            # 案例6 的 24 口 POE 要求 ERPS + 静态路由/RIP，满足它的是三层机 MODEL-0199
            # （24 千兆 + 2 万兆），按「万兆」一概排除会把三层需求降成二层，功能直接缺失。
            # 判据要落在「电口」上：3300 系列写「24个2.5G/1000M/100M/10M自适应电口」才算 2.5G 电口机；
            # 3120 写的「2个10G/2.5G/1G光口」是光口能力，不能当成端口过配（案例6 会被误排）。
            if not re.search(r"2\.5G[^。；，]{0,10}电口", ln["feat"] or "", re.I):
                _gm = [x for x in base if not re.search(r"2\.5G[^。；，]{0,10}电口", x.desc or "")]
                if _gm:
                    base = _gm
            pnote = ""
            # 清单要求三层能力（OSPF / 静态路由 / RIP）时，二层机再怎么便宜也不能顶：
            # 案例6 写「支持静态路由、RIP、RIPng、OSPF、OSPFv3」，二层 3000/3120 都不具备，
            # 库内 24 口 PoE 三层机只有 MODEL-0219（7,800，24 电 + 4 SFP + 370W + 396G）。
            # 这类是功能有无，不是指标高低，不能用「差多少写偏离」糊过去。
            if re.search(r"OSPF|静态路由|RIPng|RIP", ln["feat"] or "", re.I):
                _l3 = [x for x in base if "三层" in (x.desc or "")]
                if _l3:
                    base = _l3
            # 端口档先锁最接近档：8 口需求不得配 16/24 口（贵一倍）。
            # 旧写法只收到「2 倍以内」，8 口需求会把 16 口的 ES118 放进来，再按最低价取——
            # 案例8 因此配成 16 口弱网管机，而不是 8 电 + 2 上联的 MODEL-0184。
            _mn = min((s.ports for s in base if (s.ports or 0) >= need_p), default=0)
            if _mn:
                tight = [s for s in base if (s.ports or 0) <= max(_mn, need_p + 2)]
                if tight:
                    base = tight
            # 千兆 SFP 光口数是硬约束：案例8 24 口 POE 清单要 4 个 1G SFP，
            # 旧逻辑完全不校验，配成只有 2 个光口的 ES126GS-P-E（3,280），少 2 个口落空。
            _sfp_need = ports_from_feat(ln["feat"])["sfp"] or 0
            cand = base
            if _sfp_need:
                _spd = E.load_specs()
                def _psf(s):
                    _v = (_spd.get(s.model) or {}).get("sfp")
                    _n = 0 if (_v in (None, "不支持")) else spec_int(_v)
                    if not _n:
                        _m = re.search(r"(\d+)\s*个[^，。；]{0,6}SFP", s.desc or "")
                        _n = int(_m.group(1)) if _m else 0
                    return _n
                _oks = [x for x in cand if _psf(x) >= _sfp_need]
                if _oks:
                    cand = _oks
                elif cand:
                    _t = max(cand, key=_psf)
                    pnote += (f"；[负偏离] 千兆 SFP 光口：需求 ≥{_sfp_need} 个，"
                              f"库内该端口档最多 {_psf(_t)} 个")
            # 硬约束优先级：PoE 供电功率 > 交换容量。
            # 功率不够就带不动摄像头，属「设备废掉」级错误，不能为了满足容量而让步。
            if need_w:
                okw = [x for x in cand if (x.poe_w or 0) >= need_w]
                if okw:
                    cand = okw
                elif cand:
                    topw = max(cand, key=lambda x: (x.poe_w or 0))
                    # 升级为阻断（盲审风险 1）：PoE 功率不够 = 摄像头/AP 满载掉电，
                    # 属「设备废掉」级，不能只写一行「负偏离」然后照出单。
                    pnote += (f"；[阻断] PoE 功率：需求 ≥{need_w}W，"
                              f"库内最大仅 {topw.poe_w or 0:.0f}W，本行不得作为可交付方案")
                    cand = [topw]
            okc = [x for x in cand if (x.sw_cap or 0) >= need]
            if okc:
                cand = okc
            elif cand:
                # 无满足机型时不再挑「容量最高」（那会把更贵的一档顶上来）。
                # 用户 2026-12-06：容量只当参考，按端口与功率取最合适的便宜机型，差额写偏离。
                top = max(cand, key=lambda x: (x.sw_cap or 0))
                pnote += (f"；[负偏离] 交换容量：需求 ≥{need:.0f}G，"
                          f"库内同端口档最高 {top.sw_cap or 0:.0f}G（按端口与功率配置）")
            if spec.get("pps"):
                ok_pps = [s for s in cand if pps_of(s.desc) >= spec["pps"]]
                if ok_pps:
                    cand = ok_pps
                elif cand:
                    # 无满足机型时：先留「性能达需求 60% 以上」的，再从中取成本最低，
                    # 既不能因便宜选性能明显不够的，也不能为凑指标花 3 倍钱。
                    decent = [x for x in cand if pps_of(x.desc) >= spec["pps"] * 0.2]
                    pool = decent or cand
                    top = max(cand, key=lambda x: pps_of(x.desc))
                    pnote = (f"；[负偏离] 包转发率：需求 ≥{spec['pps']:.0f}Mpps，"
                             f"库内最高 {pps_of(top.desc):.0f}Mpps（无满足机型，按最接近档配置）")
                    cand = pool
            # 万兆口数此前完全没校验：案例1 要 4 个万兆，配成只带 2 个的 3120，
            # 表上却写着满足。库内有 3200-24GT4XS-P（24 电 + 4 万兆 + PoE，同容量），能配得上。
            _need_xs = ports_from_feat(ln["feat"])["xs"]
            if _need_xs:
                _sp = E.load_specs()
                _px = lambda s: spec_int((_sp.get(s.model) or {}).get("xs"))
                okx = [x for x in cand if _px(x) >= _need_xs]
                if okx:
                    cand = okx
                elif cand:
                    top = max(cand, key=_px)
                    pnote += (f"；[负偏离] 万兆光口：需求 ≥{_need_xs} 个，"
                              f"库内最高 {_px(top)} 个（无满足机型）")
            # 清单本行明写「企业级」时，这一行不能拿 SMB 弱网管机凑（案例8 出口交换机）。
            _lent = line_lent(ln, ent, lines)
            cand = _lf(cand, ln["feat"])
            cand = [s for s in cand if line_ok(s, _lent)]
            best = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
            note = ((f"≥{need_p} 口 PoE" + (f"，交换容量≥{need:.0f}G" if need else ""))
                    + (f"、包转发率≥{spec['pps']:.0f}Mpps" if spec.get("pps") else "") + pnote
                    + (("；" + _p_conflict) if _p_conflict else ""))
            if _soft3:
                note = (note + "；" + _soft3) if note else _soft3
        elif k == "switch":
            mp = re.search(r"(\d+)\s*口", rn)
            # 名称里没写口数时（案例4 只写「网络交换机」），必须回到规格里数端口，
            # 否则一律按 8 口配：16 口、48 口的行都会被配成 8 口机。
            _pf3 = ports_from_feat(ln["feat"])
            # 名称口数与规格电口数取大者：案例1「8口接入层交换机」名称写 8 口，
            # 规格却写「24 个 10/100/1000BASE-T 电口」，按名称配会配成 8 电口机（差 16 口）。
            need = max(int(mp.group(1)) if mp else 0, _pf3["ge"] or 0) or 8
            # 名称与规格口数冲突要在备注里写明：案例1「8口接入层交换机」名称 8 口、规格 24 电口，
            # 按规格配 24 口是对的，但客户照名称看会以为配多了、贵了，必须给出依据。
            _p_conflict = ""
            _name_p = int(mp.group(1)) if mp else 0
            _spec_p = _pf3["ge"] or 0
            if _name_p and _spec_p and _name_p != _spec_p:
                _p_conflict = (f"；清单名称写 {_name_p} 口、规格写 {_spec_p} 个电口，"
                               f"按规格 {_spec_p} 口配置")
            # 清单写明光口数量（「SFP+端口≥4」「4个1G SFP光口」）时是硬约束
            # 这里必须带 ≥ 号：清单「…SFP+端口 3.包括不仅限于…」里的 3 是条目编号，
            # 旧正则会把编号当光口数（案例1 因此误报「千兆光口要求 ≥3」）。
            ms = re.search(r"SFP\+?\s*(?:端口)?\s*[≥>]\s*(\d+)|(\d+)\s*个\s*(?:1G/10G|万兆|千兆)?\s*SFP", ln["feat"] or "", re.I)
            need_sfp = _pf3["sfp"] or (int(ms.group(1) or ms.group(2)) if ms else 0)
            # 万兆光口必须单独提：案例3 写「GE/10GE自适应以太网SFP+端口≥4」，
            # 要的是 4 个万兆口，混进千兆光口里就会让只带千兆 SFP 的机型顶上去（降档）。
            m_xr = re.search(r"SFP\+\s*(?:端口)?\s*[≥>]\s*(\d+)|(\d+)\s*个\s*(?:万兆|10G)\s*SFP\+", ln["feat"] or "", re.I)
            need_xr = _pf3["xs"] or (int(m_xr.group(1) or m_xr.group(2)) if m_xr else 0)
            # 容量/包转发率超出该端口配置的物理上限 → 标称口径，只当参考（用户 2026-12-06）
            _soft2 = ""
            _p2 = phys_cap_g(need, need_sfp, need_xr)
            _q2 = phys_pps_m(need, need_sfp, need_xr)
            _nc0 = spec.get("sw_cap") or 0
            _np0 = spec.get("pps") or 0
            if _nc0 and _p2 and _nc0 > _p2 * 8:
                _soft2 += (f"[负偏离] 交换容量：清单要求 ≥{_nc0:.0f}G，"
                           f"超出该端口配置的物理上限（约 {_p2:.0f}G），按端口与上联要求配置")
                spec["sw_cap"] = 0
            if _np0 and _q2 and _np0 > _q2 * 2.5:
                _soft2 += (("；" if _soft2 else "") +
                           f"[负偏离] 包转发率：清单要求 ≥{_np0:.0f}Mpps，"
                           f"超出线速上限（约 {_q2:.0f}Mpps），按端口与上联要求配置")
                spec["pps"] = 0
            # PoE 需求若走非 PoE 分支，会被直接配成不带供电的机型——D-390 已定「PoE 实配不足
            # 一律判死」，这里必须自己判：单点路径 name 只有「交换机」，kind_of 看不到 feat 里的
            # PoE 字样，所以 feat/name 出现 PoE 且不是「非POE/不带POE/无POE」即视为要 PoE。
            _poe_need = (bool(re.search(r"POE|PoE|poe", (ln["feat"] or "") + " " + (rn or "")))
                         and not re.search(r"非\s*POE|不带\s*POE|无\s*POE|不需\s*POE|不用\s*POE|不要\s*POE|别用\s*POE",
                                           (ln["feat"] or "") + " " + (rn or ""), re.I))
            # 速度档与形态此前只在池子里要求「千兆」，导致百兆需求（129/137/141/142 期望
            # ES05/MODEL-0647/ES105D/ES108D）永远选不到、2.5G 需求落到千兆机、机架需求配桌面塑壳。
            _feat_t = ln["feat"] or ""
            # 档位/形态/PoE 预算过滤只在单点路径启用（line_want 非 None）。
            # 整网路径若一并启用会动九案例金额（案例4 行内写「370W」原是机型能力描述，
            # 一旦当门槛就会换型、基线从 75,309 变 76,592）——改基线须用户拍板，不得静默。
            _single = line_want is not None
            _m_want = re.search(r"百兆|10/100M(?!0)", _feat_t, re.I)
            _want_100m = _single and bool(_m_want) and not re.search(r"千兆|10/100/1000", _feat_t, re.I)
            _want_25g = _single and bool(re.search(r"2\.5G", _feat_t, re.I))
            _no_rack = _single and bool(re.search(r"不(?:想|要|需|用)?(?:买|上|用)?\s*机柜|无需机架|不要机架|桌面安装|桌面摆放|不买机柜", _feat_t))
            _want_rack = _single and bool(re.search(r"机架|上架|19寸|导轨|机柜", _feat_t)) and not _no_rack
            _m_poe_w = re.search(r"PoE\s*(?:输出)?功率[^0-9]{0,10}([\d.]+)\s*W", _feat_t, re.I) if _single else None

            def _pick_ok(s):
                _d = s.desc or ""
                if _want_100m:
                    if not re.search(r"10/100M(?!0)", _d):
                        return False
                elif _want_25g:
                    if not re.search(r"2\.5G", _d):
                        return False
                elif not s.gbps:
                    return False
                if _want_rack and "机架" not in _d:
                    return False
                if _no_rack and "机架" in _d:
                    return False
                if _m_poe_w and (s.poe_w or 0) < float(_m_poe_w.group(1)):
                    return False
                return True

            cand = [s for s in skus if s.fam == "交换机" and s.ports and s.ports >= need
                    and (s.poe if _poe_need else not s.poe) and _pick_ok(s)]
            # 硬约束落空不得静默回退：池子空了要出缺口，不能拿不满足的机型顶上去。
            if not cand:
                gaps.append((rn, q, f"按本轮硬约束（端口≥{need}"
                                    f"{'、百兆' if _want_100m else ('、2.5G' if _want_25g else '、千兆')}"
                                    f"{'、机架式' if _want_rack else ''}"
                                    f"{'、PoE 输出≥' + _m_poe_w.group(1) + 'W' if _m_poe_w else ''}"
                                    f"）在报价单内无匹配成品，需人工确认或作为外购项"))
                continue
            # 非 PoE 交换分支同样要挡「上联只有固定 SC / PON 光口」的机型（D-234）：
            # NBF 光接入（ONU）实测曾混进 66 台普通交换候选池，只是被更便宜的铜交换机压住——
            # 靠价格不靠规则，换一份报价单就会漏出来。
            _f2 = (ln["feat"] or "") + (rn or "")
            if not re.search(r"光纤|光上联|光口上联|SC\s*上联|上联\s*SC|远距离|PON", _f2, re.I):
                _nf2 = [x for x in cand if not E.fiber_only_uplink(x)]
                cand = _nf2
            if wants_management(ln["feat"]):
                _mg = [x for x in cand if is_managed(x.desc)]
                if _mg:
                    cand = _mg
            # 有没有光口必须看官网端口数，不能看描述字符串：
            # 「48口千兆电口+2个千兆SFP」这种描述才带 SFP 字样，
            # 「二层非网管交换机，交换容量100Gbps…48口10/100/1000M」就不带，
            # 按描述过滤会把便宜的 48 口非网管机整批排除，只剩贵一倍的网管机。
            _spm = E.load_specs()

            def _op(s):
                d = _spm.get(s.model) or {}
                return spec_int(d.get("sfp")), spec_int(d.get("xs"))

            # 容量 / 包转发率必须硬校验，且排在端口之前：案例8 要 672G/120Mpps，
            # 旧逻辑只按「4 个千兆光口」筛，把 336G/92Mpps 的 3000 选了上来，
            # 而 5220-24GT4XS（672G/171Mpps、4 个 SFP+ 兼容千兆光）根本没被考虑。
            _cap = lambda s: ((_spm.get(s.model) or {}).get("cap_g") or s.sw_cap or 0)
            _pps = lambda s: ((_spm.get(s.model) or {}).get("pps_m") or pps_of(s.desc) or 0)
            _gap_x = ""
            if spec.get("sw_cap"):
                _nc = spec["sw_cap"]
                okc = [s for s in cand if _cap(s) >= _nc]
                if okc:
                    cand = okc
                elif cand:
                    _t = max(cand, key=_cap)
                    _gap_x += (f"；[负偏离] 交换容量：清单要求 ≥{_nc:.0f}G，"
                               f"库内最高 {_cap(_t):.0f}G")
            if spec.get("pps"):
                _np = spec["pps"]
                okp = [s for s in cand if _pps(s) >= _np]
                if okp:
                    cand = okp
                elif cand:
                    _t = max(cand, key=_pps)
                    _gap_x += (f"；[负偏离] 包转发率：清单要求 ≥{_np:.0f}Mpps，"
                               f"库内最高 {_pps(_t):.0f}Mpps")
            if need_xr:
                ok = [s for s in cand if _op(s)[1] >= need_xr]
                if ok:
                    cand = ok
                elif cand:
                    _t = max(cand, key=lambda s: _op(s)[1])
                    _gap_x += (f"；[负偏离] 万兆光口：清单要求 ≥{need_xr} 个，"
                               f"库内最大仅 {_op(_t)[1]} 个")
            if need_sfp and not need_xr:
                # 清单只写千兆 SFP、没要求万兆时，先把纯千兆光口机型挑出来：
                # 万兆 SFP+ 虽向下兼容，但那是多给一个档，价格高一倍（案例8 24 口接入
                # 因此配成 6,135 的 5220，而 2,440 的 3000 正好 24 电 + 4 千兆光）。
                _pure = [s for s in cand if _op(s)[0] >= need_sfp]
                if _pure:
                    cand = _pure
            if need_sfp:
                # 千兆光口与万兆光口合并判断：万兆 SFP+ 向下兼容千兆模块，两者都能插千兆光。
                # 旧写法先只认「纯千兆光口」，案例8 因此排掉 5220-24GT4XS（24 电 + 4 万兆、672G、
                # 1,488 元），反而选了 48 口的 5100（6,000 元）——既过配又贵 4 倍。
                ok = [s for s in cand if _op(s)[0] + _op(s)[1] >= need_sfp]
                if ok:
                    cand = ok
                    if not any(_op(s)[0] >= need_sfp for s in ok):
                        _gap_x += (f"；清单要 {need_sfp} 个千兆 SFP 光口，"
                                   f"库内按万兆 SFP+ 口向下兼容配置（口数满足，速率高一档）")
                elif cand:
                    _t = max(cand, key=lambda s: _op(s)[0] + _op(s)[1])
                    _gap_x += (f"；[负偏离] 光口：清单要求 ≥{need_sfp} 个，"
                               f"库内最大仅 {_op(_t)[0] + _op(_t)[1]} 个")
            if not need_sfp and not need_xr:
                cand = [s for s in cand if sum(_op(s)) > 0] or cand
            # 清单本行明写「企业级」时，这一行不能拿 SMB 弱网管机凑（案例8 出口交换机）。
            _lent = line_lent(ln, ent, lines)
            cand = _lf(cand, ln["feat"])
            cand = [s for s in cand if line_ok(s, _lent)]
            best = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
            note = (f"≥{need} 口千兆"
                    + (f"，SFP 光口≥{need_sfp}" if need_sfp else "")
                    + (f"，万兆光口≥{need_xr}" if need_xr else "")) + _gap_x + _p_conflict
            if _soft2:
                note = (note + "；" + _soft2) if note else _soft2
        elif k == "firewall":
            need = spec.get("fw_gbps", 0)
            _fw_lic = None   # (要加的性能授权个数, 授权价格行)，见下方「升档+性能授权」
            # 清单常把接口数写在吞吐之前（案例7：千兆电口≥12、千兆光口≥8、万兆光口≥4）。
            # 只比吞吐会选出 8 电 2 光 2 万兆的 NBW7000-05，接口差一大截还自认「偏离仅在吞吐」。
            _ft = ln["feat"]

            def _need(pat):
                m = re.search(pat, _ft)
                return int(m.group(1)) if m else 0

            need_ge = _need(r"千兆电口\s*[≥>]?=?\s*(\d+)")
            need_sfp = _need(r"千兆光口\s*[≥>]?=?\s*(\d+)")
            need_xs = _need(r"万兆光口\s*[≥>]?=?\s*(\d+)")

            def _ports(d):
                d = d or ""
                def g(pat):
                    m = re.search(pat, d)
                    return int(m.group(1)) if m else 0
                return (g(r"(\d+)\s*个千兆电口") + g(r"(\d+)\s*个10/100/1000"),
                        g(r"(\d+)\s*个千兆光口"),
                        g(r"(\d+)\s*个万兆光口"))

            pool = [s for s in skus if s.fam == "防火墙" and line_ok(s, ent)]
            # 吞吐为空按 0 参与比较，但排序时优先有实测值的；库内吞吐普遍缺失（10 台有 5 台空），
            # 若直接要求「有值且≥需求」，清单写 10G 时会整类无满足并被误报成「未识别设备」。
            good = [s for s in pool if (s.fw_gbps or 0) >= need and need > 0]
            if need_ge or need_sfp or need_xs:
                def _fit(s):
                    ge, sfp, xs = _ports(s.desc)
                    hill = ((ge >= need_ge) + (sfp >= need_sfp) + (xs >= need_xs)
                            + ((s.fw_gbps or 0) >= need and need > 0))
                    return (-hill, s.cost or s.price or 9e9)
                best = min(pool, key=_fit) if pool else None
                _bad = []
                if best:
                    ge, sfp, xs = _ports(best.desc)
                    if need_ge and ge < need_ge:
                        _bad.append(f"千兆电口 {ge}<{need_ge}")
                    if need_sfp and sfp < need_sfp:
                        _bad.append(f"千兆光口 {sfp}<{need_sfp}")
                    if need_xs and xs < need_xs:
                        _bad.append(f"万兆光口 {xs}<{need_xs}")
                    if need and (best.fw_gbps or 0) < need:
                        _bad.append(f"吞吐 {best.fw_gbps or 0}G<{need:.0f}G")
                note = ("[负偏离]" + "、".join(_bad) + "，需扩展接口板或上更高档，需人工确认"
                        if _bad else f"接口与吞吐均满足（≥{need:.0f}G）")
            elif good:
                best = min(good, key=lambda s: (s.cost or s.price or 0))
                note = f"吞吐≥{need:.0f}G"
            else:
                # 无满足时的两条路（用户 2026-12-07 选择窗拍板：能真满足就自动补足）：
                # ① 升档 + 加 1G 性能授权能达标的，直接按补足方案出；② 补足也做不到，才标负偏离。
                _ext = None
                if need > 0 and pool:
                    for _s in pool:
                        _base = _s.fw_gbps or 0
                        if _base >= need:
                            continue
                        _lic = RAW.get(f"{_s.model}-1G-LIC")
                        if not _lic:
                            continue
                        _mm = re.search(r"最大(?:可扩展|可支持|可扩)[^0-9]{0,6}(\d+(?:\.\d+)?)\s*G",
                                        _s.desc or "")
                        # 官网没写扩展上限就按「默认 + 6G」保守估，不无限叠授权
                        _cap = float(_mm.group(1)) if _mm else _base + 6
                        _gap_g = need - _base
                        _n = int(_gap_g) + (1 if _gap_g > int(_gap_g) else 0)
                        if _n <= 0 or _base + _n > _cap + 1e-6:
                            continue
                        _cc = (_s.cost or 0) + _n * (_lic["cost"] or 0)
                        if _ext is None or _cc < _ext[1]:
                            _ext = (_s, _cc, _n, _lic)
                if _ext:
                    best, _cc, _n, _lic = _ext
                    _fw_lic = (_n, _lic)
                    note = (f"吞吐：{best.fw_gbps or 0}G + {_n} 个 1G 性能授权 = "
                            f"{(best.fw_gbps or 0) + _n:.0f}G，满足清单 ≥{need:.0f}G")
                elif need > 0:
                    # 补足也做不到：不得声称「库内最高」（库内 NBW7000-10 默认 6G 可扩至 15G，
                    # 早先写「库内最高 7.0G」是假陈述），只如实说本档不足。
                    ranked = sorted(pool, key=lambda _s: -(_s.fw_gbps or 0))
                    best = ranked[0] if ranked else None
                    # N-113-2（第 113 轮 T12）：候选池为空时 best 是 None，原先直接取
                    # best.fw_gbps 会 AttributeError——选择链自检因此一直是崩的（既有债）。
                    if best is None:
                        note = (
                            f"[负偏离]清单要求吞吐≥{need:.0f}G，候选池为空，本档无法满足，"
                            "需改方案或外购高配"
                        )
                    else:
                        note = (f"[负偏离]清单要求吞吐≥{need:.0f}G，本方案 {best.fw_gbps or 0}G"
                                f"（{best.model}）不足，升档加授权也达不到，需改方案或外购高配")
                else:
                    # 清单没写吞吐要求时，取中位档而不是最高档：按最高档选会系统性过配
                    by_cost = sorted(pool, key=lambda _s: (_s.cost or _s.price or 0))
                    best = by_cost[len(by_cost) // 2] if by_cost else None
                    note = "清单未给可核吞吐，按库内中位档推定，档次需人工确认"
            if best is not None and not best.fw_gbps:
                note = (note + "；该型号官网吞吐未入库，价按档位推定").strip("；")
        elif k == "uac":
            # 上网行为管理（UAC）：清单案例7 要求「≥1U、12GE+12SFP、上网行为审计/URL审计」。
            # 此前无此分类，整行 0 元漏配；库内有 U3100(6GE+2SFP+2×10G) / U3210(6GE+2×10G)，
            # 均不满足 12GE+12SFP，须出价并标负偏离，不得静默不配。
            need_ge = spec.get("uac_ge", 0)
            need_sfp = spec.get("uac_sfp", 0)
            pool = [s for s in skus if "UAC" in (s.model or "") and "LIS" not in s.model
                    and "-LIC" not in s.model and line_ok(s, ent)]
            if pool:
                by_cost = sorted(pool, key=lambda s: (s.cost or s.price or 0))
                best = by_cost[0]
                note = "上网行为管理主机，含应用识别+URL库"
                if need_ge or need_sfp:
                    # 报价单内 UAC 只有 U3100（6 电 + 2 千兆光 + 2 万兆）与 U3210（6 电 + 2 万兆），
                    # 接口数全部达不到清单要求。把差额算出来，让人一眼看懂差多少。
                    _dg = re.search(r"(\d+)\s*个\s*10/100/1000BASE-T", best.desc or "") or \
                          re.search(r"(\d+)\s*个?\s*千兆电口", best.desc or "")
                    _ds = re.search(r"(\d+)\s*个?\s*1GE\s*SPF", best.desc or "", re.I)
                    _dx = re.search(r"(\d+)\s*个?\s*10GE\s*SPF", best.desc or "", re.I)
                    _have_ge = int(_dg.group(1)) if _dg else 0
                    _have_sfp = (int(_ds.group(1)) if _ds else 0) + (int(_dx.group(1)) if _dx else 0)
                    note = (f"[负偏离]清单要求 {need_ge:.0f}GE+{need_sfp:.0f}SFP，"
                            f"库内最大 {best.model} 实为 {_have_ge} 电 + {_have_sfp} 光，"
                            f"缺 {max(0, need_ge - _have_ge):.0f} 电 + {max(0, need_sfp - _have_sfp):.0f} 光；"
                            f"报价单内无更大接口数型号，需人工确认")
            else:
                best = None
                note = "库内无上网行为管理设备"
        elif k == "log_audit":
            # 日志审计平台：库内 PM-0003 500E-C（38,388，20 监控节点，可扩至 100）
            pool = [s for s in skus if "BDS" in (s.model or "") and "LIS" not in s.model]
            best = min(pool, key=lambda s: (s.cost or s.price or 0)) if pool else None
            note = ("日志审计平台，含 20 监控节点，按库内规格，节点数需按实际资产核对"
                    if best else "库内无日志审计设备")
        elif k == "scene":
            gaps.append((rn, q, f"楼宇/机电自控类设备（{rn}），不属于网络设备供货范围，需另行采购或由弱电专业分包"))
            continue
        elif k == "router":
            # 无线需求必须先算：无线网关在库里普遍是 5 口小机（EG105GW-E / EG205GW），
            # 一律按 ≥6 口初筛会把它们全剔掉，导致「带无线」直接空池（第 41 轮实测）。
            _wifi_txt = rn + " " + (ln["feat"] or "")
            # 无线需求走矩阵判定（否定前缀族 / 语序 / 正向动词 × 对象），见 gw_wifi_need。
            _need_wifi, _wifi_neg = gw_wifi_need(_wifi_txt)
            _why_w = gw_wifi_ambiguous_reason(_wifi_txt)
            if not _need_wifi and _why_w and _why_w != "bare":
                # 判不出「无线覆盖」的责任方：按不需要射频处理，但必须让人看见。
                # 第 67 轮 B-67-2：文案只按真实原因取，不再说句子里没有的事，也不再替客户
                # 断言「覆盖由 AP 承担」。这句「已按不带射频处理」只是复述本工具的动作。
                gaps.append((rn, q, f"说明（非缺口）：{_WIFI_WHY[_why_w]}；"
                                    "已按不带射频处理，请与客户确认后重跑"))
            elif _need_wifi and _why_w in ("medium", "bare", "partial_neg"):
                # R-65-4 的披露过去只在 need=False 分支被消费，端到端看不见；
                # 这里补一条 need=True 的说明，只陈述事实（未写介质、按无线处理）。
                gaps.append((rn, q, f"说明（非缺口）：{_WIFI_WHY[_why_w]}；请与客户确认"))
            # 上限要先算：初筛下限要按「有没有上限」分档，否则「≤8 选最接近的 6 口」选不出来。
            _pfr = ports_from_feat(ln["feat"] or "")
            _need_le_pre = _pfr.get("le") or 0
            _min_ports = 4 if _need_wifi else (5 if _need_le_pre else 6)
            cand = [s for s in skus if s.fam in ("网关", "路由器")
                    and (s.ports or 0) >= _min_ports]
            # 清单常不写带机量；按本表 AP 总数推算整网终端，避免小马拉大车
            need_c = max(200, est_clients)
            if spec.get("rt_clients"):
                need_c = int(spec["rt_clients"])
            else:
                need_c = int(round(need_c * 0.9))
            # 名称/规格里写死的口数 / PoE 是硬约束（案例2「10口全千兆PoE一体化路由器」）。
            _mp = (re.search(r"(\d+)\s*口", rn)
                   or re.search(r"(\d+)\s*个\s*(?:千兆|10/100/1000|GE|百兆)", rn + " " + (ln["feat"] or ""), re.I))
            _need_p = int(_mp.group(1)) if _mp else 0
            # 名称里的「10口」与描述里的「整机带10个千兆以太网口」是同一件事，
            # 直接取 ports_from_feat 会两者相加（案例2 读出 20 口）。优先取「整机 N 个」。
            _p_tot = re.search(r"整机(?:带|共|配|含)?\s*(\d+)\s*个", ln["feat"] or "")
            _ge = int(_p_tot.group(1)) if _p_tot else (_pfr["ge"] or 0)
            _need_p = max(_need_p, _ge)
            _need_le = _pfr.get("le") or 0
            _need_le_sfp = _pfr.get("le_sfp") or 0
            _need_xs = _pfr["xs"] or 0
            _need_sfp = _pfr["sfp"] or 0
            _need_poe = bool(re.search(r"PoE", rn + " " + (ln["feat"] or ""), re.I))
            # 六类几何硬约束一律合取式：落空即空池，由下面的守卫出缺口。
            # 旧写法「有结果才替换、空则保留旧池」会让守卫永远等不到空池（第 39/40 轮）。
            if _need_p:
                cand = [s for s in cand if (s.ports or 0) >= _need_p]
            if _need_le:
                cand = [s for s in cand if (s.ports or 0) <= _need_le]
            if _need_xs:
                cand = [s for s in cand if _count_ports(s.desc, "XS") >= _need_xs]
            if _need_sfp:
                # 万兆与千兆光都要时是两条约束，不能 elif 二选一（第 41 轮 A1 实测）。
                cand = [s for s in cand
                        if _count_ports(s.desc, "SFP") + _count_ports(s.desc, "XS") >= _need_sfp]
            if _need_le_sfp:
                cand = [s for s in cand
                        if _count_ports(s.desc, "SFP") + _count_ports(s.desc, "XS") <= _need_le_sfp]
            if _need_poe:
                cand = [s for s in cand if s.poe]
            if _need_wifi:
                # s.wifi 是「描述里最大的 Mbps 数字」，对网关常常是**宽带带宽**不是无线速率
                # （EG310XS-E 写「最大支持4000Mbps宽带」，一个射频都没有）。必须按真实射频判。
                cand = [s for s in cand if _gw_has_wifi(s)]
            # 速率只认无线语境（无线速率 / Wi-Fi 速率 / 接入速率），
            # 「转发速率 10Gbps」「吞吐速率」不得扫进来（第 41 轮 B1 实测被写成「无线速率≥10000Mbps」）。
            _need_rate = 0.0
            _m_rate = (re.search(r"(?:无线|Wi-?Fi|WLAN)[^，。；;,]{0,12}?([\d.]+)\s*([GM])bps", _wifi_txt, re.I)
                       or re.search(r"([\d.]+)\s*([GM])bps[^，。；;,]{0,8}?(?:无线|Wi-?Fi)", _wifi_txt, re.I))
            if _m_rate and not _wifi_neg:
                _need_rate = float(_m_rate.group(1)) * (1000 if _m_rate.group(2).upper() == "G" else 1)
                cand = [s for s in cand if _gw_wifi_rate(s) >= _need_rate]
            # 几何硬约束全落空时不得静默回退旧池——与交换机分支保持对称（第 38 轮 §四.2）。
            if not cand and (_need_p or _need_le or _need_le_sfp or _need_xs or _need_sfp
                             or _need_wifi or _need_poe or _need_rate):
                gaps.append((rn, q, f"按硬约束（端口≥{_need_p}"
                                    f"{'、端口≤' + str(_need_le) if _need_le else ''}"
                                    f"{'、光口≤' + str(_need_le_sfp) if _need_le_sfp else ''}"
                                    f"{'、万兆光口≥' + str(_need_xs) if _need_xs else ''}"
                                    f"{'、千兆光口≥' + str(_need_sfp) if _need_sfp else ''}"
                                    f"{'、需 PoE' if _need_poe else ''}"
                                    f"{'、需无线' if _need_wifi else ''}"
                                    f"{'、无线速率≥' + (f'{_need_rate:.0f}Mbps') if _need_rate else ''}"
                                    f"）在报价单内无匹配网关/路由器成品，需人工确认或作为外购项"))
                continue
            cand = [s for s in cand if line_ok(s, ent)]
            ok = [s for s in cand if (s.capacity or 0) >= need_c]
            _over = ""
            if not ok and cand:
                # 需求超出库内最大带机量：取带机量最大的一台并标缺口，
                # 不能退回「最便宜」——那会配一台带机 100 的网关去扛 2500 个终端。
                top = max(cand, key=lambda s: (s.capacity or 0))
                pool = [s for s in cand if (s.capacity or 0) >= (top.capacity or 0) * 0.95]
                _over = (f"[缺口] 整网约 {need_c} 台终端，库内单机最大带机 {top.capacity or 0} 台，"
                         f"单台不够，需按多台出口或旁挂扩展")
            else:
                pool = ok or cand
            # 缺规格时的默认档位（D-331，用户 2026-12-06 拍板「按中位档配」）：
            # 此前一律取最便宜（案例5 配 N7204-E 7,030，专家按工程习惯配 N7508-E 28,600，
            # 整案零重合）。改为在满足带机量的候选里取价格中位档，既不压最低配也不顶配。
            # 清单已写死带宽/带机量/口数/PoE 时属于明确需求，仍按「最低满足」走，不抬价。
            _hard = bool(spec.get("rt_gbps") or spec.get("rt_clients") or _need_p or _need_poe or _need_le)
            if _need_le and pool:
                # 用户 2026-12-07 口径：写「不超过 N 口」时，取不超过 N 里**最接近 N** 的档位
                # （例：少于 8 个 → 选 6 口，而不是随便挑一台更小的，也不是挑 8 口）。
                # 同口数再按成本最低。
                best = max(pool, key=lambda s: ((s.ports or 0), -(s.cost or s.price or 0)))
            elif _hard:
                best = min(pool, key=lambda s: (s.cost or s.price or 0)) if pool else None
            else:
                # 档位一律按**成本价**排序取值（D-257：售价只作参考列，不参与任何选型比价）。
                # 用售价排序会把档位判偏：案例5 售价中位落在 N7406-E(19,800)，成本中位却是
                # N7508-E(5,660)——售价里高毛利的机型会被误当成「中档」。
                def _c(s):
                    return s.cost or s.price or 0
                by_c = sorted(pool, key=_c)
                if by_c:
                    # 档位一律取**成本中位**（用户 2026-12-07 拍板：案例1 也按成本中位）。
                    # 原「整案高配就取最高档」（案例1 曾配 N7820-EA 76,600）已取消——
                    # 整案档位由骨架机型承担，出口路由器缺规格时按中位档即可，不顶配。
                    mid = by_c[len(by_c) // 2]
                    band = [x for x in by_c if abs(_c(x) - _c(mid)) <= _c(mid) * 0.15]
                    best = min(band, key=_c)
                else:
                    best = None
            _np = best.ports or 0 if best is not None else 0
            _nf = (_count_ports(best.desc, "SFP") + _count_ports(best.desc, "XS")) if best is not None else 0
            note = f"{_np} 电 + {_nf} 光；带机≥{need_c} 台（按 {ap_total} 个 AP 估算）"
            if _need_le and best is not None:
                # 上限只做「不超」，没做「范围内取最小」：库内 6 口以下多为小机，
                # 初筛下限 6 口会把它们挡在外面，落到 8 口企业级时会显得过配，如实标注。
                note += (f"；按清单端口上限 ≤{_need_le} 口选取，实选 {best.ports or 0} 口"
                         f"（库内 {_min_ports} 口以下机型不纳入出口候选，如点位少于 {_min_ports} 个请人工确认是否降档）")
            if _over:
                note += "；" + _over
            if not _hard:
                note += "；缺规格按中位档推定"
        elif k == "cpe":
            # 家用/消费级路由器：档次与企业方案不匹配，明确不纳入，不得静默配成企业网关
            gaps.append((rn, q, "清单项为家用消费级路由器（MODEL-0390 系列），与企业方案档次不匹配；"
                                "如确需该位置，请指定企业级出口设备型号"))
            continue
        elif k == "ap":
            # 「整机最大接入速率2.976Gbps」「整机速率≥1.2Gbps」两种写法都认，
            # 只认前者会让自然语言方案里的速率门槛失效，把 Wi-Fi 5 档配成 Wi-Fi 6 机器。
            # 2026-12-07 D-392：只认 "Gbps" 会漏掉「不能低于 1167Mbps」这类最常见写法，
            # 门槛退回默认 2900 就把人工会选的面板机全筛掉、静默改配吸顶机。
            # 现同时认 Gbps / Mbps，并允许中间夹「不能低于 / 不小于 / 至少」等措辞。
            m = re.search(r"整机(?:最大)?(?:无线)?(?:接入)?速率[^\d]{0,10}([\d.]+)\s*([GM])bps",
                          ln["feat"] or "", re.I)
            if m:
                need = float(m.group(1)) * (1000 if m.group(2).upper() == "G" else 1)
            else:
                need = 2900
            want_panel = bool(re.search(r"面板|墙面", rn + ln["feat"]))
            # 用户 2026-12-06 拍板（案例7 复查）：跟着清单走——只有清单明确写了
            # 「光纤到 AP / 光口 / 光电复合缆 / 光 AP」才用光 AP（APF）。
            # 仅凭「项目里有 OLT / 光单元」就推断 AP 走光，会和 ONU 的 PoE 口功能重复：
            # 案例7 已有 154 台带 PoE 的 ONU，289 台 AP 再走光口，整案多花约 50 万。
            is_gpon = bool(re.search(
                r"光纤到\s*AP|AP\s*光口|光口上联|光电复合缆|光\s*AP|PON\s*直连",
                ln["feat"] + " " + rn, re.I))
            cand = [s for s in skus if s.fam == "AP" and s.wifi and s.wifi >= need
                    and s.line != "易光" and s.panel == want_panel]
            # 天线方向是能力，不是空气（D-235 / plans/016）：需求写「定向 / 全向 / 方向可切换」时，
            # 只能从能力表标 switchable 的机型里选。以前这个字段一次都没被读过——
            # RAP7361(H)/7371(H) 的「全向定向可切换」在配单里等于不存在。
            if re.search(r"定向|全向|天线方向|方向可调|方向切换|波束", ln["feat"] or ""):
                _sw = [x for x in cand if E.antenna_pattern(x.model) == "switchable"]
                if _sw:
                    cand = _sw
                elif cand:
                    gaps.append((rn, q, "库内无可切换天线方向的机型，按普通 AP 配置，需人工确认"))
            if is_gpon:
                # 用户 2026-12-06：全光项目优先光 AP（APF，直接接光纤，不经光单元转接）
                apf = [s for s in skus if "APF" in s.model and s.wifi and s.wifi >= need]
                if apf:
                    # APF1261 为 86 面板式，APF2261 为放装/吸顶式
                    pick_panel = [x for x in apf if "1261" in x.model]
                    pick_ceil = [x for x in apf if "2261" in x.model]
                    cand = (pick_panel if want_panel else pick_ceil) or apf
            # 立杆 / 室外安装直接换室外款，不再「先按室内配、只写一句缺口」。
            # 库内有 PM-0007(E)（室外 Wi-Fi6，1 千兆 LAN + 1 千兆光口，成本 1,111）。
            _smb_exempt = False
            if re.search(r"立杆|室外|防水|户外", rn + ln["feat"]):
                _out = [s for s in skus if s.fam == "AP" and "室外" in (s.desc or "")
                        and s.wifi and s.wifi >= need and s.line != "易光"]
                if _out:
                    cand = _out
                    # 库内室外 AP 只有 SMB 系列（PM-0007）。企业级排除规则是为整网档次，
                    # 不应把唯一可用的室外机型排除到「配不出来」，此处例外并保留说明。
                    _smb_exempt = True
                else:
                    gaps.append((rn, q, "清单要求立杆/室外安装，库内无满足速率的室外 AP，"
                                        "已暂按室内型配，需确认是否加装防护箱"))
            # 用户 2026-12-06 拍板：企业级排除 SMB 只管「整网骨架」（核心/汇聚/接入/OLT），
            # 末端 AP 例外放 SMB 线。案例7 清单 266 台吸顶 AP，专家配 PM-0006(E)，
            # 排除 SMB 后被迫配 RAP2261（2,250/台），266 台虚高约 39 万。
            cand = _lf(cand, ln["feat"])
            _mg = re.search(r"Wi-?Fi\s*([567])", ln["feat"] or "", re.I)
            if _mg:
                _gen = [s for s in cand if wifi_gen(s.desc) == int(_mg.group(1))]
                if _gen:
                    cand = _gen
                else:
                    note_gen = f"库内无 Wi-Fi {_mg.group(1)} 机型，已按最接近制式配置"
            cand = [s for s in cand if line_ok(s, ent) or s.fam == "AP" or _smb_exempt]
            best = min(cand, key=lambda s: (s.cost or s.price or 0)) if cand else None
            note = f"速率≥{need:.0f}M"

        if combo:
            # 机箱组合整机：按 D-112 聚合为单行交付，子件明细写进说明
            for detail, total, ctotal, _cap, cnote in combo:
                rows.append([rn, q, detail.split(" + ")[0] + " 组合", total, ctotal,
                             total * q, ctotal * q,
                             "组合：" + detail + ("；" + cnote if cnote else "")])
        elif best:
            rows.append([rn, q, best.model, best.price, best.cost,
                         best.price * q, best.cost * q, note])
            # 1U 机型无内置电源（报价单描述原文：「设备无电源模块，电源模块需要另外购买」），
            # 不补就是一台插不上电的机器，按 D-023 必须补齐（同 OLT 电源逻辑）。
            _c1 = CHASSIS.get(best.model) or {}
            if (not _c1.get("cm")) and (_c1.get("slots") or 0) <= 1 and _c1.get("psu"):
                _pl = _c1["psu"] if isinstance(_c1["psu"], list) else [_c1["psu"]]
                _pn = _c1.get("psu_n") or 2
                for _psu in _pl[:_pn and 1]:
                    if _psu in RAW:
                        _pp, _pc = RAW[_psu]["price"] or 0, RAW[_psu]["cost"] or 0
                        rows.append([f"{best.model} 电源模块({_pn} 个，1+1 冗余)", q * _pn,
                                     _psu, _pp, _pc, _pp * q * _pn, _pc * q * _pn,
                                     "该机型无内置电源，必须另配，否则无法开机"])
            # 防火墙必须配套特征库授权：不配则病毒库/入侵防御/应用识别无法升级
            if k == "olt":
                psu = OLT_PSU.get(best.model)
                if psu and psu in RAW:
                    pp, pc = RAW[psu]["price"] or 0, RAW[psu]["cost"] or 0
                    rows.append(["OLT 电源模块(1+1 冗余)", q * 2, psu, pp, pc,
                                 pp * q * 2, pc * q * 2,
                                 f"{best.model} 每台配 2 个电源"])
            if k == "firewall":
                # 授权年限必须按清单要求走：案例1 写「3年IPS、AV、URL特征库升级授权」，
                # 原来写死找 -LIS-1Y / -IAA-LIS-1Y，一律配 1 年，少配 2 年（成本少 4,220）。
                # 库内 1Y/3Y/5Y 三档齐全，按年限直接命中，命中不了才降级并如实标注。
                # 默认 1 年；清单明确要求几年按几年（中文「三年」也认），只在授权上下文里认年限。
                _yr = lic_years(ln["feat"] or "")
                _ysaid = bool(re.search(r"(?:授权|特征库|升级|许可)[^。；，]{0,14}?([一二两三四五六七八九十\d]+)\s*年"
                                        r"|([一二两三四五六七八九十\d]+)\s*年[^。；，]{0,10}?(?:授权|特征库|升级|许可)",
                                        ln["feat"] or ""))
                lis = None
                _lisq = 1   # 授权行数量倍数：库内没有 N 年版时按短年限套餐 ×N（D-352）
                for suf in (f"-IAA-LIS-{_yr}Y", f"-LIS-{_yr}Y"):
                    _v = RAW.get(best.model + suf)
                    if _v:
                        lis = _v
                        break
                if not lis:
                    hit = [v for k2, v in RAW.items() if k2.startswith(best.model)
                           and "LIS" in k2 and f"{_yr}Y" in k2 and "*" not in k2]
                    # 授权套餐同属选型，按成本价取（D-343 / R-32）
                    lis = min(hit, key=lambda v: v["cost"] or v["price"] or 0) if hit else None
                if not lis:
                    # 库内没有该年限的套餐：直接加数量，2 年配 1 年版 ×2（用户 2026-12-07 拍板）。
                    for suf in ("-IAA-LIS-1Y", "-LIS-1Y"):
                        _v = RAW.get(best.model + suf)
                        if _v:
                            lis = _v
                            _lisq = _yr
                            break
                if lis:
                    lp, lc = lis["price"] or 0, lis["cost"] or 0
                    _got = (1 if _lisq > 1 else _yr)
                    _lnote = f"{best.model} 配套三合一(病毒/IPS/应用识别) {_yr}年"
                    if _yr == 1 and not _ysaid:
                        _lnote += "；清单未写授权年限，默认按 1 年（如需 3 年等请注明）"
                    if _lisq > 1:
                        _lnote += (f"；库内无 {_yr} 年版授权套餐，按 1 年版 × {_lisq} 计"
                                   f"（{_lisq} 年合计），非负偏离")
                    rows.append(["防火墙特征库授权(配套)", q * _lisq, lis["model"], lp, lc,
                                 lp * q * _lisq, lc * q * _lisq, _lnote])
                else:
                    gaps.append((rn, q, f"库内未找到 {best.model} 的配套特征库授权，需人工确认"))
                # 吞吐补足的性能授权（用户 2026-12-07 拍板「自动补足，保证真满足」）：
                # 主机默认吞吐不够时按 1G/授权叠加，单独成行，金额计入合计。
                if _fw_lic:
                    _n2, _lic2 = _fw_lic
                    _lp2, _lc2 = _lic2["price"] or 0, _lic2["cost"] or 0
                    rows.append(["防火墙性能授权(配套)", q * _n2, _lic2["model"], _lp2, _lc2,
                                 _lp2 * q * _n2, _lc2 * q * _n2,
                                 f"{best.model} 每台加 {_n2} 个 1G 性能授权，补足清单吞吐要求"])
        else:
            # 兜底：设备类型没识别出来，绝不能套用上面任何一个分支的 note
            gaps.append((rn, q, f"未识别的设备类型（分类={k}）：清单项「{rn}」无法映射到任何选型规则，"
                                f"须人工确认设备类别后补规则"))

    # 全光（GPON）项目：光单元上联需经分光器汇聚到 OLT，清单一般不列
    if any(re.search(r"OLT|光单元", real_name(l)) for l in lines):
        onu_qty = sum(x[1] for x in rows if x[2].startswith("PM-0017")
                      and "OLT" not in ((RAW.get(x[2], {}) or {}).get("desc") or ""))
        if onu_qty:
            # 分光器按「最少可搭建」配：2:32 均分型，每台挂 32 个光单元，向上取整。
            # 实际工程项目按弱电间/楼栋布局可能多配，故在说明里如实注明，不假装等于最优。
            spl = [m for m in RAW if re.match(r"PM-0061\d+-SC$", m)]
            if spl:
                # 型号 SPL2016 =「2 进 16 出」、SPL2032 =「2 进 32 出」、SPL108 =「1 进 8 出」，
                # 首位是上联口数，其后是下联路数。不能把 2016 当成 2016 路。
                def _spl_split(m):
                    g = re.search(r"SPL(\d)(\d{2,3})", m)
                    return (int(g.group(1)), int(g.group(2))) if g else (0, 0)

                sp_model = min(spl, key=lambda m: (RAW[m]["cost"] or 9e9) / max(_spl_split(m)[1], 1))
                per = _spl_split(sp_model)[1]
                sp_qty = -(-onu_qty // per)
                sp_price = RAW[sp_model]["price"] or 0
                sp_cost = RAW[sp_model]["cost"] or 0
                rows.append(["分光器", sp_qty, sp_model, sp_price, sp_cost,
                             sp_price * sp_qty, sp_cost * sp_qty,
                             f"{onu_qty} 个光单元，{sp_model} 每台 {per} 路，"
                             f"按最少可搭建配 {sp_qty} 台；实际按弱电间/楼栋布局可能需增加"])
            else:
                gaps.append(("分光器", onu_qty,
                             f"{onu_qty} 台光单元需经分光器汇聚接入 OLT；库内未找到可用分光器"))

    # 光模块：清单一般不写，但交换机的上联链路必须用光模块，缺了整网搭不起来
    # 口径：每台交换机向上级上联配 1 个（点对点两端各 1 个）；核心按 2 个冗余上联
    #
    # 前置：只在清单确实要求「组网/上联/链路/光纤」时才推算。照单核价（D-281）不做拓扑，
    # 一份纯设备替换清单（案例4 五行全是"给我换成你们对应的型号"）不含任何链路要求，
    # 若按端口自动补模块，会凭空多出 56 个万兆模块、56,000 元，整份报价失真。
    # 判据：名称 + 规格正文，但先剔掉所有括号内容。
    # 案例4「2×1000BASE-X SFP千兆光口（上行/级联）」的括号是厂家注释，不是需求；
    # 案例6「提供≥2个上联光口」「含光模块」写在正文里，是真需求。
    # 判据（两道，满足任一即算要求链路）：
    #   ① 规格里明写「光模块」——这是采购项，案例6「含光模块」；
    #   ② 清单项名称里写「上联/链路/组网/互联」——是需求标题，不是产品描述。
    # 不认规格正文里的「上联/级联」字样：那多半是「端口配置：…（上行/级联）」这类厂家写死的描述，
    # 案例4 就因此凭空多出 56 个万兆模块。
    def _nobr(t):
        # 括号里多是厂家补注（「（可接千兆/万兆光模块）」「（上行/级联）」），不算需求
        return re.sub(r"[（(][^）)]*[）)]", " ", t or "")

    _has_optics_word = any("光模块" in _nobr(l.get("feat")) for l in lines)
    _name_uplink = any(re.search(r"上联|链路|组网|互联", (l.get("name") or "")) for l in lines)
    _need_uplink = _has_optics_word or _name_uplink
    up_10g = up_1g = 0
    for r in (rows if _need_uplink else []):
        d = (RAW.get(r[2], {}) or {}).get("desc") or ""
        if re.search(r"\bAP\b|无线|防火墙|网关|路由", r[2]):
            continue
        if r[2].startswith("PM-0017") and "OLT" not in ((RAW.get(r[2], {}) or {}).get("desc") or ""):
            continue   # ONU 上联走 PON/SC 光纤，不配 SFP 模块
        is_sw = bool(re.search(r"电口|光口|SFP|Combo", d))
        if not is_sw:
            continue
        if FULL["on"]:
            # 清单要求「满配光模块」：该行光口全部插满（案例3：4 个 SFP+ × 16 台 = 64 个）
            _sd = E.load_specs().get(r[2]) or {}
            n = max(spec_int(_sd.get("xs")), spec_int(_sd.get("sfp")), 1)
        else:
            # 链路是点对点的：本机 1 个 + 上级设备对应端口 1 个 = 2 个（D-275）。
            # 原先只算 1 个，接入侧模块整体少一半，链路搭不起来。
            # 但不得突破该型号自身的可用光口数（算出来插不进去等于没算）。
            _sp = E.load_specs().get(r[2]) or {}
            _own = max(spec_int(_sp.get("xs")), spec_int(_sp.get("sfp")))
            n = max(1, min(2, _own)) if _own else 2
        # 速率按**本机自己的口**定，不按描述里的字样猜（C-123-1）：
        # 26 台 MODEL-0203 只有 4 个万兆口、没有千兆 SFP 口，此前按描述里出现「SFP」
        # 一律下千兆模块，104 个千兆模块插不进任何口，而 104 个万兆口全空着。
        # 口型优先级：只有万兆口 → 万兆；只有千兆口 → 千兆；两类都有才回退看描述。
        _sd2 = E.load_specs().get(r[2]) or {}
        _x_own = spec_int(_sd2.get("xs"))
        _s_own = spec_int(_sd2.get("sfp"))
        if _x_own and not _s_own:
            up_10g += r[1] * n
        elif _s_own and not _x_own:
            up_1g += r[1] * n
        elif re.search(r"SFP\+|万兆|10G", d):
            up_10g += r[1] * n
        elif re.search(r"SFP|光口|Combo", d):
            up_1g += r[1] * n
    # 清单已单列光模块时，不再按上联链路重复推算
    _listed_optics = any(re.search(r"光模块|模块", r[0]) and not re.search(r"交换机|路由|网关", r[0])
                         for r in rows)
    for model, cnt, label in ([] if _listed_optics else
                              [("SFP+SM1310", up_10g, "万兆单模光模块(上联链路,两端各1)"),
                               ("SFP-SM1310", up_1g, "千兆单模光模块(上联链路,两端各1)")]):
        if cnt and model in RAW:
            p_, c_ = RAW[model]["price"] or 0, RAW[model]["cost"] or 0
            rows.append([label, cnt, model, p_, c_, p_ * cnt, c_ * cnt,
                         f"按上联链路推算 {cnt} 个，清单未列"])

    # ===== 行内写明「配置 N 个 XX 光模块」的子件（D-299）=====
    # 案例1 防火墙：「配置双电源，4 个千兆多模光模块」——模块是该设备的必配子件，
    # 不单列就整台设备少配 4 个模块，现场装不通。清单没单列模块行时按此补齐。
    _module_line_exists = any(re.search(r"光模块|模块", r[0]) and
                              not re.search(r"交换机|路由|网关|防火墙", r[0]) for r in rows)
    _mod_added = {}
    for ln in lines:
        _nm = real_name(ln)
        if re.search(r"光模块|模块", _nm) and not re.search(r"交换机|路由|网关", _nm):
            continue   # 这一行本身就是模块行，上面已单独处理
        _f = ln["feat"] or ""
        for m in re.finditer(r"(\d+)\s*个\s*(千兆|万兆|10G|1G)?\s*(多模|单模)?\s*(?:SFP\+?\s*)?光模块", _f):
            _cnt = int(m.group(1))
            if _cnt <= 0 or _cnt > 200:
                continue
            _spd, _mode = (m.group(2) or ""), (m.group(3) or "")
            if re.search(r"万兆|10G", _spd):
                _mk = "SFP+MM850" if "多模" in _mode else "SFP+SM1310"
            elif re.search(r"千兆|1G", _spd):
                _mk = "SFP-MM850" if "多模" in _mode else "SFP-SM1310"
            else:
                continue
            if _mk not in RAW:
                continue
            _key = (_mk, _cnt)
            if _key in _mod_added:
                continue
            _mod_added[_key] = True
            _rr = RAW[_mk]
            # 标签只取设备名，别把整段规格拼进去
            _short = re.split(r"\s*2\.|\s*\(|\s*（", _nm)[0][:16] or "设备"
            _label = f"{_short}配套：{'万兆' if _mk.startswith('SFP+') else '千兆'}{'多模' if 'MM850' in _mk else '单模'}光模块"
            rows.append([_label, _cnt, _mk, _rr["price"], _rr["cost"] or 0,
                         _rr["price"] * _cnt, (_rr["cost"] or 0) * _cnt,
                         f"清单「{_short}」规格内写明配 {_cnt} 个模块，随设备补齐"])

    # 清单只写「配备相应的光模块数量」却不给数：不能默认 0，也不能自己拍一个，必须挂缺口
    for ln in lines:
        if re.search(r"相应的光模块|相应数量.{0,4}光模块|光模块数量", ln["feat"] or ""):
            if not re.search(r"\d+\s*个.*光模块", ln["feat"] or ""):
                gaps.append((real_name(ln), int(ln["qty"]),
                             "清单写「配备相应的光模块数量」但未给具体数量与速率；"
                             "已按下行「端口占用表」的上联链路占用逐段核算"
                             "（每段两端各 1 个，按万兆/千兆分别选型），本行未含模块费，"
                             "若要求含在本行内需在合同中明确模块型号与数量"))

    # 名称与规格端口数矛盾：按二者较大值核价，并标注（D-279 / D-313）
    for ln in lines:
        _c = name_feat_port_conflict(real_name(ln), ln["feat"])
        if _c:
            _small, _big = min(_c), max(_c)
            _base = next((x[4] for x in rows if x[0] == real_name(ln)), 0) or 0
            _alt = alt_smaller(_small, ln["feat"], _base)
            if _alt:
                _tail = (f"如实际只需 {_small} 口，可降为 {_alt[0]}"
                         f"（成本 {_alt[1]:,.0f}，每台省 {_base - _alt[1]:,.0f}）")
            else:
                _tail = (f"已核实：库内无 {_small} 口且满足其余指标的机型，"
                         f"或按 {_small} 口配反而更贵，建议维持 {_big} 口")
            gaps.append((real_name(ln), int(ln["qty"]),
                         f"清单项名称写 {_c[0]} 口、规格描述写 {_c[1]} 口，二者矛盾；"
                         f"当前按较大值 {_big} 口核价（宁多不少）；{_tail}"))

    # 规格缺失行统一挂缺口：这类行无法核验，价只能作参考。
    # 已经在缺口里的行不再重复挂：案例9「网桥」一行同时命中「非本品牌」和「未给可核参数」，
    # 缺口清单出现两条同名 ×2，客户会以为漏了两个网桥。
    _gapped = {g[0] for g in gaps}
    for ln in lines:
        if real_name(ln) in _gapped:
            continue
        if spec_missing(ln["feat"]) and kind_of(real_name(ln), ln["feat"]) is not None:
            # 只说「按最低满足推定」等于没说：客户不知道推成了什么、凭什么。
            # 把推定型号和成本写出来，客户才能判断档次够不够。
            _g = next((x for x in rows if x[0] == real_name(ln)), None)
            if _g:
                # 概算行单独打标记：它的金额是「按库内最低档推的」，不是按清单算的，
                # 混进合计里客户会当成准价用。导出和合计都要能把这部分拆出来。
                _g[7] = ("[概算] " + (_g[7] or "")).strip()
                _tail = (f"已按 {_g[2]} 推定（成本 {_g[4]:,.0f}/台，共 {_g[1]} 台）；"
                         f"清单未给参数，此价仅供概算，定标前须按图复核档次")
            else:
                _tail = "清单未给参数，且库内无同类可推定机型，需按图指定型号后再核价"
            gaps.append((real_name(ln), int(ln["qty"]),
                         f"清单未给可核参数（按设计图纸/按系统配置）；{_tail}"))

    # ===== AP 由谁管理（D-235 能力契约 + D-277）=====
    # EG / NBR 系列大量机型**自带 AC**（M0 已查清：EG 18 + NBR 18 = 36 台），
    # AP 由网关直接管，不是「没配控制器」。早期版本没消费这份能力表，误报过。
    _has_ac = any("PM-0016" in r[2] for r in rows)
    _ac_listed = any(re.search(r"控制器|AC\b", real_name(l)) for l in lines)
    if ap_total > 0 and not _has_ac:
        import capability as CAP
        _cap_map = CAP.load()
        for _r in rows:
            _rec = _cap_map.get(_r[2]) or {}
            _ac = _rec.get("ac") or {}
            if not _ac.get("capable"):
                continue
            _aps = _ac.get("max_aps") or {}
            n = _aps.get("routed")
            if n:
                cap_txt = f"可管 {n} 台 AP"
            elif _aps.get("normal_only"):
                n = _aps["normal_only"]
                cap_txt = (f"最多 {n} 台普通 AP（墙面 AP 按半数计，"
                           f"墙面口径 {_aps.get('wall_only')} 台）")
            else:
                n, cap_txt = None, "官网未给出可管台数"
            if n and ap_total > n:
                gaps.append(("AP 容量", int(ap_total - n),
                             f"[负偏离]本方案 AP {ap_total} 台，{_r[2]} 自带 AC 仅 {cap_txt}，"
                             f"超出 {ap_total - n} 台，需另配控制器或换更高型号"))
            else:
                # 原先单独出一行「（说明）…」，数量 0、金额 0：导出到 Excel 就是一行 0 元，
                # 客户会以为是没核价的行。改成挂到 AP 行的说明列，不再单独占行。
                _ans = (f"{_r[2]} 自带 AC（{cap_txt}），覆盖本方案 AP {ap_total} 台，"
                        f"无需另配控制器")
                _hit = False
                for _row in rows:
                    if re.match(r"MODEL-0583[PN]", str(_row[2] or "")):
                        _row[7] = f"{_row[7]}；{_ans}" if _row[7] else _ans
                        _hit = True
                if not _hit:
                    gaps.append(("无线管理", 0, f"说明（非缺口）：{_ans}"))
            break
        else:
            gaps.append(("无线管理方式", int(ap_total),
                         f"本方案 AP {ap_total} 台，现有设备均不具备 AC 能力，"
                         f"当前按云平台（MACC）管理部署，无额外硬件、无许可费；"
                         f"若客户要求本地集中管理，可补配一台自带 AC 的网关"
                         f"（如 EG210G-P V2，成本约 587/台）或更高型号，需重新核价"))

    # ---- 同档统一 ----
    # 同一方案里「同类 + 同口数 + 同 PoE」不该出现两种型号：采购要开两张单、备件翻倍、
    # 监理也会质疑。案例9 清单统一写「24口POE交换机」，逐行取最低价后 4 台配千兆
    # PM-0067、1 台配百兆 PM-0068，就属这种。按「组内数量最多的型号」统一，
    # 差价写进说明，不平白抬高总价。
    _by_model = {s.model: s for s in skus}
    _feat_map = {}
    for _l in lines:
        _feat_map[real_name(_l)] = _l.get("feat") or ""
        _feat_map.setdefault(_l.get("name") or "", _l.get("feat") or "")
    _grp = {}
    for _r in rows:
        if not _r[2] or _r[1] == 0 or "组合" in str(_r[2]):
            continue
        _k = kind_of(_r[0], "")
        if _k not in ("switch", "poe"):
            continue
        _m = re.search(r"(\d+)\s*(?:\+\s*\d+\s*)?口", _r[0])
        # 名称里不写口数的行（案例4 两行都叫「网络交换机」，一行 16 口一行 48 口）不参与合并：
        # 名称是唯一索引，同名行拿不到各自的规格，硬合并会把 48 口错并成 24 口。
        if not _m:
            continue
        _grp.setdefault((_k, int(_m.group(1))), []).append(_r)
    for _key, _rs in _grp.items():
        _models = [_r[2] for _r in _rs]
        if len(set(_models)) < 2:
            continue
        # 清单自己写明了哪几档速率？写明两档说明本来就该两种（D-279：案例9 8 口那组
        # 一行写「8个百兆电口」、一行写「8个千兆电口」，必须保留）；只写明一档，其余行
        # 就向该档看齐（案例9 24 口那组一行写「全千兆」、一行只写品牌，应统一千兆）。
        _tiers = set()
        for _r in _rs:
            _f = _feat_map.get(_r[0], "")
            if re.search(r"百兆|10/100M", _f):
                _tiers.add(False)
            if re.search(r"千兆|1000M|1000BASE", _f):
                _tiers.add(True)
        if len(_tiers) >= 2:
            continue
        _target = next(iter(_tiers)) if _tiers else None
        _cand = [m for m in set(_models)
                 if (_target is None) or (bool(getattr(_by_model.get(m), "gbps", False)) == _target)]
        if not _cand:
            continue
        # 主型号按「数量总和」最大选，不是按行数——一行 16 台比一行 2 台更代表主用。
        _w = {}
        for _r in _rs:
            if _r[2] in _cand:
                _w[_r[2]] = _w.get(_r[2], 0) + (_r[1] or 0)
        _main = max(_w, key=_w.get)
        _ref = _by_model.get(_main)
        if _ref is None:
            continue
        for _r in _rs:
            if _r[2] == _main:
                continue
            _old = _r[2]
            _r[2] = _main
            _r[3] = _ref.price
            _r[4] = _ref.cost or 0
            _r[5] = (_tot_price(_ref.price) * _r[1])  # 报价展示：单价×数量
            _r[6] = (_ref.cost or 0) * _r[1]
            _r[7] = (_r[7] + f"；同案同档已统一为 {_main}（原选 {_old}，避免同类两型号）").strip("；")

    tp = sum(r[5] for r in rows); tc = sum(r[6] for r in rows)
    # 准价 / 概算分开算（D-317）：概算行 = 清单未给参数、按库内最低档推定的行。
    # 配套件跟着主机走：防火墙主机是概算时，挂在它上面的特征库授权也必然是概算
    # （主机档次没定，授权型号与年限也就没定），不能标成准价。
    _est_models = [r[2] for r in rows if str(r[7] or "").startswith("[概算]")]
    for _r in rows:
        if str(_r[7] or "").startswith("[概算]"):
            continue
        _m = str(_r[2] or "")
        if "配套" in str(_r[0] or "") and any(_m.startswith(x) for x in _est_models):
            _r[7] = ("[概算] " + (_r[7] or "")).strip()

    # 交付前准入复核（D-234 / D-385）：各选型分支已各自挡过一遍，这里从**结果侧**再复核一次，
    # 防止将来新增分支漏挡——规则写在分支里等于「每个分支都得记得」，写在出口才是闸。
    # 命中即写缺口，不静默；不改行内容，避免二次改价。
    _ctx_all = " ".join(f"{l.get('name') or ''} {l.get('feat') or ''}" for l in lines)
    _fiber_ok = bool(re.search(r"光纤|光上联|光口上联|SC\s*上联|上联\s*SC|远距离|PON", _ctx_all, re.I))
    _mon_ok = bool(re.search(r"监控|安防|摄像头|摄像机", _ctx_all))
    _bym = {x.model: x for x in skus}
    for _r in rows:
        _s = _bym.get(_r[2])
        if _s is None:
            continue
        if (not _fiber_ok) and E.fiber_only_uplink(_s):
            gaps.append((_r[0], _r[1],
                         f"[准入][UPLINK_SCENARIO_UNMET] {_s.model} 上联只有固定 SC/PON 光口、无电口上联，"
                         f"本需求未声明走光纤（D-234），该行需人工确认或换机型"))
        _c = E.camera_only_poe(_s.model)
        if _c and not _mon_ok:
            # _c 来自 device-admission 的 camera_only_poe：端口只吃摄像头、不接电脑，
            # 需求里没有监控类负载属「负载类型不支撑」→ LOAD_TYPE_UNSUPPORTED
            gaps.append((_r[0], _r[1], f"[准入][LOAD_TYPE_UNSUPPORTED] {_s.model}：{_c}"))
        if _fiber_ok and E.fiber_only_uplink(_s):
            # 固定 SC 单模光口的对端必须反波长（contracts/device-admission.yaml optical_peer）：
            # 本端 TX1310/RX1550，对端就得 TX1550/RX1310。同向（FC11G-3B）接上不通，
            # 而且是「装完不亮」这种最难查的故障，交付前必须把对端型号点出来。
            _peers = [str(x[2]) for x in rows]
            _wrong = [m for m in _peers
                      if "FC11G-3B" in m or ("BIDI" in m.upper() and "1310" in m.upper())]
            if _wrong:
                # 配了同向模块：BIDI 两端收发同向，接上不通。这是确定的错，不是「待确认」
                gaps.append((_r[0], _r[1],
                             f"[阻断][OPTICAL_PEER_DIRECTION_MISMATCH] {_s.model} 上联为内置 SC 单模光口"
                             f"（TX1310/RX1550），方案配了对端 {' / '.join(_wrong)}——BIDI 两端收发同向，"
                             f"接上不亮；须换 PM-0015 或 MODEL-0113（反波长）"))
            elif not any(("FC11G-3A" in m) or ("1550" in m.upper() and "BIDI" in m.upper()) for m in _peers):
                # 压根没配对端：判不了是否同向，只 flag，不能断言「配错了」
                gaps.append((_r[0], _r[1],
                             f"[配套][OPTICAL_PEER_UNVERIFIED] {_s.model} 上联为内置 SC 单模光口"
                             f"（TX1310/RX1550），方案内未见对端模块，无法核实是否反波长；"
                             f"对端须配 PM-0015 或 MODEL-0113，禁用同向 FC11G-3B"))
    # 必配子件核对（R-07 / miss_required_child）：边表 requires 的每组子件至少要有一个在方案里。
    # 此前主路径完全不读 .local/composition-edges.csv，机框缺电源、交换机缺授权、
    # 带光口缺模块都能照出价（盲审 D3 风险 1）。命中写 [阻断]，不给「可交付」的错觉。
    for _pn, _pt in check_required_children(rows):
        gaps.append((_pn, "", _pt))
    _est = [r for r in rows if str(r[7] or "").startswith("[概算]")]
    tc_est = sum(r[6] for r in _est)
    tc_firm = tc - tc_est
    # 缺口打处置标签（D-315）：143 条缺口此前全是「需另行采购 / 需确认」这类自由文本，
    # 客户在一张表里看不出「哪条我自己买、哪条必须先确认才能定、哪条已有替代方案」。
    # 标签按说明文本判定，不改动原文，只在前面加方括号前缀。
    _tagged = []
    for g in gaps:
        _t = g[2] or ""
        if _t.startswith("[阻断]"):
            _tg = "阻断"
        elif _t.startswith("说明（非缺口）"):
            _tg = "说明"
        elif re.search(r"库外物料|另行采购|由甲方提供|非设备本体|不在网络设备报价范围|按实结算", _t):
            _tg = "库外自购"
        elif re.search(r"替代|可换|能否以", _t):
            _tg = "有替代方案"
        elif re.search(r"负偏离|无满足|库内最大|库内最高|实配", _t):
            _tg = "降档已配"
        elif re.search(r"需确认|需人工|需向厂家|须另|待确认|确认后", _t):
            _tg = "待确认"
        else:
            _tg = "待确认"
        # 文案里已经写了「说明（非缺口）：」时不再重复前缀（第 59 轮 O-59-3）
        _tagged.append((g[0], g[1], f"[{_tg}] {_t}".replace("[说明] 说明（非缺口）：", "[说明] ")))
    gaps = _tagged

    # D-390（用户 2026-12-07 当场拍板「判死」）：端口/PoE 实配不够的行**不进方案**。
    # 判据只认「全库都凑不够」那两种写法（"实配最多"、"库内最大仅"）——
    # 「差 N 个但存在更贴近机型」的降档是用户此前确认过的正确行为（案例9 序号3：
    # 28 电配 24 电，缺口 4 属 25% 内），不能一起判死，否则等于推翻已确认口径。
    _n_dead = drop_underspec(rows, gaps)
    if _n_dead:
        tp = sum(x[5] for x in rows)
        tc = sum(x[6] for x in rows)

    # 机框自洽独立断言（D-389）：与来源路径无关，只看最终清单
    try:
        for _g in chassis_selfcheck(rows):
            gaps.append(_g)
    except Exception as _e:
        sys.stderr.write(f"[chassis_selfcheck] {_e}\n")
    # ===== 出口断言（D-394）：三类「本不该在交付物里出现」的状态在最后再查一遍 =====
    # 板卡端口取不到：已在选板处剔除，这里补记，避免静默少配
    for _b in sorted(getattr(E, "_PORT_UNKNOWN_BOARDS", ())):
        gaps.append((f"板卡 {_b}", 0,
                     f"[阻断][PORT_UNKNOWN] 板卡 {_b} 端口数取不到，无法参与端口聚合，已从候选剔除"))
    # 边表整机侧不在报价单范围：该边不参与配单
    for _p in sorted(getattr(E, "_EDGES_OUT_OF_QUOTE", ())):
        gaps.append((f"组合关系 {_p}", 0,
                     f"[配套][EDGE_WHOLE_OUT_OF_QUOTE] 组合关系指向库外整机 {_p}，"
                     f"不在报价单供货范围，该关系不参与配单（D-102）"))
    # 电源决策留痕：走过 build_chassis 的机箱必须留下六字段记录，缺一即判
    _miss_log = sorted(set(getattr(E, "_GATE_BOXES", ())) - set(getattr(E, "_DECISION_LOGS", {})))
    for _b in _miss_log:
        gaps.append((f"机箱 {_b}", 0,
                     f"[阻断][DECISION_LOG_INCOMPLETE] 机箱 {_b} 经过配机框但未留下电源判定记录"
                     f"（六字段缺失），供电结论无法追溯"))
    # C-126-2：两个入口必须同口径。nl2plan 显式传归系数；这里没传就按需求文本自己判，
    # 不再默默默认 1（默认 1 会把 HA 方案按单归核算，少买一半模块）。
    if uplink_multi is None:
        _txt = " ".join(str((x or {}).get("name", "")) + str((x or {}).get("feat", ""))
                        for x in (lines or []))
        _txt += " " + str(case or "")
        uplink_multi = 2 if re.search(r"冗余|不能断|双归|1\+1", _txt) else 1
    gaps.extend(optics_ledger(rows, uplink_multi=uplink_multi, full=bool(FULL.get("on"))))
    _blk = [g for g in gaps if gap_is_blocking(g)]
    return {"rows": rows, "gaps": gaps, "exp": exp, "lines": lines, "blocking": _blk,
            "tc_est": tc_est, "tc_firm": tc_firm, "n_est": len(_est),
            "tp": tp, "tc": tc,
            "ep": sum((v["price"] or 0) * (v["qty"] or 0) for v in exp.values()),
            "ec": sum((v["cost"] or 0) * (v["qty"] or 0) for v in exp.values())}


def _opt_rate(model):
    """只认「光模块」这一种货：型号在规格表里且有口数的是设备/板卡，一律不算模块。

    C-123-1 的老写法按「型号里含 SFP」判模块，把 MODEL-0135 这类板卡也算进分子。
    """
    sp = E.load_specs().get(model) or {}
    if (spec_int(sp.get("sfp")) or spec_int(sp.get("xs"))):
        return None
    d = (RAW.get(model, {}) or {}).get("desc") or ""
    if not re.search(r"光模块|SFP", model + " " + d):
        return None
    if model.startswith("SFP+") or re.search(r"万兆|10G", model + " " + d):
        return "10g"
    return "1g"


def optic_need(links, acc_cap, full=False, spare=1):
    """一条链路两端各一个模块是**不分分支**的物理约束（C-126-1）。

    按链路：需要 = links × 2，允许 +spare 个备件。
    满配：  需要 = links × 2（两端） + 接入侧剩余空口（acc_cap - links），不允许备件外溢。
    单独抽成纯函数，是为了让门禁能拿固定数字直接断言，而不是去比源码里的字符串。
    """
    links = max(0, int(links or 0))
    acc_cap = max(0, int(acc_cap or 0))
    if full:
        return links * 2 + max(0, acc_cap - links)
    return links * 2 + (max(0, int(spare or 0)) if links else 0)


def optics_ledger(rows, uplink_multi=1, full=False):
    """链级光口过账（D-275 / C-123-1 / C-124-1 / C-125-1）。

    四代口径的演进，每一步都是被真事故逼出来的：
      ① 原版按「型号含 SFP」数分子、分母在板卡入表前算完 → 数字全错（C-123-1）。
      ② 第 124 轮改成全行聚合 + 按口型定速率，数字对了，但两端加进同一个池子比大小：
         26 台只有万兆口的接入 + 4 个核心万兆口，池子合计 108，模块 58 < 108 就放行，
         实际上一条链路都接不通（C-124-1）。
      ③ 第 125 轮改成按链路过账 + 接入/核心/安全分池，但链路数硬编码「每台接入 1 条」：
         文案写「1+1 主备、每逻辑核心接全部接入」，采购却只按单归买一半模块（C-125-1）。
      ④ 现在链路数由 `uplink_multi` 显式给出（单归 1 / 双归 2），核心侧按**机箱分账**：
         每台核心只算它自己那块板 + 本机口，一箱装不下、板卡分不均都报。

    断言：
      a) 每台核心可分到的口 ≥ 它要接的链路数（links / 核心台数，向上取整）；
      b) 板卡块数必须能被核心台数整除（否则有一箱空着或一箱塞两块）；
      c) 模块数 ≥ 链路数 × 2；≤ 两端可插口 + 备件常量 OPTIC_SPARE。
    """
    _num = spec_int

    chassis_real = {real_of(k) for k in (CHASSIS or {})}
    acc = {"1g": 0, "10g": 0}          # 需上联的接入交换机台数（按上联口型）
    acc_unknown = {"1g": 0, "10g": 0}  # 参数缺失、口数取不到的接入台数（案例6：规格表俩字段都空）
    acc_cap = {"1g": 0, "10g": 0}      # 接入侧可插口
    core_builtin = {"1g": 0, "10g": 0}  # 核心本机口（机箱/盒式核心自带）
    core_board = {"1g": 0, "10g": 0}    # 核心业务板口
    core_units = 0                     # 核心台数（机箱或盒式核心）
    board_qty = 0
    derived_ports = set()   # 口数来自型号名解析（derived），不是规格表原值
    sec_cap = {"1g": 0, "10g": 0}
    used = {"1g": 0, "10g": 0}
    bundle_opt = {"1g": 0, "10g": 0}   # 成套行内含的模块数
    has_core = False
    for row in rows:
        n = int(row[1] or 0)
        if n <= 0:
            continue
        model = row[2]
        lbl = str(row[0])
        sp = E.load_specs().get(model) or {}
        s_n, x_n = _num(sp.get("sfp")), _num(sp.get("xs"))
        def _ge_n(_sp, _model):
            v = max(_num(_sp.get("ge")), _num(_sp.get("ports")))
            if v:
                return v
            _mm = re.search(r"(\d+)(?:GT|GE|G)(?![a-zA-Z])", str(_model))
            return int(_mm.group(1)) if _mm else 0
        # 先定「这台是什么」，再看口数知不知道（N-129-3 / T12 第 129 轮 P3）：
        # 老写法先要求 sfp/xs 有值才认机箱/业务板，于是「核心机箱的端口数写在官网
        # 但形态是一句『根据实际业务卡类型和数量确定个数』」的行被整行当不存在，
        # core_units 归零 → 3 块板 / 2 台核心这种分不均永远报不出来（少生成一箱还不给缺口）。
        # N-130-2：框式「核心主控/管理板」（MODEL-0138）也带「板」字，会被当成业务板
        # 计进 board_qty。现在主控恒配 2 块才没炸，单主控或补一块就会凭空多出
        # 一条「分不均」假阻断。所以先排除主控/管理/电源/风扇/模块，再认「板」。
        _is_board = ("板" in lbl) and not re.search(r"主控|管理|电源|风扇|模块", lbl)
        # 「核心主控」「核心电源」不是一台核心：主控/电源/风扇按子件处理，
        # 否则 core_units 被撑大（实测 2 机箱 + 2 主控 + 2 电源 → 6 台，
        # 4 块板被判「无法均分到 6 台核心」，把一份正常方案判成阻断）。
        _is_chassis = (not _is_board) and (
            model in chassis_real or "机箱" in lbl
            or ("核心" in lbl and not re.search(r"主控|电源|风扇|模块", lbl)))
        if not (s_n or x_n) and not (_is_board or _is_chassis):
            # 规格表两字段为空时的兜底：型号名自己带口数（例：「24GT4SFP」段 → 4 个千兆 SFP）。
            # 型号名是厂商命名的显式文本，不是猜；规格表补上后以规格表为准。
            _m = re.search(r"(\d+)XS", str(model))
            if _m:
                x_n = int(_m.group(1))
                derived_ports.add(model)
            _m = re.search(r"(\d+)SFP(?:\b|-)", str(model)) or re.search(r"(\d+)GT4?SFP", str(model))
            if _m:
                s_n = int(_m.group(1))
                derived_ports.add(model)
        if _is_board:
            # 业务板：口算进核心池，但块数要能被核心台数整除（分箱断言 b）。
            # 口数取不到时按 0 计，后面 per_unit==0 会报「核心口未知」，
            # 不允许因为「口数未知」把整块板当不存在。
            core_board["1g"] += s_n * n
            core_board["10g"] += x_n * n
            board_qty += n
            has_core = True
            continue
        if _is_chassis:
            core_builtin["1g"] += s_n * n
            core_builtin["10g"] += x_n * n
            core_units += n
            has_core = True
            continue
        if s_n or x_n:
            if re.search(r"防火墙|路由|网关|出口|审计", lbl):
                sec_cap["1g"] += s_n * n
                sec_cap["10g"] += x_n * n
            else:
                acc_cap["1g"] += s_n * n
                acc_cap["10g"] += x_n * n
                if _ge_n(sp, model) >= 8:
                    rate = "10g" if (x_n and not s_n) else ("1g" if s_n and not x_n else
                                                           ("10g" if x_n else "1g"))
                    acc[rate] += n
            continue
        rate = _opt_rate(model)
        if rate:
            if re.search(r"含光模块|含模块|成套", str(lbl)):
                bundle_opt[rate] += n     # 成套行内含的模块：另有 [说明]，不并进散件核算
            else:
                used[rate] += n
            continue
        # 口数完全取不到的接入交换机：规格表 sfp/xs 都空，但描述里提到 SFP/光口。
        # 不能当「0 口」判死（案例6：13 台千兆 PoE 接入两个字段都空，
        # 老写法把它们算成 0 口、把 61 个模块判成「插不进去」，其实是参数没采到）。
        _d = (RAW.get(model, {}) or {}).get("desc") or ""
        if re.search(r"SFP|光口|光上联", str(_d) + str(lbl)) and _ge_n(sp, model) >= 8:
            acc_unknown["1g"] += n
    if core_units == 0 and board_qty:
        core_units = board_qty   # 只有板、没有机箱行：按板数当台数，不静默除零
    gaps = []
    multi = max(1, int(uplink_multi or 1))
    # 分不均必须与「有没有链路/模块」无关（N-130-1 / T12 第 130 轮 P1）：
    # 原先写在下面的 rate 循环里，而循环开头 `if not links and not used[rate]: continue`
    # 会把「只有板 + 机箱、没有接入也没有散模块」的场景两个速率都跳过，
    # 断言一次不跑——那正是 N-129-3 想堵的静默场景，只是换了触发条件。
    # 分不均要不要报只取决于「板数能不能被核心台数整除」，与速率无关，故提到循环前。
    if board_qty and core_units and board_qty % core_units:
        gaps.append(("光模块配置·板卡分不均", board_qty,
                     f"[阻断] 核心业务板 {board_qty} 块无法均分到 {core_units} 台核心，"
                     f"必有一箱多塞/一箱空着，接法不成立"))
    for rate, label in (("10g", "万兆"), ("1g", "千兆")):
        links = acc[rate] * multi
        if not links and not used[rate]:
            continue
        # 分箱：每台核心可分到的口 = (本机口 + 板口) / 台数，向下取整（宁严不松）
        per_unit = 0
        if core_units:
            per_unit = (core_builtin[rate] + core_board[rate]) // core_units
        if links and not has_core:
            gaps.append((f"光模块配置·{label}·无汇聚", 0,
                         f"[告警] {label}上联链路 {links} 条，但方案里没有核心交换机可汇聚，"
                         f"需人工确认接入间堆叠/直连网关的接法"))
        elif links and per_unit == 0 and has_core:
            gaps.append((f"光模块配置·{label}·核心口未知", 0,
                         f"[待核] {label}上联链路 {links} 条，但核心设备的光口数取不到，"
                         f"无法判是否接得下，须人工补参数或核对型号"))
        elif links and core_units:
            per_core_links = -(-links // core_units)   # 向上取整
            if per_unit < per_core_links:
                gaps.append((f"光模块配置·{label}·核心口不够",
                             per_core_links - per_unit,
                             f"[阻断] 每台核心只有 {per_unit} 个{label}口，却要接 {per_core_links} 条链路"
                             f"（共 {links} 条 / {core_units} 台），接入接不进核心"))
        if full and links:
            # 满配模式（C-126-1）：一条链路两端各一个模块这条物理约束**不分分支**。
            # 满配 = 每条链路两端各 1（links×2） + 接入侧剩余空口也插满（acc_cap - links）。
            # 老写法只比 used 与 acc_cap，等于把核心侧那半丢给空气，账上全绿但一根光纤都不通。
            _need_full = optic_need(links, acc_cap[rate], full=True)
            if used[rate] < _need_full:
                gaps.append((f"光模块配置·{label}·满配不足",
                             _need_full - used[rate],
                             f"[阻断] 满配口径下 {label}需要 {_need_full} 个"
                             f"（{links} 条链路两端 {links * 2} + 接入侧剩余空口 "
                             f"{max(0, acc_cap[rate] - links)}），清单只有 {used[rate]} 个"))
            elif used[rate] > acc_cap[rate] + links:
                gaps.append((f"光模块配置·{label}·模块超出端口",
                             used[rate] - (acc_cap[rate] + links),
                             f"[阻断] 满配口径下 {label}模块 {used[rate]} 个 > 两端可插上限 "
                             f"{acc_cap[rate] + links} 个"))
        elif full and not links:
            # N-128-1：双光口机型（如 24SFP+4XS）主上联走万兆，千兆侧 links=0 但满配要插满。
            # 老写法落到「按链路」分支，need=0，于是一插满就被判「多买」——方向是偏严到误判阻断。
            if used[rate] and acc_cap[rate] and used[rate] != acc_cap[rate]:
                gaps.append((f"光模块配置·{label}·非主上联满配", abs(used[rate] - acc_cap[rate]),
                             f"[待核] {label}不是主上联速率（links=0），满配口径应插满 {acc_cap[rate]} 个，"
                             f"清单 {used[rate]} 个，差 {abs(used[rate] - acc_cap[rate])} 个，需人工核"))
        else:
            spare = OPTIC_SPARE.get(rate, 0)
            need = optic_need(links, acc_cap[rate], full=False, spare=0)   # 备件单独加，不混进 need
            if used[rate] < need:
                gaps.append((f"光模块配置·{label}·模块不足",
                             need - used[rate],
                             f"[阻断] {label}上联需要模块 {need} 个（{links} 条链路两端各 1），"
                             f"清单只有 {used[rate]} 个，缺 {need - used[rate]} 个"))
            elif used[rate] > need + spare:
                gaps.append((f"光模块配置·{label}·模块多余",
                             used[rate] - need - spare,
                             f"[阻断] {label}模块 {used[rate]} 个，比 {links} 条链路所需 {need} 个"
                             f"（+备件常量 {spare}）多 {used[rate] - need - spare} 个；"
                             f"这些模块没有对应链路可插，若属堆叠/互联/预留须写明用途"))
            elif used[rate] > need:
                gaps.append((f"光模块配置·{label}·备件", used[rate] - need,
                             f"[说明] {label}模块 {used[rate]} 个 = 链路需求 {need} + "
                             f"{used[rate] - need} 个备件（常量上限 {spare}），按备件计"))
        if bundle_opt[rate]:
            gaps.append((f"光模块配置·{label}·成套内含", bundle_opt[rate],
                         f"[说明] {bundle_opt[rate]} 个{label}模块是随设备成套行一起买的（清单写「含光模块」），"
                         f"不并进散件核算；成套行是否已含两端模块需人工核一眼箱单"))
        _unk = acc_unknown[rate]
        if _unk:
            gaps.append((f"光模块配置·{label}·接入口数未知", _unk,
                         f"[待核] {_unk} 台接入交换机的{label}光口数取不到（规格表 sfp/xs 为空），"
                         f"已从端口核算里剔出，须补参数后再判端口够不够"))
        _links_known = max(0, links - _unk * multi)
        if _links_known and _links_known > acc_cap[rate]:
            gaps.append((f"光模块配置·{label}·接入端口不够",
                         _links_known - acc_cap[rate],
                         f"[阻断] {label}要接 {_links_known} 条链路（已知口数的接入机），"
                         f"接入侧只有 {acc_cap[rate]} 个{label}口，缺 {_links_known - acc_cap[rate]} 个口；"
                         f"根因是接入型号{label}上行口不够，应改选上行口更多的型号，不是加减模块"))
    if derived_ports and (acc["1g"] or acc["10g"]):
        gaps.append(("光口数·derived", len(derived_ports),
                     f"[待核] 以下 {len(derived_ports)} 个型号的光口/电口数是按型号名解析的"
                     f"（derived，规格表该字段为空），不是官网原值："
                     f"{'、'.join(sorted(derived_ports)[:6])}"
                     f"{'…' if len(derived_ports) > 6 else ''}；须补规格表后复核"))
    return gaps


def main(case):
    r = compute(case)
    rows, gaps, exp = r["rows"], r["gaps"], r["exp"]
    tp, tc, ep = r["tp"], r["tc"], r["ep"]
    print(f"案例{case}：清单 {len(r['lines'])} 条有数量的行\n")
    print(f"{'清单项':<18}{'量':>4}  {'型号':<26}{'单价':>8}{'小计':>10}  说明")
    for x in rows:
        print(f"{x[0]:<18}{x[1]:>4}  {x[2]:<26}{x[3]:>8,.0f}{x[5]:>10,.0f}  {x[7]}")
    print(f"{'合计':<24}{'':>24}{tp:>18,.0f}")

    mine = {x[2] for x in rows}
    print(f"\n专家合计 售价 {ep:,.0f} / 成本 {r['ec']:,.0f}")
    # 差额必须成本对成本（D-257）：售价只作参考。
    # 原先写 tp - ep（本引擎售价 − 专家售价），案例4 因此显示 +31,760，实际成本只差 +4,284。
    print(f"本引擎   售价 {tp:,.0f} / 成本 {tc:,.0f}   差额(成本) {tc - r['ec']:+,.0f}")
    if r.get("n_est"):
        print(f"         其中准价 {r['tc_firm']:,.0f} + 概算 {r['tc_est']:,.0f}"
              f"（{r['n_est']} 行清单未给参数，仅供参考）")
    print("\n专家逐项：")
    for m, v in exp.items():
        print(f"  {'✓' if m in mine else '≠'} {m:<28} ×{v['qty']:<5.0f} 售{v['price']:>8,.0f} 成本{v['cost']:>7,.0f}")
    for m in mine - set(exp):
        print(f"  + 本引擎另选 {m}")

    if gaps:
        print("\n库外/未配：")
        for g in gaps:
            print(f"  · {g[0]} ×{g[1]}：{g[2]}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "6")
