#!/usr/bin/env python3
"""能力层唯一读取入口（V16-1 的 enforcement 侧）。

背景：`gen_capability.py` 给 ap_group 的每一行都打了 `usage_blocked: true`
（T12 第 26 轮 V16-1：`最大支持的AP数量` 官方语义未证实）。但标记只落库、
没有任何消费方读取，等于「写了闸门但门没装在路上」。

本模块把门装上：凡是按字段值做**选型 / 召回 / 过滤 / 比对**的代码，
必须走 `query(model, group, field, purpose="select")`；命中 `usage_blocked`
直接抛 `CapabilityBlocked`，不允许静默取到值。

`purpose="audit"` 是唯一放行通道，用于人工核对与证据展示（返回原文 + 存疑说明），
调用方必须自己保证不把结果用于选型。

门禁侧另有 `check_gate_override._check_capability_gate()` 断言：
除本模块与生成器外，仓内没有脚本直接打开 rows 文件绕过这里。
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROWS = Path(__file__).resolve().parent.parent / ".local" / "sku-capability-rows.yaml"

GROUPS = ("radio", "ac", "ap_group", "poe_out", "poe_in", "sdwan", "mesh",
          "host_capacity")


class CapabilityBlocked(Exception):
    """该字段语义未证实（usage_blocked），不得用于选型。"""


def _load(path: Path | str | None = None) -> dict:
    """读产物，返回 {model: row}。**私有**：不导出给消费方。

    V18-1：上一版把它作为公共 `load()` 导出，任何人都能 `load()` 拿到
    原始行，绕过 `query()` 的 usage_blocked 拦截——等于闸门旁边开了个洞。
    现在改为私有，消费方只能走 `query()` / `describe()`；门禁另断言
    白名单外没有任何代码解析该产物。
    """
    p = Path(path) if path else ROWS
    if not p.is_file():
        raise FileNotFoundError(f"能力层产物不存在：{p}（先跑 gen_capability.py --write）")
    rows, cur = {}, None
    for ln in p.read_text(encoding="utf-8").splitlines():
        m = re.match(r'  - model: "(.+)"$', ln)
        if m:
            cur = {"model": m.group(1)}
            rows[m.group(1)] = cur
            continue
        m = re.match(r'    (\w+): (\{.*\}|".*"|null)$', ln)
        if m and cur is not None:
            k, raw = m.group(1), m.group(2)
            try:
                cur[k] = json.loads(raw)
            except json.JSONDecodeError:
                cur[k] = raw.strip('"')
    return rows


def query(model: str, group: str, field: str, purpose: str = "select",
          rows: dict | None = None):
    """取某型号某组某字段。

    purpose="select"：用于选型/召回/比对。命中 usage_blocked 抛 CapabilityBlocked。
    purpose="audit" ：仅人工核对与证据展示，放行并附带存疑说明。
    其他 purpose 一律拒绝——避免出现「随手传个字符串就绕过」的口子。
    """
    if purpose not in ("select", "audit"):
        raise ValueError(f'purpose 只能是 "select" 或 "audit"，收到 {purpose!r}')
    if group not in GROUPS:
        raise KeyError(f"未知组 {group!r}；合法组：{GROUPS}")

    rows = rows if rows is not None else _load()
    if model not in rows:
        raise KeyError(f"产物里没有型号 {model!r}")

    grp = rows[model].get(group)
    if not isinstance(grp, dict):
        raise KeyError(f"{model}.{group} 不存在")

    blocked = grp.get("usage_blocked") is True
    if blocked and purpose == "select":
        raise CapabilityBlocked(
            f"{model}.{group}.{field} 的官网语义未证实（usage_blocked=true），"
            f"不得用于选型/召回/比对。原值仅供 audit："
            f"{grp.get(field)!r}；说明：{grp.get('provenance_note')!r}")

    return grp.get(field)


def describe(model: str, group: str, rows: dict | None = None) -> dict:
    """组级摘要，供人工审查用。不返回可用于选型的判定。"""
    rows = rows if rows is not None else _load()
    grp = (rows.get(model) or {}).get(group) or {}
    return {
        "model": model,
        "group": group,
        "state": grp.get("state"),
        "usage_blocked": grp.get("usage_blocked") is True,
        "semantics_unconfirmed": grp.get("semantics_unconfirmed") is True,
        "provenance_note": grp.get("provenance_note"),
    }


def _self_test() -> int:
    checks = []

    def chk(name, cond, detail=""):
        checks.append((name, bool(cond), detail))

    rows = _load()

    # ① 拦截：ap_group.max_aps 用 select 必须抛
    try:
        query("MODEL-0542", "ap_group", "max_aps", purpose="select", rows=rows)
        chk("ap_group.max_aps 选型用途被拦截", False, "没抛异常")
    except CapabilityBlocked:
        chk("ap_group.max_aps 选型用途被拦截", True)

    # ② 放行：audit 用途能拿到原值
    v = query("MODEL-0542", "ap_group", "max_aps", purpose="audit", rows=rows)
    chk("ap_group.max_aps 审计用途放行且取值正确", v == 128, str(v))

    # ③ 不误伤：未被 blocked 的字段照常可查
    v2 = query("MODEL-0542", "poe_out", "state", purpose="select", rows=rows)
    chk("未标记 blocked 的字段正常放行", v2 is not None, str(v2))

    # ④ 非法 purpose 一律拒绝（防止随手传字符串绕过）
    try:
        query("MODEL-0542", "ap_group", "max_aps", purpose="whatever", rows=rows)
        chk("非法 purpose 被拒", False)
    except ValueError:
        chk("非法 purpose 被拒", True)

    # ⑤ 公共 API 不得暴露原始行（V18-1：load 直连是闸门旁的洞）
    chk("公共 API 不导出 load（原始行不可直取）", "load" not in globals(),
        "load 仍是可导入的公共名字")

    # ⑥ 只有 select/audit 两条通道，且两者结论必须不同（否则拦截形同虚设）
    sel_blocked = False
    try:
        query("MODEL-0542", "ap_group", "max_aps", purpose="select", rows=rows)
    except CapabilityBlocked:
        sel_blocked = True
    chk("两条通道结论必须不同（拦截非空转）",
        sel_blocked and query("MODEL-0542", "ap_group", "max_aps",
                              purpose="audit", rows=rows) is not None)

    ok = sum(1 for _, c, _ in checks if c)
    for name, cond, _ in checks:
        print(f"  {'PASS' if cond else 'FAIL'}  {name}")
    print(f"\n{ok}/{len(checks)}")
    return 0 if ok == len(checks) else 1


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    if len(sys.argv) >= 4:
        print(query(sys.argv[1], sys.argv[2], sys.argv[3], purpose="audit"))
        return 0
    print("用法：capability_query.py <model> <group> <field>  |  --self-test")
    return 2


if __name__ == "__main__":
    sys.exit(main())
