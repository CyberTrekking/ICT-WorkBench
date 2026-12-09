#!/usr/bin/env python3
"""族兼容契约 ↔ 引擎常量一致性门禁（D-545）。

为什么要这个脚本：项目里「契约写了、代码没接」和「代码改了、契约没跟」这两种漂移
已经各发生过（round 190 统计：23 份契约里 0 份能同时答出「哪些型号属哪族 /
跨族允许还是禁止 / 默认值与例外怎么登记」三问，而 `device-admission.yaml` 那 16 条规则
在配单运行时一条都不读）。所以族契约不能只写文件，必须有会红的检查：

  1. `contracts/family-compat.yaml` 的 `series_keywords` / `demand_keywords`
     必须与 `core/ingest/src/plan.rs` 的 `OPTICAL_SERIES_KEYWORDS` /
     `OPTICAL_DEMAND_KEYWORDS` **逐字且同序**一致。
  2. 契约声明的落点函数必须在源码里真实存在。
  3. 引擎里出现「易光 / PON」字面量但没走常量（散落硬编码）即失败。

退出码 0 = 通过；非 0 = 失败，CI 应拦。
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONTRACT = ROOT / "contracts" / "family-compat.yaml"
PLAN_RS = ROOT / "core" / "ingest" / "src" / "plan.rs"
PLAN_NETWORK_RS = ROOT / "core" / "ingest" / "src" / "bin" / "plan_network.rs"
NLQ_RS = ROOT / "core" / "ingest" / "src" / "nlq.rs"

failures: list[str] = []


def load_contract() -> dict:
    text = CONTRACT.read_text(encoding="utf-8")
    # 不引入 yaml 依赖：本文件只需要两个列表 + 几个落点名字，按行取即可
    out = {}
    for key in ("series_keywords", "demand_keywords"):
        m = re.search(rf"^\s*{key}:\s*(\[[^\]]*\])", text, re.M)
        if not m:
            failures.append(f"契约里找不到 {key}")
            continue
        out[key] = re.findall(r'"([^"]+)"', m.group(1))
    out["enforcement"] = re.findall(r'where:\s*"([^"]+)"', text)
    return out


def rust_const(path: Path, name: str) -> list[str] | None:
    src = path.read_text(encoding="utf-8")
    m = re.search(rf"pub const {name}: &\[&str\] = &\[([^\]]*)\];", src)
    if not m:
        return None
    return re.findall(r'"([^"]+)"', m.group(1))


def check_keywords(contract: dict) -> None:
    pairs = [
        ("series_keywords", PLAN_RS, "OPTICAL_SERIES_KEYWORDS"),
        ("demand_keywords", PLAN_RS, "OPTICAL_DEMAND_KEYWORDS"),
    ]
    for ckey, path, rname in pairs:
        want = contract.get(ckey)
        got = rust_const(path, rname)
        if want is None:
            continue
        if got is None:
            failures.append(f"{path.name} 里找不到 `{rname}`（契约 {ckey} 无承接常量）")
            continue
        if want != got:
            failures.append(
                f"{ckey} 与 {rname} 不一致：契约={want} 代码={got}（单边改动必须两边同时改）"
            )



def block_after(text: str, key: str, indent: int = 2) -> str | None:
    """取 key 这一段（缩进 indent）到下一个同级或更浅的 key 之前。"""
    m = re.search(rf"^\s{{{indent}}}{key}:\s*$", text, re.M)
    if not m:
        return None
    start = m.end()
    out = []
    for line in text[start:].splitlines():
        if line.strip() and not line.startswith(" " * (indent + 1)):
            break
        out.append(line)
    return "\n".join(out)


def check_direction() -> None:
    """方向断言（D-547）：全光是容器、以太网是纯净方。

    这条是用户当场纠正过的、且 v1/v2 真写反过一次 —— 只靠人读 yaml 拦不住，
    所以必须让「写反」直接变红：契约两个 allowed 值 + 引擎过滤式必须同向。
    """
    text = CONTRACT.read_text(encoding="utf-8")
    checks = [
        ("optical_in_ethernet", "false", "以太网网里不许出现光族"),
        ("ethernet_in_optical", "true", "全光网里允许出现以太网产品"),
    ]
    for key, want, why in checks:
        blk = block_after(text, key)
        if blk is None:
            failures.append(f"契约缺少 compat.{key}（{why}）")
            continue
        m = re.search(r"allowed:\s*(true|false)", blk)
        if not m:
            failures.append(f"compat.{key} 没写 allowed（{why}）")
            continue
        if m.group(1) != want:
            failures.append(
                f"compat.{key}.allowed={m.group(1)} 与用户口径相反（应为 {want}：{why}）——"
                "「全光可以掺以太网、以太网不许掺光」，写反过一次"
            )

    # 引擎侧：过滤式必须只在 optical_ok=false 时排除光族（即全光单放行全部）
    src = PLAN_RS.read_text(encoding="utf-8")
    m = re.search(r"\.filter\(\|c\|\s*optical_ok\s*\|\|\s*!c\.is_optical\(\)\)", src)
    if not m:
        failures.append(
            "plan.rs 的 load_candidates 过滤式不是 `optical_ok || !c.is_optical()`——"
            "若改成反方向（全光单里排除以太网），就与「全光网可含以太网产品」冲突"
        )



def check_positions() -> None:
    """位置约束断言（D-548）：以太网设备接 OLT 的两种口 + ONU 电口，三种都必须允许。

    v3 曾把这条写成「只能挂 ONU 电口之后、不得替代 OLT」——用户纠正：OLT 自带
    以太网电口与 SFP/SFP+ 光口，以太网交换机可以直接接 OLT。写窄一次，
    所以现在把「三种挂法齐不齐」做成机检。
    """
    text = CONTRACT.read_text(encoding="utf-8")
    blk = block_after(text, "ethernet_switch_in_optical_net", indent=6)
    if blk is None:
        failures.append("契约缺少 topology.interop.positions.ethernet_switch_in_optical_net")
        return
    need = ["olt_copper_port", "olt_sfp_combo_port", "onu_copper_port"]
    for item in need:
        if item not in blk:
            failures.append(
                f"位置约束缺少挂法 `{item}`——OLT 自带以太网电口、SFP/PON 复用口都能直连，"
                "写成「只能挂 ONU 之后」会与用户口径相反"
            )
    for item in ("replace_olt", "replace_splitter"):
        if item not in blk:
            failures.append(f"位置约束缺少禁止项 `{item}`（以太网设备不得顶替 OLT / 分光器）")
    # D-550：万兆 SFP+ 是上联位，必须单列成条件挂法，不能混在「SFP/SFP+ 都行」里
    if "olt_uplink_sfp_port" not in blk:
        failures.append(
            "位置约束缺少 `olt_uplink_sfp_port`（万兆 SFP+ 是上联位，只能在上联有富余时接下挂）"
        )
    # D-550：复用口的资格必须绑在证据槽位上，不能靠「库内有没有实例」这种易变事实
    if "pon_ethernet_adaptive" not in blk:
        failures.append(
            "位置约束没把 SFP/PON 复用口绑到 `pon_ethernet_adaptive` 证据上——"
            "没有这条证据就只能当分光口用"
        )
    # D-552：光口身份必须写成三态。只写「自适应=支持才可接」会把纯以太网卡（官网自适应=不支持、
    # 但它本来就是以太网口）误判成不许接下挂——那类卡正是最该接下挂的。
    for item in ("ethernet_only", "adaptive", "none"):
        if item not in blk:
            failures.append(
                f"位置约束缺少光口身份 `{item}`（D-552 三态）——只按自适应真假两分会误伤纯以太网卡"
            )
    # D-552：上联「富余」必须有分母（上联光口数）与预留口径，否则 conditional 是空话
    if "uplink_budget:" not in blk:
        failures.append("位置约束缺少 `uplink_budget`（上联富余怎么算：上联口数 − 预留）")
    for item in ("uplink_sfp_ports", "uplink_ports_reserved", "reserved_default"):
        if item not in blk:
            failures.append(f"位置约束的上联预算缺少 `{item}`——没有这条「富余」就算不出来")
    # D-553（round 195 审查收尾）：契约写 0、引擎按 2 算，这种「文档一套代码一套」
    # 光看 YAML 发现不了（实测把 reserved_default 改成 0 仍然 rc=0）。所以把契约值
    # 和引擎里的字面量直接比对。
    m_contract = re.search(r"reserved_default:\s*([0-9.]+)", blk)
    src_engine = PLAN_NETWORK_RS.read_text(encoding="utf-8") + PLAN_RS.read_text(encoding="utf-8")
    m_engine = re.search(r"uplink_ports_reserved\s*\.unwrap_or\(([0-9.]+)\)", src_engine)
    if not m_engine:
        failures.append("引擎里找不到 `uplink_ports_reserved.unwrap_or(N)`——默认预留口数没有唯一出处")
    elif m_contract and float(m_contract.group(1)) != float(m_engine.group(1)):
        failures.append(
            f"上联预留默认值不一致：契约写 {m_contract.group(1)}、引擎按 {m_engine.group(1)} 算"
        )


def check_no_forbidden_overlap() -> None:
    blk = block_after(CONTRACT.read_text(encoding="utf-8"), "ethernet_switch_in_optical_net", indent=6)
    if not blk:
        return
    m_all = re.search(r"allowed_attach:\s*\n((?:\s+-\s*\w+.*\n)+)", blk)
    m_no = re.search(r"forbidden:\s*\n((?:\s+-\s*\w+.*\n)+)", blk)
    if not m_all or not m_no:
        return
    a = set(re.findall(r"-\s*(\w+)", m_all.group(1)))
    n = set(re.findall(r"-\s*(\w+)", m_no.group(1)))
    both = a & n
    if both:
        failures.append(f"位置约束同时允许并禁止：{sorted(both)}")


def check_preference() -> None:
    """族偏好断言（D-549）：全光单默认全用易光，以太网只作备选。

    这一条是用户在 v3/v4 之后补的第三层口径：§3 管「谁允许进池」，这里管「谁优先」。
    只写契约不接引擎，现象就是「按成本选了便宜 3 倍的以太网交换机」——实测过一次。
    """
    text = CONTRACT.read_text(encoding="utf-8")
    blk = block_after(text, "preference", indent=0)
    if blk is None:
        failures.append("契约缺少 preference 段（全光单默认全用易光、以太网只作备选）")
    else:
        if not re.search(r"default_family:\s*optical", blk):
            failures.append("preference.default_family 必须是 optical（否则「默认选易光」没写死）")
        if not re.search(r"ethernet_is_fallback:\s*true", blk):
            failures.append("preference.ethernet_is_fallback 必须是 true（以太网只作备选）")
        for tid in ("optical_insufficient", "legacy_reuse"):
            if tid not in blk:
                failures.append(f"preference.fallback_triggers 缺 `{tid}`（回退条件必须穷举）")
        if "price_driven_mixing" not in blk:
            failures.append("preference.forbidden_reasons 缺 `price_driven_mixing`（便宜不能当回退理由）")
        if not re.search(r"router_layer:\s*\n\s+only:\s*ethernet", blk):
            failures.append("preference.router_layer.only 必须是 ethernet（路由器这一级不许易光顶替）")

    roles = block_after(text, "family_roles", indent=0)
    if roles is None:
        failures.append("契约缺少 family_roles（ONU 顶接入交换机、光 AP 顶无线 AP）")
    else:
        for want, have in (("switch", "onu"), ("ap", "optical_ap")):
            if not re.search(rf"want:\s*{want}\s*\n\s*have:\s*{have}", roles):
                failures.append(f"family_roles.equivalent 缺 {want}←{have}")

    # 引擎侧：偏好必须真的接在选型路径上，且方向不能反
    src = PLAN_RS.read_text(encoding="utf-8")
    for sym in ("apply_optical_preference", "family_cls_equivalent", "line_family_policy"):
        if sym not in src:
            failures.append(f"plan.rs 里找不到 `{sym}`（契约写了没接引擎）")
    if not re.search(r"demand\.optical_ok\s*&&\s*!demand\.legacy_ethernet", src):
        failures.append(
            "plan.rs 里没有 `demand.optical_ok && !demand.legacy_ethernet` 这个开关——"
            "偏好没接上选型路径，或利旧单也被强制"
        )
    if not re.search(r"t\.ok\.retain\(\|c\|\s*c\.is_optical\(\)\)", src):
        failures.append("易光优先分支必须 `retain(is_optical)`（否则优先方向写反）")
    if not re.search(r"filter\(\|c\|\s*!c\.is_optical\(\)\)\.cloned\(\)", src):
        failures.append("网关层必须是 `filter(!is_optical)`（路由器这一级不许易光整机顶替）")

    # 利旧关键词：契约与 nlq 必须逐字一致（单边加词 = 两边口径漂移）
    nlq = NLQ_RS.read_text(encoding="utf-8")
    m = re.search(r"let legacy_kw = \[([^\]]*)\];", nlq)
    got = re.findall(r'"([^"]+)"', m.group(1)) if m else None
    want = None
    m2 = re.search(r"^legacy_keywords:\s*(\[[^\]]*\])", text, re.M)
    if m2:
        want = re.findall(r'"([^"]+)"', m2.group(1))
    if got is None:
        failures.append("nlq.rs 里找不到利旧关键词数组 `legacy_kw`")
    elif want is not None and want != got:
        failures.append(f"legacy_keywords 与 nlq 的 legacy_kw 不一致：契约={want} 代码={got}")


def check_delivery_wording() -> None:
    """D-550：交付页不许再写「接 OLT 的 SFP/SFP+ 光口」这种笼统说法。

    round192-F 实测：这行文案会让客户把接入层插到 OLT 的上联 SFP+ 口上。
    口径改成三段（电口 / SFP-PON 复用口 / ONU 电口）+ 一句上联提醒，
    这里断言那三段与提醒都在，且旧的笼统说法没了。
    """
    src = PLAN_RS.read_text(encoding="utf-8")
    for frag in ("SFP/PON 复用口", "PON/以太网自适应", "上联口"):
        if frag not in src:
            failures.append(f"交付文案缺少「{frag}」——D-550 的三段说法没落进结果页")
    if "以太网电口或 SFP/SFP+ 光口的交换机" in src:
        failures.append("交付文案仍是旧说法「以太网电口或 SFP/SFP+ 光口」——会把接入层引到上联口")


def check_enforcement(contract: dict) -> None:
    for where in contract.get("enforcement", []):
        # 形如 "core/ingest/src/plan.rs::load_candidates"
        if "::" not in where:
            continue
        # 形如 `core/ingest/src/plan.rs::load_candidates` 或 `...::Cand::is_optical`：
        # 文件名一定在第 2 段，符号取最后一段
        parts = where.split("::")
        path_part, symbol = parts[0], parts[-1]
        target = ROOT / path_part
        if not target.exists():
            failures.append(f"落点文件不存在：{spot(path_part)}")
            continue
        src = target.read_text(encoding="utf-8")
        base = symbol.split("(")[0].strip()
        if base not in src:
            failures.append(f"落点符号不存在：{spot(path_part)}::{base}")


def spot(s: str) -> str:
    return s


def check_no_scattered_literals() -> None:
    """引擎里不许散落「易光 / PON」字面量（除常量定义与注释）。"""
    for path in (PLAN_RS, NLQ_RS):
        for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            stripped = line.strip()
            if stripped.startswith("//") or stripped.startswith("///"):
                continue
            if "OPTICAL_SERIES_KEYWORDS" in line or "OPTICAL_DEMAND_KEYWORDS" in line:
                continue
            # GPON/EPON 那两行是既有的「PON 协议识别」（把 GPON 层标成 pon 品类），
            # 不是族判据，豁免；族判据只认 `易光 / 全光 / 分光` 这类产品线词。
            if "GPON" in line or "EPON" in line:
                continue
            if re.search(r'"(易光|全光|分光)"', line):
                # 常量定义那两行是唯一合法出处
                if "pub const" in line:
                    continue
                failures.append(
                    f"{path.relative_to(ROOT)}:{lineno} 散落族字面量，应改用常量：" + stripped[:80]
                )


def main() -> int:
    if not CONTRACT.exists():
        print("FAMILY_COMPAT_FAIL: 契约 contracts/family-compat.yaml 不存在")
        return 1
    contract = load_contract()
    check_keywords(contract)
    check_direction()
    check_positions()
    check_no_forbidden_overlap()
    check_preference()
    check_delivery_wording()
    check_enforcement(contract)
    check_no_scattered_literals()

    if failures:
        print("FAMILY_COMPAT_FAIL:")
        for f in failures:
            print("  -", f)
        return 1

    print(
        "FAMILY_COMPAT_OK: 契约关键词与引擎常量一致（series "
        f"{len(contract.get('series_keywords', []))} / demand "
        f"{len(contract.get('demand_keywords', []))}），落点符号齐，无散落字面量"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
