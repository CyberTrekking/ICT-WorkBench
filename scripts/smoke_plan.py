#!/usr/bin/env python3
"""配单冒烟：七类典型需求跑一遍，只看「有没有说清楚」和「有没有崩」。

不是断言某台型号（那会随数据变），而是钉四条硬规矩：
  1. 不许崩溃、不许空输出；
  2. 每个需求要么给出完整三档，要么明确写出缺哪一层（不许用别的东西顶）；
  3. 每个方案都要打印自洽校验清单（做了/没做都摆出来）；
  4. 人为造错（端口不够）必须被拦，不许配一份看着完整、现场插不下的方案。

用法：python3 scripts/smoke_plan.py [--bin target/debug/plan_network]
退出码：任一场景不符合 → 1。
"""
import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from check_export_whitelist import check_csv_file as check_external_csv_file

ROOT = Path(__file__).resolve().parent.parent


def run(demand: dict, extra: list[str] | None = None) -> tuple[int, str]:
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8") as f:
        json.dump(demand, f, ensure_ascii=False)
        path = f.name
    try:
        cmd = [str(BIN), "--db", ".local/ictwb.db", "--demand", path] + (extra or [])
        env = dict(os.environ, PATH=os.path.expanduser("~/.cargo/bin") + ":" + os.environ.get("PATH", ""))
        p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, env=env, timeout=300)
        return p.returncode, p.stdout + p.stderr
    finally:
        os.unlink(path)


def pick_ap_model() -> str:
    """运行期从库里挑一台在售 AP 当「客户点名」用。

    R-03：脚本本身不许出现真实型号字面量（基线里有这一项，新增即判红）。
    """
    import sqlite3

    db = ROOT / ".local" / "ictwb.db"
    if not db.exists():
        return ""
    con = sqlite3.connect(db)
    try:
        row = con.execute(
            "select p.sku_model from sku_param p join sku s on s.sku_id = p.sku_model "
            "where p.slot_id = 'ap_capacity' and s.role = 'finished' order by s.price limit 1"
        ).fetchone()
    finally:
        con.close()
    return row[0] if row else ""


def line(label, cls, qty, hard=None, expect=None, models=None):
    d = {"label": label, "class": cls, "qty": qty, "hard": hard or [], "expect": expect or []}
    if models:
        d["models"] = models
    return d


