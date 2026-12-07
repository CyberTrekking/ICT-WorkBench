"""框式设备缺件检查：机箱配了、板卡 / 电源没配。

背景：案例1 给客户配了 2 台 MODEL-0540（主机箱，6 个业务槽位），案例7 配了
4 台 MODEL-0444 —— 清单里都没有业务板卡、没有管理板、没有电源模块。
这种方案客户买回去就是一排空铁盒，机器开不起来，属于 D-023 / R-07 的不自洽。

为什么会这样：这两案走的是「照单核价」，客户原单只写了机箱型号，引擎照着报，
不会自作主张加件。所以本检查不改金额、不擅自补件，只负责**把它们揪出来并提示**，
由人去确认槽位、端口数量和电源冗余。

用法：
    python3 spikes/pick/audit_frame.py            # 扫描 out/ 下九案例报价
"""
import glob
import os
import re
import sys

import openpyxl

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")

# 框式（机框式）设备：整机由机箱 + 业务板卡 + 管理板 + 电源组成，单卖机箱不可用
CHASSIS = re.compile(r"^(MODEL-)?(MODEL-0230|MODEL-0228|MODEL-0181?|MODEL-0231|MODEL-0227)\b", re.I)
# 能证明「这套机箱配齐了」的件
FILLER = re.compile(r"^(M|MF)\d{4}|-CM\b|MODEL-0562[FM]?\d{3}|MODEL-0582\d{3}|电源模块|业务板|管理板", re.I)
MODEL = re.compile(r"^MODEL-[A-Z0-9]")


def scan_rows(path):
    """返回 [(sheet, 型号)]，把整本 workbook 的型号串扫出来（各案表结构不同，只认型号样式）。"""
    w = openpyxl.load_workbook(path, data_only=True)
    out = []
    for sh in w.worksheets:
        for r in range(1, min(sh.max_row, 300) + 1):
            for c in range(1, min(sh.max_column, 20) + 1):
                v = sh.cell(r, c).value
                if isinstance(v, str):
                    t = v.strip()
                    if len(t) < 40 and (("MODEL-" in t) or re.match(r"^(M|MF)\d{4}|^MODEL-0562", t, re.I)):
                        out.append((sh.title, t))
    return out


def check(path):
    rows = scan_rows(path)
    models = [t for _s, t in rows]
    chass = [t for t in models if CHASSIS.search(t)]
    if not chass:
        return []
    fillers = [t for t in models if FILLER.search(t) and not CHASSIS.search(t)]
    issues = []
    for t in chass:
        # 一台机箱要配：业务板卡（M/MF 系列）+ 电源（PA/PAF/PSE）。两类都缺才算「裸机箱」
        has_board = any(re.match(r"^(MODEL-)?(M|MF)\d{4}", f, re.I) for f in fillers)
        has_psu = any(re.search(r"PA[FM]?\d{3}|PSE\d{3}|电源", f, re.I) for f in fillers)
        if not has_board and not has_psu:
            issues.append((t, "机箱、板卡、电源全缺 —— 客户拿到的是空铁盒"))
        elif not has_board:
            issues.append((t, "缺业务板卡 —— 机箱有电但没端口"))
        elif not has_psu:
            issues.append((t, "缺电源模块 —— 板卡插不亮"))
    return issues


def main():
    files = sorted(glob.glob(os.path.join(OUT, "案例*-报价（*.xlsx")))
    files += sorted(glob.glob(os.path.join(OUT, "nl", "*.xlsx")))
    bad = 0
    for f in files:
        try:
            issues = check(f)
        except Exception as e:  # noqa: BLE001
            print(f"!! {os.path.basename(f)} 读取失败: {e}")
            continue
        if issues:
            bad += 1
            print(f"\n{os.path.basename(f)}")
            for m, why in issues:
                print(f"   {m:26} {why}")
    print(f"\n扫描 {len(files)} 个文件，{bad} 个存在框式缺件")


if __name__ == "__main__":
    main()
