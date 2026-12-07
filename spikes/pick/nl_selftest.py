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

    # D-388 / 盲审 C8：天线方向能力必须真的被读到（以前全库零读取，等于能力不存在）；
    # 且解析异常不得静默返回空字典。
    import pick_engine as _E
    _sw = [m for m, v in _E.antenna_pattern_map().items() if v == "switchable"]
    if "MODEL-0593(H)" not in _sw:
        bad.append(("天线能力", f"能力表未读到 RAP7361 的 switchable（读到 {len(_sw)} 台）"))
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
        ("空机箱", [("核心", 1, "MODEL-0540")], "空机箱"),
        ("族属不符", [("机框", 1, "MODEL-0444"), ("板卡", 1, "MODEL-0132"),
                      ("主控", 2, "MODEL-0162"), ("电源", 4, "MODEL-0578")], "族属"),
        ("超槽位", [("机框", 1, "MODEL-0533"), ("板卡", 3, "MODEL-0119"),
                    ("电源", 2, "MODEL-0566")], "槽位"),
        ("缺主控", [("机框", 1, "MODEL-0540"), ("板卡", 1, "MODEL-0132"),
                    ("电源", 2, "MODEL-0572")], "主控"),
        ("缺电源", [("机框", 1, "MODEL-0540"), ("板卡", 1, "MODEL-0132"),
                    ("主控", 2, "MODEL-0138")], "电源"),
        ("电源混型", [("机框", 1, "MODEL-0542"), ("板卡", 1, "MODEL-0142"),
                      ("电源甲", 1, "MODEL-0570"), ("电源乙", 1, "MODEL-0563")], "混"),
    ]
    for _name, _neg_rows, _kw in _neg:   # 变量名不能叫 _rows，会遮住上面的 _rows() 函数
        _got = " ".join(str(x[2]) for x in P.chassis_selfcheck([_row(*r) for r in _neg_rows]))
        if _kw not in _got:
            bad.append(("机框自洽-" + _name, f"没报出来：{_got[:40] or '（空）'}"))
    # 正向：正常组合行（子件写在说明里）不得误报
    _ok = P.chassis_selfcheck([_row("框式核心", 2, "MODEL-0540 组合",
                                    "机箱MODEL-0540+主控MODEL-0138×2+电源MODEL-0572×4+线卡MODEL-0133×8")])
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
    # 第 53 轮：无线需求原来只认「带」字族 —— 「需无线 / 需要无线 / 要无线 / 支持无线」
    # 十种正常写法全部不触发，最终选出无射频网关且 gaps 为空（静默漏配）。
    # 正向四条必须落到真有射频的机型；反向四条不得触发。
    import pick_engine as _PE
    _sku = {_s.model: _s for _s in _PE.load()}
    for _f in ("需无线", "需要无线", "要无线", "支持无线"):
        _o = P.compute_lines([{"name": "出口网关", "feat": f"出口网关，{_f}", "qty": 1}],
                             line_want="probe")
        _rows_w = _o.get("rows") or []
        _pick_m = _rows_w[0][2] if _rows_w else "空池"
        if not _rows_w or not (_pick_m in _sku and P._gw_has_wifi(_sku[_pick_m])):
            _pf_bad.append(f"无线需求「{_f}」→ {_pick_m}（无射频）")
    for _f in ("不需要无线", "无需无线", "不要无线", "无线不是必须"):
        _o = P.compute_lines([{"name": "出口网关", "feat": f"出口网关，{_f}", "qty": 1}],
                             line_want="probe")
        _rows_w = _o.get("rows") or []
        if _rows_w and _rows_w[0][2] in _sku and P._gw_has_wifi(_sku[_rows_w[0][2]]):
            _pf_bad.append(f"否定写法「{_f}」却配了无线网关")
    # 第 54 轮：「有」被「没有 / 所有」抠出来、裸「无线覆盖」被当正向 —— 三族反向误伤。
    # 父版本这三族都对；这里必须钉死，否则带端口需求会变 NO_ROW + 缺口文案写反。
    for _f in ("没有无线", "没有无线需求", "没有WiFi", "所有无线AP由AC管理",
               "无线覆盖由AP负责", "无线覆盖交给AP", "无线覆盖由AP提供，网关仅路由"):
        _o = P.compute_lines([{"name": "出口网关", "feat": f"出口网关，{_f}", "qty": 1}],
                             line_want="probe")
        _rows_w = _o.get("rows") or []
        if _rows_w and _rows_w[0][2] in _sku and P._gw_has_wifi(_sku[_rows_w[0][2]]):
            _pf_bad.append(f"反向写法「{_f}」却配了无线网关")
    # 带端口时不得变成假缺口（客户说不要无线，缺口却写「需无线」）
    for _f in ("没有无线需求", "无线覆盖由AP负责"):
        _o = P.compute_lines([{"name": "8口网关", "feat": f"8口网关，{_f}", "qty": 1}],
                             line_want="probe")
        if not (_o.get("rows") or []):
            _pf_bad.append(f"「8口网关，{_f}」误成空池")
    # 「有无线」是正向，不能被「没有 / 所有」的排除误伤
    _o = P.compute_lines([{"name": "出口网关", "feat": "出口网关，有无线", "qty": 1}],
                         line_want="probe")
    _rows_w = _o.get("rows") or []
    if not _rows_w or not (_rows_w[0][2] in _sku and P._gw_has_wifi(_sku[_rows_w[0][2]])):
        _pf_bad.append("正向「有无线」未落射频机")
    for _m in _pf_bad:
        print("  !! 端口解析 →", _m)
    if _pf_bad:
        bad.append(("端口解析回归", f"{len(_pf_bad)} 条不符（首条：{_pf_bad[0]}）"))

    seen = set(CASES)
    for t, _ in bad:
        if t not in seen:
            CASES.append(t)
    for t, why in bad:
        print(f"  !! {t[:34]} → {why}")
    print(f"自然语言自检：{len(CASES) - len(bad)}/{len(CASES)} 通过")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
