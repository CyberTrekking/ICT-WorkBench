#!/usr/bin/env python3
"""D-223 四项性质检查的可运行实现（V9-1）。

四项里两项有真实输入（② 自洽、③ 零整机），两项缺前置（① 硬约束过滤要需求槽位、
④ exact_match 要意图判定）——缺前置的两项**不假装 PASS**，显式报 BLOCKED 并给出
缺什么，M2 因此仍是 BLOCKED。把「没做」写成「通过」才是这个项目的头号病。

用法：
  python3 scripts/check_property.py --catalog .local/config-catalog.csv \
      --slot-model contracts/slot-model.yaml --edges .local/composition-edges.csv \
      --roles .local/roles-266.csv [--self-test]
退出码：0 全部通过；1 有违反；2 输入缺失/契约不可读；3 有项 BLOCKED（未实现）
"""
from __future__ import annotations

import argparse
import copy
import csv
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from check_consistency import _norm_model, load_yaml  # noqa: E402


class V:
    """一条违反。code 必须在 contracts/error-codes.yaml 里存在，否则不允许报。"""

    def __init__(self, code: str, chassis: str, detail: str):
        self.code, self.chassis, self.detail = code, chassis, detail

    def __repr__(self) -> str:
        return f"{self.code} [{self.chassis}] {self.detail}"


class MissingData(Exception):
    """必需输入缺失。

    与「可选输入缺失」的分界是**方向**：缺了会让检查变宽（少报违规）的，是必需；
    缺了只会让检查变严（多报）的，才可以当空处理。
    按 R-18 型号级数据迁出仓库后，这条分界是防止「数据不在」被读成「数据为空」的唯一闸门（V11-2）。
    """


def parse_config_line(board_cell: str) -> list[tuple[str, int]]:
    """'MODEL-0136×2+MODEL-0130×1' → [('MODEL-0136',2), ('MODEL-0130',1)]"""
    out = []
    for chunk in (board_cell or "").split("+"):
        chunk = chunk.strip()
        if not chunk:
            continue
        if "×" in chunk:
            name, qty = chunk.rsplit("×", 1)
            out.append((name.strip(), int(qty)))
        else:
            out.append((chunk, 1))
    return out


def check_self_consistent(row: dict, slots: dict, psu_set: set[str],
                          engine_set: set[str]) -> list[V]:
    """② 自洽：槽位 / 引擎 / 电源五条。端口口径需板卡端口表（未建），不在此报。"""
    bad: list[V] = []
    ch = row["机箱"]
    s = slots.get(_norm_model(ch))
    if s is None:
        return [V("SLOT_MODEL_UNKNOWN", ch, "机箱未登记槽位模型，无法校验（不是通过）")]

    boards = parse_config_line(row.get("板卡", ""))
    n_boards = sum(q for _, q in boards)
    engine = (row.get("引擎") or "").strip()
    n_engine = int(row.get("引擎数") or 0)
    psu = (row.get("电源") or "").strip()
    n_psu = int(row.get("电源数") or 0)

    # 1. 板位：空机箱与超插
    if s["board_positions"] > 0 and n_boards == 0:
        bad.append(V("EMPTY_CHASSIS", ch, "有板位却一张板都没有（空机箱不得单独成单）"))
    if s.get("mainboard_in_slot1") and n_boards == 0:
        bad.append(V("SLOT1_EMPTY", ch, "一号槽必须配业务板（该板兼任主控/引擎）"))
    if n_boards > s["board_positions"]:
        bad.append(V("SLOT_OVERFLOW", ch, f"板卡 {n_boards} 张 > 板位总数 {s['board_positions']}"))

    # 2. 引擎：有槽必配、无槽不得配、多张必须同型
    if s["engine_slots"] == 0:
        if n_engine or engine:
            bad.append(V("ENGINE_NOT_ADAPTED", ch,
                         f"该机箱引擎槽为 0（主控由业务板兼任），却配了引擎 {engine or '?'}"))
    else:
        if n_engine == 0:
            bad.append(V("MISSING_ENGINE", ch, f"引擎槽 {s['engine_slots']} 个，未配引擎卡"))
        elif n_engine not in (1, s["engine_slots"]):
            bad.append(V("MISSING_ENGINE", ch,
                         f"引擎数 {n_engine} 不在 {{1, {s['engine_slots']}}} 内"))
        if engine_set and engine and _norm_model(engine) not in engine_set:
            bad.append(V("ENGINE_NOT_ADAPTED", ch, f"引擎 {engine} 不在该机箱的 engine_for 适配集内"))
        if n_engine >= 2 and "+" in engine:
            bad.append(V("ENGINE_MIXED_MODEL", ch, f"多引擎混型：{engine}"))

    # 3/4/5. 电源
    if n_psu == 0:
        bad.append(V("PSU_NOT_IN_SET", ch, "无电源（整机不可上电）"))
    if psu_set and psu and _norm_model(psu) not in psu_set:
        bad.append(V("PSU_NOT_IN_SET", ch, f"电源 {psu} 不在该机箱 requires 适配集内"))
    if n_psu >= 2 and "+" in psu:
        bad.append(V("PSU_MIXED_MODEL", ch, f"同机箱多电源混型：{psu}"))
    if n_psu > s["psu_slots"]:
        bad.append(V("PSU_OVERFLOW", ch, f"电源 {n_psu} 只 > 电源槽 {s['psu_slots']}"))
    return bad


WHITELIST_ROLES = {"finished"}


def check_role_zero(lines: list[tuple[str, str]], roles: dict[str, str],
                    expanded: bool = True) -> list[V]:
    """③ 配件/授权零整机：交付行不得出现非 finished 的独立行。"""
    bad: list[V] = []
    for sku, role in lines:
        if role in WHITELIST_ROLES:
            continue
        if role == "unknown":
            bad.append(V("BARE_CHILD", sku, "角色 unknown 不得推荐（须先进人工队列）"))
        elif role == "bundle":
            bad.append(V("BUNDLE_LEAK", sku, "套包不得作为独立成品行"))
        else:
            bad.append(V("BARE_CHILD", sku, f"角色 {role} 不得作为独立成品行"))
    if not expanded:
        bad.append(V("CHILD_INVISIBLE", "-", "组合型子件未在展开视图可见（D-112）"))
    return bad


def check_rating_conflict(row: dict, ledger: dict[str, dict]) -> list[V]:
    """电源额定功率落在两源冲突带 (432,460] 内 → 不判定，直接 FAIL。

    为什么不是 flag：冲突带里两个官方值都可能错，取大漏拦、取小误拦。
    与 POWER_UNKNOWN 同类——**拿不到可信值就不放行**，不是「标注一下继续走」。
    """
    bad: list[V] = []
    model = (row.get("电源") or "").strip()
    if not model:
        return bad
    rec = ledger.get(_norm_model(model))
    if not rec or not rec.get("conflict_band"):
        return bad
    lo, hi = (float(x) for x in rec["conflict_band"].strip("()[]").split(","))
    load = float(row.get("负载W") or 0)
    n = int(row.get("电源数") or 1) or 1
    per_psu = load / n            # 单只电源需承担的负载
    if lo < per_psu <= hi:
        bad.append(V("PSU_RATING_CONFLICT", row["机箱"],
                     f"{model} 单只承担 {per_psu:.1f}W，落在冲突带 {rec['conflict_band']}（432 vs 460 两源），不判定"))
    return bad


def check_ledger_alignment(adapters: Path, ledger: dict[str, dict]) -> list[V]:
    """适配表（派生视图）与额定台账（唯一口径）必须一致。

    为什么要机检：这两份文件描述同一批电源，手改任一边就会分叉，
    而分叉后两份都像「有依据」。第 11 轮就出现过适配表 E1-s / 台账 E1 并存。
    """
    if not adapters.is_file() or not ledger:
        return []
    bad: list[V] = []
    with open(adapters, encoding="utf-8-sig", newline="") as f:
        for r in csv.DictReader(f):
            rec = ledger.get(_norm_model(r["电源型号"]))
            if not rec:
                continue
            if str(r.get("证据等级", "")).strip() != str(rec.get("grade", "")).strip():
                bad.append(V("LEDGER_STALE", r["机箱"],
                             f"{r['电源型号']} 适配表等级 {r.get('证据等级')} ≠ 台账 {rec.get('grade')}"))
            if str(r.get("额定W", "")).strip() != str(rec.get("rating_w", "")).strip():
                bad.append(V("LEDGER_STALE", r["机箱"],
                             f"{r['电源型号']} 适配表额定 {r.get('额定W')}W ≠ 台账 {rec.get('rating_w')}W"))
    return bad


