#!/usr/bin/env python3
"""B 版（Tauri）构建前准备随包本地 OCR（PP-OCRv6 small，三端统一）。

目标：开源仓库只提交脚本与模型来源/哈希，不提交权重；构建时把固定版本的模型准备到：
  ui-tauri/src-tauri/resources/ppocr/
    ├── small/det.onnx      文本检测
    ├── small/rec.onnx      文本识别（中英等 50 语种）
    └── dict.txt            识别字典

模型来源（Apache-2.0，PaddleOCR 官方模型）：
  - ModelScope PaddlePaddle/PP-OCRv6_small_{det,rec}_onnx
  - PaddleOCR v3.7.0 ppocrv6_dict.txt
每个文件都按固定 SHA-256 与文件大小校验；下载失败/校验失败/离线无缓存直接非零退出，
绝不产出「能安装但没 OCR」的包（开箱即用门禁）。

用法：
  python3 scripts/prepare_tauri_ocr.py [--out ui-tauri/src-tauri/resources/ppocr]
                                      [--ppocr-source DIR]
                                      [--cache .local/ppocr]
  ICTWB_PPOCR_SOURCE=DIR 也可指定本地模型目录（布局同输出目录）。
"""
from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "ui-tauri" / "src-tauri" / "resources" / "ppocr"
DEFAULT_CACHE = ROOT / ".local" / "ppocr"

# (相对路径, 期望字节数, SHA-256, 下载地址列表)
MODEL_SPECS: list[tuple[str, int, str, list[str]]] = [
    (
        "small/det.onnx",
        9880512,
        "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
        [
            "https://www.modelscope.cn/models/PaddlePaddle/PP-OCRv6_small_det_onnx/resolve/master/inference.onnx",
            "https://hf-mirror.com/PaddlePaddle/PP-OCRv6_small_det_onnx/resolve/main/inference.onnx",
        ],
    ),
    (
        "small/rec.onnx",
        21159378,
        "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
        [
            "https://www.modelscope.cn/models/PaddlePaddle/PP-OCRv6_small_rec_onnx/resolve/master/inference.onnx",
            "https://hf-mirror.com/PaddlePaddle/PP-OCRv6_small_rec_onnx/resolve/main/inference.onnx",
        ],
    ),
    (
        "dict.txt",
        74947,
        "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
        [
            "https://raw.githubusercontent.com/PaddlePaddle/PaddleOCR/v3.7.0/ppocr/utils/dict/ppocrv6_dict.txt",
            "https://cdn.jsdelivr.net/gh/PaddlePaddle/PaddleOCR@v3.7.0/ppocr/utils/dict/ppocrv6_dict.txt",
        ],
    ),
]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_file(path: Path, size: int, sha: str) -> bool:
    if not path.is_file():
        return False
    if path.stat().st_size != size:
        return False
    return sha256_file(path) == sha


def download_one(rel: str, size: int, sha: str, urls: list[str], dst: Path) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    errors: list[str] = []
    for url in urls:
        tmp = dst.with_name(dst.name + ".part")
        if tmp.exists():
            tmp.unlink()
        print(f"PREPARE_OCR：下载 {rel} ← {url}")
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "ICTWB-OCR-Builder/1.0"})
            with urllib.request.urlopen(req, timeout=180) as resp, tmp.open("wb") as out:
                shutil.copyfileobj(resp, out, length=1024 * 1024)
            if verify_file(tmp, size, sha):
                tmp.replace(dst)
                print(f"PREPARE_OCR：校验通过 {rel}（{size} B，sha256={sha[:12]}…）")
                return
            errors.append(f"{url} → 下载结果大小/哈希不符（{tmp.stat().st_size} B）")
        except Exception as e:  # noqa: BLE001 - 需要汇总所有镜像失败原因
            errors.append(f"{url} → {e}")
        finally:
            if tmp.exists():
                tmp.unlink()
    raise RuntimeError(f"下载 {rel} 失败（{'; '.join(errors)}）；可离线放置模型后用 --ppocr-source DIR")


def ensure_cache(cache: Path) -> None:
    for rel, size, sha, urls in MODEL_SPECS:
        target = cache / rel
        if verify_file(target, size, sha):
            continue
        if target.exists():
            target.unlink()
        download_one(rel, size, sha, urls, target)


def import_source(source: Path, cache: Path) -> None:
    if not source.is_dir():
        raise RuntimeError(f"--ppocr-source 目录不存在：{source}")
    for rel, size, sha, _ in MODEL_SPECS:
        src = source / rel
        if not verify_file(src, size, sha):
            raise RuntimeError(
                f"--ppocr-source 缺少或校验不符：{src}（期望 {size} B，sha256={sha}）"
            )
        dst = cache / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        if not verify_file(dst, size, sha):
            shutil.copy2(src, dst)
            if not verify_file(dst, size, sha):
                raise RuntimeError(f"写入模型缓存后校验失败：{dst}")


def copy_models(cache: Path, out: Path) -> None:
    tmp_out = out.with_name(out.name + ".tmp")
    if tmp_out.exists():
        shutil.rmtree(tmp_out)
    tmp_out.mkdir(parents=True)
    for rel, size, sha, _ in MODEL_SPECS:
        src = cache / rel
        if not verify_file(src, size, sha):
            shutil.rmtree(tmp_out)
            raise RuntimeError(f"模型缓存校验失败：{src}")
        dst = tmp_out / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)
        dst.chmod(0o644)
    if out.exists():
        shutil.rmtree(out)
    tmp_out.replace(out)
    # 输出后再验一次，确保随包目录可直接被 core 读取。
    for rel, size, sha, _ in MODEL_SPECS:
        if not verify_file(out / rel, size, sha):
            raise RuntimeError(f"随包目录校验失败：{out / rel}")
    total = sum(size for _, size, _, _ in MODEL_SPECS)
    print(f"PREPARE_OCR：随包 PP-OCR 模型已就绪 → {out}（{total} B）")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(DEFAULT_OUT))
    ap.add_argument("--ppocr-source", default=os.environ.get("ICTWB_PPOCR_SOURCE"))
    ap.add_argument("--cache", default=str(DEFAULT_CACHE))
    args = ap.parse_args()
    out = Path(args.out)
    cache = Path(args.cache)
    try:
        if args.ppocr_source:
            import_source(Path(args.ppocr_source), cache)
        ensure_cache(cache)
        copy_models(cache, out)
    except Exception as e:  # noqa: BLE001 - 统一转成清晰非零退出
        print(f"PREPARE_OCR 失败：{e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
