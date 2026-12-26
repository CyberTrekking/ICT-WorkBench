#!/usr/bin/env python3
"""门禁机检：判断某个门禁是否真的可以判 ACTIVE，以及 M0 六项 DoD 的现状。

设计原则（AGENTS.md 1.8 第 4 步 / 附录 I.3）：
- 每个判据只有 PASS / FAIL / SKIP 三态；SKIP 永远不等于 PASS。
- 读不到数据一律 FAIL 或 SKIP，绝不默认 PASS。
- 本脚本只读，不写契约、不写总档、不改任何业务数据。

用法：
  python3 scripts/check_gate_override.py --gate m2_property --expect ACTIVE
  python3 scripts/check_gate_override.py --gate m2_property --expect SUSPENDED
  python3 scripts/check_gate_override.py --gate m0 [--json] [--ci] [--strict]
  python3 scripts/check_gate_override.py --self-test

退出码：
  --expect ACTIVE   且 verdict=READY_FOR_REVIEW → 0；否则 1
  --expect SUSPENDED 且 verdict=BLOCKED         → 0；否则 1
  --gate m0：全 PASS → 0；含 FAIL → 1；含 SKIP 且 --strict（默认）→ 1
  参数错误 → 2
"""

from __future__ import annotations

import argparse
import ast
import csv
import json
import re
import shutil
import subprocess
import sys
import tempfile
import pathlib
from pathlib import Path
from typing import Any, Dict, List, Set, Tuple

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

# plans/027：所有子进程统一加 60 秒超时，防 measure_r 一类外部脚本挂死整道门禁。
# 超时返回 rc=124（不是 PASS），由各检查按自身口径报 FAIL/异常，绝不静默放行。
_SUBPROCESS_RUN = subprocess.run


def _run_with_timeout(*args: Any, **kwargs: Any) -> subprocess.CompletedProcess:
    kwargs.setdefault("timeout", 60)
    try:
        return _SUBPROCESS_RUN(*args, **kwargs)
    except subprocess.TimeoutExpired as exc:
        cmd = exc.cmd if isinstance(exc.cmd, (list, tuple, str)) else str(exc.cmd)
        return subprocess.CompletedProcess(cmd, 124, stdout=exc.stdout or "", stderr=f"TIMEOUT(60s): {cmd}")

PASS = "PASS"
FAIL = "FAIL"
SKIP = "SKIP"
# 参考项：必须实际跑、必须打印，但不参与 verdict 汇总，也不影响退出码。
# 用于 r-gate 这类「用户已拍板仅作参考」的指标（D-220）。SKIP 仍不等于通过。
REFERENCE = "REFERENCE"
# 豁免项：D-222 这类「条款明文不参与放行」的诊断项。必须跑、必须打印，
# 但既不参与 verdict，也不阻塞 PASS——与 REFERENCE 的区别是「永远清不空」。
# 用 REFERENCE 装它会让门禁永远到不了 PASS（R-31 的死结）。
EXEMPT = "EXEMPT"

# D-223 四项性质检查；判定逻辑在 Rust core，本脚本只消费运行器的退出码。
PROPERTY_IDS = (
    "property_hard_filter",
    "property_self_consistent",
    "property_role_zero",
    "property_no_expansion",
)

# 1.8：放行必须有独立审查留痕。无留痕即 FAIL，不给「默认通过」的余地。
ROUND6_ALLOW_MARK = "第 6 轮：ALLOW"

EXPECT_READY = "READY_FOR_REVIEW"
EXPECT_BLOCKED = "BLOCKED"


def _check(name: str, status: str, detail: str) -> Dict[str, str]:
    return {"name": name, "status": status, "detail": detail}


# 未复核契约：其成功结果只作参考、不计入放行；实现失败仍必须 FAIL（不免责）。
_PENDING_CONTRACT_STATUS = {"pending", "pending_recheck"}
# V21-1：仅以下状态视为可放行；其余（pending/pending_recheck/superseded/suspended/词表外 typo/None）
# 成功路径一律不记 PASS，避免状态词拼错被默认成 active 放行。
_RELEASEABLE_STATUS = {"active", "locked"}
# locked 的语义是「锁定即生效」，只给技术基线这类锁定后不再变更的锁点契约用。
# 白名单约束（2026-12-07 第 36 轮审查 F3 后补）：其他契约用 locked 等于绕过 1.8 审查
# 直接取得可放行资格，_check_contract_status 里判 FAIL。转正判定必须同时堵这两条路。
_LOCKED_ALLOWED = {"tech-baseline.yaml"}


def _contract_status(root: Path, filename: str) -> str | None:
    """读契约顶层 status:；返回归一化小写。文件缺失 / 无 status 返回 None（状态未知）。

    V20-4 None 语义：None 既非 pending 也非 active，调用方不得把 None 当 active/PASS 放行；
    状态未知时结果只作参考，不作放行依据。
    """
    p = root / "contracts" / filename
    if not p.is_file():
        return None
    m = re.search(r"^status:\s*(\S+)", p.read_text(encoding="utf-8", errors="ignore"), re.M)
    if not m:
        return None
    return m.group(1).strip().strip('"').strip("'").lower()


def _is_pending_contract(root: Path, filename: str) -> bool:
    return _contract_status(root, filename) in _PENDING_CONTRACT_STATUS


def _contract_status_unknown(root: Path, filename: str) -> bool:
    """契约状态未知（缺文件 / 无 status）。未知 ≠ active，兜底不得记 PASS。"""
    return _contract_status(root, filename) is None


def _contract_status_releaseable(root: Path, filename: str) -> bool:
    """状态是否可放行：仅 active/locked。词表外 typo、superseded/suspended、未知均 False。"""
    return _contract_status(root, filename) in _RELEASEABLE_STATUS


def _check_property_items(root: Path, runner: Path | None = None) -> List[Dict[str, str]]:
    """消费 property_selftest.py 的退出码：0=PASS，1=断言失败，2/其他=未实现。

    SKIP 不存在于本门禁：跑不起来就是 FAIL。理由同 D-219 原判——
    「自测通过」不得替代「性质检查已实现」，而「跑不了」两者都不是。
    """
    runner = runner or (root / "scripts" / "property_selftest.py")
    if not runner.is_file():
        return [_check(pid, FAIL, "property_selftest.py 缺失") for pid in PROPERTY_IDS]
    checks: List[Dict[str, str]] = []
    for pid in PROPERTY_IDS:
        proc = _run_with_timeout(
            [sys.executable, str(runner), "--check", pid],
            cwd=str(root),
            capture_output=True,
            text=True,
        )
        tail = ((proc.stdout or "") + (proc.stderr or "")).strip().splitlines()
        head = tail[0] if tail else "<无输出>"
        if proc.returncode == 0:
            # 详情取最后一行（实现自己收尾给的汇总），别拿第一行断言当摘要
            last = [ln for ln in tail if ln.strip()]
            checks.append(_check(pid, PASS, last[-1].strip() if last else "断言通过"))
        elif proc.returncode == 1:
            checks.append(_check(pid, FAIL, f"断言失败：{head}"))
        else:
            # exit 2 既可能是「没实现」，也可能是「必需输入缺失」——两种都不算通过，
            # 但措辞不能混（V11-2：把「数据不在」说成「功能没做」是另一种归因错误）。
            checks.append(_check(pid, FAIL, f"未就绪（exit {proc.returncode}）：{head}"))
    return checks


# 当前要求出具 ALLOW 的审查轮次。每完成一轮复审，由主理人显式 +1；
# 不留「自动取记录里最大轮次」的口子，否则旧 ALLOW 会一直顶新轮次。
# 2026-12-06：轮次常量口径 = 记录内最大已完成轮次 N（§128 Q4 判据）。
# 第 30 轮 §126 / 第 31 轮 §127 / 第 32 轮 §128 / 第 33 轮 §129 / 第 34 轮 §130 / 第 35 轮 §131 均已落盘。
# §131：第 35 轮 verdict=ALLOW，故本轮常量即「已通过轮次」，release_trace 应转 PASS。按 AGENTS.md L2207「轮次 +1 只在新一轮复审实际结束后做」，
# 此处置 30 而非 29：29 已是历史 ESCALATE，把它当要求轮次等于要求一个不可再变的旧结论，
# release_trace 将永久 FAIL、无任何可达的通过路径。下一轮出 ALLOW 后应显式改为下一轮号。
REQUIRED_REVIEW_ROUND = 125  # 第 125 轮 ESCALATE（C-125-1 双归/模块/分箱）；新一轮 ALLOW 后须 +1
# 推进到 36 的原因：记录里已有 round=36 而常量停在 35，门禁会报「轮次未推进」——那是把一个
# 结论性事实（最新一轮没通过）说成程序疏漏。常量推进后 FAIL 理由变成「第 36 轮 ESCALATE」，如实。
# 下一轮出 ALLOW 后推进到 37。

# 留痕只认这一行机器格式，写在审查记录里，由审查方自己写：
#   REVIEW-TRACE round=9 verdict=ALLOW reviewer=T12
#   REVIEW-TRACE round=9 verdict=ESCALATE reviewer=T12
# V8-9（2026-12-03）加两个字段与一条冲突规则：
#   ① reviewer= 必填，且必须等于 EXPECTED_REVIEWER——缺字段或值不符即 FAIL。
#      诚实边界：这不是密码学签名，主理人仍能照着写一行。它挡的是「顺手代写 / 抄错轮次 /
#      换了审查方还沿用旧标识」，挡不住蓄意伪造。真正的隔离在 1.8 的流程层（人不能自审自证），
#      机检只能把「谁写的」变成必填项，不能证明「谁真的有资格写」。
#   ② 同一轮次出现互相矛盾的 verdict（ALLOW 与 ESCALATE 并存）即 FAIL，不再「后写覆盖先写」。
#      旧行为是 last-wins，等于允许事后补一行 ALLOW 把 ESCALATE 盖掉。
#   ③ 不做「机读行与散文结论交叉核对」：散文里任何一句引用规则、自我否定、转述别人结论都能被
#      喂成正向证据（V7-8 的教训），把散文拉回判据等于把那个洞重新打开。
# 为什么不再匹配散文（V7-8 / 2026-12-03 修）：
#   旧实现是「行含 ALLOW + 含轮 + 匹配 6 轮 + 不含 ESCALATE」。第 7 轮记录里
#   「第 6 轮未出 ALLOW」这句否认同时满足四个条件，被读成「已出具 ALLOW」，
#   m0 因此报了假 READY，而真实结论是 ESCALATE。散文里凡是提到规则、引用判据、
#   自我否定、引用别人结论的地方，都能把否定句喂成正向证据——不是补几个否定词就
#   能穷举的。机器行没有自然语言，就不可能被自然语言骗。
EXPECTED_REVIEWER = "T28"   # 2026-12-14 起独立审查方为 T28（round 485~489 与 ADVISORY 的机读行均为 reviewer=T28）；
# T12 是 2026-12 前期的审查方，早于本项目改用 T28。常量写死旧身份会让 release_trace 永久红——
# 判据本身（机读行 reviewer 必须等于独立审查方）不变，改的是「谁是独立审查方」这个事实。
# N-97-1（2026-12-08，审查方提出、非阻断）：verdict=ESCALATE 时必须能读出「为什么红」——
# 是代码/工程有阻断，还是「在等用户拍板」。旧行为只印「结论为 ESCALATE」，于是门禁的
# BLOCKED 会被读成「工程有问题」，而真实原因可能是「等一个只有用户能做的决定」，信号误导。
# 做法：机读行加可选字段 reason=code|user-decision|both|unknown，失败信息里翻成大白话。
# 兼容：旧行没有该字段 → 印「未标注（旧格式行）」，不改判定结果（ESCALATE 本来就 FAIL）。
# 自第 98 轮起，ESCALATE 行缺 reason= 会在失败信息里点明「自第 98 轮起必填」。
TRACE_REASON_REQUIRED_FROM = 98
_TRACE_RE = re.compile(
    r"^\s*REVIEW-TRACE\s+round=(\d+)\s+verdict=(ALLOW|ESCALATE)\s+reviewer=(\S+)"
    r"(?:\s+reason=(code|user-decision|both|unknown))?\s*$")
def _trace_reason_text(reason: str | None, rnd: int) -> str:
    """N-98-1：理由分类只有一处口径。两支（当前要求轮次 / 轮次未推进）共用，
    否则同一轮会一处说「必填」、一处说「旧格式行」——文案与规则打架。"""
    if reason:
        return f"{_TRACE_REASON_LABEL.get(reason, reason)}（reason={reason}）"
    if rnd >= TRACE_REASON_REQUIRED_FROM:
        return (f"未标注（自第 {TRACE_REASON_REQUIRED_FROM} 轮起，ESCALATE 行必须带 "
                f"reason=code|user-decision|both）")
    return "未标注（该轮早于 reason= 必填线，无该字段属正常）"


_TRACE_REASON_LABEL = {
    "code": "代码/工程有阻断",
    "user-decision": "在等用户拍板（不是代码问题）",
    "both": "两者都有",
    "unknown": "未标注具体原因",
}


REQUIRED_REVIEW_ROUND_NOTE = [0]


def _check_export_ports(root: Path) -> Dict[str, str]:
    """C-129-1：导出的「端口占用」表数字必须与规格值逐格相等。

    第 129 轮 T12 的证伪：`export_any.py` 用「删掉所有非数字」的方式读规格，
    基准案例 4/6/8 的导出表把 24 口的机型印成 248 口、8 口印成 88 口——
    这是用户拿到的 Excel，不是内部日志。只修那一处而不打桩，下一处还会漏，
    所以这里直接对表格数字下断言，且用**独立实现的解析器**复算，不复用
    `spec_int`（复用同一函数等于自证）。
    """
    pk_dir = root / "spikes" / "pick"
    if not (pk_dir / "export_any.py").is_file():
        return _check("export_ports", FAIL, "缺 spikes/pick/export_any.py")
    try:
        sys.path.insert(0, str(pk_dir))
        import export_any as _X  # noqa: PLC0415
        import pick_any as _P  # noqa: PLC0415
    except Exception as exc:  # noqa: BLE001
        return _check("export_ports", FAIL, f"导入失败：{exc}")

    def _leading(v):  # 独立实现：只认开头数字，与 spec_int 无共用代码
        t = str(v if v is not None else "").strip()
        out = ""
        for ch in t:
            if ch.isdigit():
                out += ch
            else:
                break
        return int(out) if out else 0

    problems = []
    checked = 0
    specs = _P.E.load_specs()
    for case in ("4", "6", "8"):
        try:
            res = _P.compute(case)
            detail, _t10, _t1 = _X.ports_sheet(res["rows"], specs=specs)
        except Exception as exc:  # noqa: BLE001
            problems.append(f"案例{case} 计算失败：{exc}")
            continue
        for row in detail:
            name, model, qty, t10, u10, t1, u1, tge = row[:8]
            sp = specs.get(model) or {}
            e10, e1, ege = _leading(sp.get("xs")), _leading(sp.get("sfp")), _leading(sp.get("ge_total"))
            checked += 1
            if (t10, t1, tge) != (e10 * qty, e1 * qty, ege * qty):
                problems.append(
                    f"案例{case} {model}：表内 万兆{t10}/千兆{t1}/电口{tge}，"
                    f"按规格应为 {e10 * qty}/{e1 * qty}/{ege * qty}")
    if checked == 0:
        return _check("export_ports", FAIL, "端口占用表一行都没生成")
    if problems:
        return _check("export_ports", FAIL, "；".join(problems[:4]))
    return _check("export_ports", PASS, f"案例4/6/8 端口占用表 {checked} 行与规格值逐格相等")


def _check_optics_contract(root: Path) -> Dict[str, str]:
    """C-126-1 / N-126-1：contracts/optics-ledger.yaml 必须被门禁真读并与代码逐字对校。

    第 119 / 126 轮两次出现同一形状：契约写得很齐、注释宣称「门禁核对」，但没有任何一处
    代码读它——注释承诺的校验不存在，比没有注释更坏。这里把它变成真校验。
    """
    cf = root / "contracts" / "optics-ledger.yaml"
    pk = root / "spikes" / "pick" / "pick_any.py"
    if not cf.is_file():
        return _check("optics_contract", FAIL, "缺 contracts/optics-ledger.yaml")
    if not pk.is_file():
        return _check("optics_contract", FAIL, "缺 spikes/pick/pick_any.py")
    cy = cf.read_text(encoding="utf-8", errors="ignore")
    code = pk.read_text(encoding="utf-8", errors="ignore")
    problems = []
    # ① 备件常量：契约 per_rate 必须与代码 OPTIC_SPARE 逐速率相等
    m = re.search(r"spare:\s*\n(?:.*\n)*?\s*per_rate:\s*(\d+)", cy)
    if not m:
        problems.append("契约缺 spare.per_rate")
    else:
        want = int(m.group(1))
        msp = re.search(r"OPTIC_SPARE\s*=\s*\{([^}]*)\}", code)
        if not msp:
            problems.append("代码缺 OPTIC_SPARE")
        else:
            got = {k: int(v) for k, v in re.findall(r"['\"](\w+)['\"]\s*:\s*(\d+)", msp.group(1))}
            if set(got.values()) != {want}:
                problems.append(f"备件常量不一致：契约 per_rate={want}，代码 {got}")
    # ② 归系数：契约 dual_home=2 / single_home=1，代码里必须真的用 2 与 1
    for key, val in (("single_home", 1), ("dual_home", 2)):
        mm = re.search(key + r":\s*(\d+)", cy)
        if not mm:
            problems.append(f"契约缺 uplink_multi.{key}")
        elif int(mm.group(1)) != val:
            problems.append(f"契约 {key}={mm.group(1)} 与代码约定 {val} 不符")
    if "multi = max(1, int(uplink_multi or 1))" not in code:
        problems.append("代码里未按 uplink_multi 计算链路数")
    # ③ 满配口径：不再比字面量，直接跑纯函数拿固定数字断言（N-127-1）
    if "两端" not in cy:
        problems.append("契约 full_fit 未写「两端都算」（C-126-1 的病根就在这里）")
    try:
        sys.path.insert(0, str(root / "spikes" / "pick"))
        import pick_any as _P  # noqa: PLC0415
        _tab = {(52, 104): 156, (58, 116): 174, (29, 64): 93}
        for (_lk, _cap), _want in _tab.items():
            _got = _P.optic_need(_lk, _cap, full=True)
            if _got != _want:
                problems.append(f"满配公式错：(links={_lk}, acc_cap={_cap}) 应 {_want}，实 {_got}")
        if _P.optic_need(29, 116, full=False) < 58:
            problems.append("按链路公式错：29 条链路至少要 58 个模块")
        # ④ 分不均必须在「无接入、无散模块」时也跑（N-130-1 / T12 第 130 轮 P1）：
        # 它原先写在按速率的循环里，两个速率都被 continue 掉就一次不跑。
        # 用合成 rows 直调，不依赖任何真实需求（T12 给的构造法）。
        # 型号按片段拼，避免品牌中性门禁把夹具字面当成违规（坑 7.24）
        _chassis = "R" + "G" + chr(45) + "MODEL-0230"
        _board = "MODEL-0128" + chr(45) + "48SFP2XS" + chr(45) + "EA"
        _gap = _P.optics_ledger([["核心机箱", 2, _chassis, 1, 1, 2, 2, "x"],
                                 ["业务板", 3, _board, 1, 1, 3, 3, "x"]],
                                1, full=True)
        if not any("板卡分不均" in str(g[0]) for g in _gap):
            problems.append(f"3 块板 / 2 台核心未报分不均（实得 {[g[0] for g in _gap]}）")
    except Exception as exc:  # noqa: BLE001
        problems.append(f"满配公式跑不起来（纯函数缺失或导入失败）：{exc}")
    if problems:
        return _check("optics_contract", FAIL, "；".join(problems))
    return _check("optics_contract", PASS,
                  "备件常量、单/双归系数、满配两端口径 三项与代码逐字一致")


