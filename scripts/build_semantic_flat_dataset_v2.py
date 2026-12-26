#!/usr/bin/env python3
"""Build semantic-flat-training-v2: v1 clean data + broader wording coverage.

Purpose:
  - v1b LoRA restored cross-site recall (21/48 -> 48/48 on blind-v1) but lost
    2 multi-site rows (60/60 -> 58/60) because its 768 training rows only used a
    narrow "每家装" phrasing.  v2 keeps all v1 train/dev rows and adds new,
    hand-written families for measure words, per-store prefixes, Chinese
    numerals and single-site negatives, without copying blind-v1 or blind-v2.
  - Same flat contract and same output; no prompt or schema change.
"""
from __future__ import annotations

import hashlib
import json
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
from build_semantic_flat_dataset import (  # noqa: E402
    CAM_WORDS,
    OTHER_SUFFIXES,
    PLACES,
    SITES,
    SITE_TARGETS,
    STORE_WORDS,
    cn_num,
    make_gold,
    skeleton,
)
from semantic_eval_common import build_prompt, validate_schema  # noqa: E402

OUT_DIR = ROOT / "fixtures" / "semantic-flat-training-v2"
V1_DIR = ROOT / "fixtures" / "semantic-flat-training"
SEED = 20261222

MULTI_EXTRA_TPLS = [
    "我们这边{n}家{sw}都要接监控，每个点装{m}个{cw}，画面统一送到总部。",
    "接了一个{n}处{sw}的项目，每处布{m}台{cw}，所有录像汇总到总部。",
    "客户名下共{n}间{sw}，每间需要{m}路{cw}，总部统一查看。",
    "这次覆盖{n}个{sw}，每个店装{m}个{cw}，视频都接回总部。",
    "连锁网点改造，涉及{n}家{sw}，单店配{m}路{cw}，全部传回总部。",
    "客户想给{n}家{sw}上监控，每一家装{m}个{cw}，要求总部集中显示。",
    "项目包含{n}处{sw}，每个点安装{m}台{cw}，画面汇总到总部值班室。",
    "一共{n}家{sw}，各家安装{m}路{cw}，统一接入总部大屏。",
    "客户报来{n}家{sw}，计划每家{m}个{cw}，全部汇到总部。",
    "集团在本地经营{n}家{sw}，每个门店部署{m}台{cw}，总部集中监控。",
    "这次{n}处{sw}要做远程看店，每处装{m}个{cw}，录像传回总部。",
    "客户要接{n}间{sw}的监控，每间布{m}个{cw}，总部统一调看。",
    "{n}家{sw}监控联网，每家配{m}路{cw}，所有视频汇总到总部。",
    "我们负责{n}个{sw}的摄像头，每家{m}个{cw}，需要回传总部上墙。",
    "客户这边统计了{n}家{sw}，每家安装{m}个{cw}，总部值班室集中看。",
    "旗下经营{n}处{sw}，每个点配{m}路{cw}，录像都送回总部。",
    "门店项目共{n}家{sw}，每一家{m}个{cw}，全部汇总到总部平台。",
    "这次要接{n}间{sw}，单店{m}个{cw}，统一回传总部。",
    "客户有{n}个{sw}，每个点布{m}个{cw}，画面统一汇总到总部。",
    "分公司在本地有{n}家{sw}，每家要装{m}路{cw}，都传到总部显示。",
    "项目要覆盖{n}家{sw}，每家门店{m}个{cw}，总部统一上墙。",
    "需要给{n}家{sw}装监控，每个店布{m}路{cw}，全部传回总部。",
    "客户共{n}处{sw}，每处安装{m}个{cw}，总部集中呈现。",
    "我们在本地有{n}家{sw}，每家门店装{m}台{cw}，要求汇总到总部。",
]