def load_ledger(path: Path) -> dict[str, dict]:
    # 必需：缺了 PSU_RATING_CONFLICT 整条判据消失，方案会静默通过（变宽 ⇒ 必需，V11-2）。
    if not path.is_file():
        raise MissingData(f"电源额定台账缺失：{path}（缺了额定冲突判据整体失效，不得当空集）")
    with open(path, encoding="utf-8-sig", newline="") as f:
        return {_norm_model(r["model"]): r for r in csv.DictReader(f)}


# ---------------------------------------------------------------------------
# ① 硬约束过滤（D-223 ①）
# ---------------------------------------------------------------------------
def load_board_ports(path: Path) -> dict[str, dict]:
    if not path.is_file():
        return {}
    out = {}
    with open(path, encoding="utf-8-sig", newline="") as f:
        for r in csv.DictReader(f):
            if r.get("status") == "DONE":
                out[_norm_model(r["board"])] = {"copper": int(r["copper"]),
                                                "fiber": int(r["fiber"])}
    return out


def load_slot_model(path: Path) -> dict[str, dict]:
    """槽位模型表。契约内联优先，为空时跟随 data_file。

    **空表 ≠ 没有槽位**（V11-1）：型号级数据按 R-18 迁到 `.local/` 后，契约里
    `chassis: {}` 只剩一个指针。若这里直接返回空字典，`check_self_consistent`
    会把配置目录里 2697 行全部判成 `SLOT_MODEL_UNKNOWN`——检查器还在红，但红的信息量
    归零：真正把 4 块板插进 3 槽的配置，报出来的错和正常行一模一样。
    所以这里读不到数据必须抛错（调用方转成 FAIL），不得静默当空。
    """
    if not path.is_file():
        raise MissingData(f"槽位契约不存在：{path}")
    doc = load_yaml(path)
    table = doc.get("chassis") or {}
    if not table and doc.get("data_file"):
        alt = path.resolve().parent.parent / str(doc["data_file"])
        if not alt.is_file():
            raise MissingData(
                f"槽位数据缺失：data_file={doc['data_file']} → {alt} 不存在（不得当作无槽位）")
        table = (load_yaml(alt).get("chassis") or {})
    if not table:
        raise MissingData(f"槽位模型为空：{path} 与 data_file 均无 chassis 表")
    return {_norm_model(k): v for k, v in table.items()}


def load_fixed_ports(path: Path) -> dict[str, dict]:
    """机箱固化端口。官网对组合型机箱多写「根据业务卡确定」——那是 0，不是缺失。

    型号级数据属业务数据（R-18 不入库），契约里由 data_file 指向 .local/。
    空表 ≠ 没有固化端口：读不到数据时返回空字典，调用方按「未登记」对待，
    不得据此认定机箱没有固定口（那会把 0 和「没查」混成一件事）。
    """
    if not path.is_file():
        return {}
    data = load_yaml(path)
    table = data.get("chassis_fixed_ports") or {}
    if not table and data.get("data_file"):
        alt = path.resolve().parent.parent / str(data["data_file"])
        if alt.is_file():
            table = (load_yaml(alt).get("chassis_fixed_ports") or {})
    return {_norm_model(k): v for k, v in table.items()}


def aggregate_ports(row: dict, ports: dict[str, dict],
                    fixed: dict[str, dict] | None = None
                    ) -> tuple[int, int, list[str]]:
    """返回 (电口, 光口, 取不到端口数据的板卡)。含机箱固化端口。"""
    copper = fiber = 0
    unknown: list[str] = []
    fx = (fixed or {}).get(_norm_model(row["机箱"]))
    if fx:
        copper += int(fx.get("copper") or 0)
        fiber += int(fx.get("fiber") or 0)
    for name, qty in parse_config_line(row.get("板卡", "")):
        rec = ports.get(_norm_model(name))
        if rec is None:
            unknown.append(name)
            continue
        copper += rec["copper"] * qty
        fiber += rec["fiber"] * qty
    return copper, fiber, unknown


# ---------------------------------------------------------------------------
# ④ exact_match 零整网展开（D-223 ④）
# ---------------------------------------------------------------------------
EXACT_WORDS = ["整网", "全场景", "全场", "大楼", "楼层", "园区", "办公区", "宿舍",
               "教室", "车间", "覆盖", "漫游", "无缝", "无线覆盖", "面积",
               "网关", "核心", "汇聚", "接入", "AC", "三层架构", "双机", "冗余"]
EXPANSION_ROLES = {"gateway", "core_switch", "aggregation_switch", "ap", "ac", "firewall"}


def detect_intent(text: str, known_models: set[str]) -> tuple[str, list[str]]:
    """返回 (intent, 命中的信号)。规则显式，判错能定位到词。"""
    hits: list[str] = []
    exact = network = 0
    for w in EXACT_WORDS:
        if w in text:
            hits.append(f"net:{w}")
            network += 1
    for m in known_models:
        if m and len(m) >= 5 and m.lower() in text.lower():
            hits.append(f"exact:model:{m}")
            exact += 1
            break
    import re
    if re.search(r"\d+\s*(口|端口)", text):
        hits.append("exact:ports")
        exact += 1
    if re.search(r"(一台|1台|单台)", text):
        hits.append("exact:qty")
        exact += 1
    if exact and network:
        return "full_network", hits + ["TIE→需人工确认"]
    if exact:
        return "exact_match", hits
    if network:
        return "full_network", hits
    return "full_network", ["无信号→需人工确认"]


def check_no_expansion(intent: str, plan: list[dict]) -> list[V]:
    """exact_match 下输出不得出现未要求的设备角色。

    plan 每行 {sku, role}；role 属于拓扑角色时才判。
    为什么按角色而不按行数：行数法拦不住「换成带 AC 功能的网关」这种行数不变、性质已扩张的情况。
    """
    bad: list[V] = []
    if intent != "exact_match":
        return bad
    for line in plan:
        role = (line.get("role") or "").strip()
        if role in EXPANSION_ROLES:
            bad.append(V("NETWORK_EXPANSION_ON_EXACT", line.get("sku", "-"),
                         f"exact_match 输出里出现整网角色 {role}"))
    return bad


def load_optical_modules(path: Path) -> dict[str, dict]:
    """光模块速率/系列表（.local/optical-modules.csv，由 build_optical_modules.py 生成）。"""
    out: dict[str, dict] = {}
    if not Path(path).is_file():
        return out
    for r in csv.DictReader(open(path, encoding="utf-8")):
        rate = (r.get("rate") or "").strip().upper().rstrip("G")
        try:
            g = float(rate)
        except ValueError:
            continue
        out[_norm_model(r["model"].strip())] = {"rate_g": g,
                                                "series": (r.get("series") or "").strip()}
    return out


def load_port_profile(path: Path) -> dict[str, dict]:
    """已证最高光口速率 + 光口状态（.local/port-profile.csv）。

    返回 {sku: {"max_rate_g": float|None, "fiber_state": str}}。
    fiber_state=none 表示官方明写「总光口数=0」——**确凿无光口**，不是数据缺失。
    二者混成一个「rate=None」会让「这块板插不了光模块」被报成「不知道能不能插」。
    """
    out: dict[str, dict] = {}
    if not Path(path).is_file():
        return out
    for r in csv.DictReader(open(path, encoding="utf-8")):
        v = (r.get("max_rate_g") or "").strip()
        out[_norm_model(r["model"].strip())] = {
            "max_rate_g": float(v) if v else None,
            "fiber_state": (r.get("fiber_state") or "").strip(),
        }
    return out


def check_optical_rate(plan: list[tuple[str, int]], modules: dict[str, dict],
                       profile: dict[str, float]) -> list[V]:
    """OPTICAL_RATE_OVER / OPTICAL_RATE_UNKNOWN：只判「模块会不会太快」。

    单向上界，理由见 error-codes.yaml 同码说明：官网对光电复用口的档位不可靠，
    某档写「不支持」不代表没有该速率的物理口，所以「模块比上界慢」一律不判。
    上界取**方案内所有已证机型**的最大值——方案里同时有 1G 板和 10G 板时取 10G，
    因为模块只要插进那块 10G 板就是合法的，不能按最慢的板冤枉它。
    """
    mods = [(s, q) for s, q in plan if q > 0 and _norm_model(s) in modules]
    if not mods:
        return []
    tops = [profile[_norm_model(s)]["max_rate_g"] for s, _ in plan
            if _norm_model(s) in profile and profile[_norm_model(s)]["max_rate_g"]]
    top = max(tops) if tops else 0.0
    if top <= 0:
        # 区分「确凿没光口」与「速率没写明」——前者是事实，后者才是不知道
        no_port = [_norm_model(s) for s, _ in plan
                   if _norm_model(s) in profile
                   and profile[_norm_model(s)]["fiber_state"] == "none"]
        if no_port:
            return [V("OPTICAL_RATE_UNKNOWN", mods[0][0],
                      f"所装配机型官方明写无光口（总光口数=0：{', '.join(no_port[:3])}），"
                      f"{sum(q for _, q in mods)} 个光模块无处可插")]
        return [V("OPTICAL_RATE_UNKNOWN", mods[0][0],
                  f"方案含 {len(mods)} 种光模块，但所装配机型没有已证光口速率档位"
                  "（不是没有光口，是速率档位没写明——故不判放行）")]
    bad: list[V] = []
    for sku, _q in mods:
        g = modules[_norm_model(sku)]["rate_g"]
        if g > top:
            bad.append(V("OPTICAL_RATE_OVER", sku,
                         f"模块 {g:g}G 高于方案已证最高光口速率 {top:g}G"))
    return bad


