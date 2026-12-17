#!/usr/bin/env python3
"""M3 规则前自然语言归一化层 · 程序化训练/验证对生成器（D-767）。

只用 Python 标准库，不读取任何本机真实文本/客户原文/品牌型号/价格。
做法：用中性「规范句模板」生成 target，再按固定 seed 施加保义扰动（口语同义词、
礼貌填充、常见简繁/全半角/OCR 近似字、标点/空格、中文大写/廿卅数字）生成 source；
每条训练对附 `edits` 记录本对实际发生的改写（程序化监督来源），供训练脚本按频次
学习成轻量改写表。验证对按模板族隔离（同族只落 train 或 val 一侧）。

用法：
  python3 scripts/build_normalizer_dataset.py --out 临时/norm-v1 --seed 20261217
产物：train.jsonl / val.jsonl / manifest.json（固定 seed 字节可复现）
"""
from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
GEN_VERSION = "normalizer-dataset-v1"


class Rng:
    def __init__(self, seed: int):
        s = seed & 0xFFFFFFFFFFFFFFFF
        self.state = s if s else 0x9E3779B97F4A7C15
        self._next()

    def _next(self) -> int:
        x = self.state
        x ^= (x >> 12) & 0xFFFFFFFFFFFFFFFF
        x ^= (x << 25) & 0xFFFFFFFFFFFFFFFF
        x ^= (x >> 27) & 0xFFFFFFFFFFFFFFFF
        self.state = x
        return (x * 2685821657736338717) & 0xFFFFFFFFFFFFFFFF

    def choice(self, seq):
        return seq[self._next() % len(seq)]

    def randint(self, a: int, b: int) -> int:
        return a + self._next() % (b - a + 1)

    def shuffled(self, seq):
        out = list(seq)
        for i in range(len(out) - 1, 0, -1):
            j = self._next() % (i + 1)
            out[i], out[j] = out[j], out[i]
        return out


SCENES = ["办公楼", "教学楼", "酒店客房", "医院门诊", "工厂车间", "物流园区", "连锁门店", "产业园区", "住宅小区", "会议室", "培训教室", "宿舍楼", "图书馆", "写字楼", "社区诊所", "快递站点", "咖啡馆", "食堂", "展厅", "车间办公区"]

# 规范词 → 口语/长尾变体（全部中性，不含品牌/型号/客户/价格）
SYNONYMS = {
    "交换机": ["交换器", "网络交换机", "交换设备", "交换机设备", "交换机盒子"],
    "接入交换机": ["接入层交换机", "接入交换设备", "接入用的交换机"],
    "核心交换机": ["核心层交换机", "核心交换设备", "核心用的交换机"],
    "PoE交换机": ["PoE交换器", "POE交换机", "poe交换机", "带供电的交换机"],
    "千兆交换机": ["1G交换机", "1000M交换机", "GE交换机", "千兆交换器"],
    "千兆": ["1G", "1000M", "1Gbps", "1000Mbps"],
    "万兆光口": ["10G光口", "10Gbps光口", "10GE光口"],
    "万兆上联": ["10G上联", "10Gbps上联"],
    "千兆光口": ["1G光口", "1000M光口"],
    "千兆电口": ["1G电口", "1000M电口", "千兆网口"],
    "千兆PoE电口": ["1G PoE电口", "1000M PoE电口", "千兆PoE网口"],
    "电口": ["网口", "网络接口", "网线接口", "网线插口", "以太网口", "以太网接口", "RJ45口", "RJ45接口"],
    "光口": ["光纤口", "光接口", "光纤接口"],
    "吸顶AP": ["吸顶式AP", "吸顶式无线AP", "天花板AP", "吸顶安装的AP", "吸顶无线接入点"],
    "面板AP": ["面板式AP", "面板式无线AP", "墙面AP", "入墙AP", "面板无线接入点", "无线面板"],
    "无线AP": ["无线接入点", "Wi-Fi接入点", "WiFi接入点", "无线接入设备", "无线热点", "无线信号发射点", "WiFi AP", "WIFI AP"],
    "AP": ["ap"],
    "网关": ["网关设备", "出口网关", "上网网关", "路由盒子", "路由器"],
    "路由器": ["路由设备", "出口路由", "路由盒子"],
    "防火墙": ["防火墙设备", "安全防火墙", "硬件防火墙"],
    "监控摄像头": ["监控摄像机", "网络摄像头", "摄像头", "监控探头", "监控头"],
    "无线控制器": ["无线控制设备", "AC控制器", "无线管理控制器"],
    "支持网管": ["要网管", "需要网管", "网管型", "可管理", "带网管功能"],
    "双电源": ["双电源冗余", "冗余电源", "1+1电源", "双电源模块"],
    "支持VLAN": ["要VLAN", "带VLAN", "做VLAN划分", "支持VLAN划分"],
    "支持三层": ["三层交换", "支持三层路由功能", "支持路由功能"],
    "支持堆叠": ["可堆叠", "需要堆叠", "堆叠功能"],
    "PoE供电": ["带PoE供电", "PoE供电功能", "网线供电", "带供电功能"],
    "满配光模块": ["配齐光模块", "光模块全套", "满配SFP"],
    "带机量": ["带机数", "带机人数", "可带终端数"],
    "吞吐量": ["吞吐", "吞吐能力", "吞吐率"],
}

