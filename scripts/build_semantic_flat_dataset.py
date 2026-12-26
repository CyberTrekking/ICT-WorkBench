#!/usr/bin/env python3
"""Build leakage-free FLAT-contract SFT data for the narrow local-semantic LoRA.

Design:
  - Gold labels use only the 4 production intents and 7 flat top-level fields
    defined by fixtures/semantic-runtime/contract.json.
  - Every user message is built from the canonical production prompt template
    fixtures/semantic-runtime/prompt.txt (same prompt as llama.cpp runtime).
  - train / dev / blind use disjoint hand-written sentence families. The old
    semantic-training / val sets are never used as a source.
  - Output rows keep `text` + `gold` alongside `messages`, so the same dev file
    can be scored by scripts/eval_semantic_lora.py without re-reading gold.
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
from semantic_eval_common import build_prompt, validate_schema  # noqa: E402

OUT_DIR = ROOT / "fixtures" / "semantic-flat-training"
SEED = 20261221
CN = {1: "一", 2: "两", 3: "三", 4: "四", 5: "五", 6: "六", 7: "七", 8: "八", 9: "九", 10: "十", 11: "十一", 12: "十二"}


DIGITS = "零一二三四五六七八九"


def cn_num(n: int, idx: int) -> str:
    """Return plain digits, or grammatically correct Chinese numerals on alternating rows."""
    if idx % 3 != 1 and idx % 4 != 2:
        return str(n)
    if n < 10:
        return "两" if (n == 2 and idx % 3 == 1) else DIGITS[n]
    if n == 10:
        return "十"
    if n < 20:
        return "十" + DIGITS[n % 10]
    tens, ones = divmod(n, 10)
    return DIGITS[tens] + "十" + (DIGITS[ones] if ones else "")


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


def add(rows: list[dict], split: str, kind: str, family: str, text: str, gold: dict):
    text = text.strip()
    assert text, "empty text"
    rows.append(
        {
            "id": f"{split}-{len(rows) + 1:04d}",
            "split": split,
            "family": family,
            "kind": kind,
            "text": text,
            "gold": gold,
        }
    )


STORE_WORDS = ["门店", "分店", "连锁店", "直营店", "便利店", "营业网点", "营业点", "店铺", "网点"]
CAM_WORDS = ["摄像头", "监控", "摄像机", "探头", "视频监控", "监控点位"]
CAM_MEASURE = [("个", "摄像头"), ("路", "监控"), ("台", "摄像机"), ("个", "探头"), ("路", "视频监控"), ("个", "监控点位")]
PLACES = [
    ("汕头", "深圳"), ("厦门", "福州"), ("东莞", "广州"), ("佛山", "中山"),
    ("惠州", "珠海"), ("泉州", "厦门"), ("南宁", "柳州"), ("赣州", "南昌"),
    ("长沙", "武汉"), ("成都", "重庆"), ("杭州", "宁波"), ("苏州", "无锡"),
]
SITES = ["仓库", "厂区", "园区", "站点", "办公室", "分部", "车间", "机房", "值班点"]
SITE_TARGETS = ["总部", "办公室", "中心", "值班室", "分部", "仓库", "厂区", "园区"]

MULTI_TRAIN_TPLS = [
    "{n}家{sw}，每家装{m}路{cw}，统一回传总部上墙。",
    "客户有{n}家{sw}，每家{m}个{cw}，都要传到总部大屏。",
    "公司旗下一共{n}家{sw}，每家门店装{m}台{cw}，画面汇总到总部监控室。",
    "这次要接{n}家{sw}，每家布{m}路{cw}，录像都回传总部。",
    "{n}家{sw}的监控联网项目，每家配{m}个{cw}，集中上墙到总部。",
    "客户计划在{n}家{sw}安装监控，每家装{m}路{cw}，全部传回总部值班室。",
    "一共{n}家{sw}，每家装{m}路{cw}，要求回传总部上墙。",
    "{n}家{sw}各装{m}个{cw}，统一接入总部监控大屏。",
    "有{n}家{sw}需要远程看店，每家安装{m}路{cw}，画面回总部。",
    "甲方有{n}家{sw}，每家配{m}台{cw}，需要汇总回总部上墙。",
    "{n}处{sw}，每家装{m}个{cw}，所有画面回传总部。",
    "客户这次覆盖{n}家{sw}，每家装{m}路{cw}，统一传回总部。",
    "门店监控联网：共{n}家{sw}，每家{m}个{cw}，录像回传总部上墙。",
    "{n}家{sw}要做监控回传，每家装{m}路{cw}，总部集中显示。",
    "集团在本地有{n}家{sw}，每家装{m}个{cw}，画面全部汇总到总部。",
    "需要接{n}家{sw}的{cw}，每家{m}路，实时回传总部电视墙。",
    "客户统计下来{n}家{sw}，每家安装{m}个{cw}，都要传回总部。",
    "{n}家{sw}，每个门店布{m}路{cw}，统一上墙到总部。",
    "我们计划给{n}家{sw}装监控，每家{m}台{cw}，总部统一查看。",
    "有{n}家{sw}的监控要联网，每家装{m}路{cw}，汇总回总部上墙。",
    "客户提出{n}家{sw}，每家门店装{m}个{cw}，全部回传总部大屏。",
    "{n}家{sw}同步改造，每家布放{m}路{cw}，录像传回总部。",
    "项目包含{n}家{sw}，每家装{m}路{cw}，总部电视墙集中显示。",
    "客户这边共{n}家{sw}，每家装{m}路{cw}，全部回传总部上墙。",
]

CROSS_TRAIN_TPLS = [
    "{a}{site}装了{cams}，需要传到{b}{target}，{wan}。",
    "客户要把{a}{site}的{cams}传到{b}总部，走异地组网，{wan}。",
    "{a}到{b}跨城联网，{a}这边{cams}要传过去，{wan}。",
    "异地组网：{a}{site}有{cams}，回传到{b}{target}，{wan}。",
    "{a}现场{cams}，计划传到{b}办公室，{wan}，属于跨城项目。",
    "客户在{a}和{b}各有一点，{a}{site}的{cams}要传到{b}，{wan}。",
    "{a}{site}有{cams}，要求网传到{b}{target}，{wan}。",
    "跨地域组网，把{a}{site}的{cams}汇总到{b}，{wan}。",
    "{a}分部装了{cams}，需要回传到{b}中心，{wan}。",
    "{a}{site}的{cams}要送到{b}总部，做异地组网，{wan}。",
    "客户要求把{a}的{cams}传到{b}，两端异地组网，{wan}。",
    "{a}厂区有{cams}，希望实时传到{b}{target}，{wan}。",
    "从{a}{site}到{b}做跨城视频联网，{cams}需要回传，{wan}。",
    "{a}{site}监控{cams}，要跨市传到{b}，{wan}。",
    "客户在{a}{site}部署了{cams}，全部传到{b}总部，{wan}。",
    "{a}和{b}异地互联，需要把{a}侧{cams}传过去，{wan}。",
    "{a}{site}有{cams}，录像要传回{b}{target}，{wan}。",
    "{a}站点装了{cams}，通过异地组网传到{b}，{wan}。",
    "要把{a}的{cams}网传到{b}{target}，{wan}。",
    "{a}{site}的{cams}统一回传到{b}值班室，{wan}。",
]

CLARIFY_TRAIN_TPLS = [
    # missing stores, per-store known
    "一共几家{sw}还没说，但每家装{m}路{cw}，都要回传总部上墙。",
    "{sw}数量待定，每家{m}个{cw}，画面统一回传总部。",
    "还不清楚有几家{sw}，每家装{m}台{cw}，需要汇总到总部。",
    "客户没说{sw}总数，每家配{m}路{cw}，要求回传总部上墙。",
    # missing per-store, stores known
    "{n}家{sw}要装监控回传总部，每家装几路还没说。",
    "确定有{n}家{sw}，每家{cw}数量没定，画面要传回总部上墙。",
    "{n}家{sw}需要远程看店并回传总部，每店装多少路{cw}没写。",
    "客户有{n}家{sw}，每家布几路{cw}还要再确认，先按回传总部上墙。",
    # missing both
    "有若干{sw}准备装{cw}并回传总部，{sw}数量和每店路数都没写。",
    "几家{sw}要做监控联网，每店几路也没说，统一传回总部。",
    "客户只说要给旗下{sw}装监控上墙，具体几家、每店几路都没给。",
    "计划接一批{sw}的{cw}回传总部，数量和每店路数都待补充。",
    # cross missing total cameras, wan known
    "{a}和{b}之间要做异地组网，摄像头总路数没给，宽带{w}M。",
    "客户要把{a}的监控传到{b}，走跨城组网，具体多少路没说，带宽{w}Mbps。",
    "{a}到{b}异地组网，需传摄像头，数量待定，专线{w}M。",
    "{a}{site}的监控要网传到{b}，路数还没定，出口带宽{w}M。",
    # cross missing total cameras, wan unknown
    "要把{a}的监控传到{b}做跨城组网，有多少路还没说，宽带也没写。",
    "{a}和{b}异地互联，摄像头数量还没确定，必须先补总路数。",
    "跨地域联网把{a}监控汇总到{b}，具体路数没有给。",
    "{a}{site}有一批摄像头要传到{b}，数量未知，属于异地组网。",
    # vague batch
    "{a}有一堆监控要传到{b}做异地组网，具体路数还没定。",
    "客户说{a}现场有些摄像头要传回{b}，总数没写。",
    "{a}侧的监控准备跨城传到{b}，大概有一批，数量没确认。",
    "{a}{site}有若干{cw}要传到{b}，需要先确认总路数。",
]

OTHER_TRAIN_TPLS = [
    "办公室有{n}名员工，主要想解决WiFi覆盖和漫游问题。",
    "公司新租了{n}个工位，想做无线网络和上网行为管理。",
    "宿舍楼有{n}间房，需要做无线AP覆盖。",
    "会议室要装{n}个无线接入点，方便访客上网。",
    "仓库想做无线盘点，面积{m}平方米，需要稳定信号。",
    "厂房有{n}台机床，想了解工业交换机和网络布线。",
    "机房要新增精密空调和UPS，面积{m}平方米。",
    "弱电间有{n}个机柜，需要整理跳线和配线架。",
    "新办公楼有{n}层，准备做综合布线和电话系统。",
    "财务室有{n}台打印机经常脱机，IT问怎么排查。",
    "前台有{n}台电脑上不了网，想检查路由设置。",
    "公司想装门禁和考勤系统，覆盖{n}个门口。",
    "厂区要做公共广播，大约{n}个分区。",
    "酒店有{n}间客房，想升级房间无线覆盖。",
    "食堂要装{n}个监控，只在本地录像。",
    "小超市想装{m}个摄像头，只在店里保存。",
    "单店装{n}路摄像头，本地录像，不联网。",
    "仓库要装{m}个摄像头，只做本地存储。",
    "门店想装监控，只在店里看，不往外传。",
    "家里想装{n}个摄像头看院子，本地保存。",
    "公司需要采购{n}台服务器做文件共享。",
    "会议室要装LED大屏和视频会议终端，{m}人使用。",
    "停车场要装道闸和车牌识别，共{n}个入口。",
    "食堂想做智能点餐和收银系统，{n}个窗口。",
    "办公室想换{n}台笔记本电脑，问采购建议。",
    "公司要做机房环境监测，{n}个温湿度点位。",
    "园区有{n}个路灯点位，想做智能照明改造。",
    "商店想装电子价签，大约{m}个货架。",
]

MULTI_DEV_TPLS = [
    "客户报了{n}家{sw}，每家要装{m}路{cw}，画面统一回传总部上墙。",
    "旗下共{n}家{sw}，每家安装{m}个{cw}，总部集中显示。",
    "这次接入{n}家{sw}，每家布{m}台{cw}，录像回传总部。",
    "项目覆盖{n}家{sw}，每家配{m}路{cw}，全部汇总到总部大屏。",
    "{n}家{sw}需要监控联网，每家装{m}个{cw}，统一上墙到总部。",
    "客户准备给{n}家{sw}装{cw}，每家{m}路，画面都要传回总部。",
]

CROSS_DEV_TPLS = [
    "{a}{site}现场有{cams}，要跨城传到{b}{target}，{wan}。",
    "客户要把{a}{site}的{cams}异地传到{b}，{wan}。",
    "{a}到{b}做跨地域联网，{a}侧{cams}需要回传，{wan}。",
    "{a}{site}装了{cams}，要求网传到{b}总部，{wan}。",
    "从{a}到{b}异地组网，把{cams}传过去，{wan}。",
    "{a}分部有{cams}，需要传到{b}中心，走跨市组网，{wan}。",
]

CLARIFY_DEV_TPLS = [
    "几家{sw}要做监控回传总部上墙还没说，每家装{m}路{cw}。",
    "{n}家{sw}准备装监控，每店装几路{cw}还没定，画面要回传总部。",
    "旗下{sw}要装监控并传回总部，门店数量和每店路数都待确认。",
    "{a}和{b}之间要异地组网传监控，总路数没给，宽带{w}M。",
    "要把{a}的监控网传到{b}，有多少路还没说，宽带也没写。",
    "{a}有一批摄像头要传到{b}做异地组网，具体多少路还没定。",
]

OTHER_DEV_TPLS = [
    "分公司有{n}名员工，问WiFi怎么做到全覆盖。",
    "培训室想装{n}个无线AP，供学员上网。",
    "配电间需要新增UPS和空调，面积{m}平方米。",
    "办公室要整理{n}个弱电柜，重新做标签和跳线。",
    "财务室{n}台打印机共享经常掉线，怎么排查。",
    "仓库想装{m}个本地监控，只存本地不联网。",
    "旗舰店要做门禁和考勤，覆盖{n}个通道。",
    "园区食堂需要广播系统，大约{n}个区域。",
]


def build_multi(rows: list[dict], split: str, templates: list[str], n_per: int, n_vals: list[int], m_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            n = n_vals[(fi * 3 + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi + 1) % len(m_vals)]
            sw = STORE_WORDS[(fi + vi) % len(STORE_WORDS)]
            cw = CAM_WORDS[(fi + vi * 2) % len(CAM_WORDS)]
            text = tpl.format(n=cn_num(n, vi), m=cn_num(m, vi + 1), sw=sw, cw=cw)
            gold = make_gold(
                "multi_site_cctv",
                stores=n,
                cameras_per_store=m,
                cameras_total=n * m,
                hq_display=True,
            )
            add(rows, split, "multi_site_cctv", f"{split}-multi-{fi + 1:02d}", text, gold)


def build_cross(rows: list[dict], split: str, templates: list[str], n_per: int, c_vals: list[int], wan_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            a, b = PLACES[(fi * 2 + vi) % len(PLACES)]
            site = SITES[(fi + vi) % len(SITES)]
            target = SITE_TARGETS[(fi + vi * 2) % len(SITE_TARGETS)]
            c = c_vals[(fi + vi * 3) % len(c_vals)]
            fuzzy = (vi == n_per - 1 and fi % 3 == 0)
            unit, noun = CAM_MEASURE[(fi + vi) % len(CAM_MEASURE)]
            cams = f"{cn_num(c, vi)}{'多' if fuzzy else ''}{unit}{noun}"
            missing_wan = (vi % 5 == 4)
            if missing_wan:
                wan_phrase, wan_val = "宽带没写", None
            else:
                w = wan_vals[(fi + vi * 2) % len(wan_vals)]
                wan_val = w
                wan_phrase = [
                    f"宽带{w}M",
                    f"宽带{w}Mbps",
                    f"专线{w}M",
                    f"出口带宽{w}M",
                    f"带宽{w}Mbps",
                    f"{w}M宽带",
                    f"原话写明{w}M宽带",
                ][(fi + vi) % 7]
            text = tpl.format(a=a, b=b, site=site, target=target, cams=cams, wan=wan_phrase)
            gold = make_gold(
                "cross_site_cctv",
                cameras=c,
                cameras_total=c,
                wan_mbps=wan_val,
                hq_display=False,
            )
            add(rows, split, "cross_site_cctv", f"{split}-cross-{fi + 1:02d}", text, gold)


def build_clarify(rows: list[dict], split: str, templates: list[str], n_per: int, n_vals: list[int], m_vals: list[int], wan_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi + vi * 2) % len(m_vals)]
            sw = STORE_WORDS[(fi + vi) % len(STORE_WORDS)]
            cw = CAM_WORDS[(fi + vi * 2) % len(CAM_WORDS)]
            a, b = PLACES[(fi * 2 + vi) % len(PLACES)]
            w = wan_vals[(fi + vi) % len(wan_vals)]
            has_stores = "{n}" in tpl
            has_per = "{m}" in tpl
            has_cam_total = "摄像头总路数" in tpl or "监控传到" in tpl or "传给" in tpl
            kw = {"hq_display": False}
            if has_stores:
                kw["stores"] = n
            if has_per:
                kw["cameras_per_store"] = m
            if "{w}" in tpl:
                kw["wan_mbps"] = w
            # multi-site clarify rows all contain 回传总部, hence hq_display=true.
            if any(k in tpl for k in ("总部", "上墙", "看店", "门店", "旗下")):
                kw["hq_display"] = True
            text = tpl.format(
                n=cn_num(n, vi),
                m=cn_num(m, vi + 1),
                sw=sw,
                cw=cw,
                a=a,
                b=b,
                site=SITES[(fi + vi) % len(SITES)],
                w=w,
            )
            gold = make_gold("unclear", **kw)
            add(rows, split, "unclear", f"{split}-clarify-{fi + 1:02d}", text, gold)


OTHER_SUFFIXES = [
    "", "，想先了解方案。", "，麻烦给点建议。", "，需要做预算。",
    "，场地已经看过。", "，预计下个月施工。", "，负责人想先确认。", "，目前只是咨询。",
]


def build_other(rows: list[dict], split: str, templates: list[str], n_per: int, n_vals: list[int], m_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            n = n_vals[(fi * 2 + vi) % len(n_vals)]
            m = m_vals[(fi + vi * 3) % len(m_vals)]
            text = tpl.format(n=cn_num(n, vi), m=cn_num(m, vi + 1))
            if ("{n}" not in tpl) or ("{m}" not in tpl):
                suffix = OTHER_SUFFIXES[vi]
                if suffix:
                    text = text.rstrip("。") + suffix
            gold = make_gold("other")
            add(rows, split, "other", f"{split}-other-{fi + 1:02d}", text, gold)


NUM_RE = re.compile(r"[0-9零〇一二两三四五六七八九十百千万]+")


def skeleton(text: str) -> str:
    """Coarse template skeleton used only to reject cross-split template copying."""
    s = NUM_RE.sub("#", text)
    for w in sorted(STORE_WORDS, key=len, reverse=True):
        s = s.replace(w, "S")
    for w in sorted(CAM_WORDS, key=len, reverse=True):
        s = s.replace(w, "C")
    for p in sorted([p for pair in PLACES for p in pair], key=len, reverse=True):
        s = s.replace(p, "P")
    for w in sorted(SITES + SITE_TARGETS + ["总部"], key=len, reverse=True):
        s = s.replace(w, "T")
    s = re.sub(r"[，,。.：:；;！!？?、\s]", "", s)
    s = re.sub(r"多?(个|路|台|只|套|支|点|处|部|家|间|层)", "U", s)
    return s


def add_messages(rows: list[dict]):
    for r in rows:
        r["messages"] = [
            {"role": "user", "content": build_prompt(r["text"])},
            {"role": "assistant", "content": json.dumps(r["gold"], ensure_ascii=False, separators=(",", ":"))},
        ]


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def load_old_texts() -> set[str]:
    old: set[str] = set()
    for rel in [
        "fixtures/semantic-training/train_sft.jsonl",
        "fixtures/semantic-training/val_sft.jsonl",
    ]:
        p = ROOT / rel
        if not p.exists():
            continue
        for line in p.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            obj = json.loads(line)
            u = next((m["content"] for m in obj.get("messages", []) if m.get("role") == "user"), None)
            if u:
                old.add(u)
    return old


def main() -> int:
    train: list[dict] = []
    dev: list[dict] = []

    build_multi(train, "train", MULTI_TRAIN_TPLS, 8, [3, 4, 5, 6, 7, 8, 9, 10, 11, 12], [3, 4, 5, 6, 7, 8])
    build_cross(train, "train", CROSS_TRAIN_TPLS, 8, [12, 16, 18, 20, 24, 30, 36, 40, 48, 60], [100, 200, 300, 500, 1000])
    build_clarify(train, "train", CLARIFY_TRAIN_TPLS, 8, [3, 4, 5, 6, 7, 8, 9, 10], [3, 4, 5, 6, 7, 8], [100, 200, 300, 500, 1000])
    build_other(train, "train", OTHER_TRAIN_TPLS, 8, [8, 10, 12, 15, 18, 20, 24, 30, 36, 45, 50, 60, 80], [4, 6, 8, 10, 12, 16, 20, 24, 30])

    build_multi(dev, "dev", MULTI_DEV_TPLS, 8, [4, 5, 6, 7, 8, 9, 10, 11], [3, 4, 5, 6, 7, 8])
    build_cross(dev, "dev", CROSS_DEV_TPLS, 8, [14, 18, 22, 26, 32, 38, 44, 52], [100, 200, 300, 500, 1000])
    build_clarify(dev, "dev", CLARIFY_DEV_TPLS, 8, [3, 5, 6, 8, 9, 10], [4, 5, 6, 7], [200, 300, 500, 1000])
    build_other(dev, "dev", OTHER_DEV_TPLS, 8, [9, 12, 16, 20, 25, 30, 40], [5, 8, 12, 16, 20, 28])

    blind = [json.loads(l) for l in (ROOT / "fixtures/semantic-blind-v1/test.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
    old = load_old_texts()

    for name, rows in [("train", train), ("dev", dev)]:
        texts = [r["text"] for r in rows]
        assert len(texts) == len(set(texts)), f"duplicate text in {name}"
        golds_ok = all(validate_schema(r["gold"])[0] for r in rows)
        assert golds_ok, f"invalid gold in {name}"

    train_texts = {r["text"] for r in train}
    dev_texts = {r["text"] for r in dev}
    blind_texts = {r["text"] for r in blind}
    assert not (train_texts & dev_texts), f"train/dev exact overlap: {sorted(train_texts & dev_texts)[:3]}"
    assert not (train_texts & blind_texts), f"train/blind exact overlap: {sorted(train_texts & blind_texts)[:3]}"
    assert not (dev_texts & blind_texts), f"dev/blind exact overlap: {sorted(dev_texts & blind_texts)[:3]}"
    assert not (train_texts & old), f"train overlaps old SFT: {sorted(train_texts & old)[:3]}"
    assert not (dev_texts & old), f"dev overlaps old SFT: {sorted(dev_texts & old)[:3]}"

    train_sk = {skeleton(t) for t in train_texts}
    dev_sk = {skeleton(t) for t in dev_texts}
    blind_sk = {skeleton(t) for t in blind_texts}
    assert not (train_sk & dev_sk), f"train/dev skeleton overlap: {sorted(train_sk & dev_sk)[:2]}"
    assert not (train_sk & blind_sk), f"train/blind skeleton overlap: {sorted(train_sk & blind_sk)[:2]}"
    assert not (dev_sk & blind_sk), f"dev/blind skeleton overlap: {sorted(dev_sk & blind_sk)[:2]}"

    add_messages(train)
    add_messages(dev)

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    train_path = OUT_DIR / "train_sft.jsonl"
    dev_path = OUT_DIR / "dev_sft.jsonl"
    train_path.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in train) + "\n", encoding="utf-8")
    dev_path.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in dev) + "\n", encoding="utf-8")

    manifest = {
        "dataset": "semantic-flat-training-v1",
        "seed": SEED,
        "contract": "semantic-flat-v1",
        "prompt_file": "fixtures/semantic-runtime/prompt.txt",
        "description": "生产扁平契约（4 intent / 7 顶层字段）无泄漏 SFT 数据；train/dev/盲测使用互不重叠的手写句式族。",
        "counts": {
            "train": len(train),
            "dev": len(dev),
            "train_by_kind": dict(Counter(r["kind"] for r in train)),
            "dev_by_kind": dict(Counter(r["kind"] for r in dev)),
        },
        "leakage_checks": {
            "exact_overlap_train_dev": 0,
            "exact_overlap_train_blind": 0,
            "exact_overlap_dev_blind": 0,
            "exact_overlap_train_old_sft": 0,
            "exact_overlap_dev_old_sft": 0,
            "skeleton_overlap_train_dev": 0,
            "skeleton_overlap_train_blind": 0,
            "skeleton_overlap_dev_blind": 0,
        },
        "acceptance_gate_blind_v1": {
            "runner": "scripts/run_semantic_baseline.py（生产 parse_demand_text + 随包 llama-cli b13547 + canonical prompt + enable_thinking=false）",
            "wrong_accept": 0,
            "accept_multi": ">= 57/60",
            "accept_cross": ">= 44/48",
            "clarify": ">= 46/48",
            "fallback": "= 42/42",
            "rule_success": "= 6/6",
            "note": "仅在同架构 GGUF Q4_K_M + 生产 llama-cli 全链路验收达标后才谈接入；不达标不静默替换生产权重。",
        },
        "files": {
            "train_sft.jsonl": {"sha256": sha256_text(train_path.read_text(encoding="utf-8")), "rows": len(train)},
            "dev_sft.jsonl": {"sha256": sha256_text(dev_path.read_text(encoding="utf-8")), "rows": len(dev)},
        },
    }
    (OUT_DIR / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())