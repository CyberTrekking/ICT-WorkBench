"""框式机箱自动补齐：机箱 + 管理板 + 业务板 + 电源。

规则来源：用户 2026-12-07 拍板「清单只写框式机箱、没写板卡电源时，系统自动补齐」。
背景：案例1 只报了 MODEL-0540 机箱，案例7 报了 MODEL-0181 + MODEL-0230 机箱，都没配业务板卡，
客户买回去是空铁盒，属于 D-023 / R-07 的不自洽。本模块负责补齐，并把补的件写进
「方案补充设备」区，单价用售价（对外报价单口径）。

补件口径（按报价单主数据，2026-11-23 版）：
    MODEL-0230   机箱 17,550 | 管理板 MODEL-0138 13,845 | 电源 MODEL-0572 2,580
              业务板 MODEL-0133 5,338（24 光口 + 2 万兆）
    MODEL-0181  机箱 6,825  | 管理板 MODEL-0162 5,255 | 电源 MODEL-0578 2,767
              业务板 MODEL-0159 9,660（24 光 + 24 电 + 2 万兆）

业务板块数：按「下游接入/汇聚设备台数 ÷ 24口」向上取整，再在机箱间均分，每台至少 1 块。
电源：每台 2 个（1+1 冗余），这是框式设备的基本要求。
"""
import re

# 机箱型号 → (管理板, 电源, 默认业务板, 业务板端口数)
FRAME = {
    "MODEL-0540": ("MODEL-0138", "MODEL-0572", "MODEL-0133", 24),
    "MODEL-0444": ("MODEL-0162", "MODEL-0578", "MODEL-0159", 24),
    "MODEL-0538": ("MODEL-0133", "MODEL-0572", "MODEL-0133", 24),
    "MODEL-0442": ("MODEL-0162", "MODEL-0578", "MODEL-0159", 24),
}

# 售价（对外报价口径），与主数据一致
PRICE = {
    "MODEL-0138": 13845,
    "MODEL-0162": 5255,
    "MODEL-0572": 2580,
    "MODEL-0578": 2767,
    "MODEL-0133": 5338,
    "MODEL-0159": 9660,
}

DESC = {
    "MODEL-0138": "MODEL-0230 主控/管理板，框式核心必配（否则整机无法启动）",
    "MODEL-0162": "MODEL-0181 管理模块，框式核心必配（否则整机无法启动）",
    "MODEL-0572": "600W 交流电源模块（1+1 冗余配置）",
    "MODEL-0578": "600W 交流电源模块，MODEL-0181 专用（1+1 冗余配置）",
    "MODEL-0133": "24 口千兆光 + 2 口万兆业务板（核心下行光口）",
    "MODEL-0159": "24 光 + 24 电 + 2 万兆 光网融合业务板",
}

CHASSIS = re.compile(r"^(MODEL-)?(MODEL-0230|MODEL-0228|MODEL-0181?|MODEL-0179)$", re.I)
DOWNSTREAM = re.compile(r"MODEL-0170|MODEL-0163|MODEL-0192|MODEL-0202|MODEL-0184|ES1\d{2}|YS1\d{2}|ES2\d{2}", re.I)


def attach(recs, with_price=True):
    """recs 为 fill_orig 的 (no,name,qty,unit,model,price,amt,note,is_sub) 列表。
    返回 (new_recs, notes)。不动原行，只往后追加补充件。"""
    chassis = []
    downstream = 0
    for rec in recs:
        model = str(rec[4] or "")
        if CHASSIS.match(model):
            chassis.append(rec)
        elif DOWNSTREAM.search(model) and not rec[8]:
            downstream += rec[2] or 0
    if not chassis:
        return recs, []

    notes = []
    add = []
    n_box = sum((r[2] or 1) for r in chassis)
    # 每块业务板 24 口；下游总台数决定板卡总块数，再按机箱均分
    boards_total = max(1, -(-downstream // 24)) if downstream else 1
    per_box = max(1, -(-boards_total // max(1, n_box)))

    for rec in chassis:
        qty = rec[2] or 1
        _, box_name, _, _, box_model, _, _, _, _ = rec
        mgmt, psu, board, ports = FRAME.get(box_model, FRAME["MODEL-0540"])
        for model, q, why in ((mgmt, qty, "管理板"),
                              (board, qty * per_box, "业务板"),
                              (psu, qty * 2, "电源")):
            price = PRICE.get(model, 0) if with_price else 0
            add.append([None, f"{box_name or box_model}必配：{why}",
                        q, "块" if why != "电源" else "个", model, price,
                        round(price * q, 2), DESC.get(model, ""), True])
        notes.append(f"{box_model} ×{qty}：补 {mgmt} ×{qty}、{board} ×{qty * per_box}、{psu} ×{qty * 2}")

    return recs + add, notes
