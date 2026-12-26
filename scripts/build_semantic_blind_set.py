#!/usr/bin/env python3
"""Build the tracked, reproducible blind set for the flat local-semantic fallback.

Why a new set:
  - The earlier 120-row POC files are gone; the old 400-row val set was built
    from one template family per intent and later reused for tuning/selection.
  - This set uses independent sentence families written for the production flat
    contract (4 intents / 7 top-level fields), never copied from old train/val.

Expected end-to-end outcomes (after rule -> builtin rewriter -> local model -> grounding):
  - accept_multi: accepted with exact stores/cameras_per_store/cameras_total
  - accept_cross: accepted with exact cameras/cameras_total/wan if stated
  - clarify: asks for missing count
  - fallback: falls back to original refusal (no wrong plan)
"""
from __future__ import annotations

import hashlib
import json
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
from semantic_eval_common import validate_schema  # noqa: E402

OUT_DIR = ROOT / "fixtures" / "semantic-blind-v1"
SEED = 20261221
CN = {3: "三", 4: "四", 5: "五", 6: "六", 7: "七", 8: "八", 9: "九", 10: "十", 11: "十一", 12: "十二"}


def num(n: int, idx: int) -> str:
    return CN.get(n, str(n)) if idx % 3 == 1 else str(n)


def make_gold(intent: str, **kw) -> dict:
    g = {
        "intent": intent,
        "stores": None,
        "cameras_per_store": None,
        "cameras_total": None,
        "cameras": None,
        "wan_mbps": None,
        "hq_display": False,
    }
    g.update(kw)
    ok, err = validate_schema(g)
    assert ok, (g, err)
    return g


def add(rows: list[dict], kind: str, family: str, text: str, gold: dict, expected: str, meta: dict | None = None):
    rows.append(
        {
            "id": f"sb-{len(rows) + 1:03d}",
            "text": text.strip(),
            "gold": gold,
            "expected_outcome": expected,
            "family": family,
            "bucket": kind,
            **(meta or {}),
        }
    )


def build_multi(rows: list[dict]):
    n_vals = [4, 7, 6, 9, 10, 12, 3, 8, 11, 5]
    m_vals = [5, 6, 4, 8, 3, 7, 6, 5, 4, 8]
    store_words = ["门店", "分店", "连锁店", "营业网点", "直营店", "便利店"]
    cam_words = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    templates = [
        "我们这边有{n}家{sw}，每家装{m}路{cw}，画面都要回传总部上墙。",
        "客户有{n}处{sw}准备做远程看店，每个点装{m}个{cw}，汇总到总部电视墙。",
        "连锁品牌在本地开了{n}家{sw}，要求每店{m}路{cw}统一传回总部大屏。",
        "这个客户一共有{n}家{sw}，每个门店布{m}个{cw}，视频集中传到总部监控室。",
        "旗下{n}家{sw}都想装监控，每店{m}路{cw}，老板在总部能看到所有画面。",
        "{n}家{sw}需要视频联网，每处分店{m}个{cw}，全部汇总回总部上墙。",
        "客户一共{n}家{sw}，每家装{m}路{cw}，录像统一回传给总部。",
        "{n}个{sw}各装{m}个{cw}，要求全部传到总部值班室上墙。",
        "门店改造：{n}家{sw}，每店{m}个{cw}，画面统一接入总部监控中心。",
        "{n}家{sw}要做看店监控，每个店{m}路{cw}，实时回传到总部。",
    ]
    for fi, tpl in enumerate(templates):
        for vi in range(6):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi) % len(m_vals)]
            sw = store_words[(fi + vi) % len(store_words)]
            cw = cam_words[(fi * 2 + vi) % len(cam_words)]
            use_n = num(n, vi)
            use_m = num(m, vi + 1)
            text = tpl.format(n=use_n, m=use_m, sw=sw, cw=cw)
            gold = make_gold(
                "multi_site_cctv",
                stores=n,
                cameras_per_store=m,
                cameras_total=n * m,
                hq_display=True,
            )
            add(rows, "multi_site_cctv", f"multi-{fi + 1:02d}", text, gold, "accept_multi",
                {"expected": {"stores": n, "cameras_per_store": m, "cameras_total": n * m}})