def load_admission(path: Path) -> dict:
    """设备场景准入契约（D-234）。

    必需输入（V11-2 判据）：缺了 LOAD_TYPE_UNSUPPORTED / UPLINK_SCENARIO_UNMET /
    OPTICAL_PEER_* 四码全部消失，专项件会被当普通整机拉进候选——这是「变宽」，不得当空。
    """
    if not Path(path).is_file():
        raise MissingData(f"设备准入契约缺失：{path}（专项件准入与 BIDI 对端判据全部失效）")
    y = load_yaml(Path(path)) or {}
    return {
        "rules": {_norm_model(r.get("sku", "")): r for r in (y.get("rules") or []) if r.get("sku")},
        "pairs": y.get("optical_peer", {}).get("pairs") or [],
    }


# 上联对端类型：机型能力 → 能接受的需求类型。
#   fixed_bidi  = 内置固定波长 BIDI（YS / 光纤收发器），只能点对点对波长
#   pon_or_p2p  = 可分光可普通（MODEL-0163 / 光 AP），两头都能接
#   pon_only    = 只能接 OLT/分光器（当前无机型用到，留位）
# demand 侧取值：pon(P2MP 接 OLT) / ethernet|p2p|bidi(P2P 点对点)。
_PEER_OK: dict[str, set[str]] = {
    "fixed_bidi": {"ethernet", "p2p", "bidi"},
    "pon_or_p2p": {"pon", "ethernet", "p2p", "bidi"},
    "pon_only": {"pon"},
}


# 电口上联路径判别式（V14-1）
# ----------------------------
# 背景：`admission.uplink_media` 是**手写声明**，手写会错——APF2261 就写成了 fiber-only，
# 而 dump 里明明有 `默认LAN/WAN切换口数量 = 1` 与 `光口自动WAN = 支持`，报价单也写明
# 「支持网线上联带PoE供电功能的交换机」。这条 P1 的根因就是「只信声明、不看字段事实」。
#
# 判据（任一成立即存在电口上联路径）：
#   ① 任一「LAN/WAN 切换口数量」类字段 ≥ 1
#   ② 「光口自动WAN」= 支持
#   ③ 「LAN/WAN切换」= 支持 且 有电口
#
# 三种写法必须都收：APF 用 `默认LAN/WAN切换口数量`，EG 网关用 `LAN/WAN切换口数量` + `LAN/WAN切换`。
# 只认第一种就会漏掉 EG 三台（EG105GW-E / EG105GW-X / EG205GW）——那是假阴性，不是没问题。
_COPPER_UPLINK_COUNT_FIELDS = ["默认LAN/WAN切换口数量", "LAN/WAN切换口数量"]
_COPPER_UPLINK_FLAG_FIELDS = ["LAN/WAN切换"]
_AUTO_WAN_FIELDS = ["光口自动WAN"]
_COPPER_PORT_FIELDS = ["千兆电口", "百兆电口", "2.5G电口", "万兆电口", "千兆PoE电口（受电）"]


def _as_int(v) -> int:
    m = re.match(r"^\s*(\d+)\s*$", str(v or ""))
    return int(m.group(1)) if m else 0


def has_copper_uplink(kv: dict) -> tuple[bool, str]:
    """从官网字段判断是否存在电口上联路径。返回 (结论, 依据) 便于写进报错信息。"""
    for k in _COPPER_UPLINK_COUNT_FIELDS:
        if _as_int(kv.get(k)) >= 1:
            return True, f"{k}={kv[k]}"
    for k in _AUTO_WAN_FIELDS:
        if str(kv.get(k) or "").strip() == "支持":
            return True, f"{k}=支持"
    ports = sum(_as_int(kv.get(k)) for k in _COPPER_PORT_FIELDS)
    for k in _COPPER_UPLINK_FLAG_FIELDS:
        if str(kv.get(k) or "").strip() == "支持" and ports >= 1:
            return True, f"{k}=支持 且整机有 {ports} 个电口"
    return False, ""


def _dump_kv(model: str) -> dict:
    """从 `.local/spec-dump` 取某型号的字段表（自测用，命中第一个包含该型号串的文件）。"""
    d = Path(__file__).resolve().parent.parent / ".local" / "spec-dump"
    for f in sorted(d.glob("*.json")):
        try:
            items = (json.load(open(f)).get("data") or {}).get("specItems") or []
        except Exception:
            continue
        if not items or model not in (items[0].get("productModel") or ""):
            continue
        kv: dict[str, str] = {}
        for x in items:
            t = (x.get("title") or "").strip()
            v = (x.get("val") or "").strip()
            if t:
                kv.setdefault(t, v)
        return kv
    return {}


def check_admission_declaration_consistency(adm: dict) -> list[V]:
    """契约自洽：`capability.copper_uplink` 与 `admission.uplink_media` 必须同口径。

    这条防的是「两个字段各说一套」：APF2261 曾同时写 `copper_uplink: 0` 与
    `uplink_media: [fiber]`，两处一起错、单看哪一处都发现不了。有了这条断言，
    以后只要有人只改一处，自测立刻红。
    """
    bad: list[V] = []
    for key, rule in (adm.get("rules") or {}).items():
        cap = rule.get("capability", {}) or {}
        admit_sect = rule.get("admission", {}) or {}
        media = admit_sect.get("uplink_media")
        if media is None:
            continue
        declared = "copper" in {str(x).strip().lower() for x in media}
        physical = int(cap.get("copper_uplink") or 0) >= 1
        if declared != physical:
            bad.append(V(
                "UPLINK_DECLARATION_MISMATCH",
                rule.get("sku") or key,
                f"uplink_media {'含' if declared else '不含'} copper，但 capability.copper_uplink="
                f"{cap.get('copper_uplink')}（{'有' if physical else '无'}电口上联路径）。"
                f"两处必须同口径：以 dump 实测的 copper_uplink 为准",
            ))
    return bad


