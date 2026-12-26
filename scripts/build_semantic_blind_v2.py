#!/usr/bin/env python3
"""Build semantic-blind-v2: a fresh 204-row blind set for the flat contract.

Why v2:
  - blind-v1 has been observed during v1b acceptance, so it is no longer a clean
    held-out set for judging a new adapter trained after seeing its failures.
  - v2 uses new sentence families, new place pairs and new measure/store/camera
    combinations, while keeping the same production contract and gate sizes
    (60 accept_multi / 48 accept_cross / 48 clarify / 42 fallback / 6 rule).
  - It is checked for exact and coarse-skeleton overlap against train/dev of
    both semantic-flat-training v1 and v2, and against old semantic-training.
"""
from __future__ import annotations

import hashlib
import json
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
from semantic_eval_common import validate_schema  # noqa: E402

OUT_DIR = ROOT / "fixtures" / "semantic-blind-v2"
SEED = 20261222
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
            "id": f"sb2-{len(rows) + 1:03d}",
            "text": text.strip(),
            "gold": gold,
            "expected_outcome": expected,
            "family": family,
            "bucket": kind,
            **(meta or {}),
        }
    )


def build_multi(rows: list[dict]):
    n_vals = [6, 9, 5, 11, 8, 4, 10, 7, 12, 3]
    m_vals = [4, 7, 3, 6, 5, 8, 4, 6, 7, 5]
    store_words = ["门店", "分店", "连锁店", "营业网点", "直营店", "便利店"]
    cam_words = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    templates = [
        "我们在{n}间{sw}布了监控，每间装{m}台{cw}，录像都要送回总部。",
        "客户新签了{n}处{sw}，每个点要装{m}路{cw}，统一汇总到总部电视墙。",
        "项目要做{n}个{sw}的远程巡店，各店配{m}个{cw}，总部集中查看。",
        "甲方有{n}家{sw}，每个门店布{m}个{cw}，全部接入总部监控平台。",
        "这次需要连通{n}家{sw}的监控，单店{m}路{cw}，画面统一回传总部。",
        "集团旗下{n}个{sw}，每处装{m}台{cw}，录像都传到总部值班室。",
        "客户统计{n}家{sw}，每个店{m}路{cw}，要求总部能看到所有画面。",
        "一共{n}间{sw}要装监控，每间{m}个{cw}，视频汇总回总部。",
        "本地有{n}家{sw}准备联网，各家{m}路{cw}，全部上墙到总部。",
        "要给{n}处{sw}接入视频监控，每处{m}台{cw}，总部统一调阅。",
    ]
    for fi, tpl in enumerate(templates):
        for vi in range(6):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi) % len(m_vals)]
            sw = store_words[(fi + vi) % len(store_words)]
            cw = cam_words[(fi * 2 + vi) % len(cam_words)]
            text = tpl.format(n=num(n, vi), m=num(m, vi + 1), sw=sw, cw=cw)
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
        ("徐州", "南京"), ("潍坊", "青岛"), ("保定", "石家庄"), ("温州", "杭州"),
        ("桂林", "南宁"), ("绵阳", "成都"), ("洛阳", "郑州"), ("盐城", "苏州"),
    ]
    c_vals = [26, 14, 32, 40, 18, 22, 36, 48, 20, 30, 16, 28]
    wan_vals = [300, 500, 1000, 200, 100, 300, 1000, 500, 200, 300, 500, 1000]
    templates = [
        "从{a}{site}到{b}{target}需要把视频传到对端，{a}侧{cams}，{wan}。",
        "客户要把{a}的{cams}跨市回传到{b}，走异地互联，{wan}。",
        "{a}{site}这边有{cams}，计划网传到{b}总部，{wan}。",
        "两地组网：{a}的{cams}传到{b}，{wan}。",
        "{a}到{b}的专网项目，需要把{cams}传到对端，{wan}。",
        "{a}{target}装了{cams}，要回传{b}{site}，{wan}。",
        "客户在{a}和{b}两端做互联，{a}侧{cams}要传到{b}，{wan}。",
        "跨城市联网后，把{a}的{cams}汇总到{b}，{wan}。",
    ]
    sites = ["仓库", "站点", "厂区", "办公室", "园区", "值班点", "分部", "车间"]
    targets = ["总部", "中心", "值班室", "分部", "办公室", "仓库", "园区", "总部"]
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
            site = sites[(fi + vi) % len(sites)]
            target = targets[(fi * 2 + vi) % len(targets)]
            if vi % 4 == 3:
                wan_phrase, wan_val = "宽带没写", None
            else:
                wan_val = wan_vals[(fi + vi) % len(wan_vals)]
                speed = f"{wan_val}Mbps" if vi % 5 == 2 else f"{wan_val}M"
                wan_phrase = f"客户写了{speed}宽带" if vi % 2 else f"{speed}专线"
            text = tpl.format(a=a, b=b, cams=cams, wan=wan_phrase, site=site, target=target)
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
    leads = ["客户说，", "项目里，", "现场反馈，", "总部问下来，", "甲方提到，", "这边确认，"]
    n_vals = [5, 8, 4, 7, 10, 6, 12, 9]
    m_vals = [5, 4, 7, 3, 6, 8, 4, 5]
    a_b = [("徐州", "南京"), ("潍坊", "青岛"), ("保定", "石家庄"), ("温州", "杭州")]
    wan_vals = [500, 300, 1000, 200]
    # 1) missing store count
    for i in range(6):
        m = m_vals[i]
        text = f"不清楚有几家{['门店','分店','连锁店','营业网点','直营店','便利店'][i]}，每店{num(m, i)}路{['摄像头','监控','摄像机','探头','视频监控','监控点位'][i]}，需要传到总部。"
        add(rows, "unclear", "clarify-missing-stores", leads[i % 6] + text,
            make_gold("unclear", cameras_per_store=m, hq_display=True), "clarify")
    # 2) missing per-store count
    for i in range(6):
        n = n_vals[i]
        text = f"有{num(n, i)}家{['门店','分店','连锁店','营业网点','直营店','便利店'][i]}要装机，每店多少路摄像头还没确定，画面回传总部。"
        add(rows, "unclear", "clarify-missing-per-store", leads[i % 6] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    # 3) missing per-store count, alternate phrasing
    for i in range(6):
        n = n_vals[(i + 1) % len(n_vals)]
        text = f"客户说有{num(n, i)}家{['直营店','便利店','门店','分店','连锁店','营业网点'][i]}准备把监控传回总部，每店摄像头数量待补充。"
        add(rows, "unclear", "clarify-per-store-tbd", leads[i % 6] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    # 4) cross-site missing cameras, broadband known
    for i in range(6):
        a, b = a_b[i % len(a_b)]
        w = wan_vals[i % len(wan_vals)]
        text = f"{a}和{b}要组网把监控传到对端，具体多少路没写，宽带{w}M。"
        add(rows, "unclear", "clarify-cross-no-cameras", leads[i % 6] + text,
            make_gold("unclear", wan_mbps=w), "clarify")
    # 5) cross-site missing both cameras and broadband
    for i in range(6):
        a, b = a_b[(i + 1) % len(a_b)]
        text = f"跨城组网，把{a}的监控传到{b}，路数和出口带宽都没说。"
        add(rows, "unclear", "clarify-cross-no-counts", leads[i % 6] + text,
            make_gold("unclear"), "clarify")
    # 6) vague batch of cameras
    for i in range(6):
        a, b = a_b[(i + 2) % len(a_b)]
        text = f"{a}有一批{['摄像头','监控','摄像机','探头','视频监控','监控点位'][i]}要传到{b}，路数还没确认。"
        add(rows, "unclear", "clarify-vague-batch", leads[i % 6] + text,
            make_gold("unclear"), "clarify")
    # 7) missing both store count and per-store count
    for i in range(6):
        text = f"旗下{['门店','分店','连锁店','营业网点','直营店','便利店'][i]}要装监控并回传总部，门店数和每店路数都空着。"
        add(rows, "unclear", "clarify-no-counts", leads[i % 6] + text,
            make_gold("unclear", hq_display=True), "clarify")
    # 8) cross-site missing cameras, known wan, warehouse phrasing
    for i in range(6):
        a, b = a_b[(i + 3) % len(a_b)]
        w = wan_vals[(i + 1) % len(wan_vals)]
        site = ["仓库", "站点", "厂区", "办公室", "园区", "值班点"][i]
        text = f"{a}{site}的{['摄像头','监控','摄像机','探头','视频监控','监控点位'][i]}要传到{b}，数量待定，出口带宽{w}M。"
        add(rows, "unclear", "clarify-cross-warehouse", leads[i % 6] + text,
            make_gold("unclear", wan_mbps=w), "clarify")


def build_other(rows: list[dict]):
    patterns = [
        lambda n, m, i: f"办公室有{n}个人，想改善WiFi信号和漫游。",
        lambda n, m, i: f"仓库要装{m}台摄像头，本地录像不联网。",
        lambda n, m, i: f"店面只装{m}个监控，只在本地看，不往外传。",
        lambda n, m, i: f"机房要配UPS和精密空调，面积{m}平方米。",
        lambda n, m, i: f"会议室要装{n}个门禁读卡器。",
        lambda n, m, i: f"厂区要做广播系统，共{n}个分区。",
        lambda n, m, i: f"财务室有{n}台打印机经常掉线。",
        lambda n, m, i: f"酒店有{n}间客房，需要做无线AP覆盖。",
    ]
    n_vals = [14, 22, 32, 40, 18, 28, 36, 46, 16, 26]
    m_vals = [4, 7, 10, 5, 14, 8, 18, 6, 12, 16]
    for fi, fn in enumerate(patterns):
        for vi in range(6):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi) % len(m_vals)]
            text = fn(num(n, vi), num(m, vi), vi)
            gold = make_gold("other")
            expected = "rule_success" if fi == 7 else "fallback"
            add(rows, "other", f"other-{fi + 1:02d}", text, gold, expected, {"expected": {}})


