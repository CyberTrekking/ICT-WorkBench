#!/usr/bin/env python3
"""Build semantic-blind-v3: a fresh 204-row held-out set for the flat contract.

Fresh sentence families, places, store/camera words and measure combinations;
kept disjoint in exact text and coarse skeleton from train/dev v1-v3 and both
earlier blind sets. Same gate composition as blind-v1/v2:
  60 accept_multi / 48 accept_cross / 48 clarify / 42 fallback / 6 rule_success.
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

OUT_DIR = ROOT / "fixtures" / "semantic-blind-v3"
SEED = 20261224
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
        "id": f"sb3-{len(rows) + 1:03d}",
        "text": text.strip(),
        "gold": gold,
        "expected_outcome": expected,
        "family": family,
        "bucket": kind,
        **(meta or {}),
    })


def build_multi(rows: list[dict]):
    n_vals = [5, 8, 11, 4, 9, 6, 12, 7, 10, 3]
    m_vals = [5, 3, 8, 6, 4, 9, 2, 7, 5, 6]
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    templates = [
        "准备给{n}家{sw}的监控做联网，每家配{m}个{cw}，画面统一送到总部。",
        "总部提出要接入{n}处{sw}的监控，每个点{m}台{cw}，所有画面集中展示。",
        "客户在本地有{n}家{sw}，打算每家门店装{m}路{cw}，录像汇总总部。",
        "连锁项目覆盖{n}个{sw}，单店配{m}个{cw}，需要全部传回总部。",
        "我们要做{n}家{sw}的远程查看，每个店部署{m}台{cw}，视频统一回总部。",
        "客户名单上有{n}间{sw}，每间配{m}路{cw}，最终汇聚到总部平台。",
        "一共{n}个{sw}要布监控，每个网点{m}个{cw}，总部值班室要集中看。",
        "这次接入{n}家{sw}，每家装{m}路{cw}，录像都送到总部。",
        "旗下有{n}处{sw}，每处安装{m}台{cw}，要求总部能统一调阅。",
        "给{n}家{sw}做视频监控联网，各店{m}个{cw}，全部接入总部大屏。",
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


def build_cross(rows: list[dict]):
    places = [
        ("济南", "烟台"), ("合肥", "芜湖"), ("长沙", "株洲"), ("昆明", "大理"),
        ("贵阳", "遵义"), ("太原", "大同"), ("沈阳", "大连"), ("南昌", "赣州"),
    ]
    c_vals = [24, 30, 15, 42, 18, 34, 20, 26, 36, 12, 45, 28]
    wan_vals = [300, 200, 500, 1000, 100, 300, 500, 200, 1000, 300, 500, 200]
    sites = ["办公点", "仓库", "站点", "厂区", "值班点", "分部", "机房", "车间"]
    targets = ["机房", "总部", "中心", "值班室", "办公室", "仓库", "园区", "分部"]
    nouns_units = [("摄像头", "个"), ("监控", "路"), ("摄像机", "台"), ("探头", "个"), ("视频监控", "路"), ("监控点位", "个")]
    templates = [
        "{a}办公点把{cams}传送到{b}机房，需要跨市组网，{wan}。",
        "客户要求把{a}{site}的{cams}回传至{b}{target}，跨城专线，{wan}。",
        "因为要把{a}侧{cams}送到{b}{target}，所以申请跨市互联，{wan}。",
        "跨城互联需求：{a}{site}有{cams}需要送往{b}{target}，{wan}。",
        "客户问我：{a}的{cams}能不能传到{b}{target}，走异地组网，{wan}。",
        "为了异地组网，把{a}{site}的{cams}汇总到{b}，{wan}。",
        "远端回传：{a}{site}的{cams}送至{b}{target}，跨城联网，{wan}。",
        "客户计划将{a}{site}的{cams}异地回传到{b}{target}，{wan}。",
    ]
    for fi, tpl in enumerate(templates):
        for vi in range(6):
            a, b = places[(fi + vi * 3) % len(places)]
            c = c_vals[(fi + vi * 2) % len(c_vals)]
            noun, unit = nouns_units[(fi + vi) % len(nouns_units)]
            fuzzy = (vi == 4 and fi % 2 == 0)
            cams = f"{num(c, vi)}多{unit}{noun}" if fuzzy else f"{num(c, vi)}{unit}{noun}"
            site = sites[(fi + vi) % len(sites)]
            target = targets[(fi * 2 + vi) % len(targets)]
            if vi == 5:
                wan_phrase, wan_val = "宽带未提供", None
            else:
                wan_val = wan_vals[(fi + vi) % len(wan_vals)]
                speed = f"{wan_val}Mbps" if vi % 2 == 0 else f"{wan_val}M"
                wan_phrase = f"客户发了{speed}的宽带参数" if vi == 2 else f"带宽为{speed}的专线"
            text = tpl.format(a=a, b=b, cams=cams, wan=wan_phrase, site=site, target=target)
            gold = make_gold("cross_site_cctv", cameras=c, cameras_total=c, wan_mbps=wan_val, hq_display=False)
            add(rows, "cross_site_cctv", f"cross-{fi + 1:02d}", text, gold, "accept_cross",
                {"expected": {"cameras": c, "cameras_total": c, "wan_mbps": wan_val}})


def build_clarify(rows: list[dict]):
    leads = ["总部反馈，", "项目经理说，", "客户刚回复，", "分公司报上来，", "售前确认，", "甲方补充，"]
    n_vals = [8, 5, 11, 7, 9, 4]
    m_vals = [4, 6, 3, 7, 5, 8]
    places = [("济南", "烟台"), ("合肥", "芜湖"), ("长沙", "株洲"), ("昆明", "大理")]
    wan_vals = [300, 500, 200, 1000]
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    for i in range(6):
        m, sw, cw = m_vals[i], sws[i], cws[i]
        text = f"客户没报门店数，每家{sw}要装{num(m, i)}个{cw}，都要传总部。"
        add(rows, "unclear", "clarify-missing-stores", leads[i] + text,
            make_gold("unclear", cameras_per_store=m, hq_display=True), "clarify")
    for i in range(6):
        n, sw, cw = n_vals[i], sws[i], cws[i]
        text = f"已确认{num(n, i)}家{sw}，每家装多少{cw}还没核实，画面要回总部。"
        add(rows, "unclear", "clarify-missing-per-store", leads[i] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    for i in range(6):
        n, sw, cw = n_vals[(i + 1) % 6], sws[(i + 2) % 6], cws[(i + 3) % 6]
        text = f"客户统计了{num(n, i)}家{sw}，单店{cw}路数待确认，最终汇总总部。"
        add(rows, "unclear", "clarify-per-store-tbd", leads[i] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    for i in range(6):
        a, b = places[i % len(places)]
        w = wan_vals[i % len(wan_vals)]
        text = f"{a}到{b}要组网传监控，路数未知，带宽为{w}M的专线。"
        add(rows, "unclear", "clarify-cross-no-cameras", leads[i] + text,
            make_gold("unclear", wan_mbps=w), "clarify")
    for i in range(6):
        a, b = places[(i + 1) % len(places)]
        text = f"{a}与{b}准备跨城互联传监控，摄像头数量和宽带都未提供。"
        add(rows, "unclear", "clarify-cross-no-counts", leads[i] + text, make_gold("unclear"), "clarify")
    for i in range(6):
        a, b = places[(i + 2) % len(places)]
        text = f"{a}有一批{cws[i]}要传到{b}，具体数量未确认。"
        add(rows, "unclear", "clarify-vague-batch", leads[i] + text, make_gold("unclear"), "clarify")
    for i in range(6):
        text = f"{sws[i]}要装监控回总部，总门店数和单店路数都没给。"
        add(rows, "unclear", "clarify-no-counts", leads[i] + text,
            make_gold("unclear", hq_display=True), "clarify")
    for i in range(6):
        a, b = places[(i + 3) % len(places)]
        w = wan_vals[(i + 1) % len(wan_vals)]
        site = ["仓库", "站点的机房", "厂区", "办公点", "值班点", "分部"][i]
        text = f"{a}{site}的{cws[i]}需要回传{b}，数量还没定，带宽为{w}M的专线。"
        add(rows, "unclear", "clarify-cross-warehouse", leads[i] + text,
            make_gold("unclear", wan_mbps=w), "clarify")


def build_other(rows: list[dict]):
    patterns = [
        lambda n, m, i: f"办公室有{n}台电脑，需要做综合布线。",
        lambda n, m, i: f"车间有{n}台机床，想了解联网方案。",
        lambda n, m, i: f"食堂有{n}个窗口，想装叫号屏。",
        lambda n, m, i: f"仓库要找{n}个工人，负责装卸。",
        lambda n, m, i: f"医院有{n}间病房，想装呼叫铃。",
        lambda n, m, i: f"学校有{n}间教室，需要装电子班牌。",
        lambda n, m, i: f"小区有{n}栋楼，想装门禁对讲。",
    ]
    n_vals = [14, 22, 32, 40, 18, 28, 36, 46, 16, 26]
    m_vals = [4, 7, 10, 5, 14, 8, 18, 6, 12, 16]
    for fi, fn in enumerate(patterns):
        for vi in range(6):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi) % len(m_vals)]
            text = fn(num(n, vi), num(m, vi), vi)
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
        text = f"需要采购{kind}{qty}台，每台{cu}个千兆电口，{fi}个千兆光口，支持网管。"
        add(rows, "rule_success", f"rule-{i + 1:02d}", text, make_gold("other"), "rule_success", {"expected": {}})


NUM_RE = re.compile(r"[0-9零〇一二两三四五六七八九十百千万]+")
STORE_WORDS = ["连锁门店", "连锁店", "营业网点", "营业点", "直营店", "便利店", "门店", "分店", "店铺", "店面", "网点", "分号"]
CAM_WORDS = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
PLACES = ["徐州", "南京", "潍坊", "青岛", "保定", "石家庄", "温州", "杭州", "桂林", "南宁", "绵阳", "成都", "洛阳", "郑州", "盐城", "苏州",
          "济南", "烟台", "合肥", "芜湖", "长沙", "株洲", "昆明", "大理", "贵阳", "遵义", "太原", "大同", "沈阳", "大连", "南昌", "赣州"]
SITES = ["仓库", "站点", "厂区", "办公室", "园区", "值班点", "分部", "车间", "机房", "值班室", "中心", "总部", "办公点"]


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
    assert len(set(texts)) == len(texts), "duplicate blind v3 text"

    guarded: list[Path] = []
    for rel in [
        "fixtures/semantic-flat-training/train_sft.jsonl",
        "fixtures/semantic-flat-training/dev_sft.jsonl",
        "fixtures/semantic-flat-training-v2/train_sft.jsonl",
        "fixtures/semantic-flat-training-v2/dev_sft.jsonl",
        "fixtures/semantic-flat-training-v3/train_sft.jsonl",
        "fixtures/semantic-flat-training-v3/dev_sft.jsonl",
        "fixtures/semantic-blind-v1/test.jsonl",
        "fixtures/semantic-blind-v2/test.jsonl",
    ]:
        guarded.append(ROOT / rel)
    guarded_texts = load_texts(guarded)
    exact_overlap = sorted(set(texts) & set(guarded_texts))
    assert not exact_overlap, f"blind v3 exact overlap: {exact_overlap[:3]}"
    sk_overlap = sorted({skeleton(t) for t in texts} & {skeleton(t) for t in guarded_texts})
    assert not sk_overlap, f"blind v3 skeleton overlap: {sk_overlap[:5]}"
    strict_overlap = sorted({strict_skeleton(t) for t in texts} & {strict_skeleton(t) for t in guarded_texts})
    assert not strict_overlap, f"blind v3 strict skeleton overlap: {strict_overlap[:5]}"

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    out = OUT_DIR / "test.jsonl"
    out.write_text("\n".join(json.dumps(r, ensure_ascii=False, sort_keys=False) for r in rows) + "\n", encoding="utf-8")
    counts = Counter(r["expected_outcome"] for r in rows)
    manifest = {
        "dataset": "semantic-blind-v3",
        "seed": SEED,
        "description": "第三轮独立 204 条扁平契约盲测集；与 v1-v3 训练/开发集及 blind-v1/v2 全文与粗骨架重叠均为 0",
        "generation_method": "新地点/新门店量词/新句式族；固定 seed，无客户原文/品牌/价格/型号。",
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
    (OUT_DIR / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())