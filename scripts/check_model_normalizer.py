#!/usr/bin/env python3
"""M3 内置最小模型（规则前自然语言归一化层）门禁：D-767 / 计划 043 v3。

校验：
  A. 契约 `contracts/model-contract.yaml` + 清单 `models/builtin-manifest.yaml` + 权重文件 + 源码常量一致；
  B. 静态离线断言：core/model/minimal 无网络 / 无云端 / 无凭据字段、两个占位不可用；
  C. 数据集与权重可复现：固定 seed 重跑生成/训练，sha 与清单一致；族隔离无非空交集；
  D. Rust 与 Python 推理逐条一致（验证集 348 条，0 差异）；
  E. 规则成功路径不调用模型、不追加归一化字段（行为抽样 + 源码顺序断言）；
  F. 盲测指标留档 `fixtures/model-normalizer/blind-metrics.json`：规则成功 diff=0、
     拒答子集修复率 ≥30% 且新增错单=0、非需求误放行=0、保真实体一致率 100%、
     回退可观测、T28 盲审 verdict=ALLOW。
`--self-test` 用构造样例验证判据本身会红。
"""
import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FAIL = []


def fail(msg):
    FAIL.append(msg)
    print("FAIL:", msg)


def ok(msg):
    print("OK:", msg)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def flat_value(text, key):
    """取简单 YAML 中首个 `key: value` 标量值，去掉行尾注释/引号。"""
    m = re.search(rf"(?m)^\s*{re.escape(key)}\s*:\s*(.+?)\s*$", text)
    if not m:
        return None
    v = m.group(1).strip()
    if v.startswith('"') and v.endswith('"'):
        v = v[1:-1]
    elif v.startswith("'") and v.endswith("'"):
        v = v[1:-1]
    return v


def validate_blind_metrics(data):
    errs = []
    if not isinstance(data, dict):
        return ["blind metrics 不是 JSON 对象"]
    if data.get("verdict") != "ALLOW":
        errs.append("verdict 不是 ALLOW")
    if data.get("reviewer") != "T28":
        errs.append("reviewer 不是 T28")
    if not str(data.get("review_ref", "")).strip():
        errs.append("review_ref 为空")
    if int(data.get("total", 0)) < 500:
        errs.append("盲测总条数 < 500")
    if not data.get("texts_sha256") or not data.get("predictions_sha256"):
        errs.append("缺 texts/predictions sha256 留档")
    rs = data.get("rule_success") or {}
    if rs.get("count", 0) <= 0:
        errs.append("rule_success.count 缺失/为 0")
    if rs.get("diff") != 0:
        errs.append(f"规则成功子集 diff != 0（{rs.get('diff')}）")
    dd = data.get("deploy_demand_refused") or {}
    if dd.get("count", 0) < 1:
        errs.append("deploy_demand_refused.count 缺失")
    rate = dd.get("repair_rate")
    if not isinstance(rate, (int, float)) or rate < 0.30:
        errs.append(f"修复率 < 0.30 或无记录（{rate}）")
    if dd.get("wrong_orders", 0) != 0:
        errs.append(f"新增错单/不自洽 != 0（{dd.get('wrong_orders')}）")
    if dd.get("empty_lines", 0) != 0:
        errs.append(f"空 lines != 0（{dd.get('empty_lines')}）")
    nd = data.get("non_demand_refused") or {}
    if nd.get("count", 0) < 1:
        errs.append("non_demand_refused.count 缺失")
    if nd.get("false_positives", 0) != 0:
        errs.append(f"非需求误放行 != 0（{nd.get('false_positives')}）")
    fid = data.get("fidelity") or {}
    if fid.get("hard_entity_consistency") != 1.0:
        errs.append(f"保真硬实体一致率 != 1.0（{fid.get('hard_entity_consistency')}）")
    if data.get("fallback_observable") is not True:
        errs.append("失败回退不可观测")
    if data.get("isolation_clean") is not True:
        errs.append("盲测脱敏/隔离未通过")
    return errs


