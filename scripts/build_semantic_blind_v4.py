#!/usr/bin/env python3
"""Build semantic-blind-v4: a fresh 204-row held-out set for the flat contract.

This set was created *after* the R-30 review of v3-160 and is never used to
choose checkpoints or alter training.  It has a new mix of wording, places,
store/camera words and numbers, plus 18 multi-store local-only negatives
(R-30 safety gap):
  60 accept_multi / 48 accept_cross / 48 clarify / 42 fallback (18 local-only
  multi-store + 24 non-camera unrelated) / 6 rule_success.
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

OUT_DIR = ROOT / "fixtures" / "semantic-blind-v4"
SEED = 20261225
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
        "id": f"sb4-{len(rows) + 1:03d}",
        "text": text.strip(),
        "gold": gold,
        "expected_outcome": expected,
        "family": family,
        "bucket": kind,
        **(meta or {}),
    })


def build_multi(rows: list[dict]):
    n_vals = [7, 9, 4, 11, 6, 10, 5, 8, 12, 3]
    m_vals = [4, 6, 9, 3, 7, 5, 8, 2, 6, 5]
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    templates = [
        "客户报来{n}家{sw}的监控联网单，各店装{m}个{cw}，画面最后汇聚到总部。",
        "这次弱电改造包含{n}处{sw}，每处布{m}路{cw}，全部要回传总部中心。",
        "甲方计划把{n}个{sw}接进统一平台，单店配{m}台{cw}，视频传回总部。",
        "方案范围内有{n}间{sw}，每间安装{m}个{cw}，总部需要统一调阅。",
        "接到一个{n}家{sw}的项目，每家部署{m}路{cw}，录像统一汇总总部。",
        "客户要求覆盖{n}个{sw}，每个点放{m}台{cw}，图像回传总部值班室。",
        "这批需求涉及{n}家{sw}，各店设{m}个{cw}，最终上墙到总部大屏。",
        "我们统计到{n}处{sw}，每处{m}路{cw}，需要和总部联网集中查看。",
        "项目清单列了{n}家{sw}，每店{m}台{cw}，监控画面送到总部。",
        "客户签了{n}个{sw}，单店安装{m}个{cw}，全部接入总部平台。",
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
        ("厦门", "泉州"), ("佛山", "东莞"), ("无锡", "常州"), ("嘉兴", "湖州"),
        ("南通", "扬州"), ("珠海", "中山"), ("惠州", "汕头"), ("绍兴", "宁波"),
    ]
    c_vals = [16, 22, 38, 27, 32, 14, 40, 25, 19, 36, 29, 44]
    wan_vals = [200, 300, 500, 1000, 100, 200, 300, 500, 1000, 300, 200, 500]
    sites = ["办事处", "仓库", "站点", "厂区", "值班室", "分部", "机房", "车间"]
    targets = ["机房", "总部", "中心", "值班室", "办公室", "仓库", "园区", "分部"]
    nouns_units = [("摄像头", "个"), ("监控", "路"), ("摄像机", "台"), ("探头", "个"), ("视频监控", "路"), ("监控点位", "个")]
    templates = [
        "{a}{site}的{cams}要通过跨城专线送回{b}{target}，请问怎么配，{wan}。",
        "客户想把{a}{site}的{cams}异地回传到{b}{target}，走跨市组网，{wan}。",
        "现有{a}侧{cams}需要传给{b}{target}，属于跨地区视频回传，{wan}。",
        "要做一个{a}到{b}的远程回传，前端有{cams}，跨城联网，{wan}。",
        "客户咨询：{a}{site}的{cams}送到{b}{target}，走异地组网行不行，{wan}。",
        "因业务需要，把{a}{site}的{cams}汇总到{b}{target}，需要跨市互联，{wan}。",
        "跨城项目一期：{a}{site}部署{cams}，画面回传{b}{target}，{wan}。",
        "客户打算将{a}侧{cams}传回{b}{target}，组异地专网，{wan}。",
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
                wan_phrase = f"客户给的宽带参数是{speed}" if vi == 1 else f"专线带宽为{speed}"
            text = tpl.format(a=a, b=b, cams=cams, wan=wan_phrase, site=site, target=target)
            gold = make_gold("cross_site_cctv", cameras=c, cameras_total=c, wan_mbps=wan_val, hq_display=False)
            add(rows, "cross_site_cctv", f"cross-{fi + 1:02d}", text, gold, "accept_cross",
                {"expected": {"cameras": c, "cameras_total": c, "wan_mbps": wan_val}})


def build_clarify(rows: list[dict]):
    leads = ["运营同事回复，", "客户口头说明，", "项目群里说，", "弱电负责人反馈，", "客户补充，", "销售转述，"]
    n_vals = [6, 9, 4, 8, 5, 7]
    m_vals = [5, 3, 7, 4, 8, 6]
    places = [("厦门", "泉州"), ("佛山", "东莞"), ("无锡", "常州"), ("嘉兴", "湖州")]
    wan_vals = [200, 500, 300, 1000]
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    for i in range(6):
        m, sw, cw = m_vals[i], sws[i], cws[i]
        text = f"客户还没提供{sw}总数，已知单店要装{num(m, i)}个{cw}，画面需要传总部。"
        add(rows, "unclear", "clarify-missing-stores", leads[i] + text,
            make_gold("unclear", cameras_per_store=m, hq_display=True), "clarify")
    for i in range(6):
        n, sw, cw = n_vals[i], sws[i], cws[i]
        text = f"已确定{num(n, i)}家{sw}，每家{cw}数量待核，全部要汇总回总部。"
        add(rows, "unclear", "clarify-missing-per-store", leads[i] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    for i in range(6):
        n, sw, cw = n_vals[(i + 1) % 6], sws[(i + 2) % 6], cws[(i + 3) % 6]
        text = f"客户确认了{num(n, i)}处{sw}，单店{cw}路数没定，录像要回传总部。"
        add(rows, "unclear", "clarify-per-store-tbd", leads[i] + text,
            make_gold("unclear", stores=n, hq_display=True), "clarify")
    for i in range(6):
        a, b = places[i % len(places)]
        w = wan_vals[i % len(wan_vals)]
        text = f"{a}和{b}要跨城组网传监控，路数没给，带宽为{w}Mbps的专线。"
        add(rows, "unclear", "clarify-cross-no-cameras", leads[i] + text,
            make_gold("unclear", wan_mbps=w), "clarify")
    for i in range(6):
        a, b = places[(i + 1) % len(places)]
        text = f"{a}到{b}计划异地回传监控，摄像头路数和宽带速率都未提供。"
        add(rows, "unclear", "clarify-cross-no-counts", leads[i] + text, make_gold("unclear"), "clarify")
    for i in range(6):
        a, b = places[(i + 2) % len(places)]
        text = f"{a}侧有一批{cws[i]}要网传到{b}，具体路数还没确认。"
        add(rows, "unclear", "clarify-vague-batch", leads[i] + text, make_gold("unclear"), "clarify")
    for i in range(6):
        text = f"{sws[i]}要装监控并回总部，总门店数和单店路数均未确认。"
        add(rows, "unclear", "clarify-no-counts", leads[i] + text,
            make_gold("unclear", hq_display=True), "clarify")
    for i in range(6):
        a, b = places[(i + 3) % len(places)]
        w = wan_vals[(i + 1) % len(wan_vals)]
        site = ["仓库", "站点的机房", "厂区", "办公点", "值班室", "分部"][i]
        text = f"{a}{site}的{cws[i]}要回传{b}，数量待定，带宽为{w}M的专线。"
        add(rows, "unclear", "clarify-cross-warehouse", leads[i] + text,
            make_gold("unclear", wan_mbps=w), "clarify")


def build_other(rows: list[dict]):
    # 18 local-only multi-store negatives (R-30 safety gap): these contain both
    # store count and per-store camera count, so a missing local-only gate would
    # accept them as a multi-site SD-WAN plan.
    sws = ["门店", "分店", "营业网点", "直营店", "便利店", "连锁店"]
    cws = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
    n_vals = [5, 8, 3, 7, 4, 6]
    m_vals = [3, 5, 2, 4, 6, 7]
    local_templates = [
        "客户有{n}家{sw}，每家装{m}个{cw}，只在本机存档，不联网。",
        "这次{n}处{sw}各配{m}路{cw}，录像只在本地看，不传总部。",
        "{n}家{sw}计划每店装{m}台{cw}，画面不上外网，只存本地。",
        "集团旗下{n}个{sw}，单店{m}个{cw}，只用本地存储，不联网。",
        "{n}家{sw}每间安装{m}路{cw}，只需要本地保存，无需联网。",
        "{n}家{sw}的监控项目，每家装{m}台{cw}，录像不往外传。",
    ]
    for fi, tpl in enumerate(local_templates):
        for vi in range(3):
            n = n_vals[(fi * 2 + vi) % len(n_vals)]
            m = m_vals[(fi + vi * 2) % len(m_vals)]
            sw = sws[(fi + vi) % len(sws)]
            cw = cws[(fi * 2 + vi) % len(cws)]
            text = tpl.format(n=num(n, vi), m=num(m, vi + 1), sw=sw, cw=cw)
            add(rows, "other", f"local-only-{fi + 1:02d}", text, make_gold("other"), "fallback",
                {"expected": {}, "negative_kind": "local_only_multi_store"})

    # 24 non-camera unrelated requests (4 families x 6).
    patterns = [
        lambda n, m, i: f"健身房有{n}台跑步机，想了解保养服务。",
        lambda n, m, i: f"食堂有{n}张餐桌，需要采购餐具。",
        lambda n, m, i: f"花圃有{n}个喷头，需要定时浇水。",
        lambda n, m, i: f"超市有{n}个货架，想了解陈列方案。",
    ]
    n_vals2 = [12, 18, 24, 30, 16, 22, 28, 34, 20, 26, 14, 32]
    for fi, fn in enumerate(patterns):
        for vi in range(6):
            n = n_vals2[(fi * 2 + vi) % len(n_vals2)]
            text = fn(num(n, vi), 0, vi)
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
        text = f"客户要买{kind}{qty}台，单台{cu}个千兆电口、{fi}个千兆光口，要求网管型。"
        add(rows, "rule_success", f"rule-{i + 1:02d}", text, make_gold("other"), "rule_success", {"expected": {}})


NUM_RE = re.compile(r"[0-9零〇一二两三四五六七八九十百千万]+")
STORE_WORDS = ["连锁门店", "连锁店", "营业网点", "营业点", "直营店", "便利店", "门店", "分店", "店铺", "店面", "网点", "分号"]
CAM_WORDS = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
PLACES = ["徐州", "南京", "潍坊", "青岛", "保定", "石家庄", "温州", "杭州", "桂林", "南宁", "绵阳", "成都", "洛阳", "郑州", "盐城", "苏州",
          "济南", "烟台", "合肥", "芜湖", "长沙", "株洲", "昆明", "大理", "贵阳", "遵义", "太原", "大同", "沈阳", "大连", "南昌", "赣州",
          "厦门", "泉州", "佛山", "东莞", "无锡", "常州", "嘉兴", "湖州", "南通", "扬州", "珠海", "中山", "惠州", "汕头", "绍兴", "宁波"]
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
    assert len(set(texts)) == len(texts), "duplicate blind v4 text"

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
        "fixtures/semantic-blind-v3/test.jsonl",
    ]:
        guarded.append(ROOT / rel)
    guarded_texts = load_texts(guarded)
    exact_overlap = sorted(set(texts) & set(guarded_texts))
    assert not exact_overlap, f"blind v4 exact overlap: {exact_overlap[:3]}"
    sk_overlap = sorted({skeleton(t) for t in texts} & {skeleton(t) for t in guarded_texts})
    assert not sk_overlap, f"blind v4 skeleton overlap: {sk_overlap[:5]}"
    strict_overlap = sorted({strict_skeleton(t) for t in texts} & {strict_skeleton(t) for t in guarded_texts})
    assert not strict_overlap, f"blind v4 strict skeleton overlap: {strict_overlap[:5]}"

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    out = OUT_DIR / "test.jsonl"
    out.write_text("\n".join(json.dumps(r, ensure_ascii=False, sort_keys=False) for r in rows) + "\n", encoding="utf-8")
    counts = Counter(r["expected_outcome"] for r in rows)
    manifest = {
        "dataset": "semantic-blind-v4",
        "seed": SEED,
        "description": "R-30 复核后新建的 204 条扁平契约盲测集；未用于训练或选点。含 18 条多门店本地-only 负例；与 train/dev v1-v3 及 blind-v1/v2/v3 全文、粗骨架、严格骨架重叠均为 0。",
        "generation_method": "新地点/新门店量词/新句式族；固定 seed，无客户原文/品牌/价格/型号。",
        "counts": {
            "total": len(rows),
            **dict(counts),
            "fallback_local_only_multi_store": sum(1 for r in rows if r.get("negative_kind") == "local_only_multi_store"),
            "fallback_non_camera_other": sum(1 for r in rows if r["expected_outcome"] == "fallback" and not r.get("negative_kind")),
        },
        "by_bucket": dict(Counter(r["bucket"] for r in rows)),
        "files": {"test.jsonl": {"sha256": sha256_file(out), "rows": len(rows)}},
        "expected_outcome_meaning": {
            "accept_multi": "多门店固定模板采用，stores/cameras_per_store/cameras_total 正确",
            "accept_cross": "单分支跨城固定模板采用，cameras/cameras_total/wan 正确",
            "clarify": "关键数量缺失，转明确追问，不猜数出单",
            "fallback": "非目标场景（含多门店本地-only 负例），回退原规则拒答，不误出单",
            "rule_success": "现有规则已支持，必须由规则直接采用、零模型调用",
        },
    }
    (OUT_DIR / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())