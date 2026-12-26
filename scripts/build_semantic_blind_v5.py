#!/usr/bin/env python3
"""Build semantic-blind-v5: 204-row held-out set after the second R-30 review.

Targets the R-30 follow-up gaps:
  - 18 multi-store local-only negatives using negation/upload/cloud/retention
    variants that were still accepted before the second gate fix;
  - 6 multi + 6 cross mixed sentences ("save locally AND upload to HQ") that must
    remain accepted (not be false-rejected as local-only);
  - all other families use new sentence skeletons, new places/words, no overlap
    with train/dev v1-v3 and blind-v1..v4 exact/skeleton.
Composition: 60 accept_multi / 48 accept_cross / 48 clarify / 42 fallback / 6 rule_success.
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
from build_semantic_flat_dataset import skeleton as strict_skeleton  # noqa: E402
from semantic_eval_common import validate_schema  # noqa: E402

OUT_DIR = ROOT / "fixtures" / "semantic-blind-v5"
SEED = 20261226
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
    rows.append({
        "id": f"sb5-{len(rows) + 1:03d}",
        "text": text.strip(),
        "gold": gold,
        "expected_outcome": expected,
        "family": family,
        "bucket": kind,
        **(meta or {}),
    })


def build_multi(rows: list[dict]):
    n_vals = [9, 4, 11, 6, 10, 5, 8, 12, 3]
    m_vals = [6, 9, 3, 7, 5, 8, 2, 6, 5]
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    templates = [
        "帮忙看看{n}家{sw}的监控联网，各店装{m}个{cw}，全部要往总部汇总。",
        "有个项目{n}个{sw}，每家装{m}路{cw}，录像统一传回总部。",
        "客户提了{n}家{sw}的监控需求，每处{m}个{cw}，总部那边要集中调阅。",
        "{n}处{sw}监控改造，每个点放{m}台{cw}，要求接入总部统一平台。",
        "本单包含{n}家{sw}，单店配{m}个{cw}，监控图像需要送到总部上墙。",
        "业主有{n}间{sw}，计划每间安装{m}路{cw}，全部回传到总部值班室。",
        "一共{n}个{sw}要做视频监控，单店安装{m}个{cw}，画面汇总到总部大屏。",
        "新项目涉及{n}家{sw}，每个点放{m}台{cw}，总部要能看到各店画面。",
        "{n}家{sw}的摄像头联网：每处{m}个{cw}，录像最终汇聚到总部。",
    ]
    for fi, tpl in enumerate(templates):
        for vi in range(6):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi) % len(m_vals)]
            sw = sws[(fi + vi) % len(sws)]
            cw = cws[(fi * 2 + vi) % len(cws)]
            text = tpl.format(n=num(n, vi), m=num(m, vi + 1), sw=sw, cw=cw)
            gold = make_gold("multi_site_cctv", stores=n, cameras_per_store=m, cameras_total=n * m, hq_display=True)
            add(rows, "multi_site_cctv", f"multi-{fi + 1:02d}", text, gold, "accept_multi",
                {"expected": {"stores": n, "cameras_per_store": m, "cameras_total": n * m}})

    # 6 mixed local-storage + upload-to-HQ positives (must NOT be false-rejected as local-only).
    mixed = [
        (5, 3, "门店", "摄像头", "{n}家{sw}每家装{m}个{cw}，本地存储录像，同时上传总部查看。"),
        (7, 4, "分店", "监控", "{n}家{sw}每家装{m}个{cw}，录像本地保存，同时回传总部。"),
        (4, 2, "营业网点", "摄像机", "客户有{n}家{sw}，每家装{m}个{cw}，录像存本地一份，同时回传总部。"),
        (9, 5, "直营店", "监控点位", "{n}家{sw}监控联网：每店装{m}个{cw}，本地也存一份，画面同步上传总部。"),
        (6, 3, "便利店", "视频监控", "{n}个{sw}每店装{m}台{cw}，本地留存一份，同时汇总到总部平台。"),
        (8, 4, "连锁店", "探头", "{n}处{sw}每处装{m}路{cw}，本地录像照存，同时回传总部大屏。"),
    ]
    for i, (n, m, sw, cw, tpl) in enumerate(mixed):
        text = tpl.format(n=num(n, i), m=num(m, i + 1), sw=sw, cw=cw)
        gold = make_gold("multi_site_cctv", stores=n, cameras_per_store=m, cameras_total=n * m, hq_display=True)
        add(rows, "multi_site_cctv", f"multi-mixed-{i + 1:02d}", text, gold, "accept_multi",
            {"expected": {"stores": n, "cameras_per_store": m, "cameras_total": n * m}})


def build_cross(rows: list[dict]):
    places = [
        ("镇江", "泰州"), ("金华", "衢州"), ("漳州", "龙岩"), ("肇庆", "江门"),
        ("揭阳", "潮州"), ("淮安", "宿迁"), ("安庆", "池州"), ("宜昌", "荆州"),
    ]
    c_vals = [17, 24, 33, 28, 35, 15, 42, 26, 21, 37, 30, 45]
    wan_vals = [100, 300, 500, 200, 1000, 200, 300, 500, 1000, 300, 200, 500]
    sites = ["办事处", "仓库", "厂区", "值班室", "分部", "机房", "车间", "站点"]
    targets = ["机房", "总部", "中心", "值班室", "办公室", "仓库", "园区", "分部"]
    nouns_units = [("摄像头", "个"), ("监控", "路"), ("摄像机", "台"), ("探头", "个"), ("视频监控", "路"), ("监控点位", "个")]
    templates = [
        "在{a}有个{site}，装了{cams}，想传到{b}{target}，跨城专线怎么配，{wan}。",
        "客户问{a}到{b}的监控回传方案，{a}{site}这边有{cams}，走异地组网，{wan}。",
        "{a}{site}要布{cams}，画面需要送到{b}{target}，属于跨市传输，{wan}。",
        "规划把{a}侧{cams}回传{b}{target}，走跨地区专网，{wan}。",
        "{a}和{b}两地组网，{a}{site}装{cams}，视频传去{b}{target}，{wan}。",
        "客户需求是{a}{site}的{cams}连到{b}{target}，跨城互联，{wan}。",
        "项目要做{a}至{b}远程监控回传，前端{cams}，跨市专线，{wan}。",
    ]
    for fi, tpl in enumerate(templates):
        for vi in range(6):
            a, b = places[(fi + vi * 3) % len(places)]
            c = c_vals[(fi + vi * 2) % len(c_vals)]
            noun, unit = nouns_units[(fi + vi) % len(nouns_units)]
            fuzzy = (vi == 5 and fi % 2 == 0)
            cams = f"{num(c, vi)}多{unit}{noun}" if fuzzy else f"{num(c, vi)}{unit}{noun}"
            site = sites[(fi + vi) % len(sites)]
            target = targets[(fi * 2 + vi) % len(targets)]
            if vi == 4:
                wan_phrase, wan_val = "宽带还没提供", None
            else:
                wan_val = wan_vals[(fi + vi) % len(wan_vals)]
                speed = f"{wan_val}Mbps" if vi % 2 == 0 else f"{wan_val}M"
                wan_phrase = f"客户给的宽带参数是{speed}" if vi == 1 else f"带宽为{speed}"
            text = tpl.format(a=a, b=b, cams=cams, wan=wan_phrase, site=site, target=target)
            gold = make_gold("cross_site_cctv", cameras=c, cameras_total=c, wan_mbps=wan_val, hq_display=False)
            add(rows, "cross_site_cctv", f"cross-{fi + 1:02d}", text, gold, "accept_cross",
                {"expected": {"cameras": c, "cameras_total": c, "wan_mbps": wan_val}})

    # 6 mixed cross-site positives: local copy kept AND sent to remote target.
    mixed = [
        ("镇江", "泰州", "办事处", "机房", 22, "摄像头", "个", 300, "本地存一份，同时回传"),
        ("金华", "衢州", "仓库", "总部", 36, "监控", "路", 500, "本地录像照存，画面同步上传"),
        ("漳州", "龙岩", "厂区", "中心", 28, "摄像机", "台", 200, "本地留存一份，同时汇总到"),
        ("肇庆", "江门", "分部", "办公室", 41, "探头", "个", 1000, "本地保存一份，视频照常回传"),
        ("揭阳", "潮州", "站点", "值班室", 19, "视频监控", "路", 100, "本地也存一份，同时传到"),
        ("淮安", "宿迁", "车间", "园区", 34, "监控点位", "个", 300, "本地存档一份，同时上传"),
    ]
    for i, (a, b, site, target, c, noun, unit, wan, phrase) in enumerate(mixed):
        text = f"{a}{site}有{num(c, i)}{unit}{noun}，{phrase}{b}{target}，跨城专线，带宽为{wan}M。"
        gold = make_gold("cross_site_cctv", cameras=c, cameras_total=c, wan_mbps=wan, hq_display=False)
        add(rows, "cross_site_cctv", f"cross-mixed-{i + 1:02d}", text, gold, "accept_cross",
            {"expected": {"cameras": c, "cameras_total": c, "wan_mbps": wan}})


def build_clarify(rows: list[dict]):
    leads = ["销售刚问的，", "客户微信里说，", "项目对接人回复，", "需求会上提到，", "一线同事反馈，", "客户经理转述，"]
    n_vals = [7, 4, 9, 5, 8, 6]
    m_vals = [6, 3, 8, 4, 7, 5]
    places = [("镇江", "泰州"), ("金华", "衢州"), ("漳州", "龙岩"), ("肇庆", "江门")]
    wan_vals = [300, 500, 200, 1000]
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    for i in range(6):
        m, sw, cw = m_vals[i], sws[i], cws[i]
        text = f"客户方还没报{sw}数量，只说单店装{num(m, i)}个{cw}，画面要传回总部。"
        add(rows, "unclear", "clarify-missing-stores", leads[i] + text,
            make_gold("unclear", cameras_per_store=m, hq_display=True), "clarify")
    for i in range(6):
        n, sw, cw = n_vals[i], sws[i], cws[i]
        text = f"目前明确有{num(n, i)}家{sw}，单店{cw}路数还没核实，都要汇总回总部。"
        add(rows, "unclear", "clarify-missing-per-store", leads[i] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    for i in range(6):
        n, sw, cw = n_vals[(i + 1) % 6], sws[(i + 2) % 6], cws[(i + 3) % 6]
        text = f"已经定了{num(n, i)}处{sw}，每家{cw}数量待确认，视频要传回总部。"
        add(rows, "unclear", "clarify-per-store-tbd", leads[i] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    for i in range(6):
        a, b = places[i % len(places)]
        w = wan_vals[i % len(wan_vals)]
        text = f"{a}与{b}之间要跨城组网传监控，摄像头数量未给，带宽是{w}Mbps。"
        add(rows, "unclear", "clarify-cross-no-cameras", leads[i] + text,
            make_gold("unclear", wan_mbps=w), "clarify")
    for i in range(6):
        a, b = places[(i + 1) % len(places)]
        text = f"计划从{a}异地回传监控到{b}，前端路数和宽带速率都没有。"
        add(rows, "unclear", "clarify-cross-no-counts", leads[i] + text, make_gold("unclear"), "clarify")
    for i in range(6):
        a, b = places[(i + 2) % len(places)]
        text = f"{a}那边有一批{cws[i]}想网传到{b}，具体多少还没定。"
        add(rows, "unclear", "clarify-vague-batch", leads[i] + text, make_gold("unclear"), "clarify")
    for i in range(6):
        text = f"{sws[i]}准备装监控并回总部，总店数和单店路数都还没给。"
        add(rows, "unclear", "clarify-no-counts", leads[i] + text,
            make_gold("unclear", hq_display=True), "clarify")
    for i in range(6):
        a, b = places[(i + 3) % len(places)]
        w = wan_vals[(i + 1) % len(wan_vals)]
        site = ["仓库", "机房", "厂区", "办公点", "值班室", "分部"][i]
        text = f"{a}{site}的{cws[i]}需要回传{b}，数量未定，带宽是{w}M。"
        add(rows, "unclear", "clarify-cross-warehouse", leads[i] + text,
            make_gold("unclear", wan_mbps=w), "clarify")


def build_other(rows: list[dict]):
    # 18 local-only multi-store negatives using the variant phrasings that slipped past
    # the first keyword gate (upload/cloud/retention/branch-store wording).
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    n_vals = [5, 8, 3, 7, 4, 6]
    m_vals = [3, 5, 2, 4, 6, 7]
    local_templates = [
        "{n}家{sw}每家{m}个{cw}，录像只在各店本地看，不上传总部。",
        "{n}家{sw}每家{m}个{cw}，只在各店查看，不回传总部。",
        "{n}家{sw}每家{m}个{cw}，数据不上云，只保存在门店。",
        "{n}家{sw}每家{m}个{cw}，不需要传到总部，就在各店看。",
        "{n}家{sw}每家{m}个{cw}，总部要看，录像不用上传，本地存着就行。",
        "客户统计了{n}家{sw}，每家装{m}个{cw}，录像只在各店保存，不上传总部。",
        "一共有{n}家{sw}，每家{m}个{cw}，监控画面留在各店，不回传总部。",
        "这次的{n}家{sw}每家{m}个{cw}，录像仅在各店留存，不需要传到总部。",
        "{n}家{sw}，每家{m}个{cw}，录像只在各店保存，不上传总部。",
    ]
    for fi, tpl in enumerate(local_templates):
        for vi in range(2):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi + vi * 2) % len(m_vals)]
            sw = sws[(fi + vi) % len(sws)]
            cw = cws[(fi * 2 + vi) % len(cws)]
            text = tpl.format(n=num(n, vi), m=num(m, vi + 1), sw=sw, cw=cw)
            add(rows, "other", f"local-only-{fi + 1:02d}", text, make_gold("other"), "fallback",
                {"expected": {}, "negative_kind": "local_only_multi_store"})

    # 24 non-camera unrelated requests (4 families x 6).
    patterns = [
        lambda n, i: f"面包房有{n}台烤箱，想了解清洁保养。",
        lambda n, i: f"图书馆有{n}排书架，需要整理分类。",
        lambda n, i: f"温室有{n}个喷灌头，想装定时控制。",
        lambda n, i: f"洗衣房有{n}台洗衣机，需要维修服务。",
    ]
    n_vals2 = [13, 19, 25, 31, 17, 23, 29, 35, 21, 27, 15, 33]
    for fi, fn in enumerate(patterns):
        for vi in range(6):
            n = n_vals2[(fi * 2 + vi) % len(n_vals2)]
            text = fn(num(n, vi), vi)
            add(rows, "other", f"other-{fi + 1:02d}", text, make_gold("other"), "fallback", {"expected": {}})

    # 6 rule-success rows: plain switch specs the rule parser already serves.
    rule_specs = [
        ("接入交换机", 2, 24, 4),
        ("接入交换机", 3, 48, 4),
        ("接入交换机", 1, 24, 2),
        ("接入交换机", 4, 24, 4),
        ("接入交换机", 2, 48, 6),
        ("接入交换机", 5, 24, 2),
    ]
    for i, (kind, qty, cu, fi) in enumerate(rule_specs):
        text = f"需要采购{kind}{qty}台，单台{cu}个千兆电口与{fi}个千兆光口，网管型。"
        add(rows, "rule_success", f"rule-{i + 1:02d}", text, make_gold("other"), "rule_success", {"expected": {}})


NUM_RE = re.compile(r"[0-9零〇一二两三四五六七八九十百千万]+")
STORE_WORDS = ["连锁门店", "连锁店", "营业网点", "营业点", "直营店", "便利店", "门店", "分店", "店铺", "店面", "网点", "分号"]
CAM_WORDS = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
PLACES = ["徐州", "南京", "潍坊", "青岛", "保定", "石家庄", "温州", "杭州", "桂林", "南宁", "绵阳", "成都", "洛阳", "郑州", "盐城", "苏州",
          "济南", "烟台", "合肥", "芜湖", "长沙", "株洲", "昆明", "大理", "贵阳", "遵义", "太原", "大同", "沈阳", "大连", "南昌", "赣州",
          "厦门", "泉州", "佛山", "东莞", "无锡", "常州", "嘉兴", "湖州", "南通", "扬州", "珠海", "中山", "惠州", "汕头", "绍兴", "宁波",
          "镇江", "泰州", "金华", "衢州", "漳州", "龙岩", "肇庆", "江门", "揭阳", "潮州", "淮安", "宿迁", "安庆", "池州", "宜昌", "荆州"]
SITES = ["仓库", "站点", "厂区", "办公室", "园区", "值班点", "分部", "车间", "机房", "值班室", "中心", "总部", "办公点", "办事处"]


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


def load_texts(paths: list[Path]) -> list[str]:
    out = []
    for p in paths:
        if not p.exists():
            continue
        for line in p.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            obj = json.loads(line)
            if isinstance(obj.get("text"), str):
                out.append(obj["text"].strip())
            else:
                u = next((m["content"] for m in obj.get("messages", []) if m.get("role") == "user"), None)
                if u:
                    out.append(u)
    return out


def main() -> int:
    rows: list[dict] = []
    build_multi(rows)
    build_cross(rows)
    build_clarify(rows)
    build_other(rows)
    assert len(rows) == 204, len(rows)
    texts = [r["text"] for r in rows]
    assert len(set(texts)) == len(texts), "duplicate blind v5 text"

    guarded = [ROOT / rel for rel in [
        "fixtures/semantic-flat-training/train_sft.jsonl",
        "fixtures/semantic-flat-training/dev_sft.jsonl",
        "fixtures/semantic-flat-training-v2/train_sft.jsonl",
        "fixtures/semantic-flat-training-v2/dev_sft.jsonl",
        "fixtures/semantic-flat-training-v3/train_sft.jsonl",
        "fixtures/semantic-flat-training-v3/dev_sft.jsonl",
        "fixtures/semantic-blind-v1/test.jsonl",
        "fixtures/semantic-blind-v2/test.jsonl",
        "fixtures/semantic-blind-v3/test.jsonl",
        "fixtures/semantic-blind-v4/test.jsonl",
    ]]
    guarded_texts = load_texts(guarded)
    exact_overlap = sorted(set(texts) & set(guarded_texts))
    assert not exact_overlap, f"blind v5 exact overlap: {exact_overlap[:3]}"
    sk_overlap = sorted({skeleton(t) for t in texts} & {skeleton(t) for t in guarded_texts})
    assert not sk_overlap, f"blind v5 skeleton overlap: {sk_overlap[:5]}"
    strict_overlap = sorted({strict_skeleton(t) for t in texts} & {strict_skeleton(t) for t in guarded_texts})
    assert not strict_overlap, f"blind v5 strict skeleton overlap: {strict_overlap[:5]}"

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    out = OUT_DIR / "test.jsonl"
    out.write_text("\n".join(json.dumps(r, ensure_ascii=False, sort_keys=False) for r in rows) + "\n", encoding="utf-8")
    counts = Counter(r["expected_outcome"] for r in rows)
    manifest = {
        "dataset": "semantic-blind-v5",
        "seed": SEED,
        "description": "R-30 第二轮复核后新建的 204 条扁平契约盲测集；未用于训练或选点。含 18 条门禁变体本地-only 负例与 12 条本地+上传混合正例；与 train/dev v1-v3 及 blind-v1..v4 全文、粗骨架、严格骨架重叠均为 0。",
        "generation_method": "新地点/新门店量词/新句式族；固定 seed，无客户原文/品牌/价格/型号。",
        "counts": {
            "total": len(rows),
            **dict(counts),
            "fallback_local_only_multi_store": sum(1 for r in rows if r.get("negative_kind") == "local_only_multi_store"),
            "fallback_non_camera_other": sum(1 for r in rows if r["expected_outcome"] == "fallback" and not r.get("negative_kind")),
            "mixed_local_plus_upload_accept": sum(1 for r in rows if "mixed" in r["family"]),
        },
        "by_bucket": dict(Counter(r["bucket"] for r in rows)),
        "files": {"test.jsonl": {"sha256": sha256_file(out), "rows": len(rows)}},
        "expected_outcome_meaning": {
            "accept_multi": "多门店固定模板采用，stores/cameras_per_store/cameras_total 正确（含本地+上传混合正例）",
            "accept_cross": "单分支跨城固定模板采用，cameras/cameras_total/wan 正确（含本地+上传混合正例）",
            "clarify": "关键数量缺失，转明确追问，不猜数出单",
            "fallback": "非目标场景（含门禁变体本地-only 负例），回退原规则拒答，不误出单",
            "rule_success": "现有规则已支持，必须由规则直接采用、零模型调用",
        },
    }
    (OUT_DIR / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())