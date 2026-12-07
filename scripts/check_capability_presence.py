#!/usr/bin/env python3
"""能力层收口断言：形态 × presence 表、license/bundle/accessory 全 NA、分组覆盖率下限、unknown 队列。

背景（第 71 轮 T12 §五-C ①②④）：
  ① not_dumped 266/588 未按形态收口 → 收口表 + 机检（PC-1~PC-4）；
  ② unknown 无分母、覆盖率说不出 → 每组适用分母 + unknown 上限 / present 下限；
  ④ unknown 没进人工队列 → 生成 .local/capability-unknown-queue.csv 并报登记率。

数据来源：`python3 scripts/gen_capability.py --closure-json` 产出的
`.local/capability-closure.json`（逐行状态快照）。本脚本不解析能力层产物本身——
V18-1/V18-2 规定读产物只能走 capability_query / 生成器，白名单外脚本直接解析会被门禁判否。
用法：
    python3 scripts/check_capability_presence.py                  # 跑全部断言，失败 exit 1
    python3 scripts/check_capability_presence.py --self-test      # 变异自测
    python3 scripts/check_capability_presence.py --write-queue    # 另写人工队列 CSV
"""
import csv
import hashlib
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SNAP = os.path.join(ROOT, ".local", "capability-closure.json")
QUEUE = os.path.join(ROOT, ".local", "capability-unknown-queue.csv")

GROUPS = ("radio", "ac", "ap_group", "poe_out", "poe_in", "sdwan", "mesh", "host_capacity")

# 形态上不可能具备任何一组能力的形态：8 组必须全 not_applicable。
NA_ALL_FORMS = ("license", "bundle", "accessory")

# 契约 §八 presence_closure.by_form 的形态全集：数据里出现表外形态即判否（PC-4）。
TABLE_FORMS = frozenset({
    "switch", "license", "subassembly", "optical", "bundle", "gateway",
    "ap", "accessory", "security", "home_router", "other",
})

# 覆盖率下限（2026-12-07 实测基线，588 行宇宙）：unknown 不得变多、present 不得变少。
# 行宇宙变化（新增型号 / 重跑生成器）时必须先重新基准确认，再改本表——这是刻意设的闸。
# 每项：(适用行数, unknown 上限, present 下限)
FLOORS = {
    "radio": (94, 38, 54),
    "ac": (193, 147, 36),
    "ap_group": (323, 233, 90),
    "poe_out": (208, 94, 73),
    "poe_in": (266, 224, 42),
    "sdwan": (209, 135, 13),
    "mesh": (229, 186, 37),
    "host_capacity": (260, 142, 118),
}


def load_snapshot(path=SNAP):
    if not os.path.exists(path):
        raise SystemExit(f"缺收口快照：{path}\n先跑：python3 scripts/gen_capability.py --closure-json")
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def check_freshness(snap, root=ROOT):
    """快照必须与产物同源（B-73-1）：缺指纹、指纹不符、源文件缺失都判否。

    构造保证：gen_capability.py --write 与 --closure-json 走同一个 write_closure，
    所以「只跑 --write 不跑 --closure-json」已经是同一次落盘，不会产出旧快照。
    本条兜的是另一类：产物在快照之后被手改 / 被别的分支覆盖。
    """
    bad = []
    sha = snap.get("source_sha256")
    rel = snap.get("source_path")
    if not sha or not rel:
        return ["③ 快照缺 source_sha256 / source_path，无法证明与产物同源"]
    path = rel if os.path.isabs(rel) else os.path.join(root, rel)
    if not os.path.exists(path):
        return [f"③ 快照所指产物不存在：{rel}"]
    now = hashlib.sha256(open(path, "rb").read()).hexdigest()
    if now != sha:
        bad.append(f"③ 快照过期：产物 sha256={now[:12]}… ≠ 快照记录的 {sha[:12]}…（重跑 gen_capability.py --write）")
    return bad


def stats(rows):
    st = {g: {"present": 0, "confirmed_absent": 0, "unknown": 0, "not_applicable": 0}
          for g in GROUPS}
    for r in rows:
        for g in GROUPS:
            v = r["states"].get(g)
            if v in st[g]:
                st[g][v] += 1
    n = len(rows)
    for g in GROUPS:
        st[g]["applicable"] = n - st[g]["not_applicable"]
    return st