def build_cross(rows: list[dict]):
    places = [
        ("汕头", "深圳"), ("厦门", "福州"), ("东莞", "广州"), ("佛山", "中山"),
        ("惠州", "深圳"), ("珠海", "广州"), ("泉州", "厦门"), ("南宁", "柳州"),
    ]
    c_vals = [18, 24, 36, 12, 48, 20, 30, 16, 42, 28, 54, 22]
    wan_vals = [1000, 500, 300, 200, 100, 1000, 500, 1000, 200, 300, 500, 1000]
    templates = [
        "{a}仓库装了{cams}，{wan}，画面要传到{b}总部。",
        "客户在{a}有个站点，{cams}，需要异地传到{b}办公室，{wan}。",
        "从{a}到{b}做异地组网，把{a}这边的{cams}传过去，{wan}。",
        "{a}厂区有{cams}，要跨城回传到{b}中心，{wan}。",
        "{a}的分部要把{cams}传到{b}总部，{wan}，走异地组网。",
        "跨地区组网：{a}现场{cams}需要传到{b}，{wan}。",
        "客户想把{a}仓库的{cams}网传到{b}，{wan}。",
        "{a}和{b}异地互联，{a}的{cams}要传到{b}，{wan}。",
    ]
    measure_words = [
        ("摄像头", "个"), ("监控", "路"), ("摄像机", "台"),
        ("监控", "路"), ("摄像头", "个"), ("摄像头", "路"),
    ]
    for fi, tpl in enumerate(templates):
        for vi in range(6):
            a, b = places[(fi * 2 + vi) % len(places)]
            c = c_vals[(fi + vi * 2) % len(c_vals)]
            noun, unit = measure_words[(fi + vi) % len(measure_words)]
            fuzzy = (vi % 6 == 4)
            cams = f"{num(c, vi)}多{unit}{noun}" if fuzzy else f"{num(c, vi)}{unit}{noun}"
            if vi % 4 == 3:
                wan_phrase, wan_val = "宽带没写", None
            else:
                wan_val = wan_vals[(fi + vi) % len(wan_vals)]
                speed = f"{wan_val}Mbps" if vi % 5 == 2 else f"{wan_val}M"
                wan_phrase = f"原话写着{speed}宽带" if vi % 2 else f"{speed}宽带"
            text = tpl.format(a=a, b=b, cams=cams, wan=wan_phrase)
            gold = make_gold(
                "cross_site_cctv",
                cameras=c,
                cameras_total=c,
                wan_mbps=wan_val,
                hq_display=False,
            )
            add(rows, "cross_site_cctv", f"cross-{fi + 1:02d}", text, gold, "accept_cross",
                {"expected": {"cameras": c, "cameras_total": c, "wan_mbps": wan_val}})


