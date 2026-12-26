#!/usr/bin/env python3
"""B 版（Tauri）构建前准备随包本地语义模型（D-876 / D-896）。

目标：开源仓库不提交权重与运行时；构建前把已由 scripts/vendor_local_model.py
生成的本地模型目录（默认 `.local/local-model`）校验并准备到：
  ui-tauri/src-tauri/resources/local-model/
    ├── bin/llama-cli
    ├── lib/*.dylib
    ├── share/qwen3.5-0.8b-q4_k_m.gguf
    └── share/manifest.yaml

随后 Tauri bundle.resources 映射为 `local-model/`（macOS Contents/Resources/local-model，
Windows/Linux resource_dir/local-model），Tauri setup 通过 resource_dir()/local-model
注入 core；core 仍以 ICTWB_LOCAL_MODEL_BIN / ICTWB_LOCAL_MODEL_GGUF 环境变量为最高优先。

约束：不联网、不下载；源目录缺失 / 大小或 SHA-256 不符直接非零退出，绝不产出
「能安装但没本地模型」的包。

用法：
  python3 scripts/prepare_tauri_local_model.py [--source .local/local-model]
                                               [--out ui-tauri/src-tauri/resources/local-model]
  ICTWB_LOCAL_MODEL_SOURCE=DIR 也可指定源目录
  python3 scripts/prepare_tauri_local_model.py --self-test
"""
from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from vendor_local_model import MODEL_BYTES, MODEL_GGUF_FILE, MODEL_SHA256, MODEL_VERSION  # noqa: E402

DEFAULT_SOURCE = ROOT / ".local" / "local-model"
DEFAULT_OUT = ROOT / "ui-tauri" / "src-tauri" / "resources" / "local-model"
MANIFEST_REL = Path("share") / "manifest.yaml"
GGUF_REL = Path("share") / MODEL_GGUF_FILE


def platform_layout() -> tuple[str, str]:
    """返回 (llama-cli 文件名, 动态库 glob)。构建机与目标平台一致时生效。"""
    if sys.platform == "darwin":
        return "llama-cli", "*.dylib"
    if sys.platform.startswith("win"):
        return "llama-cli.exe", "*.dll"
    return "llama-cli", "*.so*"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_manifest(path: Path) -> dict[str, str]:
    if not path.is_file():
        raise RuntimeError(f"缺少模型清单：{path}")
    out: dict[str, str] = {}
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or ":" not in line:
            continue
        key, value = line.split(":", 1)
        out[key.strip()] = value.strip()
    return out


def verify_manifest(path: Path) -> None:
    got = parse_manifest(path)
    expected = {
        "model_id": MODEL_VERSION,
        "model_version": MODEL_VERSION,
        "bytes": str(MODEL_BYTES),
        "sha256": MODEL_SHA256,
    }
    for key, want in expected.items():
        actual = got.get(key)
        if actual != want:
            raise RuntimeError(f"模型清单 {key} 不符：期望 {want}，实际 {actual}")


def verify_dir(dir_: Path, label: str) -> None:
    if not dir_.is_dir():
        raise RuntimeError(f"{label}不存在：{dir_}")
    if (dir_ / "SKIPPED.txt").exists():
        raise RuntimeError(f"{label}残留 SKIPPED.txt（此前显式跳过），不能当正式随包目录：{dir_}")
    bin_name, lib_glob = platform_layout()
    bin_path = dir_ / "bin" / bin_name
    if not bin_path.is_file():
        raise RuntimeError(f"{label}缺少 {bin_name}：{bin_path}")
    if not os.access(bin_path, os.X_OK):
        raise RuntimeError(f"{label} {bin_name} 不可执行：{bin_path}")
    lib_dir = dir_ / "lib"
    libs = sorted(p for p in lib_dir.glob(lib_glob) if p.is_file()) if lib_dir.is_dir() else []
    if not libs:
        raise RuntimeError(f"{label}缺少 llama.cpp 动态库：{lib_dir}/{lib_glob}")
    verify_manifest(dir_ / MANIFEST_REL)
    gguf = dir_ / GGUF_REL
    if not gguf.is_file():
        raise RuntimeError(f"{label}缺少 GGUF 权重：{gguf}")
    size = gguf.stat().st_size
    if size != MODEL_BYTES:
        raise RuntimeError(f"{label} GGUF 大小不符：期望 {MODEL_BYTES}，实际 {size}")
    digest = sha256_file(gguf)
    if digest != MODEL_SHA256:
        raise RuntimeError(f"{label} GGUF SHA-256 不符：期望 {MODEL_SHA256}，实际 {digest}")