def presence_table(rows):
    tab = {}
    for r in rows:
        tab.setdefault(r["form"], {}).setdefault(r["presence"], 0)
        tab[r["form"]][r["presence"]] += 1
    return tab


def check(rows, floors=FLOORS, na_all_forms=NA_ALL_FORMS):
    """返回失败原因列表；空列表 = 全过。"""
    bad = []
    # ① 形态 × presence：三类形态必须 8 组全 NA（PC-1）
    for f in na_all_forms:
        sel = [r for r in rows if r["form"] == f]
        if not sel:
            bad.append(f"① 形态 {f} 在快照里 0 台，收口表与数据不一致（PC-4）")
            continue
        for r in sel:
            for g in GROUPS:
                v = r["states"].get(g)
                if v != "not_applicable":
                    bad.append(f"① {r['model']}（{f}）的 {g} 落 {v}，该形态必须 not_applicable（PC-1）")
    # ①c 表外形态（PC-4）
    for r in rows:
        if r["form"] not in TABLE_FORMS:
            bad.append(f"① {r['model']} 的形态 {r['form']!r} 不在收口表内（PC-4）")
    # ①b 每台每 8 组必须落四分类之一（PC-3）
    for r in rows:
        for g in GROUPS:
            if r["states"].get(g) not in ("present", "confirmed_absent", "unknown", "not_applicable"):
                bad.append(f"① {r['model']} 的 {g} 状态非法：{r['states'].get(g)!r}（PC-3）")
    # ② 覆盖率下限（分母一致 + unknown 不升 + present 不降）
    st = stats(rows)
    for g, (app, unk_max, pre_min) in floors.items():
        s = st[g]
        if s["applicable"] != app:
            bad.append(f"② {g} 适用分母 {s['applicable']} ≠ 基线 {app}（行宇宙变了须先重基准）")
        if s["unknown"] > unk_max:
            bad.append(f"② {g} unknown {s['unknown']} > 上限 {unk_max}")
        if s["present"] < pre_min:
            bad.append(f"② {g} present {s['present']} < 下限 {pre_min}")
    return bad


def write_queue(rows, path=QUEUE):
    cells = 0
    lines = 0
    with open(path, "w", encoding="utf-8", newline="") as f:
        w = csv.writer(f)
        w.writerow(["model", "form", "unknown_groups", "unknown_count"])
        for r in rows:
            gs = [g for g in GROUPS if r["states"].get(g) == "unknown"]
            if gs:
                cells += len(gs)
                lines += 1
                w.writerow([r["model"], r["form"], "|".join(gs), len(gs)])
    return lines, cells


def report(snap, rows):
    print("形态 × presence 收口表（%d 行；dumped %d / not_dumped %d）" %
          (snap["totals"]["rows"], snap["totals"]["dumped"], snap["totals"]["not_dumped"]))
    tab = presence_table(rows)
    print("  %-12s %7s %11s" % ("形态", "dumped", "not_dumped"))
    for f in sorted(tab, key=lambda x: (-sum(tab[x].values()), str(x))):
        print("  %-12s %7d %11d" % (f, tab[f].get("dumped", 0), tab[f].get("not_dumped", 0)))
    st = stats(rows)
    print("\n分组覆盖率（分母 = 适用行；NA 不进分母）")
    print("  %-14s %6s %8s %8s %8s %9s %8s" % ("组", "适用", "present", "absent", "unknown", "unknown率", "判出率"))
    for g in GROUPS:
        s = st[g]
        app = s["applicable"]
        urate = (s["unknown"] * 100.0 / app) if app else 0.0
        jrate = ((s["present"] + s["confirmed_absent"]) * 100.0 / app) if app else 0.0
        print("  %-14s %6d %8d %8d %8d %8.1f%% %7.1f%%" %
              (g, app, s["present"], s["confirmed_absent"], s["unknown"], urate, jrate))
    n_models, n_cells = write_queue(rows)
    total = sum(s["unknown"] for s in st.values())
    print("\n人工队列：%d 台 / %d 个 unknown 单元 → %s" %
          (n_models, n_cells, os.path.relpath(QUEUE, ROOT)))
    print("队列登记率：%d/%d = 100%%（每台 unknown 均在队列，无静默遗留）" % (n_cells, total))


def _row(model, form, presence="dumped", **kw):
    return {"model": model, "form": form, "presence": presence,
            "states": {g: kw.get(g, "not_applicable") for g in GROUPS}}