def check_admission(plan: list[tuple[str, int]], adm: dict,
                    demand: dict | None) -> list[V]:
    """LOAD_TYPE_UNSUPPORTED / UPLINK_SCENARIO_UNMET：这台机器在这个场景下该不该出现。

    与硬约束的区别见 device-admission.yaml 头注：硬约束判「需求提了 X，你不够 X」，
    准入判「需求没提 X 时，你本就不该在这里」。所以 demand 缺槽位时**一律不判**，
    既不默认放行也不默认淘汰——但选型侧不该把这类机型放进常规候选池。
    """
    demand = demand or {}
    load_types = {str(x).strip().lower() for x in (demand.get("load_type") or []) if str(x).strip()}
    load_types.discard("any")
    uplink = str(demand.get("uplink_media") or "").strip().lower()
    peer_need = str(demand.get("uplink_peer_type") or "").strip().lower()
    copper_need = demand.get("copper_ports")

    bad: list[V] = []
    for sku, qty in plan:
        if qty <= 0:
            continue
        rule = adm["rules"].get(_norm_model(sku))
        if not rule:
            continue
        forbid = {str(x).strip().lower() for x in (rule.get("forbid", {}) or {}).get("load_type", [])}
        hit = forbid & load_types
        if hit:
            cap = rule.get("capability", {}) or {}
            bad.append(V("LOAD_TYPE_UNSUPPORTED", sku,
                         f"需求含负载类型 {sorted(hit)}，但该机型下联为 "
                         f"{cap.get('copper_speed', '?')} 口 / {cap.get('poe_ports', '?')} 个 PoE 口，"
                         f"带不动该类负载（官网字段只支持速率事实，'不能带 AP' 为业务规则，见 D-234）"))

        admit = rule.get("admission", {}) or {}
        allow_media = {str(x).strip().lower() for x in (admit.get("uplink_media") or [])}
        # 电口上联以**物理口径**为准：`uplink_media` 是手写声明，手写会错（APF2261 的 P1
        # 就是只信声明造成的）。`capability.copper_uplink >= 1` 说明 dump 里确实有电口上行路径，
        # 即使 uplink_media 漏写了 copper 也不该拦——拦了就是对着一台能接的机器报「接不起来」。
        if uplink == "copper":
            cap0 = rule.get("capability", {}) or {}
            if (allow_media and "copper" not in allow_media
                    and int(cap0.get("copper_uplink") or 0) < 1):
                bad.append(V("UPLINK_SCENARIO_UNMET", sku,
                             f"需求上联介质为 copper，但该机型上联仅 {sorted(allow_media)}"
                             f"（capability.copper_uplink=0，无电口上行，现场接不起来）"))
        elif uplink and allow_media and uplink not in allow_media:
            bad.append(V("UPLINK_SCENARIO_UNMET", sku,
                         f"需求上联介质为 {uplink}，但该机型上联仅 {sorted(allow_media)}"
                         f"（固化单模光口，无电口上行，现场接不起来）"))

        cap_copper = admit.get("max_copper")
        if isinstance(copper_need, int) and isinstance(cap_copper, int) and copper_need > cap_copper:
            bad.append(V("UPLINK_SCENARIO_UNMET", sku,
                         f"需求 {copper_need} 个电口超出该机型承载 {cap_copper} 口（选错档位）"))

        # 上联对端类型：fixed_bidi 的机器接不了 PON，pon_or_p2p 两头都能接。
        # demand 未声明 peer 时一律不判（与 uplink_media 同口径：缺槽位不默认淘汰也不默认放行）。
        cap_peer = str(admit.get("uplink_peer_type") or "").strip().lower()
        if peer_need and peer_need != "any" and cap_peer:
            ok_peers = _PEER_OK.get(cap_peer)
            if ok_peers is not None and peer_need not in ok_peers:
                bad.append(V("UPLINK_SCENARIO_UNMET", sku,
                             f"需求上联对端为 {peer_need}，但该机型上联为 {cap_peer}"
                             f"（固定波长 BIDI 口接不了 PON 侧，见 device-admission.yaml）"))
    return bad


def check_optical_peer(plan: list[tuple[str, int]], adm: dict,
                       peer_facts: dict[str, dict]) -> list[V]:
    """OPTICAL_PEER_DIRECTION_MISMATCH / OPTICAL_PEER_UNVERIFIED：内置单纤 BIDI 对端通不通。

    单纤双向两端必须收发反向。判据在装置级订正——对端是**报价单里的独立 SKU**
    （光模块或光纤收发器），不是同一台机器的另一个端口，所以要看方案里有没有它。

    peer_facts：对端型号 → {tx_nm, rx_nm, grade}；取不到 grade 的按 UNVERIFIED 报 flag，
    不按「报价单写着 1550 发」静默放行为 E1（R-13）。
    """
    present = {_norm_model(s) for s, q in plan if q > 0}
    bad: list[V] = []
    for pair in adm.get("pairs") or []:
        self_sku = _norm_model(str(pair.get("self") or ""))
        if self_sku not in present:
            continue
        declared: set[str] = set()
        for side in ("accepts", "rejects"):
            for peer in pair.get(side) or []:
                psku = _norm_model(str(peer.get("sku") or ""))
                declared.add(psku)
                if psku not in present:
                    continue
                if side == "rejects":
                    bad.append(V("OPTICAL_PEER_DIRECTION_MISMATCH", psku,
                                 f"与 {self_sku} 的固定单模口收发同向"
                                 f"（本端 TX{peer.get('tx_nm')}/RX{peer.get('rx_nm')} 与之相同），"
                                 f"两端都同波长发射，物理上不通"))
                    continue
                facts = peer_facts.get(psku) or {}
                grade = str(facts.get("grade") or peer.get("grade") or "")
                if grade != "E1":
                    # E1s（波长只见于报价单描述）同样不能当阻断证据，也不得静默放行
                    why = "官网参数库无字段，波长仅有报价单线索" if grade == "E1s" else "对端波长取不到官方值"
                    bad.append(V("OPTICAL_PEER_UNVERIFIED", psku,
                                 f"与 {self_sku} 配对，但{why}，方向无法判定，进人工队列"))
        # 该装置在方案里、对端却一个都没配：不判（可能用同型号对打，或对端未登记）
        _ = declared
    return bad


def load_psu_builtin(path: Path) -> dict[str, dict]:
    """官网「无配套电源 / 无内置电源」台账。builtin_psu=false 的行才有阻断力。

    必需输入（V11-2）：缺了 EXTERNAL_PSU_REQUIRED 一条都不会报，4 台工业机的必配性
    防线静默消失——这是「变宽」，所以不得当空表返回。
    """
    if not Path(path).is_file():
        raise MissingData(f"无内置电源台账缺失：{path}（缺了 EXTERNAL_PSU_REQUIRED 判据失效）")
    out: dict[str, dict] = {}
    for r in csv.DictReader(open(path, encoding="utf-8")):
        out[_norm_model(r["sku"].strip())] = {
            "builtin_psu": (r.get("builtin_psu") or "").strip().lower(),
            "spec": (r.get("psu_input_spec") or "").strip(),
            "url": (r.get("source_url") or "").strip(),
        }
    return out


def check_external_psu(plan: list[tuple[str, int]], builtin: dict[str, dict],
                       psu_for: dict[str, set[str]]) -> list[V]:
    """EXTERNAL_PSU_REQUIRED：官网明写「无内置电源」的整机，方案必须带它的候选电源。

    与 MISSING_REQUIRED_CHILD 的分工是刻意的：那条走边的等级（E1s ⇒ flag），
    这条走台账的 E1 事实（⇒ block）。等级决定「能不能拦」，台账决定「算不算数」（D-229）。
    判的是「该机型自己的候选电源」，不是「方案里随便有个电源」——否则给 A 机型配 B 的
    电源也能过，等于把判据换成了「方案里有个 psu 字样的 SKU」。
    """
    bad: list[V] = []
    present = {sku for sku, q in plan if q > 0}
    for sku, qty in plan:
        if qty <= 0:
            continue
        rec = builtin.get(_norm_model(sku))
        if not rec or rec["builtin_psu"] != "false":
            continue
        cands = psu_for.get(_norm_model(sku)) or set()
        if not cands:
            bad.append(V("EXTERNAL_PSU_REQUIRED", sku,
                         "官网写明无内置电源，但边表里没有任何候选电源（建模缺失，不是不用配）"))
        elif not (cands & present):
            bad.append(V("EXTERNAL_PSU_REQUIRED", sku,
                         f"官网写明无内置电源（输入规格 {rec['spec']}），方案未带候选电源 {sorted(cands)}"))
    return bad


def audit_psu_builtin(builtin: dict[str, dict], psu_for: dict[str, set[str]]) -> list[V]:
    """台账 ↔ 边表闭环：台账说「无内置电源」的机型，边表必须有候选电源。

    这一条不看方案，只看两张表对不对得上，所以能进 M0 门禁；它抓的是「加了机型忘了建边」。
    """
    bad: list[V] = []
    for sku, rec in sorted(builtin.items()):
        if rec["builtin_psu"] != "false":
            continue
        if not (psu_for.get(sku) or set()):
            bad.append(V("EXTERNAL_PSU_REQUIRED", sku, "台账标 false 但边表无候选电源"))
    return bad


def check_plan_ports(plan: list[tuple[str, int]], chassis: str, demand: dict,
                     ports: dict[str, dict], fixed: dict[str, dict],
                     slots: dict[str, dict]) -> list[V]:
    """PORT_MISMATCH：装配好的方案端口是否够、板卡是否超位、光模块是否超光口。

    这是**选型之后**的判定，与 hard_filter（选型之前筛候选）分开：
    过滤漏一个还能被这里拦住，但反过来不行——过滤阶段没有方案，判不了。
    """
    bad: list[V] = []
    s = slots.get(_norm_model(chassis))
    fx = fixed.get(_norm_model(chassis)) or {"copper": 0, "fiber": 0}
    copper, fiber = int(fx.get("copper") or 0), int(fx.get("fiber") or 0)
    n_boards = 0
    n_modules = 0
    for sku, qty in plan:
        rec = ports.get(_norm_model(sku))
        if rec is None:
            continue
        n_boards += qty
        copper += rec["copper"] * qty
        fiber += rec["fiber"] * qty
    need_c, need_f = demand.get("copper_ports") or 0, demand.get("fiber_ports") or 0
    if copper < need_c:
        bad.append(V("PORT_MISMATCH", chassis, f"电口 {copper} < 需求 {need_c}"))
    if fiber < need_f:
        bad.append(V("PORT_MISMATCH", chassis, f"光口 {fiber} < 需求 {need_f}"))
    need_mod = demand.get("optical_modules") or 0
    if need_mod > fiber:
        bad.append(V("PORT_MISMATCH", chassis,
                     f"光模块 {need_mod} > 光口 {fiber}（光模块数不得超过可用光口）"))
    if s and n_boards > s["board_positions"]:
        bad.append(V("PORT_MISMATCH", chassis,
                     f"板卡 {n_boards} 张 > 板位 {s['board_positions']}"))
    return bad