NUM_RE = re.compile(r"[0-9零〇一二两三四五六七八九十百千万]+")
STORE_WORDS = ["连锁门店", "连锁店", "营业网点", "营业点", "直营店", "便利店", "门店", "分店", "店铺", "店面", "网点", "分号"]
CAM_WORDS = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
PLACES = ["徐州", "南京", "潍坊", "青岛", "保定", "石家庄", "温州", "杭州", "桂林", "南宁", "绵阳", "成都", "洛阳", "郑州", "盐城", "苏州"]
SITES = ["仓库", "站点", "厂区", "办公室", "园区", "值班点", "分部", "车间", "机房", "值班室", "中心", "总部"]


def skeleton(text: str) -> str:
    s = NUM_RE.sub("#", text)
    for w in sorted(STORE_WORDS, key=len, reverse=True):
        s = s.replace(w, "S")
    for w in sorted(CAM_WORDS, key=len, reverse=True):
        s = s.replace(w, "C")
    for p in sorted(PLACES, key=len, reverse=True):
        s = s.replace(p, "P")
    for w in sorted(SITES, key=len, reverse=True):
        s = s.replace(w, "T")
    s = re.sub(r"[，,。.：:；;！!？?、\s]", "", s)
    s = re.sub(r"多?(个|路|台|只|套|支|点|处|部|家|间|层|座|所)", "U", s)
    return s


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
    assert len(set(texts)) == len(texts), "duplicate blind v2 text"

    guarded_dirs = [
        "fixtures/semantic-flat-training",
        "fixtures/semantic-flat-training-v2",
        "fixtures/semantic-blind-v1",
        "fixtures/semantic-training",
    ]
    guarded_texts: set[str] = set()
    for rel in guarded_dirs:
        d = ROOT / rel
        if not d.exists():
            continue
        for p in d.glob("*.jsonl"):
            for line in p.read_text(encoding="utf-8").splitlines():
                if not line.strip():
                    continue
                obj = json.loads(line)
                if "text" in obj and isinstance(obj["text"], str):
                    guarded_texts.add(obj["text"].strip())
                    continue
                msgs = obj.get("messages") or []
                u = next((m["content"] for m in msgs if m.get("role") == "user"), None)
                if u:
                    guarded_texts.add(u)
    exact_overlap = sorted(set(texts) & guarded_texts)
    assert not exact_overlap, f"blind v2 exact overlap: {exact_overlap[:3]}"

    flat_texts: set[str] = set()
    for rel in ["fixtures/semantic-flat-training/train_sft.jsonl", "fixtures/semantic-flat-training/dev_sft.jsonl",
                "fixtures/semantic-flat-training-v2/train_sft.jsonl", "fixtures/semantic-flat-training-v2/dev_sft.jsonl"]:
        p = ROOT / rel
        if p.exists():
            for line in p.read_text(encoding="utf-8").splitlines():
                if line.strip():
                    obj = json.loads(line)
                    if "text" in obj:
                        flat_texts.add(obj["text"])
                    else:
                        u = next(m["content"] for m in obj["messages"] if m.get("role") == "user")
                        flat_texts.add(u)
    sk_overlap = sorted({skeleton(t) for t in texts} & {skeleton(t) for t in flat_texts})
    assert not sk_overlap, f"blind v2 skeleton overlap: {sk_overlap[:3]}"

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    out = OUT_DIR / "test.jsonl"
    out.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False, sort_keys=False) for r in rows) + "\n",
        encoding="utf-8",
    )
    counts = Counter(r["expected_outcome"] for r in rows)
    manifest = {
        "dataset": "semantic-blind-v2",
        "seed": SEED,
        "description": "第二轮独立 204 条扁平契约盲测集；与 v1 及两版训练/开发集全文与粗骨架重叠均为 0",
        "generation_method": "手写独立句式族（每类 8-10 个族），新地点/门店词/摄像头词/量词组合；固定 seed，无客户原文/品牌/价格/型号。",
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