def self_test():
    ok = total = 0

    def expect(name, rows, should_fail, floors=None, forms=NA_ALL_FORMS):
        nonlocal ok, total
        total += 1
        bad = check(rows, floors or FLOORS, forms)
        hit = bool(bad) == should_fail
        ok += 1 if hit else 0
        print(("  PASS " if hit else "  FAIL ") + name + ("" if hit else f" → {bad[:2]}"))

    def good_universe():
        """按 FLOORS 恰好压线造数（含 3 台全 NA 形态行）。"""
        max_app = max(v[0] for v in FLOORS.values())
        rows = [_row(f"MODEL-0595{i}", "switch") for i in range(max_app)]
        rows += [_row(f"MODEL-0416{f}", f, presence="not_dumped") for f in NA_ALL_FORMS]
        for g, (app, unk, pre) in FLOORS.items():
            for i, r in enumerate(rows):
                if i < pre:
                    r["states"][g] = "present"
                elif i < pre + unk:
                    r["states"][g] = "unknown"
                elif i < app:
                    r["states"][g] = "confirmed_absent"
                else:
                    r["states"][g] = "not_applicable"
        return rows

    good = good_universe()
    total += 1
    bad = check(good)
    ok += 1 if not bad else 0
    print(("  PASS " if not bad else "  FAIL ") + "满足下限的样本应全过" + ("" if not bad else f" → {bad[:2]}"))

    base = [_row("MODEL-0273", "gateway"), _row("MODEL-0406", "license", presence="not_dumped")]

    bad1 = [dict(r) for r in base]
    bad1[1]["states"] = dict(bad1[1]["states"], ac="unknown")
    expect("license 落 unknown 必须被抓（PC-1）", bad1, True)

    rows2 = [{"model": r["model"], "form": r["form"], "presence": r["presence"],
              "states": dict(r["states"])} for r in good]
    for r in rows2:
        if r["states"]["poe_out"] == "not_applicable":
            r["states"]["poe_out"] = "unknown"
            break
    expect("poe_out unknown 超上限必须被抓", rows2, True)

    rows3 = [{"model": r["model"], "form": r["form"], "presence": r["presence"],
              "states": dict(r["states"])} for r in good]
    for r in rows3:
        if r["states"]["mesh"] == "present":
            r["states"]["mesh"] = "unknown"
            break
    expect("mesh present 掉下下限必须被抓", rows3, True)

    rows4 = [{"model": r["model"], "form": r["form"], "presence": r["presence"],
              "states": dict(r["states"])} for r in good]
    rows4[0]["states"]["radio"] = "false"
    expect("非法状态词必须被抓（PC-3）", rows4, True)

    rows5 = [r for r in good if r["form"] != "license"]
    expect("license 形态 0 台必须被抓（PC-4）", rows5, True)

    rows6 = [{"model": r["model"], "form": r["form"], "presence": r["presence"],
              "states": dict(r["states"])} for r in good]
    for r in rows6:
        if r["form"] == "switch":
            r["form"] = "switch_new"
            break
    expect("表外新形态必须被抓（PC-4）", rows6, True)

    def expect_fresh(name, snap, should_fail):
        nonlocal ok, total
        total += 1
        bad = check_freshness(snap)
        hit = bool(bad) == should_fail
        ok += 1 if hit else 0
        print(("  PASS " if hit else "  FAIL ") + name + ("" if hit else f" → {bad[:1]}"))

    expect_fresh("快照缺指纹必须被抓（B-73-1）", {"rows": []}, True)
    expect_fresh("快照指纹与产物不符必须被抓（过期）",
                 {"source_path": SNAP, "source_sha256": "0" * 64}, True)

    print(f"self-test: {ok}/{total} passed")
    return 0 if ok == total else 1


def main(argv):
    if "--self-test" in argv:
        return self_test()
    snap = load_snapshot()
    rows = snap["rows"]
    report(snap, rows)
    if "--write-queue" in argv:
        write_queue(rows)
    bad = check_freshness(snap) + check(rows)
    if bad:
        print("\n断言失败：")
        for b in bad[:20]:
            print("  " + b)
        if len(bad) > 20:
            print(f"  ...（共 {len(bad)} 条）")
        return 1
    print("\n断言全过：① 形态×presence 收口（PC-1~PC-4）② 覆盖率下限 ③ 快照与产物同源")
    print("说明：PC-4 的形态全集在本脚本 TABLE_FORMS 硬编码，改契约 §八 by_form 时必须同步改这里。")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