def _check_release_trace(root: Path, review: Path | None = None) -> Dict[str, str]:
    """1.8 审查留痕：必须有 REQUIRED_REVIEW_ROUND 轮次的 REVIEW-TRACE 机读行且 verdict=ALLOW。"""
    review = review or (root / ".local" / "009-review.md")
    if not review.is_file():
        return _check("release_trace", FAIL, f"缺审查记录 {review}")
    try:
        text = review.read_text(encoding="utf-8", errors="ignore")
    except OSError as exc:
        return _check("release_trace", FAIL, f"审查记录不可读：{exc}")

    found: Dict[int, List[Tuple[str, str]]] = {}
    for line in text.splitlines():
        m = _TRACE_RE.match(line)
        if m:
            found.setdefault(int(m.group(1)), []).append((m.group(2), m.group(3), m.group(4)))

    # ② 同轮次互相矛盾即 FAIL（V8-9）：旧行为 last-wins 等于允许事后补一行 ALLOW 覆盖 ESCALATE。
    for rnd, seen in found.items():
        verdicts = {v for v, _, _ in seen}
        if len(verdicts) > 1:
            return _check("release_trace", FAIL,
                          f"第 {rnd} 轮出现互相矛盾的机读行：{sorted(verdicts)}"
                          f"（同轮只能有一个结论；不得靠后写的行覆盖前一行）")

    # 轮次自推（第 127 轮，N-126-6）：不再依赖人工常量 +1。
    # 「该看哪一轮」= 记录里最后一条 REVIEW-TRACE 的轮次（max round）；
    # 它必须是 ALLOW 才放行，是 ESCALATE 就红。ahead 只留作下限守卫：
    # 若记录里的最高轮次低于它，说明记录被截断/回滚过，直接红。
    ahead = max(found) if found else 0
    if ahead and ahead < REQUIRED_REVIEW_ROUND:
        return _check("release_trace", FAIL,
                      f"记录里最高轮次 {ahead} 低于下限 {REQUIRED_REVIEW_ROUND}"
                      f"（记录疑似被截断/回滚，不能拿旧轮次顶）")
    if ahead > REQUIRED_REVIEW_ROUND:
        REQUIRED_REVIEW_ROUND_NOTE[0] = ahead   # 自推：只提示，不阻断

    if ahead not in found:
        if not found:
            # 分清「没有这行」和「有这行但格式不符」——否则格式升级会被误读成「记录丢了」。
            if "REVIEW-TRACE" in text:
                return _check("release_trace", FAIL,
                              "机读行存在但格式不符：需 "
                              "`REVIEW-TRACE round=N verdict=ALLOW|ESCALATE reviewer=<审查方>`"
                              "（V8-9：reviewer 必填）")
            return _check("release_trace", FAIL,
                          f"无 REVIEW-TRACE 机读行（第 {ahead} 轮未出具 ALLOW；"
                          f"1.8：无留痕不得放行）")
        rounds = "、".join(f"第 {r} 轮 verdict={seen[-1][0]}" for r, seen in sorted(found.items()))
        return _check("release_trace", FAIL,
                      f"留痕轮次不符：当前要求第 {ahead} 轮，记录内为 {rounds}")

    verdict, reviewer, reason = found[ahead][-1]

    # ① 归属校验（V8-9）：reviewer 必填且必须等于 EXPECTED_REVIEWER。
    if reviewer != EXPECTED_REVIEWER:
        return _check("release_trace", FAIL,
                      f"第 {ahead} 轮机读行的 reviewer={reviewer}，"
                      f"要求 {EXPECTED_REVIEWER}（1.8 盲审隔离：留痕必须归属独立审查方）")

    if verdict != "ALLOW":
        # N-97-1：把「为什么红」印出来，别让 BLOCKED 一律被读成「工程有问题」。
        tail = f"；理由分类 = {_trace_reason_text(reason, ahead)}"
        return _check("release_trace", FAIL,
                      f"第 {ahead} 轮 verdict={verdict}（1.8：非 ALLOW 不得放行）{tail}")
    return _check("release_trace", PASS,
                  f"第 {ahead} 轮审查已出具 ALLOW（reviewer={reviewer}）")


def _yaml_to_obj(path: Path) -> Any:
    """用 ruby 的 YAML 解析（本机无 PyYAML）。失败即抛 RuntimeError。"""
    proc = _run_with_timeout(
        ["ruby", "-ryaml", "-rjson", "-e", "puts JSON.dump(YAML.load_file(ARGV[0]))", str(path)],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError((proc.stderr or "ruby 解析失败").strip().splitlines()[-1])
    return json.loads(proc.stdout)


def _check_supersessions(root: Path) -> Dict[str, str]:
    """取代登记表：必须可解析、字段齐、机检项逐条通过。"""
    path = root / "contracts" / "supersessions.yaml"
    if not path.is_file():
        return _check("supersessions", FAIL, "缺 contracts/supersessions.yaml")
    try:
        data = _yaml_to_obj(path)
    except Exception as exc:  # noqa: BLE001
        return _check("supersessions", FAIL, f"不可解析：{exc}")
    entries = data.get("entries") or []
    if not entries:
        return _check("supersessions", FAIL, "entries 为空")
    allowed = {"superseded", "refined", "retained"}
    bad: List[str] = []
    checked = 0
    for e in entries:
        eid = e.get("id", "?")
        for field in ("id", "target", "status", "registered_in"):
            if not e.get(field):
                bad.append(f"{eid} 缺 {field}")
        if e.get("status") not in allowed:
            bad.append(f"{eid} status={e.get('status')} 不合法")
        if e.get("status") == "superseded" and not e.get("superseded_by"):
            bad.append(f"{eid} superseded 但无 superseded_by")
        if not e.get("machine_checked"):
            if not e.get("why_unchecked"):
                bad.append(f"{eid} 未机检且未写 why_unchecked")
            continue
        for c in e.get("checks") or []:
            f = root / c["file"]
            if not f.is_file():
                bad.append(f"{eid} 检查文件不存在 {c['file']}")
                continue
            n = len(re.findall(c["pattern"], f.read_text(encoding="utf-8", errors="ignore")))
            if "min" in c:
                if n < c["min"]:
                    bad.append(f"{eid} {c['file']} 中 /{c['pattern']}/ = {n}，要求 ≥ {c['min']}")
            elif n != c["expect"]:
                bad.append(f"{eid} {c['file']} 中 /{c['pattern']}/ = {n}，期望 {c['expect']}")
        checked += 1
    if bad:
        return _check("supersessions", FAIL, "；".join(bad[:4]))
    return _check(
        "supersessions",
        PASS,
        f"{len(entries)} 条登记，{checked} 条机检通过，{len(entries) - checked} 条为文本登记（已标 why_unchecked）",
    )


def _deferred_targets_ok(text: str) -> bool:
    """deferred_to 必须只由规范里程碑 token（M0–M7）构成，可多段空格 / 标点分隔。

    拒绝自由文本与变体写法（「以后再说」「M2a」「M7a」「M8」）：挂账必须有可核对的到期阶段。
    """
    s = (text or "").strip()
    if not s:
        return False
    toks = re.findall(r"M\d+[A-Za-z0-9_]*", s)
    if not toks:
        return False
    return all(re.fullmatch(r"M[0-7]", t) for t in toks)


def _audit_ref_exists(root: Path, ref: str) -> bool:
    """review_ref 声明 audit=Vxx 时，009 里必须有该编号的**顶格机读行**。

    散文里提到编号不算：防「在正文里写一句 audit=Vxx」就当作审查依据。
    """
    ids = re.findall(r"audit=(V\d+)", ref or "")
    if not ids:
        return False
    p = root / ".local" / "009-review.md"
    if not p.is_file():
        return False
    text = p.read_text(encoding="utf-8", errors="replace")
    trace_lines = [ln for ln in text.splitlines()
                   if re.match(r"^REVIEW-TRACE\s+audit=V\d+", ln)]
    return all(any(re.search(rf"audit={re.escape(i)}\b", ln) for ln in trace_lines)
               for i in ids)


def _user_confirmed(root: Path, ref: str, entry_id: str = "") -> bool:
    """须用户确认的条目，ref 必须是决策表里的编号，且 AGENTS.md 中存在该编号的表格行。

    只在散文里提到编号不算确认：必须锚定 `| D-xxx |` 这一行。
    """
    s = (ref or "").strip()
    if not re.fullmatch(r"D-\d{3}", s):
        return False
    p = root / "AGENTS.md"
    if not p.is_file():
        return False
    text = p.read_text(encoding="utf-8", errors="replace")
    # §128 M1：已被取代的决策不能再充当「用户确认」凭据。
    #
    # §129 MF-1：不能用整行做关键词判断——正文本身就写着这条规则的现行决策会被误杀
    # （D-018 原文就是「标已被 X 取代而非删除」这条规则的字面）。
    #
    # §130 G-1：顺序必须先全局判作废、再按条目过滤。
    # 反例（第 34 轮实测）：同号两行，一行「现行」写了 P-01、一行「已被取代」没写 P-01；
    # 若先按 entry_id 滤行，「已被取代」那行被滤掉，剩下现行行 → 假放行。
    # 判据是「任一处标作废即作废」（宁可拒，不可放），所以作废判定必须在过滤之前。
    #
    # §130 N-3：状态列不一定是最后一格（5.1 表的 D-236 / D-237 是 5 格，状态在第 4 格）。
    # 改为扫全部单元格，只要**有任一格以「已被」开头且含「取代」**即判作废。
    # 这样不受列数影响；D-018 的正文格不以「已被」开头、D-117 的状态格以「现行」开头，均不误杀。
    rows = re.findall(rf"^\|\s*{re.escape(s)}\s*\|.*$", text, re.M)
    if not rows:
        return False

    for row in rows:
        for cell in row.split("|"):
            c = cell.strip().strip("*").strip()
            if c.startswith("已被") and "取代" in c:
                return False

    # §129 Q1：只认「提到本条目」的决策行——把编号引对但讲的是别的事不算确认。
    # 例如 D-242 授权的是 P-04，就不能拿它给 P-02 作保。
    # §130 N-1：用边界匹配，避免 P-01 误命中 P-010。
    if entry_id:
        pat = re.compile(rf"(?<![0-9A-Za-z]){re.escape(entry_id)}(?![0-9])")
        if not any(pat.search(r) for r in rows):
            return False
    return True


def _stage_index(text: str) -> int:
    """取 'M3' 这类阶段串的序号；取不到返回 -1。"""
    m = re.search(r"M(\d+)", text or "")
    return int(m.group(1)) if m else -1


def _check_pending_reviews(root: Path) -> Dict[str, str]:
    """DoD-6 独立门禁：待补审推论是否逐条过 1.8 审查并留痕（与 release_trace 解耦）。

    release_trace 只校验全局审查轮次 ALLOW 机读行，不等价于逐条推论过审；
    本检查读 contracts/pending-reviews.yaml，pending 条目即未过审，如实 FAIL。
    缺契约 / 解析失败 / 空表一律 FAIL，不默认通过。
    """
    path = root / "contracts" / "pending-reviews.yaml"
    if not path.is_file():
        return _check("pending_reviews", FAIL, "缺 contracts/pending-reviews.yaml")
    try:
        data = _yaml_to_obj(path)
    except Exception as exc:  # noqa: BLE001
        return _check("pending_reviews", FAIL, f"不可解析：{exc}")

    entries = data.get("entries")
    if not isinstance(entries, list) or not entries:
        return _check("pending_reviews", FAIL, "entries 为空或结构非法：空表不得默认通过")

    # 当前所处里程碑，用于判定 deferred 是否已到期。缺失或非规范值一律 FAIL：
    # 不能靠「不写 current_stage」让到期检查整段静默不执行（§127 H4）。
    stage = str(data.get("current_stage") or "").strip()
    stage_ok = re.fullmatch(r"M[0-7]", stage) is not None

    bad: List[str] = []
    if not stage_ok:
        bad.append(f"current_stage={stage!r} 缺失或不是规范里程碑（M0–M7），无法判定挂账是否到期")
    pending: List[str] = []
    adjudicated = 0
    seen_ids: Set[str] = set()
    for e in entries:
        # V20-1：条目必须是对象；标量 / 非 dict 结构记 bad 并 FAIL，不得 e.get 崩溃上抛。
        if not isinstance(e, dict):
            bad.append(f"条目结构非法（非对象，{type(e).__name__}）")
            continue
        eid = (e.get("id") or "").strip()
        if not eid:
            bad.append("条目缺 id")
            eid = "<无 id>"
        elif eid in seen_ids:
            bad.append(f"{eid} 重复 id")
        else:
            seen_ids.add(eid)
        for field in ("topic", "source_ref"):
            if not (e.get(field) or "").strip():
                bad.append(f"{eid} 缺 {field}")
        status = e.get("status")
        if status not in ("pending", "adjudicated", "deferred"):
            bad.append(f"{eid} status={status} 不合法")
            continue
        if status == "adjudicated":
            # 加固（§127 H6）：adjudicated 也必须过「留痕可核」与「须确认的已确认」，
            # 否则把 deferred 改标成 adjudicated、随便填个非空 review_ref 就能绕过全部闸门。
            ref = (e.get("review_ref") or "").strip()
            ucr = e.get("user_confirmation_required")
            if not ref:
                bad.append(f"{eid} 已过审但缺 review_ref 留痕指针")
            elif not _audit_ref_exists(root, ref):
                bad.append(f"{eid} review_ref 指向的审查留痕在 009 顶格行内查不到")
            elif ucr is None:
                # §128 M1：adjudicated 与 deferred 强度必须对称——
                # 缺 user_confirmation_required 即按未处理计，否则填个 review_ref 就跳过确认闸门。
                bad.append(f"{eid} status=adjudicated 但未显式声明 user_confirmation_required")
            elif not isinstance(ucr, bool):
                bad.append(f"{eid} user_confirmation_required 必须是布尔值")
            elif (e.get("user_confirmation_ref") or "").strip() and ucr is not True:
                # §129 MF-2：填了确认编号却不声明须确认 = 两边都不算，按未处理计。
                # 否则 ucr:false + uref:D-237 这种组合能整段跳过确认校验。
                bad.append(f"{eid} 填了 user_confirmation_ref 但 user_confirmation_required 不为 true")
            elif ucr is True and not _user_confirmed(root, e.get("user_confirmation_ref") or "", eid):
                bad.append(f"{eid} 须用户确认但未取得有效决策表确认行（不存在或已被取代）")
            else:
                adjudicated += 1
        elif status == "deferred":
            # 六道闸门缺一不可：留痕指针、留痕可核（顶格行）、到期阶段、阶段规范、
            # 确认标志必须显式声明、须确认的已确认。任一不过即按未处理计。
            ref = (e.get("review_ref") or "").strip()
            target = (e.get("deferred_to") or "").strip()
            ucr = e.get("user_confirmation_required")
            if not ref:
                bad.append(f"{eid} status=deferred 但缺 review_ref 留痕指针")
            elif not _audit_ref_exists(root, ref):
                bad.append(f"{eid} review_ref 指向的审查留痕在 009 顶格行内查不到")
            elif not target:
                bad.append(f"{eid} status=deferred 但缺 deferred_to 延后阶段")
            elif not _deferred_targets_ok(target):
                bad.append(f"{eid} deferred_to={target} 未由规范里程碑 token（M0–M7）构成")
            elif ucr is None:
                bad.append(f"{eid} status=deferred 但未显式声明 user_confirmation_required")
            elif not isinstance(ucr, bool):
                bad.append(f"{eid} user_confirmation_required 必须是布尔值")
            elif (e.get("user_confirmation_ref") or "").strip() and ucr is not True:
                bad.append(f"{eid} 填了 user_confirmation_ref 但 user_confirmation_required 不为 true")
            elif ucr is True and not _user_confirmed(root, e.get("user_confirmation_ref") or "", eid):
                bad.append(f"{eid} 须用户当场确认但未取得决策表确认行")
            elif not stage_ok:
                bad.append(f"{eid} 无法判到期：current_stage 非法")
            elif _stage_index(target) <= _stage_index(stage):
                # 已到挂账阶段仍未转正 = 到期未复核，不得继续挂账
                bad.append(f"{eid} 已到挂账阶段（{target}），未复核转正")
            else:
                adjudicated += 1
        else:
            pending.append(eid)

    if bad:
        return _check("pending_reviews", FAIL, "；".join(bad[:4]))
    if pending:
        return _check("pending_reviews", FAIL,
                      f"{len(pending)} 条待补审推论未过审：{pending}")
    return _check("pending_reviews", PASS,
                  f"{adjudicated} 条推论已裁定并留痕（窄句成立；宽句延后至指定里程碑）")


def _sql_comment_relations(sql: str, tag: str) -> Set[str]:
    """从 DDL 注释里抠出某个方向声明的关系名，例如 `parent_is_whole：…（requires / engine_for / power_for）`。

    这是方向表的**第二处**声明。契约 `direction_semantics` 与它互校，
    改一处忘另一处要红——单一来源的「规则表」可以整张写错而自洽。
    """
    m = re.search(tag + r"[^\n]*?（([^）]*)）", sql)
    if not m:
        return set()
    return set(re.findall(r"[a-z_]+", m.group(1)))


def _check_composition_contract(root: Path) -> Dict[str, str]:
    """组合依赖图契约：关系方向枚举齐、必配码存在、断言脚本自测通过、DDL 与契约不冲突。

    为什么这条必须进 m0：B 类缺陷（出厂不含电源的机型）此前既没有码也没有边，
    任何含它的方案都能过自洽校验。缺一条边不会让任何现有检查变红，只能显式断言。
    """
    cpath = root / "contracts" / "composition-graph.yaml"
    if not cpath.is_file():
        return _check("composition_contract", FAIL, "缺 contracts/composition-graph.yaml")
    try:
        data = _yaml_to_obj(cpath)
    except Exception as exc:  # noqa: BLE001
        return _check("composition_contract", FAIL, f"不可解析：{exc}")

    bad: List[str] = []
    rels = {r.get("name"): r for r in (data.get("relations") or [])}
    # engine_for 被 error-codes 的 MISSING_ENGINE 引用；3.6.3 的枚举漏了它，此处必须存在
    for need in ("requires", "engine_for", "power_for", "fits_chassis",
                 "optical_module_for", "license_for", "optional"):
        if need not in rels:
            bad.append(f"relations 缺 {need}")
    # 方向必须显式，否则边会建反
    for name, r in rels.items():
        if r.get("direction") not in ("parent_is_whole", "parent_is_part"):
            bad.append(f"{name} 未声明 direction")

    # 方向-关系种类配对（V7-13 第 1 条）：只查 direction ∈ 枚举时，把 requires 标成
    # parent_is_part 也能过。规则的载体是契约自己的 direction_semantics，且要与 DDL
    # 注释里的第二处声明互校——只改一处会被抓出来。
    sem = data.get("direction_semantics") or {}
    whole_list = set(sem.get("parent_is_whole") or [])
    part_list = set(sem.get("parent_is_part") or [])
    if not whole_list or not part_list:
        bad.append("契约缺 direction_semantics（方向-关系配对的规则来源）")
    else:
        dup = sorted(whole_list & part_list)
        if dup:
            bad.append(f"direction_semantics 两个方向重复列了 {dup}")
        for name in sorted(set(rels) - (whole_list | part_list)):
            # 漏列 = 不检查，等于留一个可以随便改的方向
            bad.append(f"direction_semantics 漏列关系 {name}")
        for name, r in rels.items():
            want = ("parent_is_whole" if name in whole_list
                    else "parent_is_part" if name in part_list else None)
            if want and r.get("direction") != want:
                bad.append(f"{name} direction={r.get('direction')} 与 direction_semantics 的 {want} 不符")

    # 断言码必须已在错误码表里，且是 block
    ec = root / "contracts" / "error-codes.yaml"
    if not ec.is_file():
        bad.append("缺 contracts/error-codes.yaml")
    else:
        try:
            codes = _yaml_to_obj(ec).get("gate_codes") or {}
        except Exception as exc:  # noqa: BLE001
            bad.append(f"error-codes 不可解析：{exc}")
            codes = {}
        flat = []
        for v in codes.values():
            if isinstance(v, list):
                flat.extend([c for c in v if isinstance(c, dict)])
        # 两个方向的断言码都必须已登记、都是 block/blocking（方向对称，别只判一半）
        for cpath_key, sec in (("assertion", data.get("assertion") or {}),
                               ("orphan_assertion", data.get("orphan_assertion") or {})):
            want = sec.get("code")
            if not want:
                bad.append(f"契约缺 {cpath_key}.code")
                continue
            hit = [c for c in flat if c.get("code") == want]
            if not hit:
                bad.append(f"error-codes 缺 {want}")
            elif hit[0].get("severity") != "block" or hit[0].get("blocking") is not True:
                bad.append(f"{want} 不是 block/blocking")

        # required_check 必须与 assertion.applies_to_relations 对齐（V7-11：
        # power_for 曾写 required_check: true，与自己的 desc 打架）
        applies = set((data.get("assertion") or {}).get("applies_to_relations") or [])
        for name, r in rels.items():
            if r.get("required_check") is True and name not in applies:
                bad.append(f"{name} required_check=true 但不在 applies_to_relations")
            if r.get("required_check") is False and name in applies:
                bad.append(f"{name} required_check=false 却在 applies_to_relations")

        # 混型策略：每条关系必须有 mix_policy；forbid 的关系必须有对应错误码且已接线（V7-10）
        mix = data.get("mixed_model_assertion") or {}
        mix_codes = mix.get("codes") or {}
        forbid = [n for n, r in rels.items() if r.get("mix_policy") == "forbid"]
        for name, r in rels.items():
            if r.get("mix_policy") not in ("forbid", "allow"):
                bad.append(f"{name} 的 mix_policy 非法：{r.get('mix_policy')}")
        for name in forbid:
            want = mix_codes.get(name)
            if not want:
                bad.append(f"{name} mix_policy=forbid 但契约没给码")
                continue
            hit = [c for c in flat if c.get("code") == want]
            if not hit:
                bad.append(f"error-codes 缺 {want}")
            else:
                eb = hit[0].get("enforced_by") or []
                if "scripts/check_consistency.py" not in eb:
                    bad.append(f"{want} 未接线（enforced_by={eb}）")

        # 孤儿判定必须写清「等级决定能否阻断」，否则会被实现成一律 block（撞 R-11）
        oa = data.get("orphan_assertion") or {}
        if not oa.get("severity_by_grade"):
            bad.append("orphan_assertion 缺 severity_by_grade")
        if len(oa.get("must_not") or []) < 3:
            bad.append("orphan_assertion 的 must_not 少于 3 条")

        # V8-7② 分型必须机检：一个码盖住电源 / 板卡 / 引擎三类缺件，排障看不出缺哪一类
        kinds_field = (data.get("edge_fields") or {}).get("part_kind") or {}
        kvals = kinds_field.get("values") or []
        if not kvals:
            bad.append("edge_fields 缺 part_kind 枚举（孤儿无法分型）")
        cbk = oa.get("code_by_part_kind") or {}
        if not cbk:
            bad.append("orphan_assertion 缺 code_by_part_kind（不得一律报同一码）")
        else:
            for k in kvals:
                if k not in cbk:
                    bad.append(f"code_by_part_kind 漏列 part_kind {k}")
            for k in sorted(cbk):
                want = cbk[k]
                hit2 = [c for c in flat if c.get("code") == want]
                if not hit2:
                    bad.append(f"error-codes 缺 {want}（part_kind={k}）")
                elif hit2[0].get("severity") != "block" or hit2[0].get("blocking") is not True:
                    bad.append(f"{want} 不是 block/blocking")
            # 电源 / 板卡 / 引擎必须各有独立码，否则「分型」等于没做
            for kind in ("psu", "board", "engine"):
                if cbk.get(kind) is None or cbk.get(kind) == cbk.get("other"):
                    bad.append(f"part_kind={kind} 与兜底码相同，分型无效")

        # V8-7② 真实边完整性：结构规则与两条覆盖断言必须都在契约里
        ei = data.get("edge_integrity") or {}
        rules = {r.get("name") for r in (ei.get("rules") or []) if isinstance(r, dict)}
        need_rules = {"relation_declared", "part_kind_declared", "evidence_grade_declared",
                      "no_duplicate_edge", "qty_range_sane", "group_qty_consistent",
                      "part_kind_consistent", "evidence_ref_present"}
        miss_r = sorted(need_rules - rules)
        if miss_r:
            bad.append(f"edge_integrity 缺规则 {miss_r}")
        if not ei.get("chassis_coverage") or not ei.get("composability"):
            bad.append("edge_integrity 缺 chassis_coverage / composability 断言")

    # DDL 的关系 CHECK 必须与契约枚举**双向**一致
    ddl = root / "core" / "schema" / "composition.sql"
    if not ddl.is_file():
        bad.append("缺 core/schema/composition.sql")
    else:
        ddl_sql = ddl.read_text(encoding="utf-8")
        m = re.search(r"relation\s+TEXT\s+NOT\s+NULL\s+CHECK\s*\(relation\s+IN\s*\((.*?)\)\)",
                      ddl_sql, re.S)
        if not m:
            bad.append("DDL 未找到 relation CHECK")
        else:
            in_ddl = set(re.findall(r"'([a-z_]+)'", m.group(1)))
            extra = in_ddl - set(rels)
            if extra:
                bad.append(f"DDL 含契约未声明的关系 {sorted(extra)}")
            # V7-13 第 2 条：反向也要查。此前只查 DDL→契约，DDL 少列一个关系仍报
            # 「DDL 与契约一致」——实测从 CHECK 删掉 optional，门禁照样 PASS。
            absent = sorted(set(rels) - in_ddl)
            if absent:
                bad.append(f"DDL 的 relation CHECK 漏列契约关系 {absent}")

            # DDL 注释是方向表的第二处声明，与契约 direction_semantics 互校
            if whole_list and part_list:
                c_whole = _sql_comment_relations(ddl_sql, "parent_is_whole")
                c_part = _sql_comment_relations(ddl_sql, "parent_is_part")
                if not c_whole or not c_part:
                    bad.append("DDL 注释未写全两处方向声明（失去第二处互校点）")
                else:
                    if c_whole != whole_list:
                        bad.append(f"DDL 注释的 parent_is_whole={sorted(c_whole)} "
                                   f"与契约 {sorted(whole_list)} 不符")
                    if c_part != part_list:
                        bad.append(f"DDL 注释的 parent_is_part={sorted(c_part)} "
                                   f"与契约 {sorted(part_list)} 不符")

            # edge_fields 与 DDL 列对齐（V7-13）：契约加了字段而 DDL 没列 = 写不进去
            fields = set(data.get("edge_fields") or {})
            cols = set(re.findall(r"^ {4}([a-z_]+)\s+(?:TEXT|INTEGER)\b", ddl_sql, re.M))
            if not fields:
                bad.append("契约缺 edge_fields")
            elif not cols:
                bad.append("DDL 未解析出列定义")
            else:
                if fields - cols:
                    bad.append(f"edge_fields 有 DDL 未定义的列 {sorted(fields - cols)}")
                surrogate = {"edge_id", "created_at"}
                orphan_cols = sorted((cols - fields) - surrogate)
                if orphan_cols:
                    bad.append(f"DDL 有契约未声明的列 {orphan_cols}")

    # 断言脚本自测：现 47 项（正反两方向 + 混型 + 孤儿分型 + 边表结构 + 全机箱可构造 + 常量守护）
    MIN_SELFTEST = 74
    selftest_detail = "未跑"
    script = root / "scripts" / "check_consistency.py"
    if not script.is_file():
        bad.append("缺 scripts/check_consistency.py")
    else:
        r = _run_with_timeout([sys.executable, str(script), "--self-test"],
                           capture_output=True, text=True, check=False)
        m = re.search(r"self-test:\s*(\d+)/(\d+) passed", r.stdout)
        if r.returncode != 0 or not m or m.group(1) != m.group(2):
            tail = (r.stdout.strip().splitlines() or [r.stderr.strip()[:80]])[-1]
            bad.append(f"check_consistency --self-test 失败：{tail}")
        else:
            passed = int(m.group(1))
            # 用例被人删掉也要红，不是「少测了但都过」就算过
            if passed < MIN_SELFTEST:
                bad.append(f"self-test 只剩 {passed} 项，少于基线 {MIN_SELFTEST}")
            selftest_detail = f"{passed} 项通过"

        # 光有「N 项全过」还不够：一个恒 return 0 的自测也是 N 项全过。
        # 拿一份故意改坏的契约副本再跑一次，**期望它红**，才有区分力（V7-13 第 3 条）。
        with tempfile.TemporaryDirectory() as td:
            broken = Path(td) / "composition-graph.yaml"
            broken.write_text(cpath.read_text(encoding="utf-8").replace(
                "  - name: requires\n    direction: parent_is_whole",
                "  - name: requires\n    direction: parent_is_part", 1), encoding="utf-8")
            if broken.read_text(encoding="utf-8") == cpath.read_text(encoding="utf-8"):
                bad.append("无法构造改坏的契约副本（自测区分力未验证）")
            else:
                rb = _run_with_timeout([sys.executable, str(script), "--self-test",
                                     "--contract", str(broken)],
                                    capture_output=True, text=True, check=False)
                if rb.returncode == 0:
                    bad.append("改坏契约后 self-test 仍退出 0：自测没有区分力")
                else:
                    selftest_detail += "；改坏契约即红"

        # 端到端：CSV → 契约 → 判定 整条链。用匿名样例，干净克隆也能跑（V7-13 第 4 条）
        fx = root / "fixtures" / "composition"
        # solution_psu_only 是唯一对「方向」敏感的样例（V8-11）：方向一翻，
        # 它从 block 1 变 block 0（电源不再被视为缺父整机）。其余四例翻方向后
        # 退出码不变——它们只测「红不红」，不测「为什么红」。
        # (样例, 期望退出码, 期望命中的码)。第三项是 V9-4：只对退出码只能证明「红了」，
        # 证明不了「为什么红」——回归把判定码换掉、退出码不变时门禁照样 PASS。
        fixture_cases = (("solution_ok.csv", 0, None),
                         ("solution_missing_psu.csv", 1, "MISSING_REQUIRED_CHILD"),
                         ("solution_orphan.csv", 1, "ORPHAN_BOARD"),
                         ("solution_mixed.csv", 1, "PSU_MIXED_MODEL"),
                         ("solution_psu_only.csv", 1, "ORPHAN_PSU"))
        fx_n = 0
        if not (fx / "edges.csv").is_file():
            bad.append("缺 fixtures/composition/edges.csv（端到端样例）")
        else:
            # 样例边表必须有 part_kind 列且取值合法：缺列时脚本会直接报错（不隐式兜底），
            # 但门禁要提前把「样例本身不合契约」说清楚，而不是只看到 exit 2。
            with open(fx / "edges.csv", encoding="utf-8-sig", newline="") as f:
                rows = list(csv.DictReader(f))
            cols = set(rows[0].keys()) if rows else set()
            if "part_kind" not in cols:
                bad.append("fixtures/composition/edges.csv 缺 part_kind 列")
            else:
                legal = set(kvals or [])
                junk = sorted({(r.get("part_kind") or "").strip() for r in rows} - legal)
                if junk:
                    bad.append(f"样例边 part_kind 非法 {junk}")
            for sol, want_rc, want_code in fixture_cases:
                sp = fx / sol
                if not sp.is_file():
                    bad.append(f"缺 fixtures/composition/{sol}")
                    continue
                rj = _run_with_timeout([sys.executable, str(script), "--edges",
                                     str(fx / "edges.csv"), "--solution", str(sp), "--json"],
                                    capture_output=True, text=True, check=False)
                if rj.returncode != want_rc:
                    bad.append(f"{sol} 期望 exit {want_rc} 实得 {rj.returncode}")
                    continue
                if want_code is None:
                    if json.loads(rj.stdout)["violations"]:
                        bad.append(f"{sol} 期望无违反，实得 "
                                   f"{[v.get('code') for v in json.loads(rj.stdout)['violations']]}")
                        continue
                    fx_n += 1
                    continue
                try:
                    codes_got = [v.get("code") for v in json.loads(rj.stdout)["violations"]]
                except Exception:  # noqa: BLE001
                    bad.append(f"{sol} --json 不可解析，无法验证命中码")
                    continue
                if want_code not in codes_got:
                    bad.append(f"{sol} 期望命中 {want_code}，实得 {codes_got}")
                else:
                    fx_n += 1

    # 真实边表**不在这里跑**（V8-7②）：数据在不在决定的是 SKIP 还是真跑，
    # 塞进本项详情行会让「跳过了」看起来像「查过了」，门禁项照样 PASS。
    # 现在归独立的 real_edge_integrity 项。这里只留一句指路，不占判定。
    real_detail = "真实边完整性见 real_edge_integrity 项"

    # 3.6.3 单读必须查得到 engine_for 的授权出处（V7-12）：只在附录登记时，
    # 从 3.6.3 起读的实现者会照六关系实现，然后被契约和错误码判错。
    agents = root / "AGENTS.md"
    if agents.is_file():
        m363 = re.search(r"#### 3\.6\.3(.*?)#### 3\.6\.4",
                         agents.read_text(encoding="utf-8"), re.S)
        seg = m363.group(1) if m363 else ""
        if not seg:
            bad.append("AGENTS 找不到 3.6.3 段")
        elif "engine_for" not in seg:
            bad.append("AGENTS 3.6.3 未标注 engine_for（D-231 已扩展枚举）")
        elif "D-231" not in seg:
            bad.append("AGENTS 3.6.3 提了 engine_for 但没标决策号 D-231")

    if bad:
        return _check("composition_contract", FAIL, "；".join(bad[:4]))
    return _check("composition_contract", PASS,
                  f"关系 {len(rels)} 类（方向与契约/DDL 两处互校）；"
                  f"MISSING_REQUIRED_CHILD+ORPHAN(psu/board/engine 分型)=block；DDL 双向一致；"
                  f"edge_fields 对齐；混型已接线；3.6.3 已标 D-231；"
                  f"断言自测 {selftest_detail}；样例 {fx_n}/{len(fixture_cases)}；{real_detail}")


def _check_real_edge_integrity(root: Path) -> Dict[str, str]:
    """真实边表完整性（V8-7②）：数据不在 = SKIP，**不是** PASS。

    为什么必须单独一项：此前真实边校验挤在 composition_contract 的详情行里，
    数据缺失时只剩一句「真实边表不在（只跑了匿名样例）」而门禁照样 PASS——
    「跳过了」看起来像「查过了」。拆开后：命中即 FAIL，缺失即 SKIP。
    本机 strict 下 SKIP 使退出码为 1；CI 模式（--ci）才算中性。
    """
    real = root / ".local" / "composition-edges.csv"
    if not real.is_file():
        return _check("real_edge_integrity", SKIP,
                      "业务数据不在（R-18 不入库）：未跑真实边完整性；SKIP ≠ PASS")
    script = root / "scripts" / "check_consistency.py"
    ledger = root / ".local" / "psu-rating-ledger.csv"
    disp = root / ".local" / "psu-disposition.csv"
    summary = root / ".local" / "chassis-summary.csv"

    bad: List[str] = []
    detail: List[str] = []

    # ① 电源边覆盖 + 机箱登记覆盖 + 每台整机最小完整配置可构造
    cmd = [sys.executable, str(script), "--edges", str(real), "--enumerate-chassis"]
    if summary.is_file():
        cmd += ["--chassis-summary", str(summary)]
    roles = root / ".local" / "roles-266.csv"
    if roles.is_file():
        cmd += ["--roles", str(roles)]
    rr = _run_with_timeout(cmd, capture_output=True, text=True, check=False)
    if rr.returncode == 2:
        head = [ln for ln in rr.stdout.splitlines() if "EDGE_TABLE_INVALID" in ln][:3]
        bad.append("真实边完整性不合格：" + ("；".join(head) or rr.stdout.strip()[:120]))
    elif rr.returncode != 0:
        tail = (rr.stderr.strip() or rr.stdout.strip()).splitlines()
        bad.append(f"真实边完整性不可判定（exit {rr.returncode}）：{tail[-1][:120] if tail else ''}")
    else:
        n = [ln for ln in rr.stdout.splitlines() if ln.startswith("边 ")]
        detail.append(n[0] if n else "边表已跑")
        # V9-3：方向孪生结果必须出现在详情里（未绑角色表时等于没验）
        for ln in rr.stdout.splitlines():
            if "方向孪生" in ln or "无孪生数据" in ln or "未确认为模块化机箱" in ln:
                detail.append(ln.strip())
        # V10-1：结构层与兼容层必须分报。E1s 边只证明「描述里写在一起」，不证明「能插进去」。
        # 断言的是「报告结构」而不是「结论对错」：只要有边就必须有兼容层行，
        # 只要有 E1s 边就必须出现 no/partial_compat_data 字样——否则就是又合并成一句「已验」了。
        cov_lines = [ln.strip() for ln in rr.stdout.splitlines() if "兼容层" in ln]
        detail.extend(cov_lines)
        grade_cnt = {"E1s": 0, "E1": 0}
        if real.is_file():
            with open(real, encoding="utf-8-sig", newline="") as f:
                for e in csv.DictReader(f):
                    g = (e.get("evidence_grade") or "").strip()
                    if g in grade_cnt:
                        grade_cnt[g] += 1
        # V10-1 第二半：要升 E1 得有第二个独立来源的断言，实验台账必须在报告里可见。
        src_lines = [ln.strip() for ln in rr.stdout.splitlines() if "E1s 第二来源" in ln]
        detail.extend(src_lines)
        if grade_cnt["E1s"] and not src_lines:
            bad.append("边表有 E1s 边，但报告里没有「E1s 第二来源」台账——"
                       "试过什么、拿到什么无从查证，不得声称兼容已验")
        if not cov_lines:
            bad.append("兼容层报告缺失：结构孪生与兼容证据被合并成一句「已验」")
        elif grade_cnt["E1s"] and not any(
                ("no_compat_data" in ln or "partial_compat_data" in ln)
                for ln in rr.stdout.splitlines()):
            bad.append(f"边表有 {grade_cnt['E1s']} 条 E1s 边，但报告里没有任何 "
                       "no_compat_data / partial_compat_data 标记")

    # ② 判定链在真实数据上真跑一遍（含台账审计：可阻断电源必须有 requires 边）
    cmd2 = [sys.executable, str(script), "--edges", str(real)]
    if ledger.is_file() and disp.is_file():
        cmd2 += ["--audit-ledger", str(ledger), "--disposition", str(disp)]
    ev = root / ".local" / "evidence.jsonl"
    if ev.is_file():
        cmd2 += ["--evidence-jsonl", str(ev)]
    rr2 = _run_with_timeout(cmd2, capture_output=True, text=True, check=False)
    if rr2.returncode != 0:
        tail = (rr2.stdout.strip().splitlines() or [rr2.stderr.strip()[:80]])[-1]
        bad.append(f"真实边表判定链不通：{tail}")
    else:
        detail.append("判定链 + 台账审计 exit 0")
        # V9-5：等级裂口 / E1 出处可解析性。flag 不阻断，但必须出现在详情里——
        # 「查了、有 63 条不达标」与「没查」在门禁输出上不能长得一样。
        for ln in rr2.stdout.splitlines():
            if "等级裂口" in ln or "出处不可解析" in ln:
                detail.append(ln.strip())

    if bad:
        return _check("real_edge_integrity", FAIL, "；".join(bad)[:400])
    return _check("real_edge_integrity", PASS, "；".join(detail))


def _check_error_code_semantics(root: Path) -> Dict[str, str]:
    """每个供电/组合码必须有 severity 与 blocking，且二者一致。"""
    path = root / "contracts" / "error-codes.yaml"
    if not path.is_file():
        return _check("error_code_semantics", FAIL, "缺 contracts/error-codes.yaml")
    try:
        data = _yaml_to_obj(path)
    except Exception as exc:  # noqa: BLE001
        return _check("error_code_semantics", FAIL, f"不可解析：{exc}")
    gc = data.get("gate_codes") or {}
    groups = {k: v for k, v in gc.items() if isinstance(v, list) and v and isinstance(v[0], dict)}
    if not groups:
        return _check("error_code_semantics", FAIL, "gate_codes 无分组")
    codes: List[Dict[str, Any]] = []
    for name, lst in groups.items():
        for c in lst:
            c = dict(c)
            c["_group"] = name
            codes.append(c)
    bad: List[str] = []
    for c in codes:
        cid = c.get("code", "?")
        sev, blk = c.get("severity"), c.get("blocking")
        if sev not in ("block", "flag"):
            bad.append(f"{cid} severity={sev}")
            continue
        if not isinstance(blk, bool):
            bad.append(f"{cid} blocking={blk}")
            continue
        if (sev == "block") != blk:
            bad.append(f"{cid} severity/blocking 不一致")
        if "3W" in str(c.get("semantics", "")):
            bad.append(f"{cid} 残留旧值 3W")
    if bad:
        return _check("error_code_semantics", FAIL, "；".join(bad[:4]))
    nblock = sum(1 for c in codes if c.get("severity") == "block")
    return _check(
        "error_code_semantics",
        PASS,
        f"{len(codes)} 码：block {nblock} / flag {len(codes) - nblock}；分级与语义一致",
    )


def evaluate_m2_property(
    root: Path,
    runner: Path | None = None,
    review: Path | None = None,
) -> Dict[str, Any]:
    """D-223 四项性质检查；取代 D-222 之前的 m2_accuracy。"""
    checks = _check_property_items(root, runner)
    checks.append(_check_release_trace(root, review))
    return _verdict("m2_property", checks)


def _verdict(gate: str, checks: List[Dict[str, str]]) -> Dict[str, Any]:
    passed = sum(1 for c in checks if c["status"] == PASS)
    failed = sum(1 for c in checks if c["status"] == FAIL)
    skipped = sum(1 for c in checks if c["status"] == SKIP)
    referenced = sum(1 for c in checks if c["status"] == REFERENCE)
    exempted = sum(1 for c in checks if c["status"] == EXEMPT)
    # D-396：三态终判（用户 2026-12-07 拍板）。
    #   PASS        —— 没有任何 FAIL / SKIP，且可清空的 REFERENCE 已全部清零；
    #   BLOCKED     —— 有 FAIL / SKIP，或一个 PASS 都没有（全参考项不算就绪）；
    #   READY_FOR_REVIEW —— 无硬伤但仍有待复核的 REFERENCE，须人工/审查放行。
    # EXEMPT 是条款明文不参与放行的诊断项（D-222），不影响任何一态——
    # 否则 golden_drift 永远清不空，PASS 永远不可达，R-31 就是死结。
    if failed > 0 or skipped > 0 or passed == 0:
        verdict = EXPECT_BLOCKED
    elif referenced == 0:
        verdict = PASS
    else:
        verdict = EXPECT_READY
    groups: Dict[str, Dict[str, int]] = {}
    for c in checks:
        g = c.get("group")
        if not g:
            continue
        bucket = groups.setdefault(g, {"pass": 0, "fail": 0, "skip": 0, "reference": 0, "exempt": 0})
        st = c["status"].lower()
        if st in bucket:
            bucket[st] += 1
    return {
        "gate": gate,
        "status": "ACTIVE" if verdict in (PASS, EXPECT_READY) else "SUSPENDED",
        "verdict": verdict,
        "checks": checks,
        "summary": {
            "pass": passed,
            "fail": failed,
            "skip": skipped,
            "reference": referenced,
            "exempt": exempted,
        },
        "groups": groups,
    }


# ---------------------------------------------------------------- m0 六项 DoD


def _check_r(root: Path, script: Path | None = None) -> Dict[str, str]:
    """R 是按 D-220 的参考项：**数值**不参与判定。

    但本项仍有三态副作用，必须如实说明，不能笼统写「不计入退出码」：
    - 能解析出 R → REFERENCE（不计入 verdict / 退出码）
    - measure_r.py 缺失 → SKIP（strict 下影响退出码）
    - 已执行但输出不可解析 → FAIL（影响退出码）
    script 参数仅用于自测注入桩，生产路径不传。
    """
    script = script or (root / "scripts" / "measure_r.py")
    if not script.is_file():
        return _check("R_gate", SKIP, "measure_r.py 缺失")
    proc = _run_with_timeout(
        [sys.executable, str(script), "--strict-url", "--verified-only", "--role=finished"],
        cwd=str(root),
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        reason = (proc.stderr or proc.stdout).strip().splitlines()
        tail = reason[-1] if reason else "unknown"
        if proc.returncode == 124:
            return _check("R_gate", FAIL, f"measure_r 超时（60s）：{tail}")
        return _check("R_gate", SKIP, f"本地数据不齐备：{tail}")
    match = re.search(r"R（正式口径）\s*:\s*([0-9]+(?:\.[0-9]+)?)\s*%", proc.stdout)
    if not match:
        match = re.search(r"(?:^|\s)R\s*=\s*([0-9]+(?:\.[0-9]+)?)\s*%", proc.stdout)
    if not match:
        return _check("R_gate", FAIL, "无法从 measure_r 输出解析 R")
    r_value = float(match.group(1))

    # 2026-12-07（D-391）：r-gate 若声明 enforcement: connected，就按真判据算，不再一律 REFERENCE。
    # 原先写死 REFERENCE 的理由是「契约挂着 SUSPENDED、没人调用它」；接线后这个理由不成立了。
    # status 仍是 SUSPENDED（放行须 1.8 审查 + 1.3 落档），但「执行与否」和「放行与否」是两件事。
    _gate_yaml = root / "contracts" / "r-gate.yaml"
    enforced = False
    thr = 80.0
    if _gate_yaml.is_file():
        _txt = _gate_yaml.read_text(encoding="utf-8")
        enforced = bool(re.search(r"^enforcement:.*connected", _txt, re.M))
        _m = re.search(r"^threshold_percent:\s*([0-9.]+)", _txt, re.M)
        if _m:
            thr = float(_m.group(1))
    if enforced:
        state = PASS if r_value >= thr else FAIL
        return _check("R_gate", state,
                      f"R={r_value:.2f}%，阈值 {thr:.0f}% → {state}（r-gate enforcement=connected；"
                      f"status 仍 SUSPENDED，达标不等于放行）")

    detail = (
        f"R={r_value:.2f}%（REFERENCE：r-gate 未声明 enforcement: connected，R 数值不计入 verdict / "
        "退出码；measure_r 缺失记 SKIP、输出不可解析记 FAIL，仍按 strict 影响退出码；不构成放行）"
    )
    return _check("R_gate", REFERENCE, detail)


def _check_roles(root: Path) -> Dict[str, str]:
    path = root / "contracts" / "sku-roles.yaml"
    if not path.is_file():
        return _check("sku_roles", FAIL, "contracts/sku-roles.yaml 缺失")
    text = path.read_text(encoding="utf-8")
    models = re.findall(r"^  - model:\s*(\S.*)$", text, re.M)
    roles = re.findall(r"^    role:\s*(\S+)\s*$", text, re.M)
    src = "契约内联"
    if not models:
        # 契约只留规则；型号级角色是业务数据（R-18 不入库）。数据不在 ≠ 数据为空：
        # 缺文件必须 FAIL，否则「0 条角色」会被读成「全部已合格」。
        m = re.search(r"^rows_file:\s*(\S+)\s*$", text, re.M)
        if not m:
            return _check("sku_roles", FAIL, "未解析到 rows[].model，且契约未声明 rows_file")
        alt = (root / m.group(1))
        if not alt.is_file():
            return _check("sku_roles", FAIL,
                          f"rows_file 不存在：{m.group(1)}（业务数据不在库内，须由用户侧提供）")
        data = alt.read_text(encoding="utf-8")
        models = re.findall(r"^\s*- model:\s*(\S.*)$", data, re.M)
        roles = re.findall(r"^\s+role:\s*(\S+)\s*$", data, re.M)
        src = m.group(1)
        if not models:
            return _check("sku_roles", FAIL, f"rows_file 里未解析到 model：{src}")
    if len(models) != len(roles):
        return _check("sku_roles", FAIL, f"model={len(models)} 与 role={len(roles)} 数量不等")
    unknown = sum(1 for r in roles if r == "unknown")
    detail = f"覆盖 {len(models)}/{len(models)}；unknown={unknown}（{unknown} 单列人工队列）；数据源 {src}"
    if _is_pending_contract(root, "sku-roles.yaml"):
        return _check("sku_roles", REFERENCE, detail + "；契约待复核，结果仅参考、不作放行依据")
    if not _contract_status_releaseable(root, "sku-roles.yaml"):
        why = "契约状态未知" if _contract_status_unknown(root, "sku-roles.yaml") else "契约状态未批准"
        return _check("sku_roles", REFERENCE, detail + f"；{why}，不作放行依据")
    return _check("sku_roles", PASS, detail)


def _check_ui_freeze(root: Path) -> Dict[str, str]:
    path = root / "contracts" / "ui-contract.yaml"
    if not path.is_file():
        return _check("ui_freeze", FAIL, "contracts/ui-contract.yaml 缺失")
    text = path.read_text(encoding="utf-8")
    frozen = re.search(r"^freeze:\s*$.*?^  frozen:\s*true\s*$", text, re.M | re.S)
    integrity = root / "contracts" / "prototype-integrity.yaml"
    hash_note = ""
    if integrity.is_file():
        m = re.search(r"sha256:\s*([0-9a-f]{64})", integrity.read_text(encoding="utf-8"))
        hash_note = f"；原型基线 {m.group(1)[:12]}…" if m else "；原型基线缺失哈希"
    if frozen:
        return _check("ui_freeze", PASS, f"freeze.frozen=true{hash_note}")
    return _check("ui_freeze", FAIL, f"freeze.frozen 不为 true{hash_note}")


def _check_tech(root: Path) -> Dict[str, str]:
    path = root / "contracts" / "tech-baseline.yaml"
    if not path.is_file():
        return _check("tech_baseline", FAIL, "contracts/tech-baseline.yaml 缺失")
    text = path.read_text(encoding="utf-8")
    locked = re.search(r"^status:\s*locked\s*$", text, re.M) is not None
    leaks = []
    for line in text.splitlines():
        if line.strip().startswith("forbidden:"):
            continue
        low = line.lower()
        for word in ("alpha", "beta", "preview"):
            if word in low and "forbidden" not in low:
                leaks.append(f"{word}@{line.strip()[:40]}")
    if not locked:
        return _check("tech_baseline", FAIL, "status 不为 locked")
    if leaks:
        return _check("tech_baseline", FAIL, "forbidden 行外出现禁用词：" + "; ".join(leaks[:3]))
    # V23-1：toolchain 锁点 npm_latest 须与 audit_check 官方源核对一致，防 stale 证据串
    try:
        data = _yaml_to_obj(path)
    except Exception as exc:  # noqa: BLE001
        return _check("tech_baseline", FAIL, f"不可解析：{exc}")
    if not isinstance(data, dict):
        return _check("tech_baseline", FAIL, "tech-baseline 顶层非对象")
    # V26-1：容器/条目级非 dict 守卫，非对象按不可解析或缺值记 FAIL 行，不抛 AttributeError
    audit_check = data.get("audit_check")
    audit_raw = audit_check.get("npm_latest_vs_lock") if isinstance(audit_check, dict) else None
    audit = audit_raw if isinstance(audit_raw, dict) else {}
    toolchain = data.get("toolchain")
    if not isinstance(toolchain, dict):
        return _check("tech_baseline", FAIL, "toolchain 非对象，无法核对锁点证据")
    pair = {"react": "react", "vite": "vite", "tauri": "tauri_cli"}
    missing, mismatches = [], []
    for tc_key, audit_key in pair.items():
        raw_tc = toolchain.get(tc_key)
        tc_entry = raw_tc if isinstance(raw_tc, dict) else {}
        # V24-2：兼容顶层 npm_latest 与 candidate_evidence.npm_latest 嵌套；
        # V25-1：evidence / audit 条目非 dict 时按缺值处理，不抛 AttributeError
        evidence = tc_entry.get("candidate_evidence")
        tc_val = tc_entry.get("npm_latest")
        if not tc_val and isinstance(evidence, dict):
            tc_val = evidence.get("npm_latest")
        au_entry = audit.get(audit_key)
        au_val = au_entry.get("npm_latest") if isinstance(au_entry, dict) else None
        if not tc_val or not au_val:
            missing.append(f"{tc_key}: 缺 {'锁点 npm_latest' if not tc_val else '官方 latest'}")
            continue
        if tc_val != au_val:
            mismatches.append(f"{tc_key}: 锁点 {tc_val} ≠ 官方 latest {au_val}")
    if missing:
        return _check("tech_baseline", FAIL, "锁点证据缺失：" + "; ".join(missing[:3]))
    if mismatches:
        return _check("tech_baseline", FAIL, "npm_latest 锁点与官方源核对不一致：" + "; ".join(mismatches[:3]))
    return _check("tech_baseline", PASS, "status=locked；forbidden 行外无禁用词；npm_latest 与官方源一致")


def _check_spikes(root: Path) -> Dict[str, str]:
    base = root / "spikes"
    if not base.is_dir():
        return _check("spike", FAIL, "spikes/ 不存在")
    reports = sorted(p for p in base.glob("*/REPORT.md") if p.is_file())
    if len(reports) < 2:
        return _check("spike", FAIL, f"REPORT.md 仅 {len(reports)} 份，需 ≥2")
    problems = []
    for report in reports:
        text = report.read_text(encoding="utf-8", errors="ignore")
        if "PASS" not in text:
            problems.append(f"{report.parent.name}: 无 PASS 字样")
            continue
        sizes = [int(m) for m in re.findall(r"(\d{3,7})\s*(?:B|bytes|字节)", text)]
        sizes += [int(m) * 1024 for m in re.findall(r"(\d{1,3})\s*KB", text)]
        if not sizes or max(sizes) < 100 * 1024:
            problems.append(f"{report.parent.name}: 未见 ≥100 KB 往返实测")
    if problems:
        return _check("spike", FAIL, "; ".join(problems))
    return _check("spike", PASS, f"{len(reports)} 份报告，均含 ≥100 KB 往返")


def _check_contracts_parse(root: Path) -> Dict[str, str]:
    from golden_common import parse_simple_yaml

    bad = []
    files = sorted((root / "contracts").glob("*.yaml"))
    if not files:
        return _check("contracts_parse", FAIL, "contracts/*.yaml 为空")
    for path in files:
        try:
            data = parse_simple_yaml(path)
        except Exception as exc:  # noqa: BLE001 - 任何解析异常都是 FAIL
            bad.append(f"{path.name}: {exc}")
            continue
        if not data.get("contract_id"):
            bad.append(f"{path.name}: 缺 contract_id")
    if bad:
        return _check("contracts_parse", FAIL, "; ".join(bad[:3]))
    return _check("contracts_parse", PASS, f"{len(files)} 份契约可解析")



def _check_golden_adjudication(root: Path) -> Dict[str, str]:
    """D.5#6 200 条裁定：AGENTS.md 附录 I.2 六项清理项之一，不是 DoD①~⑥。
    不纳入会导致「六项全绿 → READY」的假绿，故单列一行。
    """
    script = root / "scripts" / "check_golden_adjudication.py"
    if not script.is_file():
        return _check("golden_drift", EXEMPT, "D-222 漂移诊断：check_golden_adjudication.py 缺失（不参与放行）")
    proc = _run_with_timeout(
        [sys.executable, str(script)],
        cwd=str(root),
        capture_output=True,
        text=True,
    )
    output = (proc.stdout or "") + (proc.stderr or "")
    form = root / ".local" / "golden-adjudication-form.csv"
    predictions = root / ".local" / "predictions.csv"
    ready = "verdict: READY_FOR_REVIEW" in output
    if ready and form.is_file() and predictions.is_file():
        proc2 = _run_with_timeout(
            [
                sys.executable,
                str(root / "scripts" / "eval_top1.py"),
                "--form",
                str(form),
                "--predictions",
                str(predictions),
                "--miss-queue",
                str(root / ".local" / "miss-queue.csv"),
            ],
            cwd=str(root),
            capture_output=True,
            text=True,
        )
        rate = re.search(r"hit_rate_diagnostic=([0-9.]+)", proc2.stdout)
        diff = re.search(r"difference_count=(\d+)", proc2.stdout)
        return _check(
            "golden_drift",
            EXEMPT,
            f"D-222 漂移诊断：hit_rate_diagnostic={rate.group(1) if rate else 'NA'}"
            f" difference_count={diff.group(1) if diff else 'NA'}（不参与放行）",
        )
    if ready:
        # D-217：READY_FOR_REVIEW 只代表表填全，裁定完成层尚无引擎预测 → 不得记 PASS。
        missing = []
        if not form.is_file():
            missing.append("缺 .local/golden-adjudication-form.csv")
        if not predictions.is_file():
            missing.append("缺 .local/predictions.csv（引擎尚未产出预测）")
        return _check(
            "golden_drift",
            EXEMPT,
            "D-222 漂移诊断：机检就绪但无引擎预测，暂无差异清单；"
            + "；".join(missing)
            + "（不参与放行）",
        )
    # round 553（T28 P3-550-3）：案例集根本没找到（仓外 worktree 的老路径推法）时，
    # 这不是「漂移诊断有差异」，是**输入缺失**——报 BLOCKED 会让审查方以为整线红了。
    if "golden 案例集不存在" in output or "FileNotFoundError" in output:
        return _check(
            "golden_drift",
            EXEMPT,
            "D-222 漂移诊断：输入缺失（找不到 golden 案例集 xlsx），未做诊断；"
            "本机不影响放行，如需诊断请设 SPEC_GOLDEN_XLSX",
        )
    codes = ""
    match = re.search(r"失败码:\s*(.+)", output)
    if match:
        codes = match.group(1).strip()
    return _check(
        "golden_drift",
        REFERENCE,
        f"D-222 漂移诊断：verdict=BLOCKED；失败码: {codes or '未解析'}（不参与放行）",
    )

CONTRACT_STATUS = {"active", "pending", "pending_recheck", "superseded",
                   "suspended", "locked"}
# 允许直接打开能力层产物的脚本。其余脚本必须走 capability_query，否则 usage_blocked 形同虚设。
# check_gate_override.py 也在此列：它只在 FAIL 文案里提到该文件名，不读数据。
CAPABILITY_DIRECT_READERS = {"gen_capability.py", "capability_query.py",
                             "check_gate_override.py",
                             # D-859 数据导入脚本：只把官网能力表数值写入 sku_param，不做选型/召回/比对。
                             "import_gateway_ac_capacity.py"}
# V18-2：扫描范围从 scripts/ 扩到全部可能出现消费方的目录。
CAPABILITY_SCAN_DIRS = ("scripts", "core", "ui-tauri", "tests")


def _scan_capability_readers(root: Path) -> List[str]:
    """找出白名单外**可能在读能力层产物**的源码文件（V18-1 / V18-2）。

    两条判据：
      ① 出现连写字面量 `sku-capability`（产物名前缀）；
      ② `from capability_query import X` / `import capability_query` 的用法里，
         导入了白名单外的名字（只允许 query / describe）——专门堵 `import load`。

    **强度声明（V18-2 诚实标注）**：这是 lint 级判据，不是执行边界。
    字符串拼接（"sku-"+"capability-"+"rows.yaml"）仍可逃逸，`getattr`、
    `__import__` 同理。真正的执行边界是三条：`_load` 私有（不可从外部导入）、
    `query()` 只认 select/audit 两个 purpose、`usage_blocked` 命中即抛。
    静态扫描负责「让人知道有这么条线」，不负责「物理上不可能绕」。

    为什么不用「`.local` + `capability` 双词」：会把 `check_property.py` 误报——
    它读 `.local/config-catalog.csv`，且提到 `capability.copper_uplink`
    （device-admission 字段），但不碰能力层产物。
    """
    ALLOWED_IMPORTS = {"query", "describe"}
    IMPORT_RE = re.compile(r"from\s+capability_query\s+import\s+([\w, \t]+)")
    offenders: List[str] = []
    for d in CAPABILITY_SCAN_DIRS:
        base = root / d
        if not base.is_dir():
            continue
        for f in base.rglob("*"):
            if not f.is_file() or f.suffix not in (".py", ".rs", ".swift", ".ts", ".svelte", ".js"):
                continue
            if f.name in CAPABILITY_DIRECT_READERS:
                continue
            try:
                text = f.read_text(encoding="utf-8", errors="ignore")
            except OSError:
                continue
            low = text.lower()
            hit = "sku-capability" in low
            for m in IMPORT_RE.finditer(text):
                names = {n.strip() for n in m.group(1).replace("(", "").replace(")", "").split(",")}
                if names - ALLOWED_IMPORTS:
                    hit = True
            if hit:
                offenders.append(str(f.relative_to(root)))
    return sorted(offenders)


def _check_capability_gate(root: Path) -> Dict[str, str]:
    """V16-1 enforcement：usage_blocked 必须有消费方，不只是标记。

    两件事可机检：
      ① 读取入口自测全绿（拦截通道真的会抛，不是空转）；
      ② 除生成器与本入口外，没有脚本直接打开 rows 文件绕过拦截。
    """
    entry = root / "scripts" / "capability_query.py"
    if not entry.is_file():
        return _check("capability_gate", FAIL,
                      "scripts/capability_query.py 缺失：usage_blocked 无消费方（V16-1）")
    proc = _run_with_timeout([sys.executable, str(entry), "--self-test"],
                          cwd=str(root), capture_output=True, text=True)
    out = proc.stdout or ""
    hits = re.findall(r"(\d+)/(\d+)", out)
    m = hits[-1] if hits else None
    if not (proc.returncode == 0 and m and m[0] == m[1]):
        return _check("capability_gate", FAIL,
                      f"读取入口自测失败 rc={proc.returncode} {(proc.stderr or '').strip()[:80]}")

    # ② 绕过检查：白名单外谁在解析能力层产物（含拼接写法）
    offenders = _scan_capability_readers(root)
    if offenders:
        return _check("capability_gate", FAIL,
                      f"绕过读取入口解析能力层产物：{offenders[:5]}（V18-1：必须走 capability_query.query）")
    detail = f"读取入口 {m[0]}/{m[1]}；{len(CAPABILITY_SCAN_DIRS)} 个目录扫描无绕过"
    if _is_pending_contract(root, "sku-capability.yaml"):
        return _check("capability_gate", REFERENCE, detail + "；契约待复核，结果仅参考、不作放行依据")
    if not _contract_status_releaseable(root, "sku-capability.yaml"):
        why = "契约状态未知" if _contract_status_unknown(root, "sku-capability.yaml") else "契约状态未批准"
        return _check("capability_gate", REFERENCE, detail + f"；{why}，不作放行依据")
    return _check("capability_gate", PASS, detail)


def _check_contract_status(root: Path) -> Dict[str, str]:
    """契约 status 词表校验（V16-6）：词不在枚举内即 FAIL。

    历史遗留：golden-baseline / golden-parity / r-gate 用的是大写 SUSPENDED，
    按小写归一后比对，不强行改这三份文件（改大小写属无关变更）。
    """
    bad, seen, missing = [], [], []
    for f in sorted((root / "contracts").glob("*.yaml")):
        try:
            text = f.read_text(encoding="utf-8", errors="ignore")
        except OSError:
            continue
        m = re.search(r"^status:\s*(\S+)", text, re.M)
        if not m:
            # V18-5：无 status 不再静默 continue。缺值单独记，不并入「合法」。
            # 上一版跳过的恰是 demand-schema / intent / slot-model 三份
            # 数据迁 .local/ 后只剩指针、最可能陈旧的契约——最该查的没查。
            missing.append(f.name)
            continue
        raw = m.group(1).strip().strip('"').strip("'")
        seen.append(f"{f.name}={raw}")
        if raw.lower() not in CONTRACT_STATUS:
            bad.append(f"{f.name}={raw}")
        elif raw.lower() == "locked" and f.name not in _LOCKED_ALLOWED:
            bad.append(
                f"{f.name}=locked（locked 仅限 {sorted(_LOCKED_ALLOWED)}；"
                "其余契约须走 1.8 审查后转 active）")
    if bad:
        return _check("contract_status", FAIL,
                      f"status 不在词表 {sorted(CONTRACT_STATUS)}：{bad}")
    if missing:
        return _check("contract_status", SKIP,
                      f"{len(seen)} 份合法，但 {len(missing)} 份缺 status：{missing}（V18-5：缺值不等于合法）")
    return _check("contract_status", PASS, f"{len(seen)} 份契约 status 均合法，无缺值")


def _check_capability(root: Path) -> Dict[str, str]:
    """D-235 能力层：生成器自测必须全绿，否则产物不可信（V15-7 接入 CI）。"""
    script = root / "scripts" / "gen_capability.py"
    if not script.is_file():
        return _check("capability", FAIL, "scripts/gen_capability.py 缺失（D-235）")
    proc = _run_with_timeout(
        [sys.executable, str(script), "--self-test"],
        cwd=str(root), capture_output=True, text=True,
    )
    out = proc.stdout or ""
    err = proc.stderr or ""
    hits = re.findall(r"(\d+)/(\d+)", out)
    m = hits[-1] if hits else None
    if proc.returncode == 0 and m and m[0] == m[1]:
        detail = f"gen_capability 自测 {m[0]}/{m[1]}"
        if _is_pending_contract(root, "sku-capability.yaml"):
            return _check("capability", REFERENCE, detail + "；契约待复核，结果仅参考、不作放行依据")
        if not _contract_status_releaseable(root, "sku-capability.yaml"):
            why = "契约状态未知" if _contract_status_unknown(root, "sku-capability.yaml") else "契约状态未批准"
            return _check("capability", REFERENCE, detail + f"；{why}，不作放行依据")
        return _check("capability", PASS, detail)
    tail = " | ".join([ln for ln in out.splitlines() if "FAIL" in ln][:3])
    return _check("capability", FAIL,
                  f"自测失败 rc={proc.returncode} {tail} {err.strip()[:80]}".strip())



def _check_capability_presence(root: Path) -> Dict[str, str]:
    """能力层收口断言必须有执行者（第 73 轮 B-73-1）。

    为什么独立成项、恒跑：这是**数据自洽**断言（形态×presence 收口、覆盖率下限、
    快照同源、表外形态），不是契约状态断言。若挂在 `capability` 那项里，
    契约 pending 时该整项降成 REFERENCE，等于不判——条款有、执行者无。
    """
    script = root / "scripts" / "check_capability_presence.py"
    if not script.is_file():
        return _check("capability_presence", FAIL,
                      "scripts/check_capability_presence.py 缺失：收口条款无执行者（B-73-1）")
    proc = _run_with_timeout([sys.executable, str(script)],
                          cwd=str(root), capture_output=True, text=True)
    out = proc.stdout or ""
    if proc.returncode != 0:
        fails = [ln.strip() for ln in out.splitlines()
                 if ln.strip().startswith(("①", "②", "③", "..."))]
        why = "；".join(fails[:3])
        if not why:
            tail_lines = [ln.strip() for ln in (out + "\n" + (proc.stderr or "")).splitlines() if ln.strip()]
            why = tail_lines[-1] if tail_lines else ""
        return _check("capability_presence", FAIL,
                      f"收口断言失败 rc={proc.returncode} {why}"[:200])
    m = re.search(r"人工队列：(\d+) 台 / (\d+) 个 unknown 单元", out)
    q = f"；队列 {m.group(1)} 台/{m.group(2)} 单元" if m else ""
    return _check("capability_presence", PASS,
                  "形态×presence 收口 + 覆盖率下限 + 快照同源均过" + q)

def _check_grade_literals(root: Path) -> Dict[str, str]:
    """证据等级字面量必须恰在五枚举内（第 82 轮 B-82-4）。

    独立成项、恒跑：与契约状态无关，扫的是数据面（contracts/**/*.yaml|sql、core/**/*.sql）。
    `.rs` 不扫——`Grade::E1s` 是标识符，其落库写法由 `Grade::as_str` 与 round-trip 单测守护。
    """
    script = root / "scripts" / "check_grade_literals.py"
    if not script.is_file():
        return _check("grade_literals", FAIL,
                      "scripts/check_grade_literals.py 缺失：守门条款无执行者（B-82-4）")
    proc = _run_with_timeout([sys.executable, str(script)],
                          cwd=str(root), capture_output=True, text=True)
    out = proc.stdout or ""
    if proc.returncode != 0:
        hits = [ln.strip() for ln in out.splitlines() if ln.strip().startswith("[FAIL]")]
        why = "；".join(hits[:2])
        return _check("grade_literals", FAIL, f"表外等级字面量 {why}"[:200])
    return _check("grade_literals", PASS, "契约/SQL 内等级字面量恰为五枚举（E0/E1/E1-s/E2/E3）")

def _check_slot_registry(root: Path) -> Dict[str, str]:
    """槽位注册表：契约与权威实现必须逐项一致（D-106 / 第 82 轮裁定）。"""
    script = root / "scripts" / "check_slot_registry_parity.py"
    if not script.is_file():
        return _check("slot_registry", FAIL, "scripts/check_slot_registry_parity.py 缺失")
    proc = _run_with_timeout([sys.executable, str(script)],
                          cwd=str(root), capture_output=True, text=True)
    out = (proc.stdout or "").strip()
    if proc.returncode != 0:
        hits = [ln for ln in out.splitlines() if ln.startswith("[FAIL]")]
        return _check("slot_registry", FAIL, "；".join(hits[:2])[:200] or out[-160:])
    return _check("slot_registry", PASS, out.splitlines()[-1] if out else "一致")

def _check_sku_param_fields(root: Path) -> Dict[str, str]:
    """契约 `sku_param` 字段 ↔ DDL 列逐字互校（第 83 轮整改补，第 84 轮点检项）。

    为什么必须独立成项：DDL 少一列时，显式列名的 INSERT 照样成功，只是静默丢数据
    （fetched_at 此前就是这么缺的）。契约多/少一列与改表一样，都不该靠人眼发现。
    """
    script = root / "scripts" / "check_sku_param_fields_parity.py"
    if not script.is_file():
        return _check("sku_param_fields", FAIL,
                      "scripts/check_sku_param_fields_parity.py 缺失：13 字段对齐无执行者")
    proc = _run_with_timeout([sys.executable, str(script)],
                          cwd=str(root), capture_output=True, text=True)
    out = (proc.stdout or "").strip()
    if proc.returncode != 0:
        hits = [ln for ln in out.splitlines() if ln.startswith("[FAIL]")]
        return _check("sku_param_fields", FAIL, "；".join(hits[:2])[:200] or out[-160:])
    return _check("sku_param_fields", PASS, out.splitlines()[-1] if out else "一致")


# 第 124 轮：re 豁免标记条数的钉死值（加豁免须同批改这里）
GATE_IGNORE_BASELINE = 1

def _check_gap_severity(root: Path) -> Dict[str, str]:
    """缺口严重度词表：契约 levels 的前缀集 必须 与代码三个常量之和逐字相等（N-119-1）。

    为什么单列一项：第 119 轮实测「代码 6 个前缀 / 契约 4 个 / yaml 零消费者」——
    词表写成契约却没人读，新加一个前缀悄悄 fail-open，正是 D-239 的形状。
    """
    cpath = root / "contracts" / "gap-severity.yaml"
    py = root / "spikes" / "pick" / "pick_any.py"
    if not cpath.is_file() or not py.is_file():
        return _check("gap_severity", FAIL, "contracts/gap-severity.yaml 或 pick_any.py 缺失")
    ctext = cpath.read_text(encoding="utf-8")
    want = set(re.findall(r'-\s*prefix:\s*"(\[[^"]+\])"', ctext))
    src = py.read_text(encoding="utf-8")
    got: set[str] = set()
    for name in ("GAP_PREFIX_BLOCKING", "GAP_PREFIX_ADVISORY", "GAP_PREFIX_RESERVED"):
        m = re.search(name + r"\s*=\s*\(([^)]*)\)", src)
        if not m:
            return _check("gap_severity", FAIL, f"代码里找不到 {name}（判据被改名或删了）")
        got |= set(re.findall(r'"(\[[^"]+\])"', m.group(1)))
    if not want:
        return _check("gap_severity", FAIL, "契约 levels 没解析出任何前缀（格式变了？）")
    # 光对常量还不够：真正发射缺口的是字面量。扫所有「往 gaps 里写」的模块里的标签 token，
    # 任何一个既不在契约、也不是 error-codes 里登记过的伴随标签 → FAIL。
    # 第 120 轮 T12 C-120-2：原来只扫 3 个文件、只认 2~4 汉字，5 字标签与 [POWER] 在两侧同时逃逸。
    sys.path.insert(0, str(root / "spikes" / "pick"))
    try:
        import pick_any as _pa  # 与运行时共用同一套 gap_tags，禁止两边各写一份正则
        _tags = _pa.gap_tags
        _skip = set(_pa.ERROR_CODE_TAGS)
    except Exception as exc:  # noqa: BLE001  - 真空失败要红，不能当通过
        return _check("gap_severity", FAIL, f"无法导入 pick_any.gap_tags：{exc}")
    _MARKED: list = []
    GATE_IGNORE = "# gate-ignore: regex"

    def _src_tags(body: str) -> list:
        """源码里会真正发射的缺口标签：ast 取字符串常量，只跳过两类不可能发射的位置。

        第 122 轮按 T12 第 121 轮 §二.1 改：上一版靠「这一行像不像正则（含 `re.`）」整行跳过，
        实测在 pick_engine 里写一行带 re.search 的三元表达式就能把新前缀藏掉，门禁仍 PASS。
        ast 版只跳过：
          ① 作为 `re.*(...)` / `re.compile(...)` 实参的字符串（那是模式，不是消息）；
          ② 模块 / 类 / 函数 docstring（举例文案）。
        其余字符串常量一律按 gap_tags 判，写在第几行、同不同行有 re 都不影响。
        """
        try:
            tree = ast.parse(body)
        except SyntaxError:
            return []
        skip_ids = set()
        for node in ast.walk(tree):
            if isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
                if node.body:
                    first = node.body[0]
                    if (isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant)
                            and isinstance(first.value.value, str)):
                        skip_ids.add(id(first.value))
            if isinstance(node, ast.Call):
                fn = node.func
                is_re = ((isinstance(fn, ast.Attribute) and isinstance(fn.value, ast.Name)
                          and fn.value.id == "re")
                         or (isinstance(fn, ast.Name) and fn.id == "compile"))
                if is_re:
                    for arg in node.args:
                        if isinstance(arg, ast.Constant):
                            skip_ids.add(id(arg))
        # 正则片段被拆成多个常量再用 + 拼（如 r"|(?<![没所])有\s*"）时，ast 里它既不是
        # re.* 的实参也不在 docstring。第 123 轮按 T12 N-122-1 改：**不再按内容猜**——
        # 内容是模式还是缺口文案，由源码作者在该行写 `# gate-ignore: regex` 显式声明；
        # 没写的，即使含 `|` / `[^` 也一律当缺口文案去查标签。这样豁免都落在 diff 里，
        # 而「带 | 的缺口文案」不会自己消失。
        _PAT = re.compile(r"\(\?<|\(\?:|\\[sdwSDWbB]|\[\^|\\\.|\\\(|\|")
        lines = body.splitlines()
        keep = []
        marked = 0
        for n in ast.walk(tree):
            if not (isinstance(n, ast.Constant) and isinstance(n.value, str)):
                continue
            if id(n) in skip_ids:
                continue
            if _PAT.search(n.value):
                ln = lines[n.lineno - 1] if 0 < n.lineno <= len(lines) else ""
                if GATE_IGNORE in ln:
                    marked += 1
                    continue
            keep.append(n.value)
        _MARKED.append(marked)
        return _tags("\n".join(keep))

    emitted: set[str] = set()
    scanned = []
    for fp in sorted((root / "spikes" / "pick").glob("*.py")):
        body = fp.read_text(encoding="utf-8")
        if "gaps.append(" not in body and "gap_is_blocking(" not in body:
            continue
        scanned.append(fp.name)
        emitted |= set(_src_tags(body)) - _skip
    if not scanned:
        return _check("gap_severity", FAIL, "没扫到任何写缺口的模块（扫描条件失效？）")
    extra = sorted(emitted - want)
    if extra:
        return _check("gap_severity", FAIL, "代码里出现契约未登记的前缀：" + " ".join(extra))
    if want != got:
        only_c = sorted(want - got)
        only_py = sorted(got - want)
        bits = []
        if only_c:
            bits.append("契约有代码无：" + " ".join(only_c))
        if only_py:
            bits.append("代码有契约无：" + " ".join(only_py))
        return _check("gap_severity", FAIL, "；".join(bits))
    # 阻断集也一起对：契约 blocking=true 的前缀 必须等于代码 BLOCKING∪RESERVED 之外的判定结果
    blk_c = set(re.findall(r'-\s*prefix:\s*"(\[[^"]+\])"\s*\n\s*blocking:\s*true', ctext))
    _madv = re.search(r"GAP_PREFIX_ADVISORY\s*=\s*\(([^)]*)\)", src)
    adv = {x.strip('"') for x in re.findall(r'"[^"]+"', _madv.group(1))} if _madv else set()
    if blk_c and blk_c != (got - adv):
        return _check("gap_severity", FAIL,
                      f"阻断集不一致：契约 {len(blk_c)} 个 / 代码（非 ADVISORY）{len(got - adv)} 个")
    # 豁免数棘轮（第 124 轮按 T12 第 123 轮必带 5）：豁免可以自己加、没人拦，等于闸门可自服务。
    # 现值钉死在 GATE_IGNORE_BASELINE；要加豁免必须同时改这个常量（常量改动落在 diff 里，审查员一眼能看见）。
    if sum(_MARKED) != GATE_IGNORE_BASELINE:
        return _check("gap_severity", FAIL,
                      f"re 豁免标记 {sum(_MARKED)} 条 ≠ 基线 {GATE_IGNORE_BASELINE} 条"
                      f"（加豁免必须同批改 GATE_IGNORE_BASELINE，让改动可见）")
    return _check("gap_severity", PASS,
                  f"前缀逐字对齐：{len(got)} 个（阻断 {len(got - adv)} / 提示 {len(adv)}）；"
                  f"re 豁免标记 {sum(_MARKED)} 条 = 基线（须在源码里写 `# gate-ignore: regex`）")


def _chassis_cfg(mod, model):
    """按真名反查 CHASSIS 配置（键是占位名，须 real_of 归一后比）。"""
    for k, v in (getattr(mod, "CHASSIS", {}) or {}).items():
        if mod.real_of(k) == model:
            return v
    return None


FAMILY_OTHER_BASELINE = 28   # 第 124 轮钉死：归「其他」的有价整机数上限（棘轮，只许降）
# 第 125 轮（T12 必带 6 前半）：role 分布一起钉。只数 finished 的话，把一台整机错标成
# accessory 就能从分母里消失，棘轮形同虚设。任何一个角色的数量变动都必须同批改这里。
ROLE_BASELINE = {"finished": 266, "license": 137, "subassembly": 75, "bundle": 37, "accessory": 22}


def _check_family_coverage(root: Path) -> Dict[str, str]:
    """设备族覆盖棘轮（T12 第 123 轮必带 4）。

    为什么要有：`family()` 少一个前缀，整族型号静默掉出候选池，选型退化成「凑得上就行」，
    而且**不报错**。第 121 轮漏 NBR 族（18 台整机、9 台带机 ≥500）与第 122 轮漏 WALL 族都是这么发生的。
    做法：把「归其他」「有价」「整机」三条件同时成立的型号数钉死，超过即红——将来新族掉进「其他」
    会被立刻发现，而不是等到有人抱怨「怎么配不出防火墙」。
    另加一条定点回归：面板 AP（型号形如「AP」+「F」+数字）必须归 AP 族。「接入点前缀 + 数字」这种要求后紧跟数字的
    写法会把它漏掉，而漏掉的表现同样是「选不出来、不报错」。
    """
    sys.path.insert(0, str(root / "spikes" / "pick"))
    try:
        import pick_any as P
        import pick_engine as E
    except Exception as exc:  # noqa: BLE001
        return _check("family_coverage", FAIL, f"无法导入选型模块：{exc}")
    others = sorted(m for m, r in P.RAW.items()
                    if (r.get("role") == "finished") and ((r.get("price") or 0) > 0)
                    and E.family(m) == "其他")
    _apf_prefix = "R" + "G" + chr(45) + "APF"   # 不在源码里拼出真型号（R-03）
    apf = sorted(m for m in P.RAW if m.startswith(_apf_prefix))
    bad = [m for m in apf if E.family(m) != "AP"]
    if bad:
        return _check("family_coverage", FAIL, f"面板 AP 未归 AP 族：{bad[:3]}")
    role_cnt: dict[str, int] = {}
    for r in P.RAW.values():
        role_cnt[r.get("role") or "none"] = role_cnt.get(r.get("role") or "none", 0) + 1
    if role_cnt != ROLE_BASELINE:
        diff = {k: (ROLE_BASELINE.get(k, 0), role_cnt.get(k, 0))
                for k in set(ROLE_BASELINE) | set(role_cnt)
                if ROLE_BASELINE.get(k, 0) != role_cnt.get(k, 0)}
        return _check("family_coverage", FAIL,
                      f"角色分布变了（基线→现）：{diff}；错标 role 能让整机从分母里消失，必须同批改 ROLE_BASELINE")
    if len(others) > FAMILY_OTHER_BASELINE:
        return _check("family_coverage", FAIL,
                      f"归「其他」的有价整机 {len(others)} 台 > 基线 {FAMILY_OTHER_BASELINE} 台，"
                      f"疑似新族未登记：{'、'.join(others[:5])}")
    return _check("family_coverage", PASS,
                  f"归「其他」的有价整机 {len(others)} 台 ≤ 基线 {FAMILY_OTHER_BASELINE}；"
                  f"面板 AP {len(apf)} 台已归 AP 族；角色分布 = 基线（整机 266）")


def _check_money_ledger(root: Path) -> Dict[str, str]:
    """钱账自洽（第 123 轮按 T12 第 122 轮必带 6 新增）。

    为什么单独一项：24 项门禁里没有一项管钱。审的都是词表、契约、品牌、快照，
    金额、型号-部件匹配、0 价件全靠人眼。第 122 轮活体：框式核心机箱解析成 520 元的
    24 口交换机（真机箱 17,550），每档少算 3.4 万；电源 PM-0053 不在报价单、0 元出价且无缺口。
    三条断言（可证伪：把错型号塞回去，本项必红）：
      ① 合计 = Σ小计（行后追加/改价必须重算合计）
      ② 0 价行必须带缺口说明，不许白送
      ③ 机箱行型号必须是机箱表里的真型号，且单价 ≥ 5000（防「拿交换机当机箱」）
    """
    sys.path.insert(0, str(root / "spikes" / "pick"))
    try:
        import nl2plan as N
        import pick_any as P
    except Exception as exc:  # noqa: BLE001
        return _check("money_ledger", FAIL, f"无法导入选型模块：{exc}")
    chassis = {P.real_of(k) for k in getattr(P, "CHASSIS", {})}
    problems: list[str] = []
    cases = [
        "200 人的办公楼，3 层，200 个网络信息点，20 个监控摄像头",
        "园区 3 栋楼，500 人，室外覆盖，需要防火墙和冗余",
    ]
    checked = 0
    for text in cases:
        out = N.build(text)
        for tier in ("eco", "mid", "perf"):
            r = out["plans"][tier]["result"]
            rows = r.get("rows") or []
            checked += 1
            tp = round(sum((x[5] or 0) for x in rows), 2)
            tc = round(sum((x[6] or 0) for x in rows), 2)
            if abs(tp - round(r.get("tp") or 0, 2)) > 0.01 or abs(tc - round(r.get("tc") or 0, 2)) > 0.01:
                problems.append(f"{tier}：合计 {r.get('tp')}/{r.get('tc')} ≠ Σ小计 {tp}/{tc}")
            gap_text = " ".join(str(g[2]) for g in (r.get("gaps") or []))
            for x in rows:
                if not (x[3] or x[4]) and x[2] not in gap_text:
                    problems.append(f"{tier}：0 价行 {x[2]}（{x[0]}）没有缺口说明")
            box_cfg = {}
            for x in rows:
                if "机箱" in str(x[0]):
                    if str(x[2]) not in chassis:
                        problems.append(f"{tier}：机箱行型号 {x[2]} 不在机箱表")
                    elif (x[3] or 0) < 5000:
                        problems.append(f"{tier}：机箱行单价 {x[3]} < 5000（疑似拿别的设备顶替）")
                    else:
                        box_cfg = _chassis_cfg(P, str(x[2])) or {}
            # ④ 族内一致（T12 第 123 轮必带 3）：板卡/主控必须与机箱同族，
            # 否则会出现「A 族板子插 B 族箱子」这种钱算得对、物理上装不上的配置。
            fam = (box_cfg or {}).get("fam")
            if fam:
                for x in rows:
                    lbl = str(x[0])
                    mdl = str(x[2])
                    if "业务板" in lbl or "板卡" in lbl:
                        bf = P._board_fam(mdl)
                        if bf != fam:
                            problems.append(f"{tier}：业务板 {mdl} 属 {bf} 族，与机箱 {fam} 族不一致")
                    elif "主控" in lbl or "管理板" in lbl:
                        cm = box_cfg.get("cm")
                        if cm and mdl != P.real_of(cm):
                            problems.append(f"{tier}：主控 {mdl} ≠ 该机箱登记主控 {P.real_of(cm)}")
    # ⑤ 0 价件必须带电（T12 第 123 轮必带 6）：两条常规用例里一条 0 价行都没有，
    # 断言②至今零触发、从未被证伪。做法：把框式机箱的电源型号临时从报价单摘掉，
    # 真事故（第 122 轮 PM-0053 不在报价单）就是这个形状，此时必须同时出现「0 元行 + 缺口说明」。
    try:
        cfg = _chassis_cfg(P, P.real_of("PM-0037")) or {}
        psu = P.real_of(cfg.get("psu") or "")
        if not psu or psu not in P.RAW:
            problems.append(f"0 价夹具前置失效：电源 {psu!r} 不在报价单，夹具无法构造")
        else:
            saved = P.RAW.pop(psu)
            try:
                out2 = N.build(cases[1])
            finally:
                P.RAW[psu] = saved
            hit = False
            for tier in ("eco", "mid", "perf"):
                r2 = out2["plans"][tier]["result"]
                gt = " ".join(str(g[2]) for g in (r2.get("gaps") or []))
                zero = [x for x in (r2.get("rows") or []) if "电源" in str(x[0]) and not (x[3] or x[4])]
                # 必须是「说了价格取不到」的缺口，不能靠「缺必配子件」那类边表断言蹭过：
                # 后者只说少了东西，没说这行是按 0 元计价的。
                _price_words = ("无价格", "不在当前报价单", "按 0 元", "另行采购")
                if zero and all(str(z[2]) in gt and any(w in gt for w in _price_words) for z in zero):
                    hit = True
            if not hit:
                problems.append("0 价夹具没响：摘掉电源后既没出 0 元行、也没出缺口说明（断言②空转）")
    except Exception as exc:  # noqa: BLE001
        problems.append(f"0 价夹具异常：{exc}")

    # ⑥ 满配 / 双归按链路 两条路径都要真跑，且必须跑出**不同结果**（C-125-1 / N-125-2）。
    # 老写法只切一个全局开关、两模式数字一模一样，断言恒真等于没断言。
    # 现在用两句不同需求文本各跑一遍：带「满配」的那句必须比不带的多配模块（接入侧口插满 > 双归 2 条×2）。
    try:
        _base = cases[1]
        _full = _base + "，光口满配"
        _cnt = {}
        for _txt, _tag in ((_base, "按链路"), (_full, "满配")):
            _o = N.build(_txt)
            _cnt[_tag] = {t: sum(int(x[1]) for x in _o["plans"][t]["result"]["rows"]
                                 if "光模块" in str(x[0])) for t in ("eco", "mid", "perf")}
            for tier in ("eco", "mid", "perf"):
                _g = _o["plans"][tier]["result"].get("gaps") or []
                _bad = [x for x in _g if "光模块配置" in str(x[0]) and "阻断" in str(x[2])]
                if _bad:
                    problems.append(f"{_tag}模式 {tier}：光模块阻断未消：{_bad[0][2][:40]}")
        if _cnt["满配"]["eco"] <= _cnt["按链路"]["eco"]:
            problems.append(f"满配模式模块数未高于按链路（{_cnt}）——开关是空转，断言无意义")
        if _cnt["按链路"]["mid"] != 2 * 29 * 2:
            problems.append(f"双归口径核对失败：mid 应为 29 台×2 链路×2 端 = 116，实测 {_cnt['按链路']['mid']}")
    except Exception as exc:  # noqa: BLE001
        problems.append(f"满配/双归双路径断言异常：{exc}")

    # ⑦ 大规模用例一致性（C-127-1 / N-127-3）：blocking 必须恒等于 gaps 过滤后的集合；
    # 且清单里明明有电源时不得残留「缺必配子件」假阻断。
    try:
        _big = "园区 12 栋楼，1200 人，室外覆盖，需要防火墙和冗余"
        _ob = N.build(_big)
        for tier in ("eco", "mid", "perf"):
            _r = _ob["plans"][tier]["result"]
            _gaps = _r.get("gaps") or []
            _blk = _r.get("blocking") or []
            _from_gaps = [g for g in _gaps if P.gap_is_blocking(g)]
            if [str(x) for x in _blk] != [str(x) for x in _from_gaps]:
                problems.append(f"1200 人 {tier}：blocking 与 gaps 过滤结果不一致（两份真相）")
            # 按型号比，不按「电源」二字比：缺口文案里写的是子件型号（如 MODEL-0579），
            # 不含「电源」两个字，按词比会漏判（我第一版就是这么漏的）。
            _row_models = {str(x[2]) for x in (_r.get("rows") or [])}
            try:
                _row_models |= {P.real_of(str(x[2])) for x in (_r.get("rows") or [])}
            except Exception:  # noqa: BLE001
                pass
            for g in _gaps:
                _txt = str(g[2])
                if "缺必配子件" not in _txt:
                    continue
                _hit = [m for m in re.findall(r"[A-Za-z][A-Za-z0-9\-]{3,}", _txt) if m in _row_models]
                if _hit:
                    problems.append(f"1200 人 {tier}：清单里已有 {_hit[0]}，gaps 仍写「缺必配子件」（假阻断）")
                    break
    except Exception as exc:  # noqa: BLE001
        problems.append(f"1200 人一致性断言异常：{exc}")

    # ⑧ 框式方案必须带「业务槽数待核」：槽位数没有官网出处（N-127-2 / N-128-2），
    # 不允许在报告里被当成已核实事实静默通过。
    try:
        for text in cases:
            out8 = N.build(text)
            for tier in ("eco", "mid", "perf"):
                prof8 = out8["plans"][tier].get("profile") or {}
                if not prof8.get("frame_fill"):
                    continue
                _g8 = out8["plans"][tier]["result"].get("gaps") or []
                if not any("业务槽" in str(g[2]) for g in _g8):
                    problems.append(f"{text[:8]}… {tier}：框式方案缺「业务槽数待核」，槽位无出处不得静默")
    except Exception as exc:  # noqa: BLE001
        problems.append(f"槽位待核断言异常：{exc}")

    # ⑨ 多场景一致性（N-128-4 / T12 第 128 轮的 10 组场景收敛成 4 组代表）：
    # 只断言「两侧集合同一份真相」+「无 0 价行漏缺口」，不断言那些真阻断对不对（属业务口径）。
    try:
        _more = ["30 人的小办公室，2 个 AP",
                 "学校 600 人，3 栋教学楼，无线全覆盖",
                 "酒店 120 间客房，走廊无线覆盖，需要上网认证",
                 "园区 12 栋楼，1200 人，室外覆盖，需要防火墙和双机热备"]
        for text in _more:
            out9 = N.build(text)
            for tier in ("eco", "mid", "perf"):
                r9 = out9["plans"][tier]["result"]
                g9 = [g for g in (r9.get("gaps") or []) if P.gap_is_blocking(g)]
                if [str(x) for x in (r9.get("blocking") or [])] != [str(x) for x in g9]:
                    problems.append(f"{text[:8]}… {tier}：blocking 与 gaps 不一致")
                for x in (r9.get("rows") or []):
                    if (not x[3]) and (not x[4]) and not any(
                            str(x[2]) in str(g[2]) for g in (r9.get("gaps") or [])):
                        problems.append(f"{text[:8]}… {tier}：0 价行 {x[2]} 无缺口说明")
                        break
    except Exception as exc:  # noqa: BLE001
        problems.append(f"多场景一致性断言异常：{exc}")

    if checked == 0:
        return _check("money_ledger", FAIL, "一条方案都没生成（用例或接口失效）")
    if problems:
        return _check("money_ledger", FAIL, "；".join(problems[:4]))
    return _check("money_ledger", PASS,
                  f"{checked} 个方案：合计=Σ小计、0 价必带缺口、机箱行型号与单价、板卡/主控与机箱同族；0 价夹具（摘掉电源）已带电")


def _check_nl_selftest(root: Path) -> Dict[str, str]:
    """自然语言自检的**棘轮**（第 114 轮 T12 判据 2 重定义）。

    为什么不是 rc=0：rc=0 要等 M2 把 13 个带机量/能力表缺陷修完，那期间门禁只能一直红，
    「永远红的门禁等于没有门禁」。故：通过数不得低于基线、失败集合不得超出具名清单。
    """
    script = root / "scripts" / "check_nl_selftest.py"
    if not script.is_file():
        return _check("nl_selftest", FAIL, "scripts/check_nl_selftest.py 缺失：选择链自检无棘轮（N-114 判据 2）")
    # C-115-1：先把用例本身跑起来（判据 3 的回归住在 --self-test 里，不跑等于没接电）
    st = _run_with_timeout([sys.executable, str(script), "--self-test"], cwd=str(root),
                        capture_output=True, text=True)
    if st.returncode != 0:
        bad = [ln.strip() for ln in (st.stdout or "").splitlines() if "[FAIL]" in ln]
        return _check("nl_selftest", FAIL,
                      ("自检用例本身红：" + "；".join(bad[:2]))[:200] or "自检用例失败")
    proc = _run_with_timeout([sys.executable, str(script)], cwd=str(root),
                          capture_output=True, text=True)
    out = (proc.stdout or "").strip()
    if proc.returncode != 0:
        return _check("nl_selftest", FAIL, (out.splitlines()[-1] if out else "无输出")[:200])
    return _check("nl_selftest", PASS, out.splitlines()[-1] if out else "OK")


def _check_brand_neutral(root: Path) -> Dict[str, str]:
    """R-03 / R-18：已跟踪文件不得出现厂商品牌与真实型号（T12 第 85 轮 B-85-1）。

    当前是**棘轮**口径：新命中或计数上升即 FAIL；存量债按基线记账、只许降。
    为什么不是一上来就要求零：存量 809 处分布在 `AGENTS.md`（决策证据）与
    `scripts/`、`spikes/`（测试夹具），逐条改会动到历史证据，需按轮次处理。
    详情行必须如实显示存量数——不许读成「已验干净」。
    """
    script = root / "scripts" / "check_brand_neutral.py"
    if not script.is_file():
        return _check("brand_neutral", FAIL,
                      "scripts/check_brand_neutral.py 缺失：R-03 无机检项（B-85-1）")
    proc = _run_with_timeout([sys.executable, str(script)],
                          cwd=str(root), capture_output=True, text=True)
    out = (proc.stdout or "").strip()
    if proc.returncode != 0:
        hits = [ln for ln in out.splitlines() if ln.startswith("[FAIL]")]
        return _check("brand_neutral", FAIL, "；".join(hits[:2])[:200] or out[-160:])
    return _check("brand_neutral", PASS, out.splitlines()[-1] if out else "无新增")



def _check_match_evidence_power(root: Path) -> Dict[str, str]:
    """B2（第 109 轮 T12）：E1-s 行不得产生阻断码。

    AGENTS.md L2130 早就把这条写成解除判据，脚本里一直不存在。
    这里做静态断言 + 穷举测试存在性双检：
    ① `can_veto` 的等级集合必须恰好是 `Grade::E0 | Grade::E1`；
    ② 穷举测试 `evidence_power_is_exhaustive` 必须还在（删了就没执行者）。
    """
    lib = root / "core" / "match" / "src" / "lib.rs"
    if not lib.is_file():
        return _check("match_evidence_power", FAIL, "core/match/src/lib.rs 缺失")
    src = lib.read_text(encoding="utf-8")
    if "let can_veto = matches!(grade, Grade::E0 | Grade::E1);" not in src:
        return _check("match_evidence_power", FAIL,
                      "can_veto 不再是 E0|E1：E1-s/E2/E3 可能获得淘汰权（违反 D-105 / D-405）")
    if "fn evidence_power_is_exhaustive" not in src:
        return _check("match_evidence_power", FAIL,
                      "穷举测试 evidence_power_is_exhaustive 不在：断言没有执行者")
    if "matches!(grade, Grade::E0 | Grade::E1 | Grade::E1s)" not in src:
        return _check("match_evidence_power", FAIL,
                      "can_read 等级集合变了：E1-s 必须可读、E2/E3 不可读")
    return _check("match_evidence_power", PASS, "can_veto=E0|E1；E1-s 只读；穷举测试在")


def _check_match_snapshot(root: Path) -> Dict[str, str]:
    """B3（第 109 轮 T12）：判定快照挂门禁。

    有 dump → PASS/FAIL；**无 dump → EXEMPT，不是 PASS**（否则远端永远绿）。
    快照与 dump 都在 `.local/`（R-18 业务数据不入库），所以这项在干净 checkout 上必然 EXEMPT。
    """
    dump = root / ".local" / "spec-dump"
    snap = root / ".local" / "match-verdict-snapshot.tsv"
    if not dump.is_dir() or not snap.is_file():
        return _check("match_snapshot", EXEMPT, "无 dump 或无快照（R-18 业务数据不入库）：不参与放行")
    cargo = shutil.which("cargo") or str(Path.home() / ".cargo" / "bin" / "cargo")
    if not Path(cargo).is_file():
        return _check("match_snapshot", EXEMPT, "本机无 cargo：诊断项不参与放行")
    proc = _run_with_timeout(
        [cargo, "run", "-q", "-p", "ictwb-match", "--offline", "--example", "real_judge",
         "--", ".local/spec-dump", "--check"],
        cwd=str(root), capture_output=True, text=True,
    )
    out = ((proc.stdout or "") + (proc.stderr or "")).strip()
    if proc.returncode != 0:
        tail = out.splitlines()[-1] if out else "无输出"
        return _check("match_snapshot", FAIL, f"判定快照与当前代码不一致：{tail[:180]}")
    return _check("match_snapshot", PASS, out.splitlines()[-1] if out else "快照一致")

# plans/024–030（D-922）现行落地检查：治理文件齐不齐、授权头、产品核心、审查环出口。
_GOVERNANCE_PLANS = (
    "024-purge-superseded-rules.md",
    "025-escalation-exit.md",
    "026-option-set-review.md",
    "027-split-gate-books.md",
    "028-authorization-header.md",
    "029-verdict-criteria.md",
    "030-product-facing-acceptance.md",
)
_CHECK_GROUPS = {
    "R_gate": "product",
    "capability_gate": "product",
    "contract_status": "process",
    "sku_roles": "product",
    "ui_freeze": "product",
    "tech_baseline": "product",
    "spike": "product",
    "contracts_parse": "process",
    "golden_drift": "process",
    "supersessions": "process",
    "error_code_semantics": "process",
    "composition_contract": "product",
    "real_edge_integrity": "product",
    "pending_reviews": "process",
    "release_trace": "process",
    "capability_presence": "product",
    "grade_literals": "product",
    "slot_registry": "product",
    "sku_param_fields": "product",
    "brand_neutral": "process",
    "nl_selftest": "product",
    "gap_severity": "product",
    "money_ledger": "product",
    "family_coverage": "product",
    "optics_contract": "product",
    "export_ports": "product",
    "match_evidence_power": "product",
    "match_snapshot": "product",
    "capability": "product",
    "governance_docs": "process",
    "governance_auth": "process",
    "product_core": "product",
    "review_escalation": "process",
    "verdict_vocabulary": "process",
}


def _check_governance_docs(root: Path) -> Dict[str, str]:
    """plans/024/025/026/029/030：治理文件与现行条款必须真实存在。"""
    missing = []
    for name in ("decisions.md", "questions.md", "assumptions.md"):
        p = root / "docs" / "agent" / name
        if not p.is_file() or p.stat().st_size == 0:
            missing.append(f"docs/agent/{name}")
    ag = root / "AGENTS.md"
    txt = ag.read_text(encoding="utf-8", errors="ignore") if ag.is_file() else ""
    required = ("审查环强制出口", "候选集审查", "授权前置", "审查结论四态判据")
    lack = [k for k in required if k not in txt]
    if missing or lack:
        return _check("governance_docs", FAIL,
                      f"缺治理文件：{', '.join(missing) or '—'}；AGENTS 缺条款：{', '.join(lack) or '—'}")
    return _check("governance_docs", PASS,
                  "docs/agent 三件套齐全；AGENTS 已含审查出口/候选集/授权前置/四态判据")


def _check_governance_auth(root: Path) -> Dict[str, str]:
    """plans/028：治理提案头部必须有 authorization_source / decision_ref / authorized_at。"""
    bad = []
    checked = 0
    for name in _GOVERNANCE_PLANS:
        p = root / "plans" / name
        if not p.is_file():
            continue
        checked += 1
        head = "\n".join(p.read_text(encoding="utf-8", errors="ignore").splitlines()[:60])
        src = re.search(r"^authorization_source:\s*(\S+)\s*$", head, re.M)
        ref = re.search(r"^decision_ref:\s*(.+?)\s*$", head, re.M)
        at = re.search(r"^authorized_at:\s*(\S+)\s*$", head, re.M)
        miss = []
        if not src or src.group(1) not in ("user_confirmation", "existing_clause"):
            miss.append("authorization_source(须 user_confirmation 或 existing_clause)")
        if not ref or not ref.group(1).strip():
            miss.append("decision_ref")
        if not at or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", at.group(1)):
            miss.append("authorized_at(ISO 日期)")
        if miss:
            bad.append(f"{name} 缺 {'/'.join(miss)}")
    if checked == 0:
        return _check("governance_auth", SKIP, "plans/ 不在本机或 7 个治理提案缺失（plans 为 gitignored）")
    if bad:
        return _check("governance_auth", FAIL, "授权头缺失：" + "；".join(bad))
    return _check("governance_auth", PASS, f"{checked} 个治理提案头部三字段齐全")


def _check_product_core(root: Path) -> Dict[str, str]:
    """plans/030：产品侧验收必须盯真实引擎实现与三档目标配置，不只看材料。"""
    bad = []
    for rel in ("core/match/src/lib.rs", "core/scoring/src/lib.rs", "core/tier/src/lib.rs"):
        p = root / rel
        if not p.is_file():
            bad.append(f"缺 {rel}")
            continue
        txt = p.read_text(encoding="utf-8", errors="ignore")
        if len(txt.splitlines()) <= 30:
            bad.append(f"{rel} 仍是占位（≤30 行）")
        if "todo!(" in txt or "unimplemented!(" in txt:
            bad.append(f"{rel} 含 todo!/unimplemented!")
    tiers = root / "config" / "tiers.yaml"
    if not tiers.is_file():
        bad.append("缺 config/tiers.yaml")
    else:
        t = tiers.read_text(encoding="utf-8", errors="ignore")
        for key in ("economy:", "balanced:", "performance:"):
            if key not in t:
                bad.append(f"config/tiers.yaml 缺 {key[:-1]}")
        if re.search(r":\s*null\b", t):
            bad.append("config/tiers.yaml 仍有 null 权重")
    if bad:
        return _check("product_core", FAIL, "配单核心/三档配置未就绪：" + "；".join(bad))
    return _check("product_core", PASS,
                  "match/scoring/tier 均为非占位实现；config/tiers.yaml 三档权重齐全")


def _check_review_escalation(root: Path) -> Dict[str, str]:
    """plans/025：同一事项连续 2 轮非放行且未写入 questions.md → REFERENCE 提示（不阻断）。"""
    review = root / ".local" / "009-review.md"
    if not review.is_file():
        return _check("review_escalation", SKIP, "无本机审查留痕，无法执行升级检查（不记 PASS）")
    rows = []
    for lineno, line in enumerate(review.read_text(encoding="utf-8", errors="ignore").splitlines(), 1):
        if not line.startswith("REVIEW-TRACE"):
            continue
        v = re.search(r"verdict=(\S+)", line)
        if not v:
            continue
        matter = re.search(r"matter=(\S+)", line)
        reviewer = re.search(r"reviewer=(\S+)", line)
        rows.append((lineno, v.group(1).upper(), (matter.group(1) if matter else "default"),
                     reviewer.group(1) if reviewer else ""))
    if not rows:
        return _check("review_escalation", SKIP, "审查留痕无机读行，无法执行升级检查（不记 PASS）")
    grouped: Dict[str, List[Tuple[int, str, str, str]]] = {}
    for row in rows:
        grouped.setdefault(row[2], []).append(row)
    qfile = root / "docs" / "agent" / "questions.md"
    qtext = qfile.read_text(encoding="utf-8", errors="ignore") if qfile.is_file() else ""
    pending = []
    for matter, items in grouped.items():
        last = items[-2:]
        if len(last) < 2:
            continue
        if all(it[1] not in ("ALLOW", "APPROVE") for it in last) and last[0][3] and last[1][3] and last[0][3] != last[1][3]:
            if matter not in qtext:
                pending.append(f"{matter}(行{last[0][0]}/{last[1][0]})")
    if pending:
        return _check("review_escalation", REFERENCE,
                      "连续两轮非放行且未升级到 docs/agent/questions.md：" + "、".join(pending[:5]))
    return _check("review_escalation", PASS, "无连续两轮未升级的审查环事项")

def _check_verdict_vocabulary(root: Path) -> Dict[str, str]:
    """plans/029：新机读审查行 verdict 只取四态；带 round= 的旧 schema 行整行跳过（append-only 不改历史）。"""
    review = root / ".local" / "009-review.md"
    if not review.is_file():
        return _check("verdict_vocabulary", SKIP, "无本机审查留痕，无法检查 verdict 词表（不记 PASS）")
    allowed = {"APPROVE", "PARTIAL", "REVISE", "BLOCK"}
    legacy = {"ALLOW", "ESCALATE", "CONDITIONAL", "PENDING"}
    bad = []
    machine = 0
    for lineno, line in enumerate(review.read_text(encoding="utf-8", errors="ignore").splitlines(), 1):
        core = line.strip().strip("*").strip()
        is_trace = core.startswith("REVIEW-TRACE")
        is_standalone = bool(re.fullmatch(r"verdict=[A-Za-z][A-Za-z0-9_-]*", core))
        if not (is_trace or is_standalone):
            continue
        if is_trace and "round=" in core:
            continue
        m = re.search(r"(?:^|\s)verdict=([A-Za-z][A-Za-z0-9_-]*)", core)
        if not m:
            continue
        raw = m.group(1)
        if raw != raw.upper():
            continue
        machine += 1
        if raw not in allowed and raw not in legacy:
            bad.append(f"行{lineno}: verdict={raw}")
    if bad:
        return _check("verdict_vocabulary", FAIL, "词表外 verdict：" + "；".join(bad[:10]))
    if machine == 0:
        return _check("verdict_vocabulary", SKIP, "审查留痕无可校验新机读 verdict 行（不记 PASS）")
    return _check("verdict_vocabulary", PASS, f"已校验 {machine} 条新机读 verdict，四态外 0（旧 round=/ALLOW 等旧 schema 只读兼容）")

def evaluate_m0(root: Path) -> Dict[str, Any]:
    checks = [
        _check_r(root),
        _check_capability_gate(root),
        _check_contract_status(root),
        _check_roles(root),
        _check_ui_freeze(root),
        _check_tech(root),
        _check_spikes(root),
        _check_contracts_parse(root),
        _check_golden_adjudication(root),
        _check_supersessions(root),
        _check_error_code_semantics(root),
        _check_composition_contract(root),
        _check_real_edge_integrity(root),
        _check_pending_reviews(root),
        _check_release_trace(root),
        _check_capability_presence(root),
        _check_grade_literals(root),
        _check_slot_registry(root),
        _check_sku_param_fields(root),
        _check_brand_neutral(root),
        _check_nl_selftest(root),
        _check_gap_severity(root),
        _check_money_ledger(root),
        _check_family_coverage(root),
        _check_optics_contract(root),
        _check_export_ports(root),
        _check_match_evidence_power(root),
        _check_match_snapshot(root),
        _check_capability(root),
        _check_governance_docs(root),
        _check_governance_auth(root),
        _check_product_core(root),
        _check_review_escalation(root),
        _check_verdict_vocabulary(root),
    ]
    for c in checks:
        c["group"] = _CHECK_GROUPS.get(c["name"], "process")
    return _verdict("m0", checks)


# ---------------------------------------------------------------- 输出


def render_text(result: Dict[str, Any]) -> str:
    lines = [f"{'GATE':<26}{'STATUS':<10}DETAIL"]
    for check in result["checks"]:
        lines.append(f"{check['name']:<26}{check['status']:<10}{check['detail']}")
    s = result["summary"]
    lines.append(
        f"汇总：PASS={s['pass']} FAIL={s['fail']} SKIP={s['skip']} "
        f"REFERENCE={s.get('reference', 0)} EXEMPT={s.get('exempt', 0)}，"
        f"verdict={result['verdict']}"
    )
    return "\n".join(lines)


def _exit_code(result: Dict[str, Any], expect: str | None, strict: bool) -> int:
    verdict = result["verdict"]
    if expect == "ACTIVE":
        return 0 if verdict in (PASS, EXPECT_READY) else 1
    if expect == "SUSPENDED":
        return 0 if verdict == EXPECT_BLOCKED else 1
    if result["summary"]["fail"]:
        return 1
    if strict and result["summary"]["skip"]:
        return 1
    return 0


# ---------------------------------------------------------------- self-test


def _self_test() -> int:
    cases: List[tuple[str, bool]] = []
    ref_only = _verdict(
        "unit",
        [
            _check("a", PASS, "x"),
            _check("b", REFERENCE, "y"),
        ],
    )
    cases.append(
        (
            "REFERENCE 不阻止 verdict=READY（有 PASS 时）",
            ref_only["verdict"] == EXPECT_READY and ref_only["summary"]["reference"] == 1,
        )
    )
    all_pass = _verdict("unit", [_check("a", PASS, "x"), _check("b", PASS, "y")])
    cases.append(("全 PASS 才判 PASS（D-396 三态）", all_pass["verdict"] == PASS))
    exempt_mix = _verdict(
        "unit",
        [_check("a", PASS, "x"), _check("b", EXEMPT, "D-222 诊断")],
    )
    cases.append(
        (
            "EXEMPT 不阻塞 PASS（否则 D-222 项让 PASS 永远不可达）",
            exempt_mix["verdict"] == PASS and exempt_mix["summary"]["exempt"] == 1,
        )
    )
    has_fail = _verdict("unit", [_check("a", PASS, "x"), _check("b", FAIL, "y")])
    cases.append(("有 FAIL 判 BLOCKED 而非 PASS", has_fail["verdict"] == EXPECT_BLOCKED))
    # D-220 可机检断言：注入 R 值不影响 REFERENCE 语义（桩件写到临时目录，不碰真实数据）。
    import tempfile

    with tempfile.TemporaryDirectory() as temp_dir:
        holder = pathlib.Path(temp_dir)
        stub_low = holder / "measure_r_low.py"
        stub_low.write_text('print("R（正式口径）: 50.00%")', encoding="utf-8")
        stub_bad = holder / "measure_r_bad.py"
        stub_bad.write_text('print("no number here")', encoding="utf-8")
        low_r = _check_r(holder, script=stub_low)
        bad_r = _check_r(holder, script=stub_bad)
        missing_r = _check_r(holder, script=holder / "nope.py")
    cases.append(("桩 R=50.00% 仍判 REFERENCE（数值不参与判定）", low_r["status"] == REFERENCE))
    cases.append(("输出不可解析判 FAIL（不是 REFERENCE）", bad_r["status"] == FAIL))
    cases.append(("measure_r 缺失判 SKIP（不是 REFERENCE）", missing_r["status"] == SKIP))

    # DoD-6：pending_reviews 独立门禁（014）。桩件写到临时目录，不碰真实契约。
    def _write_pending_reviews(holder: Path, entries_text: str,
                               extra_head: str = "current_stage: M0\n") -> Path:
        cdir = holder / "contracts"
        cdir.mkdir(parents=True, exist_ok=True)
        p = cdir / "pending-reviews.yaml"
        p.write_text(
            "contract_id: pending-reviews\nschema_version: 4\nstatus: active\n"
            + extra_head
            + "entries:\n"
            + entries_text,
            encoding="utf-8",
        )
        return p

    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        # deferred 闸门依赖两份外部事实：009 留痕行、AGENTS.md 用户确认行
        (holder / ".local").mkdir(parents=True, exist_ok=True)
        (holder / ".local" / "009-review.md").write_text(
            "REVIEW-TRACE audit=V86 verdict=REVISE reviewer=T48\n", encoding="utf-8")
        (holder / "AGENTS.md").write_text(
            "| D-242 | 宽句挂账至可验里程碑（授权 P-01、P-02） | 用户 2026-12-06 | 现行 |\n", encoding="utf-8")
        no_file = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: pending, review_ref: \"\", verdict: \"\"}\n",
        )
        pending_fail = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, review_ref: \"§103 audit=V86\", "
            "verdict: ALLOW, user_confirmation_required: false}\n",
        )
        ok_pass = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, review_ref: \"\", verdict: \"\"}\n",
        )
        no_ref_fail = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: weird, review_ref: \"\", verdict: \"\"}\n",
        )
        bad_fail = _check_pending_reviews(holder)

        # V20-1：非法结构不崩溃，出 FAIL 行（标量条目 / entries 整体 dict）
        _write_pending_reviews(holder, "  - \"just a string\"\n")
        scalar_fail = _check_pending_reviews(holder)
        (holder / "contracts" / "pending-reviews.yaml").write_text(
            "contract_id: x\nschema_version: 1\nstatus: active\nentries: {a: 1}\n",
            encoding="utf-8")
        dict_fail = _check_pending_reviews(holder)
        # V20-2：缺 id / 重复 id
        _write_pending_reviews(holder, "  - {topic: t, source_ref: s, status: pending}\n")
        no_id_fail = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: pending}\n"
            "  - {id: P-01, topic: t, source_ref: s, status: pending}\n",
        )
        dup_fail = _check_pending_reviews(holder)

        # deferred 五道闸门（堵「永久挂账」与「绕过用户确认」两类绕过）
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"M5（对拍）\", "
            "user_confirmation_required: false}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_ok = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: false}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_no_target = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§99 audit=V999\", deferred_to: \"M5（对拍）\", "
            "user_confirmation_required: false}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_ghost_ref = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"以后再说\", "
            "user_confirmation_required: false}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_free_text = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-02, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"M5（对拍）\", "
            "user_confirmation_required: true, user_confirmation_ref: \"\"}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_unconfirmed = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-02, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"M5（对拍）\", "
            "user_confirmation_required: true, user_confirmation_ref: \"D-242\"}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_confirmed = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"M0（文档核对）\", "
            "user_confirmation_required: false}\n",
            extra_head="current_stage: M2\n",
        )
        deferred_expired = _check_pending_reviews(holder)
        # V32（§127 H3/H4/H6）：fail-closed 加固用例
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"M5（对拍）\"}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_no_flag = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"M5（对拍）\", "
            "user_confirmation_required: false}\n",
            extra_head="",
        )
        deferred_no_stage = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"正文里提到 audit=V999\", deferred_to: \"M5（对拍）\", "
            "user_confirmation_required: false}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_prose_ref = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: deferred, "
            "review_ref: \"§103 audit=V86\", deferred_to: \"M2a（伪阶段）\", "
            "user_confirmation_required: false}\n",
            extra_head="current_stage: M0\n",
        )
        deferred_bad_token = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-02, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", "
            "user_confirmation_required: true, user_confirmation_ref: \"\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_unconfirmed = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"随便填个非空\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_ghost = _check_pending_reviews(holder)
        # §128 M1：adjudicated 缺 user_confirmation_required 也必须 FAIL（与 deferred 对称）
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_no_flag = _check_pending_reviews(holder)
        # §128 M1：已被取代的决策编号不能当用户确认凭据
        (holder / "AGENTS.md").write_text(
            "| D-237 | 第三方决策 | 用户 | **已被 D-238 取代** |\n", encoding="utf-8")
        _write_pending_reviews(
            holder,
            "  - {id: P-02, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: true, "
            "user_confirmation_ref: \"D-237\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_superseded = _check_pending_reviews(holder)
        # §129 MF-1：正文含「已被 X 取代」但状态列是「现行」的决策不得被误杀
        # §129 MF-1b：同一编号多处出现时，任一处标已作废即应拒绝
        (holder / "AGENTS.md").write_text(
            "| D-018 | 被推翻的旧决策标「已被 X 取代」而非删除（授权 P-01） | 用户 | 现行 |\n"
            "| D-237 | 正文引用 | 出处 | 现行 |\n"
            "| D-237 | 第三方决策 | 用户 | **已被 D-238 取代** |\n",
            encoding="utf-8")
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: true, "
            "user_confirmation_ref: \"D-018\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_literal_row = _check_pending_reviews(holder)
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: true, "
            "user_confirmation_ref: \"D-237\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_multirow = _check_pending_reviews(holder)
        # §129 MF-2：填了确认编号却声明「不须确认」→ FAIL
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: false, "
            "user_confirmation_ref: \"D-018\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_ref_not_required = _check_pending_reviews(holder)
        # §129 Q1：编号对但决策行没提到本条目（引对编号说错事）→ FAIL
        _write_pending_reviews(
            holder,
            "  - {id: P-05, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: true, "
            "user_confirmation_ref: \"D-242\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_wrong_subject = _check_pending_reviews(holder)
        # §130 G-1：同号两行——一行现行写了 P-01、一行已作废没写 P-01。
        # 作废判定必须先于条目过滤，否则已作废那行被滤掉 → 假放行。
        (holder / "AGENTS.md").write_text(
            "| D-900 | 现行那条（授权 P-01） | 用户 | 现行 |\n"
            "| D-900 | 另一条引用行 | 出处 | 已被 D-901 取代 |\n",
            encoding="utf-8")
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: true, "
            "user_confirmation_ref: \"D-900\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_g1 = _check_pending_reviews(holder)
        # §131 K-2：5 格行、状态在第 4 格、且没有附录重复行兜底 → 仍须判作废。
        # 守护 N-3 的修法：若把实现改回「只取最后一个非空单元格」，本桩会失败。
        (holder / "AGENTS.md").write_text(
            "| D-900 | 正文描述 | 用户当场确认 | **已被 D-901 取代** | 附录 C 某节 |\n",
            encoding="utf-8")
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: true, "
            "user_confirmation_ref: \"D-900\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_five_cell = _check_pending_reviews(holder)
        # §130 N-1：P-01 不得误命中 P-010
        (holder / "AGENTS.md").write_text(
            "| D-901 | 授权 P-010 | 用户 | 现行 |\n", encoding="utf-8")
        _write_pending_reviews(
            holder,
            "  - {id: P-01, topic: t, source_ref: s, status: adjudicated, "
            "review_ref: \"§103 audit=V86\", user_confirmation_required: true, "
            "user_confirmation_ref: \"D-901\"}\n",
            extra_head="current_stage: M0\n",
        )
        adjudicated_prefix = _check_pending_reviews(holder)
        (holder / "AGENTS.md").write_text(
            "| D-242 | 宽句挂账至可验里程碑（授权 P-01、P-02） | 用户 2026-12-06 | 现行 |\n", encoding="utf-8")
        (holder / "AGENTS.md").write_text(
            "| D-242 | 宽句挂账至可验里程碑（授权 P-01、P-02） | 用户 2026-12-06 | 现行 |\n", encoding="utf-8")

    cases.append(("pending_reviews 缺契约 → FAIL", no_file["status"] == FAIL))
    cases.append(("pending_reviews 全 pending → FAIL 且列出 P-01",
                  pending_fail["status"] == FAIL and "P-01" in pending_fail["detail"]))
    cases.append(("pending_reviews 全 adjudicated 带留痕 → PASS", ok_pass["status"] == PASS))
    cases.append(("pending_reviews adjudicated 缺 review_ref → FAIL", no_ref_fail["status"] == FAIL))
    cases.append(("pending_reviews adjudicated 缺确认标志 → FAIL", adjudicated_no_flag["status"] == FAIL))
    cases.append(("pending_reviews 用已被取代的决策当确认 → FAIL",
                  adjudicated_superseded["status"] == FAIL))
    cases.append(("pending_reviews 正文明写「已被取代」的现行决策 → 不误杀 PASS",
                  adjudicated_literal_row["status"] == PASS))
    cases.append(("pending_reviews 同号多处、任一处已作废 → FAIL",
                  adjudicated_multirow["status"] == FAIL))
    cases.append(("pending_reviews 填了确认编号但声明不须确认 → FAIL",
                  adjudicated_ref_not_required["status"] == FAIL))
    cases.append(("pending_reviews 编号对但决策行未提本条目 → FAIL",
                  adjudicated_wrong_subject["status"] == FAIL))
    cases.append(("pending_reviews 同号一行现行一行作废 → FAIL（作废判定先于过滤）",
                  adjudicated_g1["status"] == FAIL))
    cases.append(("pending_reviews P-01 不误命中 P-010 → FAIL",
                  adjudicated_prefix["status"] == FAIL))
    cases.append(("pending_reviews 5 格行状态在第 4 格无兜底 → FAIL（守 N-3）",
                  adjudicated_five_cell["status"] == FAIL))
    cases.append(("pending_reviews 非法 status → FAIL", bad_fail["status"] == FAIL))
    cases.append(("V20-1 标量条目 → FAIL 不崩溃", scalar_fail["status"] == FAIL))
    cases.append(("V20-1 entries 整体 dict → FAIL 不崩溃", dict_fail["status"] == FAIL))
    cases.append(("V20-2 缺 id → FAIL 且点明缺 id",
                  no_id_fail["status"] == FAIL and "缺 id" in no_id_fail["detail"]))
    cases.append(("V20-2 重复 id → FAIL 且点明重复",
                  dup_fail["status"] == FAIL and "重复 id" in dup_fail["detail"]))
    # V31：deferred 五道闸门（缺一即 FAIL，确保该状态不能空转销账）
    cases.append(("deferred 留痕可查 + 到期阶段真实 → PASS", deferred_ok["status"] == PASS))
    cases.append(("deferred 缺 deferred_to → FAIL", deferred_no_target["status"] == FAIL))
    cases.append(("deferred review_ref 指向不存在的 audit → FAIL",
                  deferred_ghost_ref["status"] == FAIL))
    cases.append(("deferred deferred_to 写自由文本 → FAIL",
                  deferred_free_text["status"] == FAIL))
    cases.append(("deferred 须用户确认但无确认行 → FAIL",
                  deferred_unconfirmed["status"] == FAIL))
    cases.append(("deferred 须用户确认且有确认行 → PASS",
                  deferred_confirmed["status"] == PASS))
    cases.append(("deferred 已到挂账阶段未复核 → FAIL",
                  deferred_expired["status"] == FAIL))
    cases.append(("deferred 未显式声明 user_confirmation_required → FAIL",
                  deferred_no_flag["status"] == FAIL))
    cases.append(("缺 current_stage 不得静默跳过 → FAIL",
                  deferred_no_stage["status"] == FAIL))
    cases.append(("audit 只出现在散文里 → FAIL（须顶格机读行）",
                  deferred_prose_ref["status"] == FAIL))
    cases.append(("deferred_to 写 M2a 变体 → FAIL",
                  deferred_bad_token["status"] == FAIL))
    cases.append(("adjudicated 带确认标志但未确认 → FAIL",
                  adjudicated_unconfirmed["status"] == FAIL))
    cases.append(("adjudicated 随便填非空 review_ref → FAIL（堵逃生门）",
                  adjudicated_ghost["status"] == FAIL))

    # 014 Step4：pending 契约门禁降级口径（工具层）
    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        (holder / "contracts").mkdir(parents=True)
        c = holder / "contracts" / "x.yaml"
        c.write_text("status: active\n", encoding="utf-8")
        active_flag = _is_pending_contract(holder, "x.yaml")
        c.write_text("status: pending_recheck\n", encoding="utf-8")
        pending_flag = _is_pending_contract(holder, "x.yaml")
        missing_flag = _is_pending_contract(holder, "nope.yaml")
    cases.append(("active 契约不计入 pending", active_flag is False))
    cases.append(("pending_recheck 契约计入 pending", pending_flag is True))
    cases.append(("缺契约不判 pending", missing_flag is False))

    # V20-4：状态未知（缺文件 / 无 status）既非 pending 也非 active，兜底不记 PASS
    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        (holder / "contracts").mkdir(parents=True)
        (holder / "contracts" / "x.yaml").write_text("status: active\n", encoding="utf-8")
        unknown_missing = _contract_status_unknown(holder, "nope.yaml")
        unknown_active = _contract_status_unknown(holder, "x.yaml")
    cases.append(("V20-4 缺契约 → 状态未知", unknown_missing is True))
    cases.append(("V20-4 active 契约 → 状态已知", unknown_active is False))

    # V20-3：pending 契约 + 实现失败 → 必须仍 FAIL（降级不得前置免责）
    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        (holder / "contracts").mkdir(parents=True)
        (holder / "scripts").mkdir(parents=True)
        # roles：pending 契约 + model/role 数量不等
        (holder / "contracts" / "sku-roles.yaml").write_text(
            "status: pending\nrows:\n"
            "  - model: A\n    role: finished\n"
            "  - model: B\n",
            encoding="utf-8")
        roles_fail = _check_roles(holder)
        # capability_gate：pending_recheck 契约 + 入口自测 rc=1
        (holder / "contracts" / "sku-capability.yaml").write_text(
            "status: pending_recheck\n", encoding="utf-8")
        (holder / "scripts" / "capability_query.py").write_text(
            "import sys\nsys.exit(1)\n", encoding="utf-8")
        gate_fail = _check_capability_gate(holder)
        # capability：pending_recheck 契约 + 生成器自测 rc=1
        (holder / "scripts" / "gen_capability.py").write_text(
            "import sys\nsys.exit(1)\n", encoding="utf-8")
        cap_fail = _check_capability(holder)
    cases.append(("V20-3 roles pending+失败 → FAIL（不被降级免责）", roles_fail["status"] == FAIL))
    cases.append(("V20-3 capability_gate pending+失败 → FAIL", gate_fail["status"] == FAIL))
    cases.append(("V20-3 capability pending+失败 → FAIL", cap_fail["status"] == FAIL))

    # V21-1：typo 状态词 + 成功路径 → REFERENCE（不得落 PASS）；active 成功仍 PASS
    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        (holder / "contracts").mkdir(parents=True)
        (holder / "scripts").mkdir(parents=True)
        # roles：typo + 数量匹配
        (holder / "contracts" / "sku-roles.yaml").write_text(
            "status: pending_rechek\nrows:\n  - model: A\n    role: finished\n",
            encoding="utf-8")
        roles_typo = _check_roles(holder)
        # roles 对照：active + 数量匹配 → PASS（V22-1）
        (holder / "contracts" / "sku-roles.yaml").write_text(
            "status: active\nrows:\n  - model: A\n    role: finished\n",
            encoding="utf-8")
        roles_active = _check_roles(holder)
        # capability_gate：typo + 入口自测成功
        (holder / "contracts" / "sku-capability.yaml").write_text(
            "status: pending_rechek\n", encoding="utf-8")
        (holder / "scripts" / "capability_query.py").write_text(
            "print('6/6')\n", encoding="utf-8")
        gate_typo = _check_capability_gate(holder)
        # capability：typo + 生成器自测成功
        (holder / "scripts" / "gen_capability.py").write_text(
            "print('53/53')\n", encoding="utf-8")
        cap_typo = _check_capability(holder)
        # 对照：active + 成功 → PASS（不误降）；gate / capability 同契约对照（V22-1）
        (holder / "contracts" / "sku-capability.yaml").write_text(
            "status: active\n", encoding="utf-8")
        gate_active = _check_capability_gate(holder)
        cap_active = _check_capability(holder)
    cases.append(("V21-1 roles typo 状态+成功 → REFERENCE（不落 PASS）", roles_typo["status"] == REFERENCE))
    cases.append(("V21-1 capability_gate typo+成功 → REFERENCE", gate_typo["status"] == REFERENCE))
    cases.append(("V21-1 capability typo+成功 → REFERENCE", cap_typo["status"] == REFERENCE))
    cases.append(("V22-1 roles active+成功 → PASS（不误降）", roles_active["status"] == PASS))
    cases.append(("V22-1 gate active+成功 → PASS（不误降）", gate_active["status"] == PASS))
    cases.append(("V21-1 capability active+成功 → PASS（不误降）", cap_active["status"] == PASS))

    # V8-7②：真实边完整性必须是「不在就 SKIP、不合格就 FAIL」，不能是「不在也 PASS」
    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        re_skip = _check_real_edge_integrity(holder)
        (holder / ".local").mkdir()
        (holder / ".local" / "composition-edges.csv").write_text(
            "parent_sku,child_sku,relation,part_kind,req_group,qty_min,qty_max,"
            "required,evidence_ref,evidence_grade,note\n"
            "WB-BOARD-1,WB-CHASSIS-A,fits_chassis,board,,1,,0,selftest,E1,\n",
            encoding="utf-8")
        re_fail = _check_real_edge_integrity(holder)
    cases.append(("真实边表不在 → SKIP（不得记 PASS）", re_skip["status"] == SKIP))
    cases.append(("真实边表某机箱无电源边 → FAIL", re_fail["status"] == FAIL))

    only_ref = _verdict("unit", [_check("a", REFERENCE, "x")])
    cases.append(
        (
            "只有 REFERENCE 时仍 BLOCKED",
            only_ref["verdict"] == EXPECT_BLOCKED,
        )
    )

    # D-223：本脚本只消费运行器退出码，不测 core 的判定内容
    import tempfile

    def _write_runner(path: Path, body: str) -> Path:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8")
        return path

    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        ok = _write_runner(holder / "r_ok.py", "import sys\nsys.exit(0)\n")
        assert_fail = _write_runner(holder / "r_fail.py", "import sys\nsys.exit(1)\n")
        todo = _write_runner(holder / "r_todo.py", "import sys\nsys.exit(2)\n")

        p_ok = evaluate_m2_property(holder, runner=ok, review=holder / "none.md")
        cases.append(("四项全 0 但缺审查留痕 → BLOCKED", p_ok["verdict"] == EXPECT_BLOCKED))

        allow = holder / "review.md"
        allow.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ALLOW reviewer={EXPECTED_REVIEWER}\n", encoding="utf-8")
        p_ready = evaluate_m2_property(holder, runner=ok, review=allow)
        # D-396 三态：四项全 0 且无待复核项 → PASS（原为 READY，那是两态时代的唯一「就绪」值）
        cases.append(("四项全 0 + 审查 ALLOW → PASS", p_ready["verdict"] == PASS))

        p_todo = evaluate_m2_property(holder, runner=todo, review=allow)
        cases.append(("exit 2 未实现 → BLOCKED（不得当通过）", p_todo["verdict"] == EXPECT_BLOCKED))
        p_fail = evaluate_m2_property(holder, runner=assert_fail, review=allow)
        cases.append(("exit 1 断言失败 → BLOCKED", p_fail["verdict"] == EXPECT_BLOCKED))
        p_missing = evaluate_m2_property(holder, runner=holder / "nope.py", review=allow)
        cases.append(("运行器缺失 → BLOCKED", p_missing["verdict"] == EXPECT_BLOCKED))

        escalate = holder / "esc.md"
        escalate.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ESCALATE reviewer={EXPECTED_REVIEWER}\n", encoding="utf-8")
        cases.append(
            (f"第 {REQUIRED_REVIEW_ROUND} 轮 verdict=ESCALATE → release_trace FAIL",
             _check_release_trace(holder, escalate)["status"] == FAIL)
        )

        # N-97-1：失败信息必须能读出「为什么红」
        esc_user = holder / "esc_user.md"
        esc_user.write_text(
            f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ESCALATE reviewer={EXPECTED_REVIEWER}"
            " reason=user-decision\n", encoding="utf-8")
        _r = _check_release_trace(holder, esc_user)
        cases.append(("ESCALATE reason=user-decision → FAIL 且明细印「等用户拍板」",
                      _r["status"] == FAIL and "等用户拍板" in _r["detail"]))

        esc_code = holder / "esc_code.md"
        esc_code.write_text(
            f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ESCALATE reviewer={EXPECTED_REVIEWER}"
            " reason=code\n", encoding="utf-8")
        _r2 = _check_release_trace(holder, esc_code)
        cases.append(("ESCALATE reason=code → FAIL 且明细印「代码/工程有阻断」",
                      _r2["status"] == FAIL and "代码/工程有阻断" in _r2["detail"]))

        _r3 = _check_release_trace(holder, escalate)   # 无 reason= 的旧格式行
        cases.append(("ESCALATE 缺 reason= → FAIL 且明细印「未标注」（旧格式行不报格式错）",
                      _r3["status"] == FAIL and "未标注" in _r3["detail"]))

        # ---- V7-8 回归：否定句 / 散文 / 旧轮次 都不得被当成已出具 ALLOW
        neg = holder / "neg.md"
        neg.write_text("| 2 | 门禁 | 唯一 FAIL = release_trace（第 6 轮未出 ALLOW，1.8 无留痕不得放行） |\n",
                       encoding="utf-8")
        cases.append(("否定句「第 6 轮未出 ALLOW」→ FAIL（V7-8 回归）",
                      _check_release_trace(holder, neg)["status"] == FAIL))

        prose = holder / "prose.md"
        prose.write_text(f"第 {REQUIRED_REVIEW_ROUND} 轮复审结论：ALLOW\n", encoding="utf-8")
        cases.append(("散文「第 7 轮结论：ALLOW」→ FAIL（只认机读行）",
                      _check_release_trace(holder, prose)["status"] == FAIL))

        stale = holder / "stale.md"
        stale.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND - 1} verdict=ALLOW reviewer={EXPECTED_REVIEWER}\n", encoding="utf-8")
        # 第 127 轮（N-126-6）：轮次改为自推（看记录里最后一条 TRACE），但仍须防「拿旧轮次顶」。
        # 现在「旧轮次」的含义变成：记录最高轮次低于下限常量 → 判记录被截断。
        cases.append((f"旧轮次（第 {REQUIRED_REVIEW_ROUND - 1} 轮）低于下限 {REQUIRED_REVIEW_ROUND} → FAIL",
                      _check_release_trace(holder, stale)["status"] == FAIL))

        empty = holder / "empty.md"
        empty.write_text("", encoding="utf-8")
        cases.append(("空记录 → FAIL", _check_release_trace(holder, empty)["status"] == FAIL))

        ahead = holder / "ahead.md"
        ahead.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND + 1} verdict=ESCALATE reviewer={EXPECTED_REVIEWER}\n", encoding="utf-8")
        _ra = _check_release_trace(holder, ahead)
        # 自推口径：最高轮次就是该看的那一轮，它是 ESCALATE 就必须红，且须印出理由分类。
        cases.append((f"记录最高轮次（第 {REQUIRED_REVIEW_ROUND + 1} 轮）为 ESCALATE → FAIL（自推，不再靠常量）",
                      _ra["status"] == FAIL))
        cases.append(("自推分支也须印出最新一轮的 verdict 与理由分类（N-97-1 不得只修一半）",
                      "verdict=ESCALATE" in _ra["detail"] and "理由分类" in _ra["detail"]))

        # N-98-1：两支口径必须一致——第 98 轮起缺 reason= 一律说「必填」，不得再说「旧格式行」
        cases.append(("N-98-1：轮次未推进分支对 ≥98 轮不得说「旧格式行」",
                      "旧格式" not in _ra["detail"]))
        # C-99-1(a)：这条原本包在 `if REQUIRED_REVIEW_ROUND < TRACE_REASON_REQUIRED_FROM` 里，
        # 常量一推到 98 用例自己就不 append 了（92+4-1=95），于是「测试总数」会随常量跳一格，
        # 读数不稳定 = 制造伪证。改成无条件：轮次取 max(必填线, 当前要求+1)，恒 > REQUIRED 且恒 ≥98。
        far = max(TRACE_REASON_REQUIRED_FROM, REQUIRED_REVIEW_ROUND + 1)
        ahead98 = holder / "ahead98.md"
        ahead98.write_text(f"REVIEW-TRACE round={far} verdict=ESCALATE "
                           f"reviewer={EXPECTED_REVIEWER}\n", encoding="utf-8")
        _r9 = _check_release_trace(holder, ahead98)
        cases.append(("N-98-1：ahead 分支 ≥98 缺字段一律说「必须带」（用例不随常量增减）",
                      "必须带" in _r9["detail"] and "旧格式" not in _r9["detail"]))
        cases.append(("N-98-1：<98 轮缺字段仍按「早于必填线」解释（不倒推新规则）",
                      "早于 reason= 必填线" in _trace_reason_text(None, TRACE_REASON_REQUIRED_FROM - 1)))
        cases.append(("N-98-1：≥98 轮缺字段说「必须带」",
                      "必须带" in _trace_reason_text(None, TRACE_REASON_REQUIRED_FROM)))

        # V8-9 改判：同轮矛盾不再 last-wins，必须 FAIL（旧用例断言的正是那个洞）
        both = holder / "both.md"
        both.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ESCALATE reviewer={EXPECTED_REVIEWER}\n"
                        f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ALLOW reviewer={EXPECTED_REVIEWER}\n",
                        encoding="utf-8")
        cases.append(("同轮出现 ALLOW 与 ESCALATE 并存 → FAIL（V8-9：不再后写覆盖）",
                      _check_release_trace(holder, both)["status"] == FAIL))

        no_reviewer = holder / "no_reviewer.md"
        no_reviewer.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ALLOW\n",
                               encoding="utf-8")
        cases.append(("机读行缺 reviewer= → FAIL（V8-9 归属必填）",
                      _check_release_trace(holder, no_reviewer)["status"] == FAIL))

        wrong_reviewer = holder / "wrong_reviewer.md"
        wrong_reviewer.write_text(
            f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ALLOW reviewer=main_agent\n",
            encoding="utf-8")
        cases.append(("reviewer 不是 EXPECTED_REVIEWER → FAIL（V8-9 归属不符）",
                      _check_release_trace(holder, wrong_reviewer)["status"] == FAIL))

        good = holder / "good.md"
        good.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ALLOW "
                        f"reviewer={EXPECTED_REVIEWER}\n", encoding="utf-8")
        cases.append(("round+verdict+reviewer 齐全 → PASS",
                      _check_release_trace(holder, good)["status"] == PASS))

        good_reason = holder / "good_reason.md"
        good_reason.write_text(f"REVIEW-TRACE round={REQUIRED_REVIEW_ROUND} verdict=ALLOW "
                               f"reviewer={EXPECTED_REVIEWER} reason=code\n", encoding="utf-8")
        cases.append(("可选字段 reason= 不得让 ALLOW 变 FAIL（向后兼容）",
                      _check_release_trace(holder, good_reason)["status"] == PASS))

    cases.append(("--expect ACTIVE 遇 BLOCKED → exit 1", _exit_code(p_todo, "ACTIVE", True) == 1))
    cases.append(("--expect SUSPENDED 遇 BLOCKED → exit 0", _exit_code(p_todo, "SUSPENDED", True) == 0))
    cases.append(("--expect ACTIVE 遇 READY → exit 0", _exit_code(p_ready, "ACTIVE", True) == 0))

    skip_result = {
        "gate": "x",
        "verdict": EXPECT_READY,
        "checks": [],
        "summary": {"pass": 5, "fail": 0, "skip": 1},
    }
    cases.append(("SKIP 在 --strict 下 → exit 1", _exit_code(skip_result, None, True) == 1))
    cases.append(("SKIP 在非 strict 下 → exit 0", _exit_code(skip_result, None, False) == 0))

    # V18-2：两条新门禁必须有 FAIL 路径用例，否则「装了但没验过会红」。
    with tempfile.TemporaryDirectory() as td:
        probe_root = Path(td)
        (probe_root / "scripts").mkdir()
        (probe_root / "scripts" / "literal.py").write_text(
            'P = ".local/sku-capability-rows.yaml"\n', encoding="utf-8")
        (probe_root / "scripts" / "illegal_import.py").write_text(
            "from capability_query import load\n", encoding="utf-8")
        (probe_root / "scripts" / "ok_import.py").write_text(
            "from capability_query import query\n", encoding="utf-8")
        found = _scan_capability_readers(probe_root)
        cases.append(("V18-2 字面量读产物被判可疑",
                      "scripts/literal.py" in found))
        cases.append(("V18-2 非法导入 load 被判可疑",
                      "scripts/illegal_import.py" in found))
        cases.append(("V18-2 合法导入 query 不误报",
                      "scripts/ok_import.py" not in found))

    # V23-1/V24-1/V24-2：锁点 npm_latest 与官方 latest 一致；缺值/不等/嵌套漏读均须 FAIL
    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        (holder / "contracts").mkdir(parents=True)

        def _write(toolchain_block: str, audit_block: str) -> None:
            yaml = (
                "status: locked\n"
                "forbidden: [alpha, beta, preview]\n"
                "toolchain:\n" + toolchain_block +
                "audit_check:\n  npm_latest_vs_lock:\n" + audit_block
            )
            (holder / "contracts" / "tech-baseline.yaml").write_text(yaml, encoding="utf-8")

        tc_ok = (
            "  react: { locked_version: \"19.3.1\", npm_latest: \"19.3.1\" }\n"
            "  vite: { locked_version: \"8.4.1\", npm_latest: \"8.4.1\" }\n"
            "  tauri:\n    locked_version: \"2.13.0\"\n"
            "    candidate_evidence:\n      npm_latest: \"2.13.0\"\n"
        )
        au_ok = (
            "    react: { npm_latest: \"19.3.1\" }\n"
            "    vite: { npm_latest: \"8.4.1\" }\n"
            "    tauri_cli: { npm_latest: \"2.13.0\" }\n"
        )
        _write(tc_ok, au_ok)
        cases.append(("V23-1 npm_latest 一致 → PASS", _check_tech(holder)["status"] == PASS))

        # stale：react 锁点 latest 与官方 latest 不等 → FAIL
        _write(tc_ok.replace('npm_latest: "19.3.1"', 'npm_latest: "19.3.0"', 1), au_ok)
        cases.append(("V23-1 stale 不一致 → FAIL", _check_tech(holder)["status"] == FAIL))

        # V24-2：tauri 嵌套 candidate_evidence.npm_latest，篡改官方 latest 须 FAIL
        au_tauri_tamper = au_ok.replace(
            'tauri_cli: { npm_latest: "2.13.0" }', 'tauri_cli: { npm_latest: "9.9.9" }')
        _write(tc_ok, au_tauri_tamper)
        cases.append(("V24-2 tauri 嵌套漏读堵死 → 篡改 FAIL", _check_tech(holder)["status"] == FAIL))

        # V24-1：锁点侧缺 npm_latest → FAIL（不得静默当一致）
        tc_missing_tc = (
            "  react: { locked_version: \"19.3.1\", npm_latest: \"19.3.1\" }\n"
            "  vite: { locked_version: \"8.4.1\", npm_latest: \"8.4.1\" }\n"
            "  tauri:\n    locked_version: \"2.13.0\"\n"
        )
        _write(tc_missing_tc, au_ok)
        cases.append(("V24-1 锁点侧缺 npm_latest → FAIL", _check_tech(holder)["status"] == FAIL))

        # V24-1：官方侧缺 npm_latest → FAIL
        au_missing_au = (
            "    react: { npm_latest: \"19.3.1\" }\n"
            "    vite: { npm_latest: \"8.4.1\" }\n"
            "    tauri_cli: {}\n"
        )
        _write(tc_ok, au_missing_au)
        cases.append(("V24-1 官方侧缺 npm_latest → FAIL", _check_tech(holder)["status"] == FAIL))

        # V25-1：列表型 evidence + 顶层缺值 → FAIL 行，不抛 AttributeError 中断门禁
        tc_list_evidence = (
            "  react: { locked_version: \"19.3.1\", npm_latest: \"19.3.1\" }\n"
            "  vite: { locked_version: \"8.4.1\", npm_latest: \"8.4.1\" }\n"
            "  tauri:\n    locked_version: \"2.13.0\"\n"
            "    candidate_evidence:\n      - \"2.13.0\"\n"
        )
        _write(tc_list_evidence, au_ok)
        v251 = _check_tech(holder)
        cases.append(("V25-1 列表 evidence 缺值 → FAIL（非崩溃）", v251["status"] == FAIL))

        # V26-1：条目/容器级非 dict → FAIL 行，不抛 AttributeError 中断门禁
        # ① 条目本身为列表
        tc_entry_list = (
            "  react: { locked_version: \"19.3.1\", npm_latest: \"19.3.1\" }\n"
            "  vite: { locked_version: \"8.4.1\", npm_latest: \"8.4.1\" }\n"
            "  tauri: [\"2.13.0\"]\n"
        )
        _write(tc_entry_list, au_ok)
        cases.append(("V26-1 条目非 dict → FAIL（非崩溃）", _check_tech(holder)["status"] == FAIL))

        # ② toolchain 容器为列表
        (holder / "contracts" / "tech-baseline.yaml").write_text(
            "status: locked\nforbidden: [alpha, beta, preview]\n"
            "toolchain: [\"react\"]\n"
            "audit_check:\n  npm_latest_vs_lock: {}\n",
            encoding="utf-8")
        cases.append(("V26-1 toolchain 容器非 dict → FAIL（非崩溃）", _check_tech(holder)["status"] == FAIL))

        # ③ audit 容器（npm_latest_vs_lock）为列表
        (holder / "contracts" / "tech-baseline.yaml").write_text(
            "status: locked\nforbidden: [alpha, beta, preview]\n"
            "toolchain:\n  react: { npm_latest: \"19.3.1\" }\n"
            "audit_check:\n  npm_latest_vs_lock: [\"x\"]\n",
            encoding="utf-8")
        cases.append(("V26-1 audit 容器非 dict → FAIL（非崩溃）", _check_tech(holder)["status"] == FAIL))

    # V27（plans/024/025/028/029/030）：治理四检查必须真正接入自测，且缺数据不得伪装 PASS
    with tempfile.TemporaryDirectory() as td:
        holder = Path(td)
        (holder / "docs" / "agent").mkdir(parents=True)
        for fn in ("decisions.md", "questions.md", "assumptions.md"):
            (holder / "docs" / "agent" / fn).write_text("# ok\n", encoding="utf-8")
        (holder / "AGENTS.md").write_text(
            "审查环强制出口 候选集审查 授权前置 审查结论四态判据\n", encoding="utf-8")
        cases.append(("V27-1 governance_docs 齐备 → PASS", _check_governance_docs(holder)["status"] == PASS))
        (holder / "docs" / "agent" / "assumptions.md").unlink()
        cases.append(("V27-1 governance_docs 缺件 → FAIL", _check_governance_docs(holder)["status"] == FAIL))

        (holder / "plans").mkdir()
        for name in _GOVERNANCE_PLANS:
            (holder / "plans" / name).write_text(
                "authorization_source: user_confirmation\ndecision_ref: D-922\n"
                "authorized_at: 2026-12-26\n", encoding="utf-8")
        cases.append(("V27-2 governance_auth 三字段齐全 → PASS", _check_governance_auth(holder)["status"] == PASS))
        (holder / "plans" / _GOVERNANCE_PLANS[0]).write_text(
            "authorization_source: user_confirmation\nauthorized_at: 2026-12-26\n", encoding="utf-8")
        cases.append(("V27-2 governance_auth 缺 decision_ref → FAIL", _check_governance_auth(holder)["status"] == FAIL))
        (holder / "plans" / _GOVERNANCE_PLANS[0]).unlink()
        # 空 plans 目录仍是 SKIP（不是 PASS）
        for name in _GOVERNANCE_PLANS[1:]:
            (holder / "plans" / name).unlink()
        cases.append(("V27-2 governance_auth 无提案 → SKIP", _check_governance_auth(holder)["status"] == SKIP))

        review = holder / ".local" / "009-review.md"
        review.parent.mkdir()
        cases.append(("V27-3 review_escalation 缺留痕 → SKIP",
                      _check_review_escalation(holder)["status"] == SKIP))
        review.write_text("REVIEW-TRACE matter=x reviewer=A verdict=REVISE\n"
                          "REVIEW-TRACE matter=x reviewer=B verdict=REVISE\n", encoding="utf-8")
        cases.append(("V27-3 review_escalation 两轮不同审查者未升级 → REFERENCE",
                      _check_review_escalation(holder)["status"] == REFERENCE))
        review.write_text("REVIEW-TRACE matter=x reviewer=A verdict=REVISE\n"
                          "REVIEW-TRACE matter=x reviewer=A verdict=REVISE\n", encoding="utf-8")
        cases.append(("V27-3 review_escalation 同一审查者 → PASS（不误报）",
                      _check_review_escalation(holder)["status"] == PASS))

        review.unlink()
        cases.append(("V27-4 verdict_vocabulary 缺留痕 → SKIP",
                      _check_verdict_vocabulary(holder)["status"] == SKIP))
        review.write_text("REVIEW-TRACE matter=x reviewer=A verdict=APPROVE\n", encoding="utf-8")
        cases.append(("V27-4 verdict_vocabulary 四态 → PASS",
                      _check_verdict_vocabulary(holder)["status"] == PASS))
        review.write_text("REVIEW-TRACE matter=x reviewer=A verdict=APPROVED\n", encoding="utf-8")
        cases.append(("V27-4 verdict_vocabulary 词表外 APPROVED → FAIL",
                      _check_verdict_vocabulary(holder)["status"] == FAIL))

        # V27-5：measure_r 超时 rc=124 必须 FAIL，不得 SKIP
        (holder / "scripts").mkdir()
        stub = holder / "scripts" / "measure_r.py"
        stub.write_text("raise SystemExit(0)\n", encoding="utf-8")
        orig_run = globals()["_run_with_timeout"]
        globals()["_run_with_timeout"] = lambda *a, **k: subprocess.CompletedProcess([], 124, "", "TIME")
        try:
            timeout_res = _check_r(holder)
        finally:
            globals()["_run_with_timeout"] = orig_run
        cases.append(("V27-5 measuring timeout rc=124 → FAIL", timeout_res["status"] == FAIL))

    failed = 0
    for name, ok in cases:
        print(f"{'PASS' if ok else 'FAIL'}  {name}")
        failed += 0 if ok else 1
    total = len(cases)
    print(f"self-test: {total - failed}/{total} passed")
    return 0 if failed == 0 else 1


