#!/usr/bin/env python3
"""扫描 PDF 栅格化 + 本地 Tesseract 回归门禁（D-765 / M3 第 4 项）。

走真实入口 `parse_doc_table`，喂中性纯图片 PDF（无文本层，无品牌型号）：
  ① 命中 AnyDoc NeedsOcr 后必须用 hayro 整份逐页栅格化 + 本地 Tesseract OCR，
     输出 OCR 原文 +「未重建单元格」缺口，退出码 1（整份 C 档）；
  ② `--json` 必须 models=[] 且 notes 带 E_NO_HEAD_TABLE；`--demand-out` 必须 lines=[]、
     parse_notes 带 E_NO_HEAD_TABLE（不自动建层、不出价）；
  ③ 临时目录不许留下中间页图（内存页图经 stdin 交 Tesseract，不落盘）；
  ④ 缺本地 Tesseract 或 Tesseract 识别失败时退出码 2，stderr 明确报错且不说改用云端。

用法：
  python3 scripts/check_ocr_pdf.py
  python3 scripts/check_ocr_pdf.py --self-test   # 判据双侧自证
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target" / "debug" / "parse_doc_table"
FIXTURE_1P = ROOT / "fixtures" / "ocr" / "scan-sample.pdf"
FIXTURE_2P = ROOT / "fixtures" / "ocr" / "scan-sample-2p.pdf"
REFUSE = "E_NO_HEAD_TABLE"
RASTER_MARK = "扫描 PDF 逐页栅格化（hayro，纯 Rust"


def check_payloads(models_raw: str, demand_raw: str, pages: int = 1) -> list[str]:
    """校验 --json / --demand-out 的 C 档拒答载荷；pages = 期望逐页 OCR 的页数。"""
    errs: list[str] = []
    try:
        m = json.loads(models_raw)
    except Exception as e:
        return [f"--json 不是合法 JSON：{e}"]
    try:
        d = json.loads(demand_raw)
    except Exception as e:
        return [f"--demand-out 不是合法 JSON：{e}"]
    if m.get("models") != []:
        errs.append(f"--json 应无归槽型号，实际 {m.get('models')!r}")
    mnotes = " ".join(str(n) for n in (m.get("notes") or []))
    if REFUSE not in mnotes:
        errs.append(f"--json notes 缺 {REFUSE}：{mnotes[:160]!r}")
    if "逐页栅格化" not in mnotes:
        errs.append(f"--json notes 没说明走了逐页栅格化：{mnotes[:160]!r}")
    if "未重建单元格" not in mnotes:
        errs.append(f"--json notes 没说清未重建结构：{mnotes[:160]!r}")
    if f"逐页栅格化（{pages} 页" not in mnotes:
        errs.append(f"--json notes 页数不是 {pages} 页：{mnotes[:200]!r}")
    if d.get("lines") != []:
        errs.append(f"--demand-out 应 0 层，实际 {d.get('lines')!r}")
    dnotes = " ".join(str(n) for n in (d.get("parse_notes") or []))
    if REFUSE not in dnotes:
        errs.append(f"--demand-out parse_notes 缺 {REFUSE}：{dnotes[:160]!r}")
    if "逐页栅格化" not in dnotes:
        errs.append(f"--demand-out parse_notes 没说明走了逐页栅格化：{dnotes[:160]!r}")
    if f"逐页栅格化（{pages} 页" not in dnotes:
        errs.append(f"--demand-out parse_notes 页数不是 {pages} 页：{dnotes[:200]!r}")
    return errs


def _run(
    fixture: Path,
    extra_env: dict[str, str] | None = None,
    timeout: int = 60,
) -> tuple[subprocess.CompletedProcess[str], Path, Path, tempfile.TemporaryDirectory]:
    td = tempfile.TemporaryDirectory(prefix="ictwb-scanpdf-")
    tmpdir = Path(td.name)
    jpath = tmpdir / "models.json"
    dpath = tmpdir / "demand.json"
    env = os.environ.copy()
    env["TMPDIR"] = str(tmpdir / "tmproot")
    (tmpdir / "tmproot").mkdir()
    if extra_env:
        env.update(extra_env)
    p = subprocess.run(
        [str(BIN), str(fixture), "--json", str(jpath), "--demand-out", str(dpath)],
        cwd=ROOT, capture_output=True, text=True, env=env, timeout=timeout,
    )
    return p, jpath, dpath, td


def main() -> int:
    if "--self-test" in sys.argv:
        return self_test()
    bad: list[str] = []
    for fixture in (FIXTURE_1P, FIXTURE_2P):
        if not fixture.is_file():
            print(f"OCR_PDF_FAIL：缺少夹具 {fixture.relative_to(ROOT)}")
            return 1
    if not BIN.is_file():
        print(f"OCR_PDF_FAIL：缺少可执行文件 {BIN.relative_to(ROOT)}（先 cargo build）")
        return 1

    # 单页与 2 页纯图片扫描 PDF：逐页栅格化 + 本地 OCR → 原文 + 整份 C 档，不落临时文件。
    for fixture, pages in ((FIXTURE_1P, 1), (FIXTURE_2P, 2)):
        tag = f"{fixture.name}（{pages} 页）"
        p, jpath, dpath, td = _run(fixture)
        try:
            if p.returncode != 1:
                bad.append(f"{tag} 好路径退出码 {p.returncode}（期望 1）：stderr={p.stderr.strip()[:200]}")
            if "panicked at" in p.stdout or "panicked at" in p.stderr:
                bad.append(f"{tag} 好路径出现 panic")
            if RASTER_MARK not in p.stdout:
                bad.append(f"{tag} stdout 缺逐页栅格化说明：{p.stdout.strip()[:200]!r}")
            if "【OCR 原文（未重建单元格/表格结构，仅供人工核对）】" not in p.stdout:
                bad.append(f"{tag} stdout 缺 OCR 原文段落：{p.stdout.strip()[:200]!r}")
            if p.stdout.count("交换机") < pages:
                bad.append(f"{tag} 每页原文没都认出「交换机」（出现 {p.stdout.count('交换机')} 次）：{p.stdout.strip()[:300]!r}")
            if REFUSE not in p.stdout:
                bad.append(f"{tag} stdout 缺 {REFUSE}：{p.stdout.strip()[:300]!r}")
            if "不会改用云端 OCR" in p.stderr:
                bad.append(f"{tag} stderr 出现云端提示（不该走失败路径）：{p.stderr.strip()[:200]!r}")
            if jpath.is_file() and dpath.is_file():
                bad += [f"{tag} {e}" for e in check_payloads(
                    jpath.read_text(encoding="utf-8"),
                    dpath.read_text(encoding="utf-8"),
                    pages,
                )]
            else:
                bad.append(f"{tag} 未写出 --json / --demand-out 结果")
            leftover = [
                x for x in Path(td.name).rglob("*")
                if x.is_file() and x.name not in {"models.json", "demand.json"}
            ]
            if leftover:
                bad.append(f"{tag} 临时目录留下文件：{[str(x) for x in leftover]}")
        finally:
            td.cleanup()

    # 超大页尺寸（80000px > u16 上限）：预检必须先报错，不能真的分配十几 GB 位图。
    with tempfile.TemporaryDirectory(prefix="ictwb-huge-pdf-") as htd:
        huge = Path(htd) / "huge-page.pdf"
        huge.write_text(
            "%PDF-1.4\n"
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n"
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40000 40000] >>\nendobj\n"
            "trailer\n<< /Size 4 /Root 1 0 R >>\n%%EOF\n",
            encoding="ascii",
        )
        try:
            p4, _, _, td4 = _run(huge, timeout=20)
        except subprocess.TimeoutExpired:
            bad.append("超大页尺寸没有在 20s 内被预检拒绝（疑似先分配位图）")
            td4 = None
            p4 = None
        try:
            if p4 is not None:
                if p4.returncode != 2:
                    bad.append(f"超大页尺寸退出码 {p4.returncode}（期望 2）：stderr={p4.stderr.strip()[:200]}")
                if "本地 PDF 栅格化失败" not in p4.stderr or "超出可表示范围" not in p4.stderr:
                    bad.append(f"超大页尺寸 stderr 没写明栅格化失败/超出范围：{p4.stderr.strip()[:200]!r}")
                if "第 1 页" not in p4.stderr:
                    bad.append(f"超大页尺寸 stderr 没说哪一页：{p4.stderr.strip()[:200]!r}")
                if "panicked at" in p4.stdout or "panicked at" in p4.stderr:
                    bad.append("超大页尺寸出现 panic")
                if "云端" not in p4.stderr or "无网络" not in p4.stderr:
                    bad.append(f"超大页尺寸 stderr 没写明无网络/无云端兜底：{p4.stderr.strip()[:200]!r}")
        finally:
            if td4 is not None:
                td4.cleanup()

    # 缺 tesseract：退出码 2、明确报「找不到或无法启动」、不说改用云端。
    p2, _, _, td2 = _run(FIXTURE_1P, {"ICTWB_TESSERACT_BIN": "/no/such/ictwb-tesseract"})
    try:
        if p2.returncode != 2:
            bad.append(f"缺 tesseract 退出码 {p2.returncode}（期望 2）")
        if "找不到或无法启动本地 Tesseract" not in p2.stderr:
            bad.append(f"缺 tesseract stderr 不明确：{p2.stderr.strip()[:200]!r}")
        if "不会改用云端 OCR" not in p2.stderr:
            bad.append(f"缺 tesseract stderr 缺「不会改用云端 OCR」：{p2.stderr.strip()[:200]!r}")
    finally:
        td2.cleanup()

    # Tesseract 识别失败：用假脚本返回非零，退出码 2、明确报失败。
    with tempfile.TemporaryDirectory(prefix="ictwb-fake-tess-") as ftd:
        fake = Path(ftd) / "fake-tesseract"
        fake.write_text("#!/bin/sh\necho 'fake ocr failure' >&2\nexit 1\n", encoding="utf-8")
        fake.chmod(0o755)
        p3, _, _, td3 = _run(FIXTURE_1P, {"ICTWB_TESSERACT_BIN": str(fake)})
        try:
            if p3.returncode != 2:
                bad.append(f"OCR 失败退出码 {p3.returncode}（期望 2）")
            if "识别失败" not in p3.stderr or "不会改用云端 OCR" not in p3.stderr:
                bad.append(f"OCR 失败 stderr 不明确：{p3.stderr.strip()[:200]!r}")
        finally:
            td3.cleanup()

    if bad:
        print("OCR_PDF_FAIL：扫描 PDF 栅格化 + 本地 OCR 回归未通过")
        for b in bad:
            print("  - " + b)
        return 1
    print("OCR_PDF_OK：单页与 2 页扫描 PDF 均逐页栅格化（hayro，纯 Rust）→ 本地 Tesseract 原文 + E_NO_HEAD_TABLE C 档；超大页预检拒绝；缺/失败 tesseract 明确报错；无临时页图残留")
    return 0


def self_test() -> int:
    good_m = json.dumps({"models": [], "notes": [
        "扫描 PDF 命中 AnyDoc NeedsOcr：已用纯 Rust hayro 整份逐页栅格化（1 页，逐页内存页图，不落盘）并交本地 Tesseract OCR；只出原文，未重建单元格/表格结构",
        "整份文档只有 OCR 原始文本，没有可归槽的表格结构，整份 C 档（E_NO_HEAD_TABLE）",
    ]}, ensure_ascii=False)
    good_d = json.dumps({"lines": [], "parse_notes": [
        "扫描 PDF 命中 AnyDoc NeedsOcr：已用纯 Rust hayro 整份逐页栅格化（1 页）",
        "整份文档只有 OCR 原始文本，没有可归槽的表格结构，整份 C 档（E_NO_HEAD_TABLE）",
    ]}, ensure_ascii=False)
    good2_m = good_m.replace("（1 页", "（2 页")
    good2_d = good_d.replace("（1 页", "（2 页")
    cases = [
        ("好拒答 1 页", good_m, good_d, 1, False),
        ("好拒答 2 页", good2_m, good2_d, 2, False),
        ("1 页载荷冒充 2 页", good_m, good_d, 2, True),
        ("偷偷出型号", json.dumps({"models": [{"model": "接入交换机"}], "notes": ["E_NO_HEAD_TABLE", "逐页栅格化（1 页 未重建单元格"]}), good_d, 1, True),
        ("缺 C 档码", good_m.replace("E_NO_HEAD_TABLE", ""), good_d, 1, True),
        ("缺栅格化说明", good_m.replace("逐页栅格化", "解析"), good_d, 1, True),
        ("需求层非空", good_m, json.dumps({"lines": [{"label": "x"}], "parse_notes": ["E_NO_HEAD_TABLE", "逐页栅格化（1 页）"]}), 1, True),
    ]
    fails = 0
    for name, m, d, pages, should_fail in cases:
        got = check_payloads(m, d, pages)
        if should_fail and not got:
            print(f"  FAIL 坏样例没被拦住：{name}")
            fails += 1
        if not should_fail and got:
            print(f"  FAIL 好样例被误伤：{name} → {got}")
            fails += 1
    total = len(cases)
    if fails:
        print(f"ocr_pdf self-test: {total - fails}/{total} passed")
        return 1
    print(f"ocr_pdf self-test: {total}/{total} passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