OCR_PAIRS = [
    ("交换机", "交换杌"), ("交换机", "交换枝"), ("交换机", "交涣机"),
    ("交换机", "交换机"), ("交换机", "交换机"),
    ("网关", "网观"), ("路由器", "路油器"), ("防火墙", "防火强"),
    ("千兆", "干兆"), ("万兆", "万照"), ("端口", "端囗"),
    ("电口", "电囗"), ("光口", "光囗"), ("网口", "网囗"),
    ("接口", "接囗"), ("插口", "插囗"), ("PoE", "POE"), ("PoE", "poe"),
    ("AP", "ap"), ("VLAN", "vlan"), ("DHCP", "dhcp"),
]

# 简→繁（只覆盖网络需求常见字；模型学习其反向映射）
SIMPLIFIED_TO_TRADITIONAL = {
    "机": "機", "换": "換", "网": "網", "络": "絡", "无": "無", "线": "線",
    "电": "電", "台": "臺", "两": "兩", "个": "個", "只": "隻", "块": "塊",
    "条": "條", "对": "對", "纤": "纖", "万": "萬", "双": "雙", "架": "架",
    "柜": "櫃", "层": "層", "楼": "樓", "办": "辦", "区": "區", "厂": "廠",
    "监": "監", "摄": "攝", "头": "頭", "门": "門", "诊": "診", "图": "圖",
    "书": "書", "馆": "館", "厅": "廳", "场": "場", "体": "體", "铁": "鐵",
    "仓": "倉", "库": "庫", "园": "園", "学": "學", "会": "會", "议": "議",
    "训": "訓", "写": "寫", "医": "醫", "连": "連", "锁": "鎖", "员": "員",
    "带": "帶", "数": "數", "据": "據", "预": "預", "储": "儲", "转": "轉",
    "发": "發", "认": "認", "证": "證", "级": "級", "节": "節", "点": "點",
    "讯": "訊", "视": "視", "频": "頻", "话": "話", "连": "連", "接": "接",
    "组": "組", "满": "滿", "齐": "齊", "单": "單", "余": "餘", "叠": "疊",
    "虚": "虛", "拟": "擬", "权": "權", "号": "號", "径": "徑", "宽": "寬",
    "传": "傳", "输": "輸", "务": "務", "区": "區", "间": "間", "时": "時",
    "长": "長", "扩": "擴", "展": "展", "连": "連", "管": "管", "理": "理",
}

FILLERS_PRE = ["麻烦", "麻烦帮忙", "请帮忙", "请问", "帮忙看下", "我们这边", "我们", "项目上", "领导让", "客户想要", "想采购", "这边需要", "麻烦报个价，", "麻烦看一下，", "客户临时要的，", "急，"]
FILLERS_SUF = ["，谢谢", "，麻烦报个价", "，在线等", "，谢谢啦", "，尽快回复", "（急）", "，客户等着要", "，请尽快", ""]

PUNCT_VARIANTS = [("，", ","), ("，", ";"), ("，", "、"), ("，", "。")]