def build_clarify(rows: list[dict]):
    n_vals = [3, 6, 8, 5, 10, 7, 12, 4]
    m_vals = [4, 6, 5, 8, 3, 7, 4, 6]
    a_b = [("汕头", "深圳"), ("厦门", "福州"), ("东莞", "广州"), ("佛山", "中山")]
    wan_vals = [500, 1000, 300, 200]
    # 1) missing store count
    for i in range(6):
        m = m_vals[i]
        text = f"几家{['门店','分店','连锁店','营业网点','直营店','便利店'][i]}，每店{num(m, i)}路{['摄像头','监控','摄像机','探头','视频监控','监控点位'][i]}要回传总部上墙。"
        add(rows, "unclear", "clarify-missing-stores", text,
            make_gold("unclear", cameras_per_store=m, hq_display=True), "clarify")
    # 2) missing per-store count
    for i in range(6):
        n = n_vals[i]
        text = f"{num(n, i)}家{['门店','分店','连锁店','营业网点','直营店','便利店'][i]}准备装摄像头回传总部，每店装几路还没说。"
        add(rows, "unclear", "clarify-missing-per-store", text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    # 3) cross-site missing camera count, broadband known
    for i in range(6):
        a, b = a_b[i % len(a_b)]
        w = wan_vals[i % len(wan_vals)]
        lead = ["客户", "甲方", "项目", "现场", "总部那边", "这边"][i]
        text = f"{lead}在{a}和{b}之间做异地组网，想把摄像头传过去，原话写了{w}M宽带。"
        add(rows, "unclear", "clarify-cross-no-cameras", text,
            make_gold("unclear", wan_mbps=w), "clarify")
    # 4) cross-site missing count, warehouse phrasing
    for i in range(6):
        a, b = a_b[(i + 1) % len(a_b)]
        w = wan_vals[(i + 1) % len(wan_vals)]
        site = ["仓库", "站点", "厂区", "办公室", "园区", "值班点"][i]
        text = f"{a}{site}的摄像头要网传到{b}，数量还没定，宽带是{w}M。"
        add(rows, "unclear", "clarify-cross-warehouse", text,
            make_gold("unclear", wan_mbps=w), "clarify")
    # 5) missing both counts
    for i in range(6):
        text = f"总部下面有几个{['分店','门店','营业网点','连锁店','直营店','点'][i]}要装监控并传回总部，数量都没说。"
        add(rows, "unclear", "clarify-no-counts", text,
            make_gold("unclear", hq_display=True), "clarify")
    # 6) stores known, per-store missing
    for i in range(6):
        n = n_vals[(i + 1) % len(n_vals)]
        text = f"{num(n, i)}家{['直营店','门店','分店','连锁店','营业网点','便利店'][i]}想把本地画面汇总到总部，每店多少路没写。"
        add(rows, "unclear", "clarify-per-store-missing", text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    # 7) cross-site missing cameras and broadband
    for i in range(6):
        a, b = a_b[i % len(a_b)]
        word = ["宽带", "专线速率", "出口带宽", "线路速度", "上网带宽", "链路带宽"][i]
        text = f"跨城组网，把{a}的监控传到{b}，多少路和{word}都没写。"
        add(rows, "unclear", "clarify-cross-no-counts", text,
            make_gold("unclear"), "clarify")
    # 8) vague batch of cameras
    for i in range(6):
        a, b = a_b[(i + 2) % len(a_b)]
        text = f"{a}有一批{['摄像头','监控','摄像机','探头','视频监控','监控点位'][i]}要传到{b}做异地组网。"
        add(rows, "unclear", "clarify-vague-batch", text,
            make_gold("unclear"), "clarify")


def build_other(rows: list[dict]):
    patterns = [
        lambda n, m, i: f"办公室有{n}个人，主要想解决WiFi覆盖和漫游问题。",
        lambda n, m, i: f"机房想加精密空调和UPS，面积大概{m}平方米。",
        lambda n, m, i: f"财务室有{n}台打印机老是脱机，{m}台电脑也连不上，怎么处理？",
        lambda n, m, i: f"单店想装{m}路监控，就在店里看，不传总部。",
        lambda n, m, i: f"仓库要装{m}个摄像头，本地录像就行。",
        lambda n, m, i: f"办公楼有{n}层想做弱电改造，了解网线布放和{m}个机柜整理。",
        lambda n, m, i: f"酒店有{n}间客房，想做房间里的无线覆盖。",
        lambda n, m, i: f"公司有{n}个人准备换办公场地，{m}个工位，问下搬迁时间怎么安排。",
    ]
    n_vals = [12, 20, 30, 45, 18, 25, 36, 50, 15, 28]
    m_vals = [3, 8, 12, 6, 15, 9, 20, 5, 10, 18]
    for fi, fn in enumerate(patterns):
        for vi in range(6):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi) % len(m_vals)]
            text = fn(num(n, vi), num(m, vi), vi)
            gold = make_gold("other")
            # 酒店客房无线覆盖是现有规则已支持的场景；保留 6 条作为「规则先行、不得调用模型」的哨兵。
            expected = "rule_success" if fi == 6 else "fallback"
            add(rows, "other", f"other-{fi + 1:02d}", text, gold, expected, {"expected": {}})


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    rows: list[dict] = []
    build_multi(rows)
    build_cross(rows)
    build_clarify(rows)
    build_other(rows)
    assert len(rows) == 204, len(rows)
    texts = [r["text"] for r in rows]
    assert len(set(texts)) == len(texts), "duplicate blind text"

    # Guard against accidental copying from the old contaminated SFT sets.
    old_texts = set()
    for rel in [
        "fixtures/semantic-training/train_sft.jsonl",
        "fixtures/semantic-training/val_sft.jsonl",
    ]:
        p = ROOT / rel
        if p.exists():
            for line in p.read_text(encoding="utf-8").splitlines():
                if line.strip():
                    obj = json.loads(line)
                    msgs = obj.get("messages") or []
                    u = next((x["content"] for x in msgs if x.get("role") == "user"), None)
                    if u:
                        old_texts.add(u)
    overlap = sorted(set(texts) & old_texts)
    assert not overlap, f"blind text overlaps old SFT: {overlap[:3]}"

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    out = OUT_DIR / "test.jsonl"
    out.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False, sort_keys=False) for r in rows) + "\n",
        encoding="utf-8",
    )
    counts = Counter(r["expected_outcome"] for r in rows)
    manifest = {
        "dataset": "semantic-blind-v1",
        "seed": SEED,
        "description": "独立于旧 semantic-training 模板的 204 条生产扁平契约盲测集",
        "generation_method": "手写独立句式族（每类 8-10 个族），仅用中文数字/量词/地点/数量槽位变化；固定 seed，无客户原文/品牌/价格/型号；与旧 train_sft/val_sft 全文重叠 0。",
        "counts": {"total": len(rows), **dict(counts)},
        "by_bucket": dict(Counter(r["bucket"] for r in rows)),
        "files": {"test.jsonl": {"sha256": sha256_file(out), "rows": len(rows)}},
        "expected_outcome_meaning": {
            "accept_multi": "多门店固定模板采用，stores/cameras_per_store/cameras_total 正确",
            "accept_cross": "单分支跨城固定模板采用，cameras/cameras_total/wan 正确",
            "clarify": "关键数量缺失，转明确追问，不猜数出单",
            "fallback": "非目标场景，回退原规则拒答，不误出单",
            "rule_success": "现有规则已支持，必须由规则直接采用、零模型调用",
        },
    }
    (OUT_DIR / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())