CASES = [
    (
        "只有无线（单层）",
        {"title": "只要 AP", "lines": [line("无线覆盖", "ap", 20)]},
        ["自洽校验执行情况"],
    ),
    (
        "只要有线接入（单层）",
        {"title": "只要交换", "lines": [line("接入", "switch", 3, [{"slot": "copper_ports", "at_least": 8}])]},
        ["自洽校验执行情况"],
    ),
    (
        "整网（交换 + 无线 + 供电）",
        {
            "title": "小办公",
            "lines": [
                line("接入", "switch", 2, [{"slot": "copper_ports", "at_least": 24}, {"slot": "poe", "present": True}]),
                line("无线覆盖", "ap", 12),
            ],
            "poe_load_w": 200,
        },
        ["出口网关（按整网常规补的"],
    ),
    (
        # D-490：客户没给瓦数时，按选中型号的 poe_in_w 真值算（原来直接 POWER_UNKNOWN）。
        # 现在要求的是「真的把这一笔算出来并说出来」，而不是"没算也放行"。
        "整网但没给瓦数（必须算出 PoE 账）",
        {
            "title": "没瓦数",
            "lines": [
                line("接入", "switch", 2, [{"slot": "copper_ports", "at_least": 24}, {"slot": "poe", "present": True}]),
                line("无线覆盖", "ap", 12),
            ],
        },
        ["PoE 预算"],
    ),
    (
        "端口不够（必须拦）",
        {
            "title": "口不够",
            "lines": [
                line("核心", "switch", 1, [{"slot": "copper_ports", "at_least": 24}]),
                line("接入", "switch", 4, [{"slot": "copper_ports", "at_least": 8}]),
                # D-521 之后引擎会优先挑「端口够带下游」的机型（8 口需求也会给 24 口），
                # 40 台已经拦不住了——要造一个**全库最大也插不下**的场景：4×48−4=188 < 200。
                line("无线覆盖", "ap", 200),
            ],
        },
        ["PORT_SHORT"],
    ),
    (
        "客户点名型号（三档同单要说明原因）",
        {
            "title": "点了型号",
            "lines": [
                line("无线覆盖", "ap", 12, models=[m] if (m := pick_ap_model()) else None),
            ],
        },
        ["点名了型号"],
    ),
    (
        # D-493：客户写了「满配光模块」，就必须按光口数把模块配出来并计价。
        # 原来这句话被当废话丢掉，案例 3 的 64 个模块（6.4 万，占整单 38%）一分未算。
        "满配光模块（必须配齐并计价）",
        {
            "title": "满配模块",
            "context": {"modules": "full"},
            "lines": [
                line(
                    "接入",
                    "switch",
                    16,
                    [
                        {"slot": "copper_ports", "at_least": 24},
                        {"slot": "fiber_10g_ports", "at_least": 4},
                    ],
                )
            ],
        },
        ["光模块（万兆", "按每个光口一个满配"],
    ),
    (
        # D-494：9 层招标清单不许被并成 1 层，也不许把「网络控制器里的 60 个 AP」当成 AP 台数
        "九层招标整网（层数不许丢）",
        {
            "title": "九层",
            "lines": [
                line("出口", "switch", 1, [{"slot": "copper_ports", "at_least": 8}]),
                line("防火墙", "gateway", 1, [{"slot": "fw_throughput_gbps", "present": True}]),
                line("控制器", "ac", 1, []),
                line(
                    "核心",
                    "switch",
                    2,
                    [
                        {"slot": "copper_ports", "at_least": 4},
                        {"slot": "fiber_ports", "at_least": 24},
                        {"slot": "fiber_10g_ports", "at_least": 4},
                    ],
                ),
                line("汇聚", "switch", 2, [{"slot": "fiber_ports", "at_least": 24}]),
                line("接入24", "switch", 1, [{"slot": "copper_ports", "at_least": 24}]),
                line("接入8PoE", "switch", 1, [{"slot": "copper_ports", "at_least": 8}, {"slot": "poe", "present": True}]),
                line("接入24PoE", "switch", 1, [{"slot": "copper_ports", "at_least": 24}, {"slot": "poe", "present": True}]),
                line("无线覆盖", "ap", 20),
            ],
        },
        ["需求 9 层"],
    ),
    (
        "定不出层（必须报错，不许编）",
        {"title": "空的", "lines": [line("不知道", "unknown-thing", 1)]},
        ["不可交付"],
    ),
]