def canonical_families():
    """返回 [(family_id, canonical_text, expected)]；覆盖交换机/AP/网关/防火墙/控制器/摄像头。"""
    fams = []
    scenes = SCENES
    # 1) 接入/核心/千兆/PoE 交换机
    port_specs = [
        "24个千兆电口", "48个千兆电口", "8个千兆电口", "16个千兆电口",
        "24个千兆PoE电口", "48个千兆PoE电口", "4个千兆光口", "8个千兆光口",
        "4个万兆光口", "12个电口和12个光口", "24口千兆", "48口千兆",
    ]
    devices = ["接入交换机", "核心交换机", "千兆交换机", "PoE交换机"]
    constraints_pool = ["", "，支持网管", "，要千兆", "，支持VLAN", "，支持三层", "，支持堆叠", "，双电源"]
    idx = 0
    for di, dev in enumerate(devices):
        for pi, port in enumerate(port_specs):
            scene = scenes[(di * 11 + pi * 7) % len(scenes)]
            qty = [2, 4, 6, 8, 12][(di + pi) % 5]
            cons = constraints_pool[(di * 3 + pi) % len(constraints_pool)]
            # 规范句把端口写在设备前，规则实测可解析
            text = f"{scene}需要{qty}台{port}{dev}{cons}"
            fam = f"sw_{di}_{pi}"
            fams.append((fam, text, {"device": "switch", "qty": qty, "port": port}))
            idx += 1
    # 2) AP
    aps = ["吸顶AP", "面板AP", "无线AP"]
    ap_cons = ["", "，PoE供电", "，要千兆", "，支持网管"]
    for ai, ap in enumerate(aps):
        for k in range(8):
            scene = scenes[(ai * 5 + k * 3) % len(scenes)]
            qty = [10, 20, 30, 40, 60][(ai + k) % 5]
            cons = ap_cons[(ai + k) % len(ap_cons)]
            text = f"{scene}需要{qty}台{ap}{cons}"
            fams.append((f"ap_{ai}_{k}", text, {"device": "ap", "qty": qty}))
    # 3) 网关
    gw_cons = ["", "，支持网管", "，带机量300人", "，带机量500人"]
    for k in range(10):
        scene = scenes[(k * 3) % len(scenes)]
        qty = [1, 2, 3][k % 3]
        cons = gw_cons[k % len(gw_cons)]
        if "带机量" in cons:
            cons = ""
        people = [100, 200, 300, 500][k % 4]
        text = f"{scene}需要{qty}台网关，带机量{people}人"
        fams.append((f"gw_{k}", text, {"device": "gateway", "qty": qty}))
    # 4) 防火墙
    for k in range(10):
        scene = scenes[(k * 7) % len(scenes)]
        qty = [1, 2][k % 2]
        gbps = [4, 8, 10, 20][k % 4]
        text = f"{scene}需要{qty}台防火墙，吞吐量{gbps}Gbps"
        fams.append((f"fw_{k}", text, {"device": "firewall", "qty": qty}))
    # 5) 无线控制器
    for k in range(6):
        scene = scenes[(k * 4) % len(scenes)]
        qty = [1, 2][k % 2]
        apn = [30, 60, 100][k % 3]
        text = f"{scene}需要{qty}台无线控制器，管理{apn}台AP"
        fams.append((f"wc_{k}", text, {"device": "controller", "qty": qty}))
    return fams


def convert_traditional(text: str, rng: Rng) -> tuple[str, list[tuple[str, str]]]:
    edits = []
    out = []
    for ch in text:
        trad = SIMPLIFIED_TO_TRADITIONAL.get(ch)
        if trad and trad != ch and rng.randint(0, 2) == 0:
            out.append(trad)
            edits.append((trad, ch))
        else:
            out.append(ch)
    return "".join(out), edits


def to_fullwidth(text: str) -> tuple[str, list[tuple[str, str]]]:
    edits = []
    out = []
    for ch in text:
        code = ord(ch)
        if 0x21 <= code <= 0x7E:
            out.append(chr(code + 0xFEE0))
            edits.append((chr(code + 0xFEE0), ch))
        else:
            out.append(ch)
    return "".join(out), edits


def numeral_variant(text: str, rng: Rng) -> str:
    """把部分阿拉伯数字+单位换成中文大写/廿卅/两，测试归一化。"""
    def repl(m):
        n = int(m.group(1))
        unit = m.group(2)
        forms = []
        if n <= 99:
            digits = "零一二三四五六七八九"
            upper = "壹贰叁肆伍陆柒捌玖"
            if n < 10:
                forms = [digits[n], "两" if n == 2 else digits[n], upper[n - 1]]
            elif n == 10:
                forms = ["十", "拾"]
            elif n < 20:
                forms = ["十" + digits[n % 10], "拾" + upper[n % 10 - 1]]
            else:
                tens = n // 10
                ones = n % 10
                std = digits[tens] + "十" + (digits[ones] if ones else "")
                up = upper[tens - 1] + "拾" + (upper[ones - 1] if ones else "")
                forms = [std, up]
                if tens == 2:
                    forms.append("廿" + (digits[ones] if ones else ""))
                elif tens == 3:
                    forms.append("卅" + (digits[ones] if ones else ""))
        if not forms:
            return m.group(0)
        # 只改部分出现，避免整句全是生僻数字
        if rng.randint(0, 2) != 0:
            return m.group(0)
        return rng.choice(forms) + unit
    return re.sub(r"(\d+)(台|口|个|套|只|件|路|根|条|块|张|片|对|间|米|人)", repl, text)


def spaces_variant(text: str, rng: Rng) -> str:
    if rng.randint(0, 3) != 0:
        return text
    if rng.randint(0, 1) == 0:
        return text.replace("，", "， ")
    return text