CROSS_EXTRA_TPLS = [
    "客户把{a}{site}的{cams}传到{b}{target}，走跨城组网，{wan}。",
    "跨市项目：{a}{site}有{cams}，要回传{b}，{wan}。",
    "{a}和{b}要做异地互联，把{a}的{cams}传到{b}，{wan}。",
    "{a}{site}现场装了{cams}，通过专线传到{b}，{wan}。",
    "要把{a}{site}的{cams}实时传到{b}{target}，做跨地区组网，{wan}。",
    "客户计划把{a}的{cams}网传到{b}{target}，{wan}。",
    "{a}到{b}异地组网项目，{a}侧{cams}需要传过去，{wan}。",
    "客户在{a}有个点，装了{cams}，需要传到{b}总部，{wan}。",
    "从{a}{site}到{b}{target}做跨城联网，把{cams}汇总过去，{wan}。",
    "{a}和{b}跨城互联，{a}侧{cams}要传到{b}，{wan}。",
    "{a}{site}的{cams}需要异地回传{b}{target}，{wan}。",
    "客户要把{a}{site}的{cams}送到{b}，走异地组网，{wan}。",
]

CLARIFY_EXTRA_TPLS = [
    "客户没说具体几家{sw}，每店{m}个{cw}，统一传回总部。",
    "{n}家{sw}要做监控联网，每店装多少路{cw}说不清，先回传总部。",
    "{sw}数量待确认，每家{m}路{cw}，需要汇总到总部。",
    "{n}家{sw}，每家{cw}路数没定，画面要回总部。",
    "{a}和{b}异地组网传监控，摄像头路数还没给，宽带{w}M。",
    "要把{a}的{cw}传到{b}做跨城组网，有多少路没写，带宽{w}Mbps。",
    "{a}{site}有一批{cw}要传到{b}，数量待定。",
    "{a}和{b}要跨城互联传监控，路数和宽带都没确认。",
]

OTHER_EXTRA_TPLS = [
    "公司有{n}个工位，想做无线覆盖和有线点位。",
    "培训室要装{n}个AP，学员上网用。",
    "仓库有{m}个摄像头，只做本地存储。",
    "小卖部装{m}路监控，只在店里看。",
    "园区有{n}栋楼，想做门禁对讲。",
    "办公室有{n}台电脑需要布线。",
    "厂房有{n}个配电柜，想了解工业交换机。",
    "会议室要装视频会议终端，{m}人使用。",
    "厂区要装{m}个路灯控制器。",
    "餐厅有{n}个收银台，想升级网络。",
    "车间有{m}台设备要联网，需要工业网络方案。",
    "宿舍有{n}间房，想装无线AP。",
]


def row_from_v1(path: Path) -> list[dict]:
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        obj = json.loads(line)
        out.append(
            {
                "id": obj["id"],
                "split": obj["split"],
                "family": obj["family"],
                "kind": obj["kind"],
                "text": obj["text"],
                "gold": obj["gold"],
            }
        )
    return out


def add_row(rows: list[dict], split: str, kind: str, family: str, text: str, gold: dict):
    text = text.strip()
    assert text, "empty text"
    rows.append(
        {
            "id": f"{split}-v2-{len(rows) + 1:04d}",
            "split": split,
            "family": family,
            "kind": kind,
            "text": text,
            "gold": gold,
        }
    )


def build_multi_extra(rows: list[dict], split: str, templates: list[str], n_per: int, n_vals: list[int], m_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            n = n_vals[(fi * 3 + vi) % len(n_vals)]
            m = m_vals[(fi * 2 + vi + 1) % len(m_vals)]
            sw = STORE_WORDS[(fi + vi * 3) % len(STORE_WORDS)]
            cw = CAM_WORDS[(fi + vi * 2) % len(CAM_WORDS)]
            text = tpl.format(n=cn_num(n, vi), m=cn_num(m, vi + 1), sw=sw, cw=cw)
            gold = make_gold(
                "multi_site_cctv",
                stores=n,
                cameras_per_store=m,
                cameras_total=n * m,
                hq_display=True,
            )
            add_row(rows, split, "multi_site_cctv", f"{split}-v2-multi-{fi + 1:02d}", text, gold)


def build_cross_extra(rows: list[dict], split: str, templates: list[str], n_per: int, c_vals: list[int], wan_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            a, b = PLACES[(fi * 3 + vi) % len(PLACES)]
            site = SITES[(fi + vi * 2) % len(SITES)]
            target = SITE_TARGETS[(fi + vi * 3) % len(SITE_TARGETS)]
            c = c_vals[(fi + vi * 3) % len(c_vals)]
            fuzzy = (vi == n_per - 1 and fi % 3 == 1)
            unit, noun = [("个", "摄像头"), ("路", "监控"), ("台", "摄像机"), ("个", "探头"), ("路", "视频监控"), ("个", "监控点位")][(fi + vi) % 6]
            cams = f"{cn_num(c, vi)}{'多' if fuzzy else ''}{unit}{noun}"
            missing_wan = (vi % 5 == 3)
            if missing_wan:
                wan_phrase, wan_val = "宽带没写", None
            else:
                w = wan_vals[(fi + vi * 2) % len(wan_vals)]
                wan_val = w
                wan_phrase = [
                    f"宽带{w}M", f"专线{w}M", f"出口带宽{w}Mbps", f"带宽{w}M", f"{w}M宽带",
                ][(fi + vi) % 5]
            text = tpl.format(a=a, b=b, site=site, target=target, cams=cams, wan=wan_phrase)
            gold = make_gold(
                "cross_site_cctv",
                cameras=c,
                cameras_total=c,
                wan_mbps=wan_val,
                hq_display=False,
            )
            add_row(rows, split, "cross_site_cctv", f"{split}-v2-cross-{fi + 1:02d}", text, gold)


def build_clarify_extra(rows: list[dict], split: str, templates: list[str], n_per: int, n_vals: list[int], m_vals: list[int], wan_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            n = n_vals[(fi + vi) % len(n_vals)]
            m = m_vals[(fi + vi * 2) % len(m_vals)]
            sw = STORE_WORDS[(fi + vi * 2) % len(STORE_WORDS)]
            cw = CAM_WORDS[(fi + vi) % len(CAM_WORDS)]
            a, b = PLACES[(fi * 2 + vi) % len(PLACES)]
            w = wan_vals[(fi + vi) % len(wan_vals)]
            has_stores = "{n}" in tpl
            has_per = "{m}" in tpl
            kw = {"hq_display": False}
            if has_stores:
                kw["stores"] = n
            if has_per:
                kw["cameras_per_store"] = m
            if "{w}" in tpl:
                kw["wan_mbps"] = w
            if any(k in tpl for k in ("总部", "上墙", "看店", "门店", "回传总部")):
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
            add_row(rows, split, "unclear", f"{split}-v2-clarify-{fi + 1:02d}", text, gold)


def build_other_extra(rows: list[dict], split: str, templates: list[str], n_per: int, n_vals: list[int], m_vals: list[int]):
    for fi, tpl in enumerate(templates):
        for vi in range(n_per):
            n = n_vals[(fi * 2 + vi) % len(n_vals)]
            m = m_vals[(fi + vi * 3) % len(m_vals)]
            text = tpl.format(n=cn_num(n, vi), m=cn_num(m, vi + 1))
            if ("{n}" not in tpl) or ("{m}" not in tpl):
                suffix = OTHER_SUFFIXES[vi % len(OTHER_SUFFIXES)]
                if suffix:
                    text = text.rstrip("。") + suffix
            gold = make_gold("other")
            add_row(rows, split, "other", f"{split}-v2-other-{fi + 1:02d}", text, gold)


def add_messages(rows: list[dict]):
    for r in rows:
        r["messages"] = [
            {"role": "user", "content": build_prompt(r["text"])},
            {"role": "assistant", "content": json.dumps(r["gold"], ensure_ascii=False, separators=(",", ":"))},
        ]


def load_split_texts(path: Path) -> set[str]:
    out = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        obj = json.loads(line)
        if "text" in obj:
            out.add(obj["text"])
        else:
            u = next(m["content"] for m in obj["messages"] if m.get("role") == "user")
            out.add(u)
    return out


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def main() -> int:
    train = row_from_v1(V1_DIR / "train_sft.jsonl")
    dev = row_from_v1(V1_DIR / "dev_sft.jsonl")

    build_multi_extra(train, "train", MULTI_EXTRA_TPLS, 6, [3, 5, 6, 8, 10, 13, 16], [3, 4, 5, 6, 7, 8, 9])
    build_cross_extra(train, "train", CROSS_EXTRA_TPLS, 6, [10, 14, 18, 22, 28, 36, 44], [100, 200, 300, 500, 1000])
    build_clarify_extra(train, "train", CLARIFY_EXTRA_TPLS, 6, [3, 4, 6, 8, 10, 12], [3, 5, 6, 8], [100, 200, 300, 500, 1000])
    build_other_extra(train, "train", OTHER_EXTRA_TPLS, 4, [8, 12, 16, 20, 30, 40], [4, 6, 10, 16, 24, 30])

    # dev stays exactly v1 dev to remain a comparable diagnostics set.
    train_texts = [r["text"] for r in train]
    dev_texts = [r["text"] for r in dev]
    assert len(train_texts) == len(set(train_texts)), "duplicate text in train v2"
    assert len(dev_texts) == len(set(dev_texts)), "duplicate text in dev v2"
    for r in train + dev:
        ok, err = validate_schema(r["gold"])
        assert ok, (r["text"], err)

    train_set, dev_set = set(train_texts), set(dev_texts)
    assert not (train_set & dev_set), f"train/dev exact overlap: {sorted(train_set & dev_set)[:3]}"

    # Never overlap with either blind set (exact or coarse skeleton).
    blinds = []
    for rel in ["fixtures/semantic-blind-v1/test.jsonl", "fixtures/semantic-blind-v2/test.jsonl"]:
        p = ROOT / rel
        if p.exists():
            blinds.append((rel, load_split_texts(p)))
    for rel, b in blinds:
        assert not (train_set & b), f"train/{rel} exact overlap: {sorted(train_set & b)[:3]}"
        assert not (dev_set & b), f"dev/{rel} exact overlap: {sorted(dev_set & b)[:3]}"
        train_sk = {skeleton(t) for t in train_set}
        dev_sk = {skeleton(t) for t in dev_set}
        b_sk = {skeleton(t) for t in b}
        assert not (train_sk & b_sk), f"train/{rel} skeleton overlap: {sorted(train_sk & b_sk)[:3]}"
        assert not (dev_sk & b_sk), f"dev/{rel} skeleton overlap: {sorted(dev_sk & b_sk)[:3]}"

    train_sk = {skeleton(t) for t in train_set}
    dev_sk = {skeleton(t) for t in dev_set}
    assert not (train_sk & dev_sk), f"train/dev skeleton overlap: {sorted(train_sk & dev_sk)[:3]}"

    add_messages(train)
    add_messages(dev)

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    train_path = OUT_DIR / "train_sft.jsonl"
    dev_path = OUT_DIR / "dev_sft.jsonl"
    train_path.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in train) + "\n", encoding="utf-8")
    dev_path.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in dev) + "\n", encoding="utf-8")

    manifest = {
        "dataset": "semantic-flat-training-v2",
        "seed": SEED,
        "contract": "semantic-flat-v1",
        "prompt_file": "fixtures/semantic-runtime/prompt.txt",
        "description": "v1 无泄漏训练/开发集 + 新增 24×6 多门店、12×6 跨城、8×6 追问、12×4 非目标句式（门店量词/每店前缀/中文数字/否定例），不复制 v1/v2 盲测句。",
        "counts": {
            "train": len(train),
            "dev": len(dev),
            "train_by_kind": dict(Counter(r["kind"] for r in train)),
            "dev_by_kind": dict(Counter(r["kind"] for r in dev)),
        },
        "leakage_checks": {
            "exact_overlap_train_dev": 0,
            "skeleton_overlap_train_dev": 0,
            "exact_overlap_train_blind_v1": 0,
            "exact_overlap_dev_blind_v1": 0,
            "skeleton_overlap_train_blind_v1": 0,
            "skeleton_overlap_dev_blind_v1": 0,
            "exact_overlap_train_blind_v2": 0,
            "exact_overlap_dev_blind_v2": 0,
            "skeleton_overlap_train_blind_v2": 0,
            "skeleton_overlap_dev_blind_v2": 0,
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