def check_static(root, manifest_text, contract_text):
    model_rs = root / "core/model/minimal/src/lib.rs"
    bin_rs = root / "core/ingest/src/bin/parse_demand_text.rs"
    impl_rs = root / "core/ingest/src/text_request.rs"
    if not model_rs.is_file():
        fail("缺 core/model/minimal/src/lib.rs")
        return
    ms = model_rs.read_text(encoding="utf-8")
    bs = bin_rs.read_text(encoding="utf-8") if bin_rs.is_file() else ""
    ts = impl_rs.read_text(encoding="utf-8") if impl_rs.is_file() else ""
    # 权重/常量一致
    for key, path in [("model_sha256", None)]:
        pass
    model_path = root / "models/builtin-normalizer-v1.bin"
    if not model_path.is_file():
        fail("缺 models/builtin-normalizer-v1.bin")
        return
    sha = sha256_file(model_path)
    size = model_path.stat().st_size
    if sha != flat_value(manifest_text, "sha256"):
        fail(f"权重 sha256 与 manifest 不一致：{sha} vs {flat_value(manifest_text, 'sha256')}")
    if str(size) != flat_value(manifest_text, "bytes"):
        fail(f"权重大小与 manifest 不一致：{size} vs {flat_value(manifest_text, 'bytes')}")
    if sha not in ms:
        fail("lib.rs 内 MODEL_SHA256 常量与权重 sha 不一致")
    if flat_value(manifest_text, "model_version") not in ms:
        fail("lib.rs 内 MODEL_VERSION 常量与 manifest 不一致")
    if flat_value(contract_text, "decision_ref") is None or "D-767" not in (flat_value(contract_text, "decision_ref") or ""):
        fail("model-contract.yaml 缺 decision_ref / 未引用 D-767")
    if flat_value(contract_text, "status") != "active":
        fail("model-contract.yaml status 不是 active")
    if flat_value(contract_text, "confidence_threshold") != "none":
        fail("model-contract.yaml 必须声明 confidence_threshold: none")
    manifest_sha = flat_value(manifest_text, "sha256")
    if manifest_sha not in contract_text:
        fail("model-contract.yaml 权重 sha 与 manifest 不一致")
    # 离线静态断言：模型 crate 不得出现网络/云端/凭据代码路径
    for pat in [r"\breqwest\b", r"\bhyper\b", r"\bureq\b", r"\bcurl\b", r"std::net", r"TcpStream", r"https?://", r"api_key", r"authorization", r"Bearer\s"]:
        if re.search(pat, ms, re.I):
            fail(f"core/model/minimal/src/lib.rs 出现网络/凭据字样：{pat}")
    if "CloudProviderStub" not in ms or "OpenLocalModelAdapter" not in ms:
        fail("缺 1 主实现 + 2 编译期占位（BuiltinMinimalModel / OpenLocalModelAdapter / CloudProviderStub）")
    if "fn is_available(&self) -> bool {\n        false\n    }" not in ms:
        fail("占位 provider 不应可用（is_available 应为 false）")
    # 规则先跑：成功分支必须在模型调用之前 return（共享实现在 text_request.rs；CLI 只做参数/输出）
    if "if matches!(first.kind, ParsedKind::Success)" not in ts:
        fail("text_request.rs 缺规则成功先行分支")
    rule_return = re.search(
        r"return TextParseOutcome::Parsed \{[^}]*human: first\.human,[^}]*normalization_line: (?:None|forced_external_line),[^}]*\};",
        ts,
        re.S,
    )
    if rule_return is None or rule_return.start() > ts.find("BuiltinMinimalModel::new()"):
        fail("text_request.rs 规则成功分支未在模型调用前返回")
    if ts.find("let first = parse_rule(&text, &cap);") > ts.find("let model = BuiltinMinimalModel::new();"):
        fail("text_request.rs 模型创建早于规则首跑")
    if "BuiltinMinimalModel::new()" in bs:
        fail("parse_demand_text.rs 不应直接创建模型（须走 text_request.rs 同一入口）")
    if "parse_text(&text, &cap)" not in bs:
        fail("parse_demand_text.rs 未调用共享入口 parse_text")