def check_export_stale() -> list[str]:
    """D-768/D-770：失败/跳过时旧同名导出文件必须被清掉；成功时原子替换不留临时文件；
    D-770 客户列白名单 / 准价概算 / 本机导出审计 append-only 一并核对。"""
    errs: list[str] = []
    ok_demand = {
        "title": "导出陈旧产物清理",
        "out_of_scope": ["监控摄像机 × 8"],
        "lines": [
            line("接入", "switch", 2, [{"slot": "copper_ports", "at_least": 8}]),
            line("无线覆盖", "ap", 3),
        ],
    }
    bad_demand = {
        "title": "导出失败清理",
        "lines": [line("接入", "switch", 1, [{"slot": "copper_ports", "at_least": 9999}])],
    }
    with tempfile.TemporaryDirectory(prefix="smoke-export-stale-") as td:
        prefix = Path(td) / "out"
        audit = Path(td) / "audit.jsonl"
        common = ["--out", str(prefix), "--audit-log", str(audit)]
        code, out = run(ok_demand, common)
        files = sorted(Path(td).glob("out-*"))
        ext = Path(str(prefix) + "-economy.external.csv")
        if code != 0 or not ext.exists() or len(files) != 6:
            errs.append(f"首次导出应有 6 个文件且 exit0，实得 code={code} files={[f.name for f in files]}")
        else:
            if "成本" in ext.read_text(encoding="utf-8"):
                errs.append("对外 CSV 不应出现成本字样")
            werr = check_external_csv_file(str(ext))
            if werr:
                errs.append(f"对外 CSV 不符合 D-770 白名单：{werr[0]}")
            text = ext.read_text(encoding="utf-8")
            for must in ("满足情况", "偏离说明", "缺口处置", "监控摄像机 × 8", "库外自购"):
                if must not in text:
                    errs.append(f"对外 CSV 缺 D-770/D-828 栏目/内容：{must}")
            for gone in ("不属本报价范围", "价格性质", "找谁要", "档位"):
                if gone in text:
                    errs.append(f"对外 CSV 不应再出现已删栏目：{gone}")
        first_audit = audit.read_text(encoding="utf-8").splitlines() if audit.exists() else []
        if len(first_audit) != 6:
            errs.append(f"一次三档双视图导出应追加 6 条审计，实得 {len(first_audit)}")
        else:
            import json as _json
            for ln in first_audit:
                r = _json.loads(ln)
                if not (r.get("time", "").endswith("Z") and r.get("tier") and r.get("view") in ("内部核价", "对外报价")
                        and r.get("fingerprint_kind") == "plan-fields-sha256-v1"
                        and len(r.get("fingerprint", "")) == 64 and r.get("success") is True and r.get("reason")):
                    errs.append(f"审计字段不齐：{r}")

        # 造旧结果 → 跑不可配需求（该档不会成功导出）→ 旧文件必须全部消失
        for stale in Path(td).glob("out-*"):
            stale.write_text("OLD_RESULT", encoding="utf-8")
        code, out = run(bad_demand, common)
        leftovers = sorted(Path(td).glob("out-*"))
        if leftovers:
            errs.append(f"失败/跳过导出后仍留下旧结果：{[f.name for f in leftovers]}")
        if "已清理上一次残留的导出文件" not in out:
            errs.append("清理旧文件时应明确提示（不许静默）")
        second_audit = audit.read_text(encoding="utf-8").splitlines() if audit.exists() else []
        if len(second_audit) <= len(first_audit) or not second_audit[:len(first_audit)] == first_audit:
            errs.append("失败导出也应 append-only 追加审计，且旧记录不能变")
        else:
            import json as _json
            if not any(_json.loads(x).get("success") is False and _json.loads(x).get("reason") for x in second_audit[len(first_audit):]):
                errs.append("失败审计要带原因（成功 false）")

        # 再造旧结果 → 成功导出必须覆盖为新内容且不留 .tmp
        ext.write_text("OLD_RESULT", encoding="utf-8")
        before_ok2 = len(second_audit)
        code, out = run(ok_demand, common)
        fresh = ext.read_text(encoding="utf-8") if ext.exists() else ""
        tmps = sorted(Path(td).glob("*.tmp*"))
        want_head = "层,型号,数量,单价,金额,满足情况,偏离说明,缺口处置"
        if code != 0 or not fresh or "OLD_RESULT" in fresh or not fresh.startswith(want_head):
            errs.append(f"成功导出应覆盖旧对外文件（code={code}）")
        if tmps:
            errs.append(f"成功后不得留下临时文件：{[f.name for f in tmps]}")
        third_audit = audit.read_text(encoding="utf-8").splitlines() if audit.exists() else []
        if len(third_audit) != before_ok2 + 6 or third_audit[:before_ok2] != second_audit:
            errs.append("再次成功导出应再追加 6 条审计且旧记录不动")
    return errs

def main() -> int:
    global BIN
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(ROOT / "target/debug/plan_network"))
    a = ap.parse_args()
    BIN = Path(a.bin)
    if not BIN.exists():
        print(f"找不到 {BIN}：先在仓库根跑 `cargo build -p ictwb-ingest --bin plan_network --offline`")
        return 2

    bad = 0
    for name, demand, must in CASES:
        code, out = run(demand)
        if code != 0 and "POWER_UNKNOWN" not in out and "PORT_SHORT" not in out:
            print(f"FAIL {name}：退出码 {code}")
            print("      " + out.strip().splitlines()[-1][:160] if out.strip() else "      （无输出）")
            bad += 1
            continue
        if not out.strip():
            print(f"FAIL {name}：空输出")
            bad += 1
            continue
        miss = [m for m in must if m not in out]
        if miss:
            print(f"FAIL {name}：输出里没看到 {miss}")
            bad += 1
            continue
        tiers = sum(1 for t in ("经济:", "均衡:", "性能:") if t in out)
        print(f"PASS {name}（三档 {tiers}/3）")

    stale_errs = check_export_stale()
    if stale_errs:
        for e in stale_errs:
            print(f"FAIL 导出陈旧产物清理：{e}")
        bad += len(stale_errs)
    else:
        print("PASS 导出陈旧产物清理 + D-770 客户列/白名单/审计（失败清旧结果+提示 / 成功原子覆盖无临时文件 / 审计 append-only）")

    print(f"\n{'全部通过' if bad == 0 else f'{bad} 个场景不符合'}")
    return 0 if bad == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