def copy_verified(source: Path, out: Path) -> bool:
    """校验并准备随包目录；返回是否实际复制。源和目标都已有效时幂等跳过。"""
    verify_dir(source, "源模型目录")
    if out.is_dir():
        try:
            verify_dir(out, "现有随包目录")
            return False
        except RuntimeError:
            pass
    tmp = out.with_name(out.name + ".tmp")
    if tmp.exists():
        shutil.rmtree(tmp)
    try:
        shutil.copytree(source, tmp, symlinks=True)
        verify_dir(tmp, "临时随包目录")
        if out.exists():
            shutil.rmtree(out)
        tmp.replace(out)
        verify_dir(out, "随包目录")
    finally:
        if tmp.exists():
            shutil.rmtree(tmp)
    return True


def _self_test() -> int:
    # 锁点必须与 vendor_local_model.py / semantic.rs 一致（防脚本漂移）。
    sem = ROOT / "core/ingest/src/semantic.rs"
    if sem.is_file():
        text = sem.read_text(encoding="utf-8")
        assert f'MODEL_SHA256: &str = "{MODEL_SHA256}"' in text, "MODEL_SHA256 与 semantic.rs 不一致"
        assert f'MODEL_GGUF_FILE: &str = "{MODEL_GGUF_FILE}"' in text, "MODEL_GGUF_FILE 与 semantic.rs 不一致"
        assert f'MODEL_VERSION: &str = "{MODEL_VERSION}"' in text, "MODEL_VERSION 与 semantic.rs 不一致"

    with tempfile.TemporaryDirectory(prefix="ictwb-prepare-tauri-model-") as td:
        base = Path(td)
        # 负向 1：缺源目录必须失败
        try:
            verify_dir(base / "missing", "源模型目录")
            raise AssertionError("缺源目录必须失败")
        except RuntimeError:
            pass
        # 负向 2：清单锁点不符必须失败
        fake = base / "fake"
        (fake / "share").mkdir(parents=True)
        (fake / "bin").mkdir()
        (fake / "lib").mkdir()
        bin_name, lib_glob = platform_layout()
        (fake / "bin" / bin_name).write_text("#!/bin/sh\n")
        fake_lib = "libfake.dll" if lib_glob == "*.dll" else ("libfake.so" if lib_glob == "*.so*" else "libfake.dylib")
        (fake / "lib" / fake_lib).write_bytes(b"fake")
        (fake / GGUF_REL).write_bytes(b"fake")
        (fake / MANIFEST_REL).write_text(
            f"model_id: {MODEL_VERSION}\nmodel_version: {MODEL_VERSION}\n"
            f"bytes: {MODEL_BYTES}\nsha256: {'0' * 64}\n",
            encoding="utf-8",
        )
        try:
            verify_manifest(fake / MANIFEST_REL)
            raise AssertionError("清单 sha256 不符必须失败")
        except RuntimeError:
            pass
    print("PREPARE_TAURI_LOCAL_MODEL_SELF_TEST_OK（锁点一致 + 负向 2 例）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--source", default=os.environ.get("ICTWB_LOCAL_MODEL_SOURCE", str(DEFAULT_SOURCE)))
    ap.add_argument("--out", default=str(DEFAULT_OUT))
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return _self_test()
    source = Path(args.source)
    out = Path(args.out)
    # 仅限无法取得本地权重的仓库 CI（如 OCR 三端门禁）显式跳过；
    # 默认缺源直接失败，避免本地/发布构建悄悄产出不带模型的安装包。
    if os.environ.get("ICTWB_SKIP_LOCAL_MODEL") == "1":
        try:
            verify_dir(out, "现有随包目录")
            print(f"PREPARE_LOCAL_MODEL：保留已就绪的随包本地模型 → {out}")
            return 0
        except RuntimeError:
            pass
        out.mkdir(parents=True, exist_ok=True)
        (out / "SKIPPED.txt").write_text(
            "本地模型准备被 ICTWB_SKIP_LOCAL_MODEL=1 显式跳过（仅限 OCR CI）。\n",
            encoding="utf-8",
        )
        print(f"PREPARE_LOCAL_MODEL：按 ICTWB_SKIP_LOCAL_MODEL=1 跳过 → {out}")
        return 0
    try:
        copied = copy_verified(source, out)
    except Exception as e:  # noqa: BLE001 - 统一转成清晰非零退出
        print(f"PREPARE_LOCAL_MODEL 失败：{e}", file=sys.stderr)
        return 1
    state = "已就绪" if copied else "已是最新，跳过复制"
    print(
        f"PREPARE_LOCAL_MODEL：随包本地模型{state} → {out}"
        f"（model={MODEL_VERSION}，{MODEL_BYTES} B，sha256={MODEL_SHA256[:12]}…）"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())