def hard_filter(demand: dict, catalog_rows: list[dict], ports: dict[str, dict],
                roles: dict[str, str], fixed: dict[str, dict] | None = None
                ) -> tuple[list[dict], dict]:
    """按 hard 槽位过滤候选配置。返回 (候选, 统计)。"""
    need_c = demand.get("copper_ports") or 0
    need_f = demand.get("fiber_ports") or 0
    stats = {"seen": 0, "unknown_ports": 0, "rejected_ports": 0, "rejected_role": 0}
    out: list[dict] = []
    for row in catalog_rows:
        stats["seen"] += 1
        if roles.get(_norm_model(row["机箱"])) != "finished":
            stats["rejected_role"] += 1
            continue
        c, f, unknown = aggregate_ports(row, ports, fixed)
        if unknown:
            stats["unknown_ports"] += 1
            continue
        if c < need_c or f < need_f:
            stats["rejected_ports"] += 1
            continue
        out.append(row)
    return out, stats


# 已知答案的需求集：答案由官网板卡端口表独立算出，不由过滤逻辑反推。
HARD_FILTER_CASES = [
    {"id": "F1", "demand": {"copper_ports": 24, "fiber_ports": 2},
     "expect_nonempty": True, "why": "24 电 + 2 光：单板 24GT2XS 一类即可满足"},
    {"id": "F2", "demand": {"copper_ports": 48, "fiber_ports": 18},
     "expect_nonempty": True, "why": "需多板叠加，验聚合口径不是只看单板"},
    {"id": "F3", "demand": {"copper_ports": 5000, "fiber_ports": 0},
     "expect_nonempty": False, "why": "远超产品库上限 → 必须返回空，不许凑一个出来"},
    {"id": "F4", "demand": {"copper_ports": 0, "fiber_ports": 400},
     "expect_nonempty": False, "why": "纯光口极端需求 → 同样必须为空"},
]


def check_hard_filter(catalog: Path, board_ports: Path, roles_csv: Path,
                      slot_model: Path | None = None) -> tuple[list[str], dict]:
    """① 的两条断言：① 输出全部满足硬约束；② 收紧约束后原候选必须被淘汰。"""
    ports = load_board_ports(board_ports)
    fixed = load_fixed_ports(slot_model) if slot_model else {}
    if not ports:
        return ["端口表缺失，无法过滤（不是通过）"], {}
    rows = list(csv.DictReader(open(catalog, encoding="utf-8-sig")))
    roles = {_norm_model(r["产品型号"]): (r.get("建议角色") or "").strip()
             for r in csv.DictReader(open(roles_csv, encoding="utf-8-sig"))}
    problems: list[str] = []
    info: dict = {}
    for case in HARD_FILTER_CASES:
        picked, st = hard_filter(case["demand"], rows, ports, roles, fixed)
        info[case["id"]] = {"n": len(picked), "stats": st}
        if case["expect_nonempty"] and not picked:
            problems.append(f"{case['id']} 期望有解却为空（过滤过严或端口表缺口）")
        if not case["expect_nonempty"] and picked:
            problems.append(f"{case['id']} 期望为空却有 {len(picked)} 解（过滤失效）")
        # 断言 1：每个解都必须真的满足硬约束（不信任过滤函数自己的判断）
        need_c = case["demand"].get("copper_ports", 0)
        need_f = case["demand"].get("fiber_ports", 0)
        for r in picked:
            c, f, unknown = aggregate_ports(r, ports, fixed)
            if unknown or c < need_c or f < need_f:
                problems.append(f"{case['id']} 放行了不满足的配置：{r['机箱']} {c}/{f}")
                break
    # 断言 2：收紧 1 个电口后，原解必须减少（证明过滤对约束敏感，不是恒真）
    base, _ = hard_filter({"copper_ports": 24, "fiber_ports": 2}, rows, ports, roles, fixed)
    tight, _ = hard_filter({"copper_ports": 25, "fiber_ports": 2}, rows, ports, roles, fixed)
    info["tighten"] = {"base": len(base), "tight": len(tight)}
    if not (len(tight) < len(base)):
        problems.append(f"收紧电口 24→25 未减少解（{len(base)}→{len(tight)}），过滤对约束不敏感")
    return problems, info


def audit_catalog(catalog: Path, slot_model: Path, edges: Path, roles_csv: Path,
                  ledger_csv: Path | None = None) -> tuple[list[V], dict]:
    slots = load_slot_model(slot_model)
    ledger = load_ledger(ledger_csv) if ledger_csv else {}
    adapters = ledger_csv.parent / "psu-adapters.csv" if ledger_csv else None
    stale = check_ledger_alignment(adapters, ledger) if adapters else []

    psu_set: dict[str, set[str]] = {}
    engine_set: dict[str, set[str]] = {}
    with open(edges, encoding="utf-8-sig", newline="") as f:
        for e in csv.DictReader(f):
            rel = e["relation"]
            if rel in ("requires", "power_for") and (e.get("part_kind") == "psu"):
                psu_set.setdefault(_norm_model(e["parent_sku"]), set()).add(_norm_model(e["child_sku"]))
            if rel == "engine_for":
                engine_set.setdefault(_norm_model(e["parent_sku"]), set()).add(_norm_model(e["child_sku"]))

    # 必需（V11-2）：角色表缺了会把 2697 行全按 unknown 判，零整机检查形同虚设。
    if not roles_csv.is_file():
        raise MissingData(f"角色表缺失：{roles_csv}（缺了 ③ 零整机检查整体失效）")
    roles: dict[str, str] = {}
    with open(roles_csv, encoding="utf-8-sig", newline="") as f:
        for r in csv.DictReader(f):
            roles[_norm_model(r["产品型号"])] = (r.get("建议角色") or "").strip()

    bad: list[V] = []
    rows = 0
    with open(catalog, encoding="utf-8-sig", newline="") as f:
        for row in csv.DictReader(f):
            rows += 1
            ch = _norm_model(row["机箱"])
            bad += check_self_consistent(row, slots, psu_set.get(ch, set()),
                                         engine_set.get(ch, set()))
            bad += check_rating_conflict(row, ledger)
            # ③ 用同一行展开后的子件当交付行，验「零整机」
            lines = [(ch, roles.get(ch, "unknown"))]
            for name, _q in parse_config_line(row.get("板卡", "")):
                lines.append((_norm_model(name), roles.get(_norm_model(name), "unknown")))
            if (row.get("引擎") or "").strip():
                lines.append((_norm_model(row["引擎"]), roles.get(_norm_model(row["引擎"]), "unknown")))
            if (row.get("电源") or "").strip():
                lines.append((_norm_model(row["电源"]), roles.get(_norm_model(row["电源"]), "unknown")))
            # 只有「独立交付行」才受 ③ 约束；组合内子件本就允许存在。
            # 所以这里只验整机行本身是不是 finished。
            bad += [v for v in check_role_zero(lines[:1], roles) if v.code in ("BARE_CHILD", "BUNDLE_LEAK")]
    bad += stale
    # 必配性闭环：台账说「无内置电源」的机型，边表必须有候选电源（不看方案，能进 M0）
    builtin = load_psu_builtin(Path(".local/psu-builtin.csv"))
    bad += audit_psu_builtin(builtin, psu_set)
    stats = {"rows": rows, "psu_sets": len(psu_set), "engine_sets": len(engine_set),
             "roles": len(roles), "ledger": len(ledger), "stale": len(stale),
             "builtin": len(builtin)}
    return bad, stats