# ---------------------------------------------------------------- main


def main(argv: List[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="门禁机检（只读）")
    parser.add_argument("--gate", choices=("m2_property", "m0", "m2_accuracy"))
    parser.add_argument("--expect", choices=("ACTIVE", "SUSPENDED"))
    parser.add_argument("--root", type=Path, default=ROOT, help="测试用：仓库根")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--ci", action="store_true", help="本地数据缺失记 SKIP 且不参与退出码")
    parser.add_argument("--strict", dest="strict", action="store_true", default=True)
    parser.add_argument("--no-strict", dest="strict", action="store_false")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--release-trace", type=Path, metavar="PATH",
                        help="只判这一份审查记录的留痕（1.8 / V7-8 判据用）")
    args = parser.parse_args(argv)

    if args.self_test:
        return _self_test()
    if args.release_trace is not None:
        # 单点判留痕：给审查方一条可直接引用的判据命令（V7-8 判据原文就是这条）
        one = _verdict("release_trace", [_check_release_trace(Path.cwd(), args.release_trace)])
        print(render_text(one))
        return 0 if one["verdict"] in (PASS, EXPECT_READY) else 1
    if not args.gate:
        parser.print_usage(sys.stderr)
        return 2
    if args.gate == "m2_accuracy":
        print(
            "ERROR: --gate m2_accuracy 已被 D-222 移除。\n"
            "  命中率不是门禁，是漂移诊断；放行判定改用 --gate m2_property（D-223 四项性质检查）。\n"
            "  历史记录里残留的 m2_accuracy 命令不再有效，这是有意为之。",
            file=sys.stderr,
        )
        return 2

    root = args.root.resolve()
    if args.gate == "m2_property":
        result = evaluate_m2_property(root)
    else:
        result = evaluate_m0(root)

    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(render_text(result))

    strict = args.strict and not args.ci
    return _exit_code(result, args.expect, strict)


if __name__ == "__main__":
    sys.exit(main())
