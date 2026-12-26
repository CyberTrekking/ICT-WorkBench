#!/usr/bin/env python3
"""B 版（Tauri）三端随包 OCR 开箱即用门禁（D-888）。

先执行：
  cd ui-tauri && npm run tauri:build -- --debug   # 或各平台等价 --bundles
  cargo build -p ictwb-ingest --bin parse_doc_table
再运行：
  python3 scripts/check_tauri_ocr_bundle.py

检查三件事：
  ① 随包目录存在且 3 个 PP-OCRv6 small 模型文件大小 / SHA-256 全匹配；
  ② 包里没有残留 tesseract / vision-ocr 目录（B 版不依赖外部二进制）；
  ③ 在清空 PATH/OCR 覆盖的干净环境里，用包内模型跑 fixtures/ocr/scan-sample.png，
     输出必须认出「交换机」，且不能报 PP-OCR 模型加载失败。
macOS 会把 parse_doc_table 临时放进 .app/Contents/MacOS 验证真实相对路径，结束后删除。
Windows / Linux 验证 `<exe_dir>/ppocr`（Tauri dev/安装布局）与 target/debug/ppocr。
"""
from __future__ import annotations

import hashlib
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPECS = {
    "small/det.onnx": (9880512, "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e"),
    "small/rec.onnx": (21159378, "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634"),
    "dict.txt": (74947, "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d"),
}


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_models(dir_: Path) -> list[str]:
    errs: list[str] = []
    for rel, (size, sha) in SPECS.items():
        p = dir_ / rel
        if not p.is_file():
            errs.append(f"缺少随包模型 {p}")
        elif p.stat().st_size != size or sha256(p) != sha:
            errs.append(f"随包模型校验不符 {p}")
    for legacy in ("tesseract", "vision-ocr"):
        if (dir_.parent / legacy).exists():
            errs.append(f"B 包不应残留外部 OCR 目录：{dir_.parent / legacy}")
    return errs


def run_clean(bin_path: Path, fixture: Path) -> tuple[int, str, str]:
    env = {"PATH": os.defpath, "HOME": os.environ.get("HOME", str(Path.home()))}
    for key in ("SystemRoot", "SYSTEMROOT", "WINDIR", "TEMP", "TMP"):
        if key in os.environ:
            env[key] = os.environ[key]
    p = subprocess.run(
        [str(bin_path), str(fixture)],
        capture_output=True,
        text=True,
        env=env,
        timeout=120,
    )
    return p.returncode, p.stdout, p.stderr


def check_one(bin_path: Path, fixture: Path, label: str) -> list[str]:
    errs: list[str] = []
    try:
        rc, out, err = run_clean(bin_path, fixture)
    except Exception as e:  # noqa: BLE001
        return [f"{label} 启动失败：{e}"]
    if rc != 1:
        errs.append(f"{label} 退出码 {rc}（期望 1：C 档未结构化）stderr={err.strip()[:200]}")
    if "交换机" not in out:
        errs.append(f"{label} OCR 未认出「交换机」：{out.strip()[:300]!r}")
    if "PP-OCR" in err or "识别失败" in err:
        errs.append(f"{label} OCR 报错：{err.strip()[:300]!r}")
    return errs


def main() -> int:
    errs: list[str] = []
    fixture = ROOT / "fixtures" / "ocr" / "scan-sample.png"
    cli = ROOT / "target" / "debug" / ("parse_doc_table.exe" if os.name == "nt" else "parse_doc_table")
    if not fixture.is_file():
        errs.append(f"缺少夹具 {fixture}")
    if not cli.is_file():
        errs.append(f"缺少 {cli}（先 cargo build -p ictwb-ingest --bin parse_doc_table）")
    if errs:
        print("TAURI_OCR_FAIL：" + "；".join(errs))
        return 1

    target_debug = ROOT / "ui-tauri" / "src-tauri" / "target" / "debug"
    target_release = ROOT / "ui-tauri" / "src-tauri" / "target" / "release"
    if sys.platform == "darwin":
        app = target_debug / "bundle" / "macos" / "ICT WorkBench.app"
        if not app.is_dir():
            rel_app = target_release / "bundle" / "macos" / "ICT WorkBench.app"
            if rel_app.is_dir():
                app = rel_app
        print(f"检查应用包：{app}")
        models = app / "Contents" / "Resources" / "ppocr"
        errs += verify_models(models)
        macos_dir = app / "Contents" / "MacOS"
        staged = macos_dir / "parse_doc_table"
        try:
            shutil.copy2(cli, staged)
            errs += check_one(staged, fixture, "B 版 .app")
        finally:
            if staged.exists():
                staged.unlink()
    else:
        if target_debug.is_dir() and (target_debug / "ppocr").is_dir():
            models = target_debug / "ppocr"
        else:
            models = target_release / "ppocr"
        errs += verify_models(models)
        staged = target_debug / ("parse_doc_table.exe" if os.name == "nt" else "parse_doc_table")
        try:
            shutil.copy2(cli, staged)
            errs += check_one(staged, fixture, "B 版 target/debug")
        finally:
            if staged.exists():
                staged.unlink()

    if errs:
        print("TAURI_OCR_FAIL：" + "；".join(errs))
        return 1
    print(f"TAURI_OCR_OK：{sys.platform} 随包 PP-OCR 模型校验通过，干净环境 OCR 认出「交换机」")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