def self_test() -> int:
    slots = {"CH-A": {"business_slots": 3, "engine_slots": 0, "board_positions": 3,
                      "psu_slots": 2, "mainboard_in_slot1": True},
             "CH-B": {"business_slots": 6, "engine_slots": 2, "board_positions": 6,
                      "psu_slots": 4, "mainboard_in_slot1": False}}
    PS = {"PSU-1", "PSU-2"}
    ES = {"ENG-1"}

    def row(**kw):
        base = {"机箱": "CH-A", "引擎": "", "引擎数": "0", "板卡": "B1×1",
                "电源": "PSU-1", "电源数": "1"}
        base.update({k: str(v) for k, v in kw.items()})
        return base

    fails = 0
    # T1 正常配置不报
    bad = check_self_consistent(row(), slots, PS, ES)
    ok = bad == []
    print(f"  {'PASS' if ok else 'FAIL'}  P01 三槽满配 → 不报（实得 {len(bad)}）")
    fails += 0 if ok else 1
    # T2 空机箱
    bad = check_self_consistent(row(板卡=""), slots, PS, ES)
    ok = {v.code for v in bad} >= {"EMPTY_CHASSIS", "SLOT1_EMPTY"}
    print(f"  {'PASS' if ok else 'FAIL'}  P02 空机箱 → EMPTY_CHASSIS+SLOT1_EMPTY（{ {v.code for v in bad} }）")
    fails += 0 if ok else 1
    # T3 超板位
    bad = check_self_consistent(row(板卡="B1×3+B2×1"), slots, PS, ES)
    ok = any(v.code == "SLOT_OVERFLOW" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P03 4 张板 / 3 位 → SLOT_OVERFLOW")
    fails += 0 if ok else 1
    # T4 无引擎槽却配引擎（主控由业务板兼任，不得要求也不需要引擎卡）
    bad = check_self_consistent(row(引擎="ENG-1", 引擎数=1), slots, PS, ES)
    ok = any(v.code == "ENGINE_NOT_ADAPTED" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P04 引擎槽=0 却配引擎 → ENGINE_NOT_ADAPTED")
    fails += 0 if ok else 1
    # T5 有槽未配
    bad = check_self_consistent(row(机箱="CH-B", 板卡="B1×6"), slots, PS, ES)
    ok = any(v.code == "MISSING_ENGINE" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P05 引擎槽=2 未配 → MISSING_ENGINE")
    fails += 0 if ok else 1
    # T6 冗余 1 张合法
    bad = check_self_consistent(row(机箱="CH-B", 板卡="B1×6", 引擎="ENG-1", 引擎数=1), slots, PS, ES)
    ok = not any(v.code == "MISSING_ENGINE" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P06 2 槽只配 1 张 → 合法（不报 MISSING_ENGINE）")
    fails += 0 if ok else 1
    # T7 电源不在适配集
    bad = check_self_consistent(row(电源="PSU-X"), slots, PS, ES)
    ok = any(v.code == "PSU_NOT_IN_SET" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P07 非适配电源 → PSU_NOT_IN_SET")
    fails += 0 if ok else 1
    # T8 电源超槽
    bad = check_self_consistent(row(电源="PSU-1", 电源数=3), slots, PS, ES)
    ok = any(v.code == "PSU_OVERFLOW" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P08 3 只电源 / 2 槽 → PSU_OVERFLOW")
    fails += 0 if ok else 1
    # T9 混型
    bad = check_self_consistent(row(电源="PSU-1+PSU-2", 电源数=2), slots, PS, ES)
    ok = any(v.code == "PSU_MIXED_MODEL" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P09 两电源混型 → PSU_MIXED_MODEL")
    fails += 0 if ok else 1
    # T10 未知机箱不得静默放过
    bad = check_self_consistent(row(机箱="CH-GHOST"), slots, PS, ES)
    ok = any(v.code == "SLOT_MODEL_UNKNOWN" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P10 未登记机箱 → SLOT_MODEL_UNKNOWN（不静默放过）")
    fails += 0 if ok else 1
    # T11 零整机：板卡当独立行必须报
    bad = check_role_zero([("BOARD-1", "subassembly-board")], {})
    ok = any(v.code == "BARE_CHILD" for v in bad)
    print(f"  {'PASS' if ok else 'FAIL'}  P11 板卡作独立行 → BARE_CHILD")
    fails += 0 if ok else 1
    # T12 finished 不报；unknown 要报
    ok = check_role_zero([("CH-A", "finished")], {}) == [] and \
        any(v.code == "BARE_CHILD" for v in check_role_zero([("X", "unknown")], {}))
    print(f"  {'PASS' if ok else 'FAIL'}  P12 finished 放过 / unknown 拦截")
    fails += 0 if ok else 1
    # T13 子件不可见
    ok = any(v.code == "CHILD_INVISIBLE" for v in check_role_zero([("CH-A", "finished")], {}, expanded=False))
    print(f"  {'PASS' if ok else 'FAIL'}  P13 子件未展开可见 → CHILD_INVISIBLE")
    fails += 0 if ok else 1
    # T14 冲突带：460 类电源单只承担 440W → 必报（不判定）
    led = {"PSU-460": {"conflict_band": "(432,460]"}}
    got = check_rating_conflict({"机箱": "CH-A", "电源": "PSU-460", "电源数": "1", "负载W": "440"}, led)
    ok = len(got) == 1 and got[0].code == "PSU_RATING_CONFLICT"
    print(f"  {'PASS' if ok else 'FAIL'}  P14 单只 440W 落在 (432,460] → PSU_RATING_CONFLICT")
    fails += 0 if ok else 1
    # T15 冲突带外不报（320W 挡得住，432W 挡不住，只在带内拦）
    ok = (check_rating_conflict({"机箱": "CH-A", "电源": "PSU-460", "电源数": "1", "负载W": "320"}, led) == []
          and check_rating_conflict({"机箱": "CH-A", "电源": "PSU-460", "电源数": "1", "负载W": "500"}, led) == [])
    print(f"  {'PASS' if ok else 'FAIL'}  P15 带外（320 / 500W）不报，只拦带内")
    fails += 0 if ok else 1
    # T16~T19 PORT_MISMATCH（选型后判定）
    PORTS = {"B24": {"copper": 24, "fiber": 2}, "B48": {"copper": 48, "fiber": 2}}
    FX = {"CH-A": {"copper": 0, "fiber": 8}}
    SL = {"CH-A": {"business_slots": 3, "engine_slots": 0, "board_positions": 3,
                   "psu_slots": 2, "mainboard_in_slot1": True}}
    ok = check_plan_ports([("B24", 1)], "CH-A", {"copper_ports": 24, "fiber_ports": 8},
                          PORTS, FX, SL) == []
    print(f"  {'PASS' if ok else 'FAIL'}  P16 端口刚好够（含机箱固化 8 光口）→ 不报")
    fails += 0 if ok else 1
    ok = any(v.code == "PORT_MISMATCH" and "电口" in v.detail
             for v in check_plan_ports([("B24", 1)], "CH-A", {"copper_ports": 25}, PORTS, FX, SL))
    print(f"  {'PASS' if ok else 'FAIL'}  P17 电口差 1 → PORT_MISMATCH")
    fails += 0 if ok else 1
    ok = any("光模块" in v.detail for v in check_plan_ports(
        [("B24", 1)], "CH-A", {"optical_modules": 11}, PORTS, FX, SL))
    print(f"  {'PASS' if ok else 'FAIL'}  P18 光模块 11 > 光口 10（固化 8 + 板卡 2）→ PORT_MISMATCH")
    fails += 0 if ok else 1
    ok = any("板位" in v.detail for v in check_plan_ports(
        [("B24", 4)], "CH-A", {}, PORTS, FX, SL))
    print(f"  {'PASS' if ok else 'FAIL'}  P19 4 张板 / 3 位 → PORT_MISMATCH")
    fails += 0 if ok else 1
    # T20~T23 ④ 意图判定与零整网展开
    MODELS = {"MODEL-0537", "MODEL-0411"}
    ok = detect_intent("要一台 48 口的千兆交换机", MODELS)[0] == "exact_match"
    print(f"  {'PASS' if ok else 'FAIL'}  P20 参数型单机需求 → exact_match")
    fails += 0 if ok else 1
    ok = detect_intent("整栋楼 200 个终端，要无缝漫游，核心汇聚都要", MODELS)[0] == "full_network"
    print(f"  {'PASS' if ok else 'FAIL'}  P21 场景规模描述 → full_network")
    ok2 = detect_intent("整栋楼 200 个终端", MODELS)[0] == "full_network"
    ok = ok and ok2
    fails += 0 if ok else 1
    # 冲突必须判 network 并标注，不许静默按 exact
    it, hits = detect_intent("要一台 48 口交换机，整栋楼覆盖", MODELS)
    ok = it == "full_network" and any("TIE" in h for h in hits)
    print(f"  {'PASS' if ok else 'FAIL'}  P22 exact/network 信号冲突 → full_network + 标注人工确认")
    fails += 0 if ok else 1
    ok = (check_no_expansion("exact_match", [{"sku": "SW", "role": "switch"}]) == []
          and len(check_no_expansion("exact_match", [{"sku": "SW", "role": "switch"},
                                                     {"sku": "AC", "role": "ac"}])) == 1
          and check_no_expansion("full_network", [{"sku": "AC", "role": "ac"}]) == [])
    print(f"  {'PASS' if ok else 'FAIL'}  P23 exact 加 AC 拦住 / network 放行（差分可观测）")
    fails += 0 if ok else 1
    # T24~T26 外部电源必配（台账 E1 → block；与 E1s 边的 flag 分权）
    BUILTIN = {"MODEL-0234": {"builtin_psu": "false", "spec": "46~57V DC/2.2A", "url": "u"},
               "SW-A": {"builtin_psu": "true", "spec": "", "url": "u"}}
    PSUFOR = {"MODEL-0234": {"PA-120", "PA-240"}, "SW-A": set()}
    v = check_external_psu([("MODEL-0234", 1)], BUILTIN, PSUFOR)
    ok = len(v) == 1 and v[0].code == "EXTERNAL_PSU_REQUIRED"
    print(f"  {'PASS' if ok else 'FAIL'}  P24 无内置电源机型裸配 → EXTERNAL_PSU_REQUIRED")
    fails += 0 if ok else 1
    ok = check_external_psu([("MODEL-0234", 1), ("PA-120", 1)], BUILTIN, PSUFOR) == []
    print(f"  {'PASS' if ok else 'FAIL'}  P25 带上候选电源 → 放行")
    fails += 0 if ok else 1
    # 鉴别力：配了**别的**电源、以及本就含电源的机型，两种都不许被这条误伤/漏放
    ok = (len(check_external_psu([("MODEL-0234", 1), ("PA-999", 1)], BUILTIN, PSUFOR)) == 1
          and check_external_psu([("SW-A", 1)], BUILTIN, PSUFOR) == []
          and len(audit_psu_builtin(BUILTIN, {"SW-A": set()})) == 1)
    print(f"  {'PASS' if ok else 'FAIL'}  P26 配错电源仍拦 / 含电源机型不误伤 / 台账有边表无 → 报")
    fails += 0 if ok else 1
    # T27~T29 光模块速率单向判定（只判太快；拿不到上界不判放行）
    OPT = {"MOD-10G": {"rate_g": 10.0, "series": "general"},
           "MOD-1G": {"rate_g": 1.0, "series": "general"}}
    PROF = {"BRD-1G": {"max_rate_g": 1.0, "fiber_state": "known"},
            "BRD-10G": {"max_rate_g": 10.0, "fiber_state": "known"},
            "BRD-NOFIBER": {"max_rate_g": None, "fiber_state": "none"}}
    v = check_optical_rate([("BRD-1G", 1), ("MOD-10G", 2)], OPT, PROF)
    ok = len(v) == 1 and v[0].code == "OPTICAL_RATE_OVER"
    print(f"  {'PASS' if ok else 'FAIL'}  P27 10G 模块配 1G 板 → OPTICAL_RATE_OVER")
    fails += 0 if ok else 1
    ok = (check_optical_rate([("BRD-10G", 1), ("MOD-1G", 2)], OPT, PROF) == []
          and check_optical_rate([("BRD-1G", 1), ("BRD-10G", 1), ("MOD-10G", 2)], OPT, PROF) == [])
    print(f"  {'PASS' if ok else 'FAIL'}  P28 模块比上界慢 → 不判 / 上界取方案内最大值 → 不误伤")
    fails += 0 if ok else 1
    v = check_optical_rate([("CH-X", 1), ("MOD-10G", 2)], OPT, PROF)
    ok = len(v) == 1 and v[0].code == "OPTICAL_RATE_UNKNOWN"
    # 明写无光口的机型要说「无处可插」，不能说成「速率不知道」
    v2 = check_optical_rate([("BRD-NOFIBER", 1), ("MOD-10G", 2)], OPT, PROF)
    ok = ok and len(v2) == 1 and "无处可插" in v2[0].detail
    print(f"  {'PASS' if ok else 'FAIL'}  P29 无已证速率上界 → UNKNOWN（不是放行）；确凿无光口 → 文案点明无处可插")
    fails += 0 if ok else 1
    # T30~T36 设备场景准入（D-234）：专项件该不该进候选、BIDI 对端通不通
    ADM = {
        "rules": {
            _norm_model("MODEL-0628"): {
                "sku": "MODEL-0628",
                "capability": {"copper_speed": "100M", "poe_ports": 2},
                "admission": {"load_type": ["camera"], "requires_upstream_poe": True},
                "forbid": {"load_type": ["ap", "wireless"]},
            },
            _norm_model("MODEL-0629"): {
                "sku": "MODEL-0629",
                "capability": {"copper_ports": 4},
                "admission": {"uplink_media": ["fiber"], "max_copper": 4},
                "forbid": {},
            },
        },
        "pairs": [{
            "self": "MODEL-0629",
            "accepts": [{"sku": "MODEL-0400", "tx_nm": 1550, "rx_nm": 1310, "grade": "E1"},
                        {"sku": "MODEL-0113", "tx_nm": 1550, "rx_nm": 1310, "grade": "E1s"}],
            "rejects": [{"sku": "MODEL-0401", "tx_nm": 1310, "rx_nm": 1550}],
        }],
    }
    v = check_admission([("MODEL-0628", 1)], ADM, {"load_type": ["ap"]})
    ok = len(v) == 1 and v[0].code == "LOAD_TYPE_UNSUPPORTED"
    print(f"  {'PASS' if ok else 'FAIL'}  P30 百兆 PoE 机承接 AP → LOAD_TYPE_UNSUPPORTED")
    fails += 0 if ok else 1
    ok = (check_admission([("MODEL-0628", 1)], ADM, {"load_type": ["camera"]}) == []
          and check_admission([("MODEL-0628", 1)], ADM, {}) == [])
    print(f"  {'PASS' if ok else 'FAIL'}  P31 明确摄像头 / 未声明负载 → 均不报（不默认当摄像头也不默认放行）")
    fails += 0 if ok else 1
    v = check_admission([("MODEL-0629", 1)], ADM, {"uplink_media": "copper"})
    ok = len(v) == 1 and v[0].code == "UPLINK_SCENARIO_UNMET"
    print(f"  {'PASS' if ok else 'FAIL'}  P32 固定光口上联却要求电口上行 → UPLINK_SCENARIO_UNMET")
    fails += 0 if ok else 1
    ok = (check_admission([("MODEL-0629", 1)], ADM,
                          {"uplink_media": "fiber", "copper_ports": 4}) == []
          and len(check_admission([("MODEL-0629", 1)], ADM,
                                  {"uplink_media": "fiber", "copper_ports": 6})) == 1)
    print(f"  {'PASS' if ok else 'FAIL'}  P33 光纤上行 4 口 → 合法；6 口 → 超出承载（选错档位）")
    fails += 0 if ok else 1
    PF = {"FC11G-3A": {"tx_nm": 1550, "rx_nm": 1310, "grade": "E1"},
          "MODEL-0113": {"tx_nm": 1550, "rx_nm": 1310, "grade": "E1s"}}
    v = check_optical_peer([("MODEL-0629", 1), ("MODEL-0401", 1)], ADM, PF)
    ok = len(v) == 1 and v[0].code == "OPTICAL_PEER_DIRECTION_MISMATCH"
    print(f"  {'PASS' if ok else 'FAIL'}  P34 内置 1310 口配同向 3B → OPTICAL_PEER_DIRECTION_MISMATCH（接上不通）")
    fails += 0 if ok else 1
    ok = check_optical_peer([("MODEL-0629", 1), ("MODEL-0400", 1)], ADM, PF) == []
    print(f"  {'PASS' if ok else 'FAIL'}  P35 配反向 3A → 不报（收发互补）")
    fails += 0 if ok else 1
    v = check_optical_peer([("MODEL-0629", 1), ("MODEL-0113", 1)], ADM,
                           {"MODEL-0113": {"tx_nm": 1550, "rx_nm": 1310, "grade": ""}})
    ok = len(v) == 1 and v[0].code == "OPTICAL_PEER_UNVERIFIED"
    print(f"  {'PASS' if ok else 'FAIL'}  P36 对端官网无字段 → OPTICAL_PEER_UNVERIFIED flag（不静默放行）")
    fails += 0 if ok else 1
    v = check_optical_peer([("MODEL-0629", 1), ("MODEL-0113", 1)], ADM, {})
    ok = len(v) == 1 and v[0].code == "OPTICAL_PEER_UNVERIFIED" and "报价单线索" in v[0].detail
    print(f"  {'PASS' if ok else 'FAIL'}  P37 对端只有报价单波长（E1s）→ 仍报 flag，不升 E1 放行")
    fails += 0 if ok else 1
    # P38~P41 上联对端类型（uplink_peer_type）：混合型判定的鉴别力
    # 这四条要同时成立才说明「pon_or_p2p 真的生效且没变成一刀切」：
    #   fixed_bidi 拦 PON、放以太；pon_or_p2p 两头都放。
    # 这四条**不用上面的内联 ADM**，改用真实契约文件：要验的是「yaml 里字段真写了 + 代码真读了」，
    # 拿手搓字典测只能证明逻辑本身，证明不了契约落盘。
    REAL_ADM = load_admission(Path(__file__).resolve().parent.parent / "contracts" / "device-admission.yaml")
    v = check_admission([("MODEL-0629", 1)], REAL_ADM, {"uplink_peer_type": "pon"})
    ok = len(v) == 1 and v[0].code == "UPLINK_SCENARIO_UNMET"
    print(f"  {'PASS' if ok else 'FAIL'}  P38 固定 BIDI 机型接 PON 侧 → UPLINK_SCENARIO_UNMET（波长段对不上）")
    fails += 0 if ok else 1
    ok = check_admission([("MODEL-0629", 1)], REAL_ADM, {"uplink_peer_type": "ethernet"}) == []
    print(f"  {'PASS' if ok else 'FAIL'}  P39 固定 BIDI 机型接以太点对点 → 不报（本来就能接）")
    fails += 0 if ok else 1
    ok = check_admission([("MODEL-0421", 1)], REAL_ADM, {"uplink_peer_type": "pon"}) == []
    print(f"  {'PASS' if ok else 'FAIL'}  P40 混合型接 PON 侧 → 不报（普通端口模式=支持 不排除分光用法）")
    fails += 0 if ok else 1
    ok = check_admission([("MODEL-0421", 1)], REAL_ADM, {"uplink_peer_type": "ethernet"}) == []
    print(f"  {'PASS' if ok else 'FAIL'}  P41 混合型接以太点对点 → 不报（判成「只能接 OLT」就是这里红）")
    fails += 0 if ok else 1
    # P42~P43 电口上联路径：fiber-only 与「可光可电」的鉴别力（V12-1）
    # 这两条是要把 APF2261 与 APF1261 分开：前者 LAN/WAN 切换口=1 且 光口自动WAN=支持，
    # 后者两项都不支持、受电类型也无 PoE 以太网供电。判据写在 device-admission.yaml
    # 的 caveat 里：默认LAN/WAN切换口数量 >= 1 或 光口自动WAN=支持 即存在电口上联路径。
    v = check_admission([("MODEL-0280(MG)", 1)], REAL_ADM, {"uplink_media": "copper"})
    ok = v == []
    print(f"  {'PASS' if ok else 'FAIL'}  P42 APF2261 接电口上联 → 不报（LAN/WAN切换口=1，能网线上联）")
    fails += 0 if ok else 1
    v = check_admission([("MODEL-0279(MG)", 1)], REAL_ADM, {"uplink_media": "copper"})
    ok = len(v) == 1 and v[0].code == "UPLINK_SCENARIO_UNMET"
    print(f"  {'PASS' if ok else 'FAIL'}  P43 APF1261 接电口上联 → UPLINK_SCENARIO_UNMET（fiber-only，电口全是下联）")
    fails += 0 if ok else 1
    # P44~P47 电口上联判别式落地（V14-1）：从「文档里的一句话」变成「能改坏即红的检查」
    #   P44 声明漏写不误拦（物理口径优先）
    #   P45 别名覆盖（EG 网关用另一套字段名）
    #   P46 真实契约 0 条不一致
    #   P47 只改一处就红（防止「两个字段各说一套」）
    adm_decl_missing = copy.deepcopy(REAL_ADM)
    for r in adm_decl_missing["rules"].values():
        if (r.get("sku") or "") == "MODEL-0280(MG)":
            r["admission"]["uplink_media"] = ["fiber"]
    v = check_admission([("MODEL-0280(MG)", 1)], adm_decl_missing, {"uplink_media": "copper"})
    ok = v == []
    print(f"  {'PASS' if ok else 'FAIL'}  P44 声明漏写 copper 但 copper_uplink=1 → 不误拦（物理口径优先）")
    fails += 0 if ok else 1
    eg_kv = _dump_kv("MODEL-0312")
    hit_eg, why_eg = has_copper_uplink(eg_kv)
    ok = bool(eg_kv) and hit_eg and "LAN/WAN切换口数量" in why_eg
    print(f"  {'PASS' if ok else 'FAIL'}  P45 EG 网关用 LAN/WAN切换口数量 → 别名覆盖（只认『默认』前缀会漏）")
    fails += 0 if ok else 1
    ok = check_admission_declaration_consistency(REAL_ADM) == []
    print(f"  {'PASS' if ok else 'FAIL'}  P46 真实契约 uplink_media 与 copper_uplink 同口径 → 0 条不一致")
    fails += 0 if ok else 1
    adm_half = copy.deepcopy(REAL_ADM)
    for r in adm_half["rules"].values():
        if (r.get("sku") or "") == "MODEL-0280(MG)":
            r["capability"]["copper_uplink"] = 0
    bad_half = check_admission_declaration_consistency(adm_half)
    ok = any(x.code == "UPLINK_DECLARATION_MISMATCH" for x in bad_half)
    print(f"  {'PASS' if ok else 'FAIL'}  P47 只改 copper_uplink 不改 uplink_media → UPLINK_DECLARATION_MISMATCH（改坏即红）")
    fails += 0 if ok else 1
    print(f"self-test: {47 - fails}/47 passed")
    return 0 if fails == 0 else 1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--catalog")
    ap.add_argument("--slot-model", default="contracts/slot-model.yaml")
    ap.add_argument("--edges")
    ap.add_argument("--roles")
    ap.add_argument("--admission-plan",
                    help="方案清单，如 'MODEL-0628×1+MODEL-0401×1'；给出则跑准入 + BIDI 对端判定")
    ap.add_argument("--demand", default="{}",
                    help='需求 JSON，如 {"load_type":["ap"],"uplink_media":"copper","copper_ports":6}')
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not (a.catalog and a.edges and a.roles):
        print("用法：--catalog / --edges / --roles 同时给；或 --self-test", file=sys.stderr)
        return 2
    # 电源额定台账改成必需（V11-2）：原写法「不存在就传 None」会让额定冲突判据整条消失。
    try:
        bad, stats = audit_catalog(Path(a.catalog), Path(a.slot_model),
                                   Path(a.edges), Path(a.roles),
                                   Path(".local/psu-rating-ledger.csv"))
        adm = load_admission(Path("contracts/device-admission.yaml"))
    except MissingData as exc:
        print(f"FAIL（输入缺失）：{exc}", file=sys.stderr)
        return 2
    print(f"枚举目录 {stats['rows']} 行；电源适配集 {stats['psu_sets']} 台；"
          f"引擎适配集 {stats['engine_sets']} 台；角色 {stats['roles']} 条；"
          f"无内置电源台账 {stats['builtin']} 台")
    if bad:
        print(f"  ② 自洽 / ③ 零整机：违反 {len(bad)} 条")
        for v in bad[:20]:
            print(f"    {v!r}")
        if len(bad) > 20:
            print(f"    ...（另有 {len(bad) - 20} 条）")
    else:
        print("  ② 自洽 / ③ 零整机：违反 0 条")
    # ① / ④ 不在这条入口判：它们要需求文本 / 方案，给不出就明说「不判」，不写 PASS。
    # （原本文案写「未建」已过期——第 12 / 13 轮已实现，见 --hard-filter 与自测 P20-P23。）
    print("  ① 硬约束过滤 / ④ 零整网展开：本入口不判（由 hard_filter / detect_intent 入口单独跑）")

    # 设备场景准入（D-234）：只判「需求明说了条件」的部分；没给需求就明说不判，不写 PASS。
    if a.admission_plan:
        import json
        plan = parse_config_line(a.admission_plan)
        demand = json.loads(a.demand or "{}")
        adm_bad = check_admission(plan, adm, demand) + check_optical_peer(plan, adm, {})
        print(f"  准入（{len(plan)} 项 / 需求 {demand or '未给'}）：违反 {len(adm_bad)} 条")
        for v in adm_bad:
            print(f"    {v!r}")
        bad = list(bad) + adm_bad
    else:
        print(f"  准入：契约已载 {len(adm['rules'])} 条规则 / {len(adm['pairs'])} 组 BIDI 配对，"
              "未给 --admission-plan，本入口不判（不写 PASS）")

    if bad:
        return 1
    return 3


if __name__ == "__main__":
    sys.exit(main())