def check_repro(root, manifest_text, tmpdir):
    gen = root / "scripts/build_normalizer_dataset.py"
    tr = root / "scripts/train_normalizer.py"
    out = Path(tmpdir) / "norm-repro"
    subprocess.run([sys.executable, str(gen), "--out", str(out), "--seed", "20261217", "--variants-per-family", "12"], check=True, capture_output=True, text=True)
    man = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
    if man.get("family_overlap") != []:
        fail(f"数据集族隔离有重叠：{man.get('family_overlap')}")
    for key, mkey in [("train_sha256", "train_sha256"), ("val_sha256", "val_sha256"), ("train_rows", "train_rows"), ("val_rows", "val_rows"), ("seed", "seed")]:
        if str(man.get(key)) != flat_value(manifest_text, mkey):
            fail(f"数据集复现 {key} 与 manifest 不一致：{man.get(key)} vs {flat_value(manifest_text, mkey)}")
    model_out = Path(tmpdir) / "model.bin"
    met_out = Path(tmpdir) / "metrics.json"
    subprocess.run([sys.executable, str(tr), "--train", str(out / "train.jsonl"), "--val", str(out / "val.jsonl"), "--out", str(model_out), "--metrics-out", str(met_out)], check=True, capture_output=True, text=True)
    if sha256_file(model_out) != flat_value(manifest_text, "sha256"):
        fail("训练复现权重 sha 与 manifest 不一致")
    met = json.loads(met_out.read_text(encoding="utf-8"))
    if met.get("canonical_idempotence_bad") != 0:
        fail("canonical 幂等检查失败")
    if str(met.get("val_exact_target")) != flat_value(manifest_text, "val_exact_target"):
        fail(f"val_exact_target 与 manifest 不一致：{met.get('val_exact_target')}")
    # Rust/Python 推理逐条对拍
    bin_path = root / "target/debug/normalize_text"
    if not bin_path.is_file():
        subprocess.run(["cargo", "build", "--offline", "-q", "-p", "ictwb-model-minimal", "--bin", "normalize_text"], cwd=str(root), check=True)
    sys.path.insert(0, str(root / "scripts"))
    import train_normalizer as tn  # noqa: E402
    ce, le = tn.load_model(model_out)
    cm = {f: t for f, t, w in ce}
    val_rows = [json.loads(l) for l in (out / "val.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
    src = "\n".join(r["source_text"] for r in val_rows)
    p = subprocess.run([str(bin_path)], input=src, capture_output=True, text=True, check=True)
    lines = p.stdout.splitlines()
    if len(lines) != len(val_rows):
        fail("Rust normalize_text 输出行数与验证集不一致")
        return
    bad = 0
    for r, line in zip(val_rows, lines):
        parts = line.split("\t", 3)
        if parts[0] != "OK":
            bad += 1
            continue
        exp = tn.normalize(r["source_text"], cm, le)
        if parts[3] != exp:
            bad += 1
    if bad:
        fail(f"Rust/Python 推理不一致 {bad}/{len(val_rows)} 条")
    else:
        ok(f"数据集/训练可复现且 Rust=Python 推理对拍 0 差异（val {len(val_rows)} 条）")


def check_behavior(root, tmpdir):
    bin_path = root / "target/debug/parse_demand_text"
    if not bin_path.is_file():
        return
    # 规则成功样例：不调用模型、无 normalization 字段
    for text in ["办公楼需要2台24个千兆电口接入交换机", "会议室需要6台8个千兆光口交换机"]:
        p = subprocess.run([str(bin_path), "--text", text], capture_output=True, text=True)
        if p.returncode != 0:
            fail(f"规则成功样例退出码非 0：{text}")
        if "【模型归一化】" in p.stdout or '"normalization"' in p.stdout:
            fail(f"规则成功样例被模型改写：{text}")
    # 规则拒答样例：模型可救则带完整溯源；不可救则回退可观测
    p = subprocess.run([str(bin_path), "--text", "麻烦帮忙办公楼需要两台廿四个网线插口接入交换器，谢谢"], capture_output=True, text=True)
    if p.returncode != 0 or "【模型归一化】结果=已采用" not in p.stdout or '"model_sha256"' not in p.stdout:
        fail("规则拒答样例未走归一化层或缺少溯源字段")
    p = subprocess.run([str(bin_path), "--text", "24 口交换机 几十台"], capture_output=True, text=True)
    if p.returncode != 3 or "【模型归一化】结果=回退" not in p.stdout:
        fail("不可救/不明确样例未回退原规则路径或回退不可观测")
    ok("规则成功路径零模型调用/规则拒答路径归一化或回退可观测")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        good = {
            "verdict": "ALLOW", "reviewer": "T28", "review_ref": "x", "total": 600,
            "texts_sha256": "a", "predictions_sha256": "b",
            "rule_success": {"count": 100, "diff": 0},
            "deploy_demand_refused": {"count": 300, "repair_rate": 0.5, "wrong_orders": 0, "empty_lines": 0},
            "non_demand_refused": {"count": 200, "false_positives": 0},
            "fidelity": {"hard_entity_consistency": 1.0},
            "fallback_observable": True, "isolation_clean": True,
        }
        errs = []
        if validate_blind_metrics(good):
            errs.append("好样例应通过")
        for name, mut in [
            ("verdict", {"verdict": "REVISE"}),
            ("repair", {"deploy_demand_refused": {"count": 300, "repair_rate": 0.29, "wrong_orders": 0, "empty_lines": 0}}),
            ("wrong", {"deploy_demand_refused": {"count": 300, "repair_rate": 0.5, "wrong_orders": 1, "empty_lines": 0}}),
            ("fp", {"non_demand_refused": {"count": 200, "false_positives": 1}}),
            ("diff", {"rule_success": {"count": 100, "diff": 1}}),
            ("fidelity", {"fidelity": {"hard_entity_consistency": 0.99}}),
            ("total", {"total": 499}),
            ("fallback", {"fallback_observable": False}),
        ]:
            case = json.loads(json.dumps(good))
            case.update(mut)
            if not validate_blind_metrics(case):
                errs.append(f"坏样例 {name} 应判红")
        if errs:
            print("MODEL_NORMALIZER_SELFTEST_FAIL:", "; ".join(errs))
            return 1
        print("MODEL_NORMALIZER_SELFTEST_OK（1 好 + 8 坏样例）")
        return 0

    manifest_text = (ROOT / "models/builtin-manifest.yaml").read_text(encoding="utf-8")
    contract_text = (ROOT / "contracts/model-contract.yaml").read_text(encoding="utf-8")
    check_static(ROOT, manifest_text, contract_text)
    tmpdir = tempfile.mkdtemp(prefix="ictwb-norm-gate-")
    try:
        check_repro(ROOT, manifest_text, tmpdir)
        check_behavior(ROOT, tmpdir)
    except Exception as e:  # noqa: BLE001
        fail(f"复现/行为检查异常：{e}")
    finally:
        shutil.rmtree(tmpdir, ignore_errors=True)
    bp = ROOT / "fixtures/model-normalizer/blind-metrics.json"
    if not bp.is_file():
        fail("缺 fixtures/model-normalizer/blind-metrics.json（盲测指标留档）")
    else:
        data = json.loads(bp.read_text(encoding="utf-8"))
        for e in validate_blind_metrics(data):
            fail(e)
        if not FAIL:
            ok("盲测指标留档通过（规则成功 diff=0 / 修复率≥30% / 错单0 / 误放行0 / 保真100% / 回退可观测 / T28 ALLOW）")
    if FAIL:
        print(f"MODEL_NORMALIZER_FAIL（{len(FAIL)} 项）")
        return 1
    print("MODEL_NORMALIZER_OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
