#!/usr/bin/env python3
"""Build semantic-flat-training-v3: v2 balanced + small cross Mbps + local-only negatives.

Purpose:
  - v2-120 fixed multi-site wording generalization (60/60 on both blind sets)
    but lost cross-site recall; continuing from its adapter collapsed safety.
  - v3 starts from base again, keeps all v2 rows, and adds only a small number
    of cross-site Mbps/number disambiguation rows plus additional single-site
    local-only surveillance negatives, so longer/balanced training does not
    bias the intent prior toward cross_site_cctv.
  - Fresh templates only; leakage check rejects exact or coarse-skeleton
    overlap with blind-v1 / blind-v2.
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
    PLACES,
    SITES,
    SITE_TARGETS,
    cn_num,
    make_gold,
    skeleton,
)
from semantic_eval_common import build_prompt, validate_schema  # noqa: E402

V2_DIR = ROOT / "fixtures" / "semantic-flat-training-v2"
OUT_DIR = ROOT / "fixtures" / "semantic-flat-training-v3"
BLIND_V1 = ROOT / "fixtures" / "semantic-blind-v1" / "test.jsonl"
BLIND_V2 = ROOT / "fixtures" / "semantic-blind-v2" / "test.jsonl"

CROSS_MBPS_TPLS = [
    "项目要把{a}{site}的{cams}汇总到{b}{target}，走跨地区联网，{wan}。",
    "{a}这边的{cams}要传输到{b}，做跨城互联，{wan}。",
    "客户计划从{a}{site}向{b}{target}回传{cams}，异地组网，{wan}。",
    "为了把{a}{site}的{cams}送到{b}{target}，需要跨市联网，{wan}。",
    "跨城项目：{a}侧的{cams}统一传到{b}{target}，{wan}。",
    "客户在{a}装了{cams}，计划传到{b}{target}，走跨市组网，{wan}。",
    "两地要做跨地区互联，{a}{site}的{cams}需要传往{b}，{wan}。",
    "把{a}{site}的{cams}远程送到{b}{target}，做跨市组网，{wan}。",
]
WAN_FORMS = ["{w}Mbps专线", "专线带宽{w}Mbps", "带宽为{w}Mbps", "宽带是{w}Mbps"]
C_VALS = [14, 22, 26, 28, 30, 36]
W_VALS = [100, 200, 300, 500]

LOCAL_ONLY_TPLS = [
    "{site}装了{n}个{cw}，只在本地录像，不连外网。",
    "{site}有{n}路{cw}，录像机本地存，不传到别处。",
    "{site}的{n}个{cw}接本地NVR，不做跨点传输。",
    "{site}安装了{n}台{cw}，只在本区域看，不上传其他城市。",
    "{site}的{n}路{cw}只做本地存储，不接外网。",
    "本地监控：{site}{n}个{cw}，不联网也不外传。",
    "{site}监控共{n}路{cw}，就地录像，只在本机存档。",
    "{site}配了{n}个{cw}，只接本地硬盘录像机。",
    "{site}自己看{n}个{cw}的画面，不往外地传。",
    "{site}装了{n}台{cw}，视频只存本地，不需要外网。",
    "{site}有{n}个{cw}，仅供现场查看，无需联网。",
    "{site}新增{n}路{cw}，只在门卫室本地显示。",
]
LOCAL_SITES = ["仓库", "厂区", "车间", "办公室", "门店", "机房", "学校", "医院", "园区值班室"]
LOCAL_CAMS = ["摄像头", "监控", "摄像机", "探头", "监控点位"]
C_NUMS = [6, 8, 10, 12, 14, 16, 20, 24]


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def fixture_texts(path: Path) -> list[str]:
    return [json.loads(line)["text"] for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def main() -> int:
    train = [json.loads(l) for l in (V2_DIR / "train_sft.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
    dev = [json.loads(l) for l in (V2_DIR / "dev_sft.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]

    extra = []
    # 8 templates x 4 rows = 32 cross Mbps rows
    for fi, tpl in enumerate(CROSS_MBPS_TPLS):
        for vi in range(4):
            a, b = PLACES[(fi * 5 + vi * 2 + 1) % len(PLACES)]
            site = SITES[(fi * 2 + vi) % len(SITES)]
            target = SITE_TARGETS[(fi + vi * 2) % len(SITE_TARGETS)]
            c = C_VALS[(fi * 3 + vi * 2) % len(C_VALS)]
            w = W_VALS[(fi + vi * 3) % len(W_VALS)]
            unit, noun = [("个", "摄像头"), ("路", "监控"), ("台", "摄像机"), ("个", "探头")][(fi + vi) % 4]
            cams = f"{c}{unit}{noun}" if vi % 2 else f"{cn_num(c, vi // 2)}{unit}{noun}"
            wan = WAN_FORMS[(fi + vi) % len(WAN_FORMS)].format(w=w)
            text = tpl.format(a=a, b=b, site=site, target=target, cams=cams, wan=wan)
            gold = make_gold("cross_site_cctv", cameras=c, cameras_total=c, wan_mbps=w, hq_display=False)
            assert validate_schema(gold)[0], (text, validate_schema(gold)[1])
            extra.append({
                "id": f"train-v3-cross-mbps-{fi + 1:02d}-{vi + 1:02d}",
                "split": "train",
                "family": f"train-v3-cross-mbps-{fi + 1:02d}",
                "kind": "cross_site_cctv",
                "text": text,
                "gold": gold,
            })

    # 12 templates x 4 rows = 48 local-only negatives
    for fi, tpl in enumerate(LOCAL_ONLY_TPLS):
        for vi in range(4):
            site = LOCAL_SITES[(fi * 2 + vi) % len(LOCAL_SITES)]
            n = C_NUMS[(fi + vi * 2) % len(C_NUMS)]
            cw = LOCAL_CAMS[(fi + vi) % len(LOCAL_CAMS)]
            text = tpl.format(site=site, n=f"{n}", cw=cw)
            gold = make_gold("other")
            assert validate_schema(gold)[0], (text, validate_schema(gold)[1])
            extra.append({
                "id": f"train-v3-local-only-{fi + 1:02d}-{vi + 1:02d}",
                "split": "train",
                "family": f"train-v3-local-only-{fi + 1:02d}",
                "kind": "other",
                "text": text,
                "gold": gold,
            })

    for r in extra:
        r["messages"] = [
            {"role": "user", "content": build_prompt(r["text"])},
            {"role": "assistant", "content": json.dumps(r["gold"], ensure_ascii=False, separators=(",", ":"))},
        ]
    train = train + extra
    train_texts = [r["text"] for r in train]
    dev_texts = [r["text"] for r in dev]
    assert len(train_texts) == len(set(train_texts)), "duplicate text in train v3"

    train_sk = {skeleton(t) for t in train_texts}
    dev_sk = {skeleton(t) for t in dev_texts}
    assert not (set(train_texts) & set(dev_texts))
    assert not (train_sk & dev_sk), "train/dev skeleton overlap"

    leakage = {}
    for name, path in (("blind_v1", BLIND_V1), ("blind_v2", BLIND_V2)):
        btexts = fixture_texts(path)
        bsk = {skeleton(t) for t in btexts}
        leakage[f"exact_overlap_train_{name}"] = len(set(train_texts) & set(btexts))
        leakage[f"skeleton_overlap_train_{name}"] = len(train_sk & bsk)
        leakage[f"exact_overlap_dev_{name}"] = len(set(dev_texts) & set(btexts))
        leakage[f"skeleton_overlap_dev_{name}"] = len(dev_sk & bsk)
        if any(leakage.values()):
            # show offending texts for quick template fix
            bad = sorted(train_sk & bsk)
            raise AssertionError({"leakage": leakage, "skeleton_overlap_examples": bad[:5]})

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    train_path = OUT_DIR / "train_sft.jsonl"
    dev_path = OUT_DIR / "dev_sft.jsonl"
    train_path.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in train) + "\n", encoding="utf-8")
    dev_path.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in dev) + "\n", encoding="utf-8")

    manifest = {
        "dataset": "semantic-flat-training-v3",
        "contract": "semantic-flat-v1",
        "prompt_file": "fixtures/semantic-runtime/prompt.txt",
        "description": "v2 全量训练/开发集 + 8×4 跨城 Mbps/数字消歧 + 12×4 单点本地监控负例（不与 blind-v1/v2 句子或骨架重叠）。",
        "counts": {
            "train": len(train),
            "dev": len(dev),
            "train_by_kind": dict(Counter(r["kind"] for r in train)),
            "dev_by_kind": dict(Counter(r["kind"] for r in dev)),
        },
        "leakage_checks": leakage,
        "base_dataset": "semantic-flat-training-v2",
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