def make_variant(canonical: str, rng: Rng) -> tuple[str, list[dict]]:
    text = canonical
    edits: list[dict] = []

    def record(kind: str, frm: str, to: str):
        if frm and frm != to:
            edits.append({"kind": kind, "from": frm, "to": to})

    # 1) 同义/口语替换（1~2 处）
    reps = rng.randint(1, 2)
    keys = [k for k in SYNONYMS if k in text]
    for _ in range(reps):
        keys = [k for k in SYNONYMS if k in text]
        if not keys:
            break
        key = rng.choice(keys)
        variant = rng.choice(SYNONYMS[key])
        if variant not in text:
            text = text.replace(key, variant, 1)
            record("literal", variant, key)
    # 2) OCR/常见错字/大小写（0~2 处）
    for _ in range(rng.randint(0, 2)):
        pairs = [(a, b) for a, b in OCR_PAIRS if a in text]
        if not pairs:
            break
        frm, to = rng.choice(pairs)
        if to != frm:
            text = text.replace(frm, to, 1)
            record("literal", to, frm)
    # 3) 简繁混写
    if rng.randint(0, 2) == 0:
        text2, eds = convert_traditional(text, rng)
        text = text2
        for frm, to in eds:
            record("char", frm, to)
    # 4) 中文数字/廿卅/大写数字
    text = numeral_variant(text, rng)
    # 5) 全角数字/字母
    if rng.randint(0, 5) == 0:
        text2, eds = to_fullwidth(text)
        text = text2
        for frm, to in eds:
            record("char", frm, to)
    # 6) 标点变体
    if rng.randint(0, 2) == 0:
        for canon_p, variant_p in PUNCT_VARIANTS:
            if canon_p in text:
                text = text.replace(canon_p, variant_p, 1)
                record("literal", variant_p, canon_p)
                break
    # 7) 空格变体
    text = spaces_variant(text, rng)
    # 8) 礼貌填充/前后缀
    if rng.randint(0, 1) == 0:
        pre = rng.choice(FILLERS_PRE)
        if pre and not text.startswith(pre):
            text = pre + text
            record("literal", pre, "")
    if rng.randint(0, 1) == 0:
        suf = rng.choice(FILLERS_SUF)
        if suf and not text.endswith(suf):
            text = text + suf
            record("literal", suf, "")
    return text, edits


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--seed", type=int, default=20261217)
    ap.add_argument("--variants-per-family", type=int, default=8)
    ap.add_argument("--val-fraction", type=float, default=0.3)
    args = ap.parse_args()

    out_dir = pathlib.Path(args.out)
    if not out_dir.is_absolute():
        out_dir = ROOT / out_dir
    out_dir.mkdir(parents=True, exist_ok=True)

    fams = canonical_families()
    rng = Rng(args.seed)
    order = rng.shuffled(range(len(fams)))
    val_set = set(order[: max(1, int(len(fams) * args.val_fraction))])

    train_rows, val_rows = [], []
    seen = set()
    for fi, (fam, canonical, expected) in enumerate(fams):
        split = "val" if fi in val_set else "train"
        bucket = val_rows if split == "val" else train_rows
        for vi in range(args.variants_per_family):
            for attempt in range(8):
                variant, edits = make_variant(canonical, rng)
                if variant == canonical:
                    continue
                key = (split, variant)
                if key in seen:
                    continue
                seen.add(key)
                bucket.append({
                    "id": f"{split}-{fi:03d}-{vi:02d}",
                    "family": fam,
                    "split": split,
                    "source_text": variant,
                    "target_text": canonical,
                    "expected": expected,
                    "edits": edits if split == "train" else [],
                })
                break
    # 固定顺序输出，字节可复现
    for bucket in (train_rows, val_rows):
        bucket.sort(key=lambda r: r["id"])

    def dump(path: pathlib.Path, rows: list[dict]) -> str:
        data = "".join(json.dumps(r, ensure_ascii=False, sort_keys=True) + "\n" for r in rows)
        path.write_text(data, encoding="utf-8")
        return hashlib.sha256(data.encode("utf-8")).hexdigest()

    train_sha = dump(out_dir / "train.jsonl", train_rows)
    val_sha = dump(out_dir / "val.jsonl", val_rows)
    train_fams = {r["family"] for r in train_rows}
    val_fams = {r["family"] for r in val_rows}
    manifest = {
        "gen_version": GEN_VERSION,
        "seed": args.seed,
        "variants_per_family": args.variants_per_family,
        "val_fraction": args.val_fraction,
        "family_count": len(fams),
        "train_rows": len(train_rows),
        "val_rows": len(val_rows),
        "train_families": len(train_fams),
        "val_families": len(val_fams),
        "family_overlap": sorted(train_fams & val_fams),
        "train_sha256": train_sha,
        "val_sha256": val_sha,
        "note": "中性规范句模板 + 保义扰动程序化生成；不含真实品牌/型号/客户/价格，不读本机真实文本。",
    }
    (out_dir / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps(manifest, ensure_ascii=False, indent=2))
    if train_fams & val_fams:
        print("FAMILY_OVERLAP", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())