import os
"""自然语言出方案自检：几种典型说法跑一遍，六项自洽必须全过、三档金额必须递增。

失败即退出码非 0，供 check_all.py 汇总。
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import audit_nl as A  # noqa: E402
import nl2plan as N  # noqa: E402
import pick_any as P  # noqa: E402

CASES = [
    "200 人的办公楼，3 层，200 个网络信息点，20 个监控摄像头，要 WiFi6 全覆盖",
    "120 间客房的酒店，需要 WiFi6 全覆盖和上网认证",
    "300 个信息点，80 个 AP，要 WiFi6",
    "30 人的小型办公室，10 个信息点，要 WiFi",
    "写字楼 8 层，每层 40 个点，要 WiFi6",
    "学校宿舍 400 间，需要上网认证",
    "1000 人的工厂，要工业级交换机，6 栋厂房",
    "医院门诊楼，200 个信息点，要 WiFi6，等保",
    "2000 平方米的餐厅，20 个监控，要 WiFi6",
    "园区 3 栋楼，500 人，室外覆盖，需要防火墙和冗余",
    "200 人的办公楼，每 80 平方米一个 AP",
    "300 人的办公室，每人 1.5 个点，要 WiFi6",
    "1000 平方米的办公室，50 平米一个 AP",
]

# N-118-1：checker import 这个 tuple，核对条数与 sha256——防「一加一删」对冲掉分母
STATIC_CASES: tuple[str, ...] = tuple(CASES)


def main():
    bad = []
    for t in CASES:
        try:
            o = N.build(t)
        except Exception as e:  # noqa: BLE001
            bad.append((t, f"构建失败 {e}"))
            continue
        fails = [r for tr in ("eco", "mid", "perf") for r in A.check_plan(o, tr) if r[1] == "FAIL"]
        v = [o["plans"][tr]["result"]["tp"] for tr in ("eco", "mid", "perf")]
        if fails:
            bad.append((t, f"{len(fails)} 项自检失败：" + fails[0][2][:40]))
        elif not (v[0] <= v[1] <= v[2]):
            bad.append((t, "三档金额没按 经济<均衡<性能 递增"))
    # D-375 / D-376 专项断言（2026-12-07）：小微场景不配光模块；双核心必须是真 1+1 或明确分区
    def _rows(o, tr):
        return o["plans"][tr]["result"]["rows"]

    o = N.build("30 人的小办公室，50 个信息点，要 WiFi6")
    for tr in ("eco", "mid", "perf"):
        if any("光模块" in str(r[0]) for r in _rows(o, tr)):
            bad.append(("小办公 30 人", f"{tr} 档仍配了光模块（应铜缆上联）"))
        if any("未识别" in str(g[2]) for g in o["plans"][tr]["result"]["gaps"]):
            bad.append(("小办公 30 人", f"{tr} 档出现自造假缺口（说明行被当需求）"))

    # 第 123 轮 T12 N-122-2：含「需要防火墙」的用例必须真的选出防火墙，而不是出一句
    # 「未识别的设备类型（分类=firewall）」就过——family() 漏登记那 WALL 族时，三档全出这句话，
    # 而用例照样「通过」，因为断言只查了自洽六项、没查这一类设备到底有没有落行。
    _fw = N.build("园区 3 栋楼，500 人，室外覆盖，需要防火墙和冗余")
    for tr in ("eco", "mid", "perf"):
        _rr = _fw["plans"][tr]["result"]
        if not any("防火墙" == str(r[0]) for r in _rr["rows"]):
            bad.append(("需要防火墙", f"{tr} 档没有防火墙行（家族未登记或规则缺失）"))
        if any("分类=firewall" in str(g[2]) for g in _rr["gaps"]):
            bad.append(("需要防火墙", f"{tr} 档仍报「未识别的设备类型（分类=firewall）」"))

    # D-388 / 盲审 C8：天线方向能力必须真的被读到（以前全库零读取，等于能力不存在）；
    # 且解析异常不得静默返回空字典。
    import pick_engine as _E

    def _real_of(ph):
        """占位符 → 数据侧真名（.local/pseudo-model-map.csv；业务数据不入库，故测试里只写占位符）。"""
        import os as _os
        p_map = _os.path.normpath(_os.path.join(_os.path.dirname(_os.path.abspath(__file__)),
                                                "..", "..", ".local", "pseudo-model-map.csv"))
        try:
            with open(p_map, encoding="utf-8") as f:
                for line in f:
                    parts = [x.strip() for x in line.split(",")]
                    if len(parts) >= 2 and parts[1] == ph:
                        return parts[0]
        except OSError:
            return ""
        return ""

    _ant = _E.antenna_pattern_map()
    _sw = [m for m, v in _ant.items() if v == "switchable"]
    _real = _real_of("PM-0059")   # 映射表按母型号登记（占位符不带 (H) 后缀）
    # 族内变体（如带 (H) 后缀）与母型号同族：认真名本身、或真名后紧跟括号/连字符/结尾的键
    import re as _re
    _fam = _re.compile(r"^" + _re.escape(_real) + r"(?:$|[(-])") if _real else None
    _hit = bool(_fam) and any(_fam.match(k) for k in _sw)
    if not _hit:
        bad.append(("天线能力", f"能力表未读到 PM-0059 族（真名 {_real or '映射缺失'}）的 switchable（读到 {len(_sw)} 台）"))
    if "__parse_error__" in _E.antenna_pattern_map():
        bad.append(("天线能力", "能力表解析失败：" + _E.antenna_pattern_map()["__parse_error__"]))
    o1 = N.build("要一台天线可定向/全向切换的无线 AP")
    if (o1.get("single") or {}).get("rows") and "RAP7361" not in o1["single"]["rows"][0][2]:
        bad.append(("天线选型", f"要求方向可切换却选了 {o1['single']['rows'][0][2]}"))

    # D-388 / 盲审 C7：必配子件必须按边表核对（读到 0 条边说明根本没读表）
    if len(P.required_children_map()) < 10:
        bad.append(("子件校验", f"边表 requires 只读到 {len(P.required_children_map())} 个父型号"))

    # D-389：机框自洽必须是独立断言，不能只靠 build_chassis 自己「拼得对」。
    # 六类负例各造一条，任何一条不报都算回归（盲审实测这 6 条里原本只有「超槽位」在跑）。
    def _row(nm, q, mdl, why=""):
        return [nm, q, mdl, 1, 1, q, q, why]

    _neg = [
        ("空机箱", [("核心", 1, "PM-0037")], "空机箱"),
        ("族属不符", [("机框", 1, "PM-0021"), ("板卡", 1, "MODEL-0132"),
                      ("主控", 2, "MODEL-0162"), ("电源", 4, "PM-0057")], "族属"),
        ("超槽位", [("机框", 1, "PM-0031"), ("板卡", 3, "MODEL-0119"),
                    ("电源", 2, "PM-0049")], "槽位"),
        ("缺主控", [("机框", 1, "PM-0037"), ("板卡", 1, "MODEL-0132"),
                    ("电源", 2, "PM-0053")], "主控"),
        ("缺电源", [("机框", 1, "PM-0037"), ("板卡", 1, "MODEL-0132"),
                    ("主控", 2, "MODEL-0138")], "电源"),
        ("电源混型", [("机框", 1, "PM-0038"), ("板卡", 1, "MODEL-0142"),
                      ("电源甲", 1, "PM-0052"), ("电源乙", 1, "PM-0047")], "混"),
    ]
    for _name, _neg_rows, _kw in _neg:   # 变量名不能叫 _rows，会遮住上面的 _rows() 函数
        _got = " ".join(str(x[2]) for x in P.chassis_selfcheck([_row(*r) for r in _neg_rows]))
        if _kw not in _got:
            bad.append(("机框自洽-" + _name, f"没报出来：{_got[:40] or '（空）'}"))
    # N-117-1：机框电源白名单缺失必须出声（不能静默通过）；临时改表，跑完复原
    _save = dict(P.CHASSIS["PM-0037"])
    try:
        P.CHASSIS["PM-0037"] = {**_save, "psu": None}
        _nopsu = P.chassis_selfcheck([
            _row("框式", 1, "PM-0037"), _row("板卡", 1, "MODEL-0132"), _row("主控", 1, "MODEL-0138"),
        ])
        if not any("电源取证缺失" in str(x[2]) for x in _nopsu):
            bad.append(("机框自洽-电源未取证", f"psu 为空时没出声：{_nopsu[:1]}"))
    finally:
        P.CHASSIS["PM-0037"] = _save

    # N-118-3：缺口严重度只有一套判据（阻断 / 待核 都阻断，负偏离 / 告警 不阻断）
    for _g, _want in ((("[x]", 0, "[阻断] 缺必配子件"), True), (("[x]", 0, "[待核] 电源取证缺失"), True),
                      (("[x]", 0, "[负偏离] 端口差 4 个"), False), (("[x]", 0, "[告警] 热卖"), False)):
        if P.gap_is_blocking(_g) is not _want:
            bad.append(("缺口词表", f"{_g[2][:12]} 应为 {'阻断' if _want else '不阻断'}"))

    # N-116-3：双机框各带各的电源，不得被判成「同一机框混装」（第 116 轮 T12 实测的正例对照）
    _two = P.chassis_selfcheck([
        _row("核", 1, "PM-0031"), _row("板", 1, "MODEL-0119"), _row("电", 2, "PM-0049"),
        _row("汇", 1, "PM-0034"), _row("板", 1, "MODEL-0119"), _row("电", 2, "PM-0051"),
    ])
    if _two:
        bad.append(("机框自洽-双机框", f"两台机框各带各的电源被误报 {len(_two)} 条：{_two[0][2][:30]}"))
    # 正向：正常组合行（子件写在说明里）不得误报
    _ok = P.chassis_selfcheck([_row("框式核心", 2, "PM-0037 组合",
                                    "机箱PM-0037+主控MODEL-0138×2+电源PM-0053×4+线卡MODEL-0133×8")])
    if _ok:
        bad.append(("机框自洽-正向", f"完整组合行被误报 {len(_ok)} 条"))

    # D-390（用户 2026-12-07 拍板「判死」）：端口/供电实配不够的行不许留在方案里；
    # 但「差 N 个、存在更贴近机型」的降档（案例9 序号3 已确认口径）必须留住。
    _rows3 = [["交换机", 1, "A", 1, 1, 100, 50, "正常"],
              ["交换机", 1, "B", 1, 1, 200, 80, "[负偏离] 千兆电口：需求 ≥60 个，实配最多 48 个"],
              ["PoE", 1, "C", 1, 1, 300, 90, "[阻断] PoE 功率：需求 ≥2000W，库内最大仅 740W"]]
    _g3 = []
    if P.drop_underspec(_rows3, _g3) != 2 or len(_rows3) != 1:
        bad.append(("判死-实配不足", f"应剔 2 留 1，实得 剔{2-len(_rows3)+1} 留{len(_rows3)}"))
    _rows4 = [["交换机", 1, "D", 1, 1, 200, 80,
               "[负偏离] 千兆电口：需求 ≥28 个，实配 24 个（差 4 个，再上一档为 48 口）"]]
    _g4 = []
    if P.drop_underspec(_rows4, _g4) != 0:
        bad.append(("判死-误伤降档", "案例9 序号3 那种 25% 内降档被剔除了"))

    # D-380：别墅这类小微场景，性能档不该硬塞 24 口光核心
    o = N.build("别墅三层，全屋 WiFi7，300 平方米，30 个信息点")
    if any("核心交换机" in str(r[0]) for r in _rows(o, "perf")):
        bad.append(("别墅性能档", "30 点别墅仍配了独立核心交换机"))

    o = N.build("500 人的研发楼，300 个信息点，要 WiFi6")
    rule = o["plans"]["perf"]["profile"].get("core_rule", "")
    if "1+1" not in rule:
        bad.append(("研发楼 500 人", f"性能档口径不是真 1+1：{rule[:30]}"))

    # D-378（用户 2026-12-07「性能档取消双核心」）：默认不做 1+1；
    # 只有客户明说「不能断 / 冗余」才升级（下联 >24 走框式，且机箱不能是空铁盒）
    o = N.build("医院门诊楼，800 人，600 个信息点，60 个监控摄像头，要 WiFi6 全覆盖，需要等保")
    rule = o["plans"]["perf"]["profile"].get("core_rule", "")
    if rule.startswith("客户要求不中断") or rule.startswith("框式核心"):
        bad.append(("医院门诊楼", f"客户没要求冗余却做了双核心：{rule[:30]}"))

    # D-379（用户 2026-12-07）：经济档即便客户写了"不能断"也不双核心，且说明不能误导客户去写"不能断"
    o = N.build("园区 5 栋楼，2000 人，3000 个信息点，要 WiFi6，不能断")
    if "1+1" in o["plans"]["eco"]["profile"].get("core_rule", "").split("不做")[0]:
        bad.append(("园区（写了不能断）", "经济档也上了双核心"))
    if "客户未要求冗余" in o["plans"]["eco"]["profile"].get("core_rule", ""):
        bad.append(("园区（写了不能断）", "经济档说明误称客户未要求冗余"))

    o = N.build("园区 5 栋楼，2000 人，3000 个信息点，要 WiFi6，不能断")
    pr = o["plans"]["perf"]["profile"]
    names = [str(r[0]) for r in o["plans"]["perf"]["result"]["rows"]]
    if "框式核心 1+1" not in pr.get("core_rule", ""):
        bad.append(("园区 2000 人（写了不能断）", f"未上框式真 1+1：{pr.get('core_rule','')[:30]}"))
    for must in ("框式核心机箱", "框式核心主控/管理板", "核心下行光口业务板", "框式核心电源模块"):
        if must not in names:
            bad.append(("园区 2000 人（写了不能断）", f"框式核心缺必配件：{must}"))

    # 端口口语解析回归网：golden 200 条对「否定式 / 上下限 / 断句」零覆盖，
    # 第 42~47 轮全靠人工探针兜，这里固化成断言，防止下一轮再改回去。
    _pf_bad = []
    _expect = [
        ("电口低于8个", "le", 7), ("电口小于8个", "le", 7), ("电口不到8个", "le", 7),
        ("电口不足8个", "le", 7), ("电口不够8个", "le", 7), ("电口达不到8个", "le", 7),
        ("电口没到8个", "le", 7), ("电口少于8个", "le", 7), ("电口最多8个", "le", 8),
        ("电口不足8个不行", "ge", 8), ("电口不足8个，不行", "ge", 8),
        ("电口不足8个,不行", "ge", 8), ("电口不足8个。不行", "ge", 8),
        ("电口不够8个不行", "ge", 8), ("电口没到8个不行", "ge", 8),
        ("不行，电口不足8个", "ge", 8),
        ("电口不少于8个，电口不超过10个", "le", 10),
        ("电口不少于8个，光口不超过2个", "le_sfp", 2),
        ("24个千兆电口.4个万兆SFP+光口", "ge", 24),
        ("24个千兆电口.4个万兆SFP+光口", "xs", 4),
        ("24口.全千兆电口", "ge", 24),
        ("接入交换机，24口.全千兆电口", "ge", 24),
        # 裸 N口 + 另一句数出别的端口类型：电口地板不能丢（第 48 轮实测 24 口交 8 口）
        ("24口.2个千兆SFP光口", "ge", 24), ("24口.2个千兆SFP光口", "sfp", 2),
        ("接入交换机：24口.2个千兆SFP光口", "ge", 24),
        ("24口.千兆电口，4个万兆SFP+光口", "ge", 24),
        ("支持4口堆叠.24口", "ge", 24),
        # 「管理型」是产品类型不是管理口，不能被排除表误伤（第 49 轮实测 24 口掉 8 口）
        ("24口管理型交换机", "ge", 24), ("24口管理交换机", "ge", 24),
        # 「模块化」是产品形态不是模块槽；「1口管理」是管理口（第 50 轮实测两处都错交付）
        ("24口模块化交换机", "ge", 24),
        # 排除表统一加 (?!型|式|化)：形容词用法的品类说法全部放行
        ("24口堆叠式交换机", "ge", 24), ("24口扩展型交换机", "ge", 24),
        ("24口模块式交换机", "ge", 24),
        # 「整机带 N 个 <电口类>」是整机总数，不能与名称的 N 口相加（第 53 轮实测 8+8=16）
        ("8口千兆交换机，整机带8个千兆以太网口", "ge", 8),
        ("10口全千兆PoE一体化路由器，整机带10个千兆以太网口", "ge", 10),
        ("48口，整机带48个千兆电口，4个万兆SFP+", "ge", 48),
        ("48口，整机带48个千兆电口，4个万兆SFP+", "xs", 4),
        # 「整机带 4 个光口」不是电口总数，不得覆盖电口地板
        ("24口交换机，整机带4个光口", "ge", 24),
        # 光口写在整机数前面，电口地板不能丢（第 53 轮 T12 抓到的回归：24 电口被砍成 4）
        ("整机带4个千兆光口，24个千兆电口", "ge", 24),
        ("整机带4个千兆光口，24个千兆电口", "sfp", 4),
        ("24口交换机，整机带4个千兆光口和24个千兆电口", "ge", 24),
    ]
    for _t, _k, _v in _expect:
        _r = P.ports_from_feat(_t)
        if (_r.get(_k) or 0) != _v:
            _pf_bad.append(f"{_t} 期望 {_k}={_v}，实得 {_r}")
    for _t in ("整机支持4口堆叠", "整机支持2口风扇", "1口管理", "24口管理口",
               "4个模块槽", "24口扩展槽"):
        _r = P.ports_from_feat(_t)
        if _r.get("ge"):
            _pf_bad.append(f"{_t} 不是面板端口，实得 {_r}")
    for _t in ("电口不足8个,PoE不行", "光口不行，电口不足8个即可", "PoE不行，电口不足8个"):
        _r = P.ports_from_feat(_t)
        if _r.get("ge"):
            _pf_bad.append(f"{_t} 不应读成正向，实得 {_r}")
    # 半角逗号必须能断句（第 53 轮）：否则「无线不是必须,转发速率10Gbps」会跨句
    # 读出「无线速率≥10000Mbps」并空池——「转发速率」不是无线速率，父/子同错。
    _ph = P.compute_lines([{"name": "出口网关",
                            "feat": "出口网关，无线不是必须,转发速率10Gbps", "qty": 1}],
                          line_want="probe")
    _ph_gap = " ".join(str(g[2]) for g in (_ph.get("gaps") or []))
    if not (_ph.get("rows") or []) or "无线速率" in _ph_gap:
        _pf_bad.append(f"半角逗号断句 → rows={len(_ph.get('rows') or [])} gaps={_ph_gap[:40]}")
    # 无线需求判定改成矩阵（第 55 轮 T12 建议）：连续四轮同型漏网，都是「规则按句子写、
    # 断言按句子补、缺陷按族出现」。这里按四张矩阵跑，判定与选型同源（gw_wifi_need），
    # 不再依赖已经抓到的句子清单。
    import pick_engine as _PE
    _sku = {_s.model: _s for _s in _PE.load()}
    _wifi_bad = []
    # 矩阵一：否定前缀 × 对象 → 一律不要射频
    for _a in ("不", "没有", "没带", "未带", "没有带", "无"):
        for _b in ("无线", "无线功能", "无线覆盖"):
            if P.gw_wifi_need(f"出口网关，{_a}{_b}")[0]:
                _wifi_bad.append(f"否定「{_a}{_b}」被判成要射频")
    # 矩阵二：责任在 AP 的两种语序 → 不要射频
    for _s in ("出口网关，无线覆盖由AP负责", "出口网关，由AP做无线覆盖",
               "出口网关，要由AP做无线覆盖", "出口网关，无线覆盖交给AP",
               "出口网关，支持Wi-Fi覆盖由AP提供",
               "出口网关，无线覆盖由AP提供，网关仅路由"):
        if P.gw_wifi_need(_s)[0]:
            _wifi_bad.append(f"责任在 AP「{_s}」被判成要射频")
    # 矩阵三：整网级「无线覆盖」→ 不是网关射频需求（语料 108 条中 4 次全是整网级）
    for _s in ("客户要无线覆盖整个厂区200亩", "要做无线覆盖加认证计费",
               "无线覆盖强度不低于-65dBm", "出口网关，需要无线覆盖"):
        if P.gw_wifi_need(_s)[0]:
            _wifi_bad.append(f"整网级覆盖「{_s}」被判成设备级")
    # 矩阵四：正向动词 × 对象 → 一律要射频
    for _a in ("需", "需要", "要", "支持", "有", "带", "具有", "本机有", "含有"):
        for _b in ("无线", "无线功能"):
            if not P.gw_wifi_need(f"出口网关，{_a}{_b}")[0]:
                _wifi_bad.append(f"正向「{_a}{_b}」未判成要射频")
    if not P.gw_wifi_need("出口网关，本机自带无线覆盖")[0]:
        _wifi_bad.append("设备级覆盖「本机自带无线覆盖」未判成要射频")
    # 端到端双向：要射频的必须落真有射频机型；否定/整网级不得落射频机、也不得空池
    for _s, _want in (("出口网关，需无线", True), ("出口网关，没有无线", False),
                      ("出口网关，由AP做无线覆盖", False), ("8口网关，没有无线需求", False),
                      ("出口网关，有无线", True)):
        _nm, _ft = _s.split("，", 1)
        _o = P.compute_lines([{"name": _nm, "feat": _ft, "qty": 1}], line_want="probe")
        _rows_w = _o.get("rows") or []
        if _want and not _rows_w:
            _wifi_bad.append(f"「{_s}」应配射频机却空池")
        elif _want and not (_rows_w[0][2] in _sku and P._gw_has_wifi(_sku[_rows_w[0][2]])):
            _wifi_bad.append(f"「{_s}」配了无射频机")
        elif (not _want) and not _rows_w:
            _wifi_bad.append(f"「{_s}」不该空池")
        elif (not _want) and _rows_w[0][2] in _sku and P._gw_has_wifi(_sku[_rows_w[0][2]]):
            _wifi_bad.append(f"「{_s}」配了射频机")
    # 审查方独立 holdout：`tests/holdout/t12.tsv`，**入 git**，只由 T12 追加，实现方不得编辑。
    # 第 58 轮 T12 指出：放 .local/ 会被 .gitignore 排除，换机 / CI 等于没这个机制；
    # 且文件缺失时静默 0/0 绿 = 假通过。故此处三条硬失败：文件缺失、句数少于登记下限、轮次回退。
    _HO_MIN = None        # 由文件头 `# EXPECT_ROUNDS=56:12,...` 推导；缺失则硬失败
    _ho_path = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(
        os.path.abspath(__file__)))), "tests", "holdout", "t12.tsv")
    _ho = []
    _ho_reg = {}
    if not os.path.exists(_ho_path):
        _wifi_bad.append(f"holdout 文件缺失：{_ho_path}（冻结期望必须入 git，缺失即硬失败）")
    else:
        with open(_ho_path, encoding="utf-8") as _f:
            for _ln in _f:
                _ln = _ln.rstrip("\n")
                if _ln.startswith("# EXPECT_ROUNDS="):
                    # 每轮登记句数：防止「删掉最新 10 行」或「中间删一行 + 尾部补一行」
                    for _kv in _ln.split("=", 1)[1].split(","):
                        if ":" in _kv:
                            _k, _v = _kv.split(":", 1)
                            _ho_reg[int(_k)] = int(_v)
                    continue
                if not _ln or _ln.startswith("#"):
                    continue
                _r, _sent, _exp = _ln.split("\t")
                _ho.append((int(_r), _sent, _exp == "1"))
        _HO_MIN = sum(_ho_reg.values()) if _ho_reg else None
        if _HO_MIN is None:
            _wifi_bad.append("holdout 文件缺少 `# EXPECT_ROUNDS=` 登记行（下限不可推导，硬失败）")
        else:
            if len(_ho) < _HO_MIN:
                _wifi_bad.append(f"holdout 句数 {len(_ho)} < 登记下限 {_HO_MIN}（只许追加，不许删除历史行）")
            _cnt = {}
            for _r, _, _ in _ho:
                _cnt[_r] = _cnt.get(_r, 0) + 1
            for _r, _n in sorted(_ho_reg.items()):
                if _cnt.get(_r, 0) < _n:
                    _wifi_bad.append(f"holdout 第 {_r} 轮只剩 {_cnt.get(_r, 0)}/{_n} 句（历史行被删）")
        _rs = [r for r, _, _ in _ho]
        if _rs != sorted(_rs):
            _wifi_bad.append("holdout 轮次非单调（历史行被改动或插入）")
    _ho_fail = 0
    for _r, _s, _exp in _ho:
        if P.gw_wifi_need(_s)[0] != _exp:
            _ho_fail += 1
            _wifi_bad.append(f"holdout r{_r}「{_s}」期望 {_exp}，实得 {P.gw_wifi_need(_s)[0]}")
    _ho_rounds = sorted({r for r, _, _ in _ho})
    # 端到端固定四族各 2 条（T12 第 57 轮口径）：正向 / 否定前缀 / 责任在 AP 两语序 / 整网级。
    # 同一条分支换主语不算新覆盖，已合并；「8 口版」只留在假缺口那一族。
    _E2E = (
        ("出口网关，本机自带无线覆盖", True), ("出口网关，支持Wi-Fi 6", True),
        ("出口网关，没有无线", False), ("出口网关，本机不带无线", False),
        ("出口网关，下挂AP做无线覆盖", False), ("出口网关，所有无线AP由AC管理", False),
        # AP 侧被否定后翻转给本机：属同一族的另一侧，必须有端到端（第 58 轮 B-58-2）
        ("出口网关，无线覆盖不是由AP负责，而是由本机提供", True),
        ("出口网关，无线覆盖不由AP做，由本机做", True),
        ("出口网关，客户要无线覆盖整个厂区200亩", False), ("出口网关，所在大楼无线覆盖", False),
    )
    for _s, _want in _E2E:
        _nm, _ft = _s.split("，", 1)
        _o = P.compute_lines([{"name": _nm, "feat": _ft, "qty": 1}], line_want="probe")
        _rows_w = _o.get("rows") or []
        if not _rows_w:
            _wifi_bad.append(f"端到端「{_s}」空池")
        else:
            _has = _rows_w[0][2] in _sku and P._gw_has_wifi(_sku[_rows_w[0][2]])
            if _has != _want:
                _wifi_bad.append(f"端到端「{_s}」期望射频={_want}，实得 {_has}")
    # 第 60 轮 T12 指定的三条「顺序 / 宾语 / 括号」判别断言：
    # 只用「本机负+AP正」「本机正+AP负」两对锁不住顺序（两种顺序结论相同），
    # 必须用「两个分句各说各的」——归属优先会把 ap_owner 先命中而判反。
    for _s, _want in (("出口网关，无线覆盖由本机提供，AP负责办公楼覆盖", True),   # ① 顺序判别
                      ("出口网关，无线覆盖由AP负责，本机不负责", False)):        # ② 对照
        if P.gw_wifi_need(_s)[0] != _want:
            _wifi_bad.append(f"顺序判别「{_s}」期望 {_want}，实得 {P.gw_wifi_need(_s)[0]}")
    for _s in ("出口网关，本机提供，但本机不负责维护",          # ③ 宾语约束：有谓词无对象
               "出口网关，本机提供电源",
               "出口网关，整机内置风扇，不支持无线",
               "出口网关，本机负责安装，但不负责无线覆盖",
               "出口网关，本机提供机柜，不提供无线覆盖"):
        if P.gw_wifi_need(_s)[0]:
            _wifi_bad.append(f"宾语约束「{_s}」被判成要射频")
    for _s, _want in (("出口网关，无线覆盖由AP提供（由本机提供电源）", False),   # ④ 括号剥离
                      ("出口网关，本机负责无线覆盖（含AP管理）", True)):
        if P.gw_wifi_need(_s)[0] != _want:
            _wifi_bad.append(f"括号「{_s}」期望 {_want}，实得 {P.gw_wifi_need(_s)[0]}")
    # 第 61 轮 B-61-1：对象词要区分「能力」与「设备定语」
    for _s in ("出口网关，本机提供无线AP，覆盖由甲方负责", "出口网关，整机内置无线控制器",
               "出口网关，本机提供无线控制器，AP另配", "出口网关，本机负责管理无线控制器",
               "出口网关，无线覆盖由AP负责，本机提供无线AP", "出口网关，本机提供无线AP"):
        if P.gw_wifi_need(_s)[0]:
            _wifi_bad.append(f"设备定语「{_s}」被判成要射频")
    if not P.gw_wifi_need("出口网关，本机提供WLAN")[0]:
        _wifi_bad.append("同义词「本机提供WLAN」未判成要射频")
    # 5G / 信号：不判真，必须披露
    for _s in ("出口网关，客户要5G信号覆盖", "出口网关，需要5G信号覆盖整个厂区"):
        if P.gw_wifi_need(_s)[0] or not P.gw_wifi_ambiguous(_s):
            _wifi_bad.append(f"制式歧义「{_s}」应 need=False + 披露")
    # 补盲不算归属他人：本机自带无线 + AP 补盲 → 仍要射频，且不刷「责任方待确认」
    if not P.gw_wifi_need("出口网关，本机自带无线，覆盖由AP补盲")[0]:
        _wifi_bad.append("「本机自带无线，覆盖由AP补盲」被判成不要射频")
    # 第 62 轮：归属短语也必须绑定覆盖（甲方布线/供电/施工不是覆盖归属）
    for _s in ("出口网关，本机提供无线覆盖，由甲方负责布线",
               "出口网关，本机提供无线覆盖，由甲方负责供电",
               "出口网关，本机负责无线覆盖，由总包承担施工",
               "出口网关，本机负责无线漫游", "出口网关，本机负责无线终端接入",
               "出口网关，无线信号覆盖由本机提供", "出口网关，整机内置无线模块",
               "出口网关，本机支持5G无线", "出口网关，本机即无线AP"):
        if not P.gw_wifi_need(_s)[0]:
            _wifi_bad.append(f"应判要射频却判否「{_s}」")
    # 未知「无线X」不再判真（能力白名单），且必须披露
    for _s in ("出口网关，本机提供无线摄像头接入", "出口网关，本机提供无线门锁网关接入"):
        if P.gw_wifi_need(_s)[0]:
            _wifi_bad.append(f"未知设备「{_s}」被判成要射频")
    # ⑤ 「各管一半」类：同结果 + 必须披露（不得静默选边）
    for _s in ("无线覆盖由本机和AP各管一半", "本机负责一半，AP负责一半", "本机和AP分别承担无线覆盖"):
        _r = P.gw_wifi_need("出口网关，" + _s)
        if _r[0] or not P.gw_wifi_ambiguous("出口网关，" + _s):
            _wifi_bad.append(f"共同承担「{_s}」应 need=False + 披露，实得 {_r}")
    # 假缺口族（否定绑定 / 待定 + 口数下限）：必须出方案，不能 NO_ROW + 反写「需无线」
    for _s in ("8口网关，无线覆盖不是由本机负责", "8口网关，无线覆盖并非由本机提供",
               "8口网关，网关是否带无线待定", "8口网关，无线覆盖由本机提供的情况尚未确定"):
        _nm, _ft = _s.split("，", 1)
        if not (P.compute_lines([{"name": _nm, "feat": _ft, "qty": 1}],
                                line_want="probe").get("rows") or []):
            _wifi_bad.append(f"端到端「{_s}」空池（假缺口）")
    # 第 63 轮：5G 制式歧义 / 2 字设备族已收 / 信号左侧窗口 / 归属披露镜像
    for _s in ("网关支持5G上行", "整机内置5G模块", "本机支持5G回传", "本机支持5G专网"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"裸 5G「{_s}」被判成要射频")
    for _s in ("本机支持5GHz无线", "本机支持5G无线", "支持双频无线"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"5GHz/双频「{_s}」应判要射频")
    for _s in ("本机提供无线门禁接入", "本机提供无线门铃接入", "本机提供无线话筒接入",
               "本机提供无线打印接入", "本机提供无线投屏接入", "本机提供无线对讲接入",
               "本机提供无线扫码接入", "本机提供无线门禁覆盖", "本机提供无线AP覆盖"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"设备定语「{_s}」被判成要射频")
    for _s in ("本机提供无线终端接入", "本机提供无线接入", "本机负责无线漫游", "整机内置无线模块"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"能力「{_s}」应判要射频")
    for _s in ("无线网络信号覆盖由本机提供", "无线局域网信号覆盖由本机提供"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"信号左侧带能力词「{_s}」应判要射频")
    if P.gw_wifi_need("出口网关，客户要5G信号覆盖") != (False, True):
        _wifi_bad.append("「客户要5G信号覆盖」应 False + 披露")
    if P.gw_wifi_ambiguous("8口网关，整机内置风扇，不支持无线，由甲方负责供电"):
        _wifi_bad.append("「由甲方负责供电」凭空造出覆盖归属披露")
    if not P.gw_wifi_ambiguous("无线覆盖由甲方负责"):
        _wifi_bad.append("「无线覆盖由甲方负责」应披露")
    if P.gw_wifi_ambiguous("本机提供无线覆盖，由甲方负责布线"):
        _wifi_bad.append("「本机提供无线覆盖，由甲方负责布线」不该披露")
    # 第 64 轮 B-64-1：5GHz/5G频段/5G双频/2.4G+5G 是射频，不许静默判否
    for _s in ("本机支持5GHz", "本机支持5G频段", "本机支持5G双频",
               "本机支持2.4G/5G双频", "本机支持5G频段无线"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"频段写法「{_s}」被判成不要射频（静默漏配）")
    # 判不了的裸 5G：不判真，但必须披露（R-64-4 不变式）
    for _s in ("网关支持5G", "客户要5G信号覆盖"):
        _r = P.gw_wifi_need("出口网关，" + _s)
        if _r != (False, True) or not P.gw_wifi_ambiguous("出口网关，" + _s):
            _wifi_bad.append(f"裸 5G「{_s}」应 False + 披露，实得 {_r}")
    # 第 64 轮 B-64-2：WLAN / 射频 的同义写法要和「无线」同规则（设备定语不算能力）
    for _s in ("本机提供WLAN AP", "整机内置WLAN控制器", "本机提供WLAN网卡", "本机提供射频识别"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"WLAN/射频 设备定语「{_s}」被判成要射频")
    # 第 64 轮 B-64-3：短语右边界——「无线网络摄像机」「无线接入点」是设备名
    for _s in ("本机提供无线网络摄像机接入", "无线局域网摄像头接入",
               "本机提供无线网络门禁接入", "本机提供无线接入点"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"设备名词「{_s}」被短语前缀吞掉判成要射频")
    # 第 65 轮 B-65-1：频段句必须有需求谓词/本机，提问、排除、可选、他方能力都不算
    for _s in ("客户问5GHz频段", "本项目不考虑5GHz", "5G频段可选", "5G频段非必须",
               "不要求5G双频", "AP支持2.4G/5G双频，网关只做路由"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"非需求句「{_s}」被判成要射频")
    for _s in ("本机支持5GHz", "本机支持5G频段", "本机支持2.4G/5G双频", "支持5GHz"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"频段需求「{_s}」被判成不要射频")
    # 第 65 轮 B-65-2：右边界翻正向枚举——「无线接入网关」不算，「无线网络」裸形态要算
    for _s in ("本机提供无线接入网关", "本机提供无线接入控制器", "本机提供WLAN接入网关",
               "本机提供无线接入点", "本机提供无线网络摄像机接入"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"设备名「{_s}」被前缀吞掉")
    for _s in ("本机提供无线网络", "本机提供无线网络能力", "本机提供无线局域网"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"裸形态「{_s}」应判要射频")
    # R-65-4：只写「覆盖」不写介质 → 判真但必须披露
    if P.gw_wifi_need("出口网关，本机负责覆盖")[0] is not True or not P.gw_wifi_ambiguous("出口网关，本机负责覆盖"):
        _wifi_bad.append("「本机负责覆盖」应判真且披露介质不明")
    # 第 66 轮 B-66-1：对象集与蜂窝集冲突时蜂窝优先（剥离 token，不整句早退）
    for _s in ("本机支持5G频段专网", "网关提供5G频段专网上行", "本机支持5G频段上行",
               "整机内置5G频段模块", "本机提供5G频段专网接入"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"蜂窝句「{_s}」被判成要射频")
    for _s in ("本机支持5G频段专网，本机提供无线覆盖", "本机支持5G频段专网，另需无线覆盖"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"混合句「{_s}」应保留无线覆盖那半句的需求")
    # R-66-3：能力后缀去掉 服务/需求 后，规划/需求分析服务与能力词同规则
    for _s in ("本机提供无线网络需求分析服务", "本机提供无线网络规划服务"):
        if P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"服务句「{_s}」被判成要射频")
    for _s in ("本机提供无线网络能力", "本机提供无线网络", "本机提供无线接入"):
        if not P.gw_wifi_need("出口网关，" + _s)[0]:
            _wifi_bad.append(f"能力句「{_s}」应判要射频")
    # 第 69 轮 B-69-1：列头否定要在「行名 + 规格」的真实拼串上生效（作用域不再锚首）
    for _s in ("8口网关 不含：监控、无线覆盖", "8口网关 不含监控、无线覆盖",
               "不包含监控、门禁、无线覆盖", "8口网关 不含AP、无线覆盖",
               "备注：不含：监控、无线覆盖"):
        if P.gw_wifi_need(_s)[0] or P.gw_wifi_ambiguous_reason(_s):
            _wifi_bad.append(f"列头否定「{_s}」端到端应判不要、且不出理由")
    if P.gw_wifi_need("不含：监控，另需无线覆盖") != (True, False) \
            or P.gw_wifi_ambiguous_reason("不含：监控，另需无线覆盖") != "partial_neg":
        _wifi_bad.append("「不含：监控，另需无线覆盖」应判真且给 partial_neg 原因，不许静默")
    # 第 68 轮 B-68-1：裸对象的理由必须与判定同向；列头否定作用到整串清单
    for _s in ("不含：无线覆盖", "不支持：无线覆盖", "不含 无线覆盖", "不含：监控、无线覆盖"):
        if P.gw_wifi_need(_s)[0] or P.gw_wifi_ambiguous_reason(_s):
            _wifi_bad.append(f"列头否定「{_s}」不该判真，也不该出「已按本机提供」的理由")
    if P.gw_wifi_need("无线网络信号覆盖") != (True, False) or P.gw_wifi_ambiguous_reason("无线网络信号覆盖") != "bare":
        _wifi_bad.append("「无线网络信号覆盖」是裸对象（三个载体词），应判 True+bare")
    # 第 68 轮（D-401 ⑦）：裸对象——整格只有对象短语时算「本机要提供覆盖」，并带可见说明
    for _s in ("无线覆盖", "无线网络覆盖", "无线局域网覆盖", "无线接入", "8口网关 无线覆盖"):
        if P.gw_wifi_need(_s) != (True, False) or P.gw_wifi_ambiguous_reason(_s) != "bare":
            _wifi_bad.append(f"裸对象「{_s}」应判 True+bare")
    for _s in ("所在大楼无线覆盖", "整栋楼无线覆盖", "WiFi", "无线", "监控、WiFi、广播"):
        if P.gw_wifi_need(_s) != (False, False):
            _wifi_bad.append(f"非裸对象「{_s}」不该判真")
    if P.gw_wifi_ambiguous_reason("无线覆盖 由甲方负责") != "owner":
        _wifi_bad.append("裸对象带归属时原因码必须是 owner，不能报 bare 说成「本机提供」")
    # 第 67 轮 B-67-1：5G 左边界——2.5G/25G/10G 不是 5G 制式（holdout 只存 need，这几条靠 amb 断言）
    for _s in ("客户要求核心到楼层25G，接入到桌面10G", "支持2.5G电口", "2.5G电口≥4",
               "本机带4个2.5G电口", "10G/25G上联", "25G光口上行", "核心25G上行"):
        if P.gw_wifi_need("出口网关，" + _s) != (False, False) or P.gw_wifi_ambiguous("出口网关，" + _s):
            _wifi_bad.append(f"速率写法「{_s}」被当成 5G 制式")
    # 第 67 轮 B-67-2：披露文案必须按真实原因取，不许说句子里没有的事
    _why_expect = {
        "无线覆盖由甲方负责": "owner",
        "客户要5G信号覆盖": "tech",
        "无线覆盖由本机和AP各管一半": "shared",
        "网关是否带无线待定": "tbd",
        "本机负责覆盖": "medium",
    }
    for _s, _w in _why_expect.items():
        _got = P.gw_wifi_ambiguous_reason("出口网关，" + _s)
        if _got != _w:
            _wifi_bad.append(f"披露原因「{_s}」应 {_w}，实得 {_got or '空'}")
    if P.gw_wifi_ambiguous_reason("出口网关，2.5G电口≥4"):
        _wifi_bad.append("「2.5G电口≥4」不该有任何无线披露")
    print(f"  holdout：{len(_ho) - _ho_fail}/{len(_ho)} 绿（轮次 {','.join(str(x) for x in _ho_rounds)}）")
    for _m in _wifi_bad:
        _pf_bad.append(f"无线矩阵 → {_m}")
    for _m in _pf_bad:
        print("  !! 端口解析 →", _m)
    if _pf_bad:
        bad.append(("端口解析回归", f"{len(_pf_bad)} 条不符（首条：{_pf_bad[0]}）"))

    static_n = len(CASES)   # N-117-2：分母分两种——静态用例数（只许增）与总数（含运行时追记的失败名）
    seen = set(CASES)
    for t, _ in bad:
        if t not in seen:
            CASES.append(t)
    for t, why in bad:
        print(f"  !! {t[:34]} → {why}")
    print(f"静态用例：{static_n}")
    print(f"自然语言自检：{len(CASES) - len(bad)}/{len(CASES)} 通过")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
