#!/usr/bin/env python3
"""B 版（Tauri）随包本地语义模型开箱即用门禁（D-876 / D-896）。

先构建：
  cd ui-tauri && npm run tauri:build -- --bundles app   # macOS；其他平台换对应 bundle
并准备测试用 CLI：
  cargo build -p ictwb-ingest --bin parse_demand_text

再运行：
  python3 scripts/check_tauri_local_model_bundle.py [--app ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app]

检查四件事：
  ① 安装包内包含 local-model/{bin/llama-cli, lib/*.dylib, share/*.gguf, share/manifest.yaml}，
     且权重字节数 / SHA-256 与 production 锁点一致；
  ② 包内没有 `SKIPPED.txt`（防止显式跳过模型的 CI 产物被误当正式包）；
  ③ 在清空 ICTWB_LOCAL_MODEL_* / PATH / HOME 的干净环境里，把改源码构建的
     parse_demand_text 临时放进 app，按真实相对布局调用包内模型，必须走
     「【本地语义兜底】结果=已采用」并出 7 门店 × 每店 6 路方案；
  ④ macOS 的 codesign --verify --deep --strict 通过（若存在签名）。
"""
from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from vendor_local_model import MODEL_BYTES, MODEL_GGUF_FILE, MODEL_SHA256, MODEL_VERSION  # noqa: E402


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_manifest(path: Path) -> None:
    if not path.is_file():
        raise AssertionError(f"缺少模型清单 {path}")
    got: dict[str, str] = {}
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if line and not line.startswith("#") and ":" in line:
            k, v = line.split(":", 1)
            got[k.strip()] = v.strip()
    for key, want in {
        "model_id": MODEL_VERSION,
        "model_version": MODEL_VERSION,
        "bytes": str(MODEL_BYTES),
        "sha256": MODEL_SHA256,
    }.items():
        actual = got.get(key)
        if actual != want:
            raise AssertionError(f"模型清单 {key} 不符：期望 {want}，实际 {actual}")


def platform_layout() -> tuple[str, str]:
    if sys.platform == "darwin":
        return "llama-cli", "*.dylib"
    if sys.platform.startswith("win"):
        return "llama-cli.exe", "*.dll"
    return "llama-cli", "*.so*"


def verify_bundle_dir(model_dir: Path) -> list[str]:
    errs: list[str] = []
    if not model_dir.is_dir():
        return [f"缺少随包模型目录：{model_dir}"]
    if (model_dir / "SKIPPED.txt").exists():
        errs.append(f"发现 SKIPPED.txt：该包显式跳过了本地模型准备（{model_dir}）")
    bin_name, lib_glob = platform_layout()
    bin_path = model_dir / "bin" / bin_name
    if not bin_path.is_file():
        errs.append(f"缺少包内 {bin_name}：{bin_path}")
    elif not os.access(bin_path, os.X_OK):
        errs.append(f"包内 {bin_name} 不可执行：{bin_path}")
    libs = sorted((model_dir / "lib").glob(lib_glob)) if (model_dir / "lib").is_dir() else []
    if not libs:
        errs.append(f"缺少包内 llama.cpp 动态库：{model_dir / 'lib'}/{lib_glob}")
    try:
        verify_manifest(model_dir / "share" / "manifest.yaml")
    except AssertionError as e:
        errs.append(str(e))
    gguf = model_dir / "share" / MODEL_GGUF_FILE
    if not gguf.is_file():
        errs.append(f"缺少包内 GGUF 权重：{gguf}")
    elif gguf.stat().st_size != MODEL_BYTES:
        errs.append(f"包内 GGUF 大小不符：{gguf.stat().st_size} != {MODEL_BYTES}")
    elif sha256(gguf) != MODEL_SHA256:
        errs.append(f"包内 GGUF SHA-256 不符：{gguf}")
    return errs


def clean_env(home: Path) -> dict[str, str]:
    env = {"PATH": os.defpath, "HOME": str(home)}
    for key in ("SystemRoot", "SYSTEMROOT", "WINDIR", "TEMP", "TMP"):
        if key in os.environ:
            env[key] = os.environ[key]
    return env


def run_bundled_model(app: Path, cli: Path) -> list[str]:
    if not cli.is_file():
        return [f"缺少测试 CLI：{cli}（先 cargo build -p ictwb-ingest --bin parse_demand_text）"]
    macos_dir = app / "Contents" / "MacOS"
    if not macos_dir.is_dir():
        return [f"不是 macOS .app 布局：{app}"]
    staged = macos_dir / "parse_demand_text_local_model_probe"
    errs: list[str] = []
    with tempfile.TemporaryDirectory(prefix="ictwb-tauri-lm-home-") as home:
        try:
            shutil.copy2(cli, staged)
            staged.chmod(0o755)
            p = subprocess.run(
                [str(staged), "--text", "7家连锁门店，每店6路摄像头需要传回总部上墙"],
                capture_output=True,
                text=True,
                env=clean_env(Path(home)),
                timeout=120,
            )
        finally:
            if staged.exists():
                staged.unlink()
    if p.returncode != 0:
        errs.append(f"随包模型语义解析退出码 {p.returncode}：stderr={p.stderr.strip()[:300]}")
    out = p.stdout
    for needle in ("【本地语义兜底】结果=已采用", "门店=7", "每店摄像头=6", "合计=42", '"qty": 7'):
        if needle not in out:
            errs.append(f"随包模型输出缺少 {needle!r}：{out.strip()[:400]}")
    if "model_unavailable" in p.stderr or "model_hash_mismatch" in p.stderr:
        errs.append(f"随包模型解析报错：{p.stderr.strip()[:300]}")
    return errs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument(
        "--app",
        default=str(ROOT / "ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app"),
    )
    ap.add_argument("--model-dir", default="", help="已知 resource_dir/local-model 时直接校验（Linux/Windows 安装解包目录）")
    args = ap.parse_args()
    app = Path(args.app)
    errs: list[str] = []
    if args.model_dir:
        model_dir = Path(args.model_dir)
    elif sys.platform == "darwin":
        if not app.is_dir():
            print(f"TAURI_LOCAL_MODEL_FAIL：缺少 B 版安装包 {app}")
            return 1
        model_dir = app / "Contents" / "Resources" / "local-model"
    else:
        # Tauri Windows/Linux 把 resources 放在可执行文件旁的 resources/ 或 local-model/；
        # 允许 --app 指向安装解包后的应用根目录，或显式 --model-dir。
        candidates = [app / "local-model", app / "resources" / "local-model", app / "Resources" / "local-model"]
        model_dir = next((c for c in candidates if c.is_dir()), candidates[0])
    errs += verify_bundle_dir(model_dir)
    if sys.platform == "darwin" and not args.model_dir:
        cli = ROOT / "target/debug/parse_demand_text"
        if not cli.is_file():
            cli = ROOT / "target/release/parse_demand_text"
        if not errs:
            errs += run_bundled_model(app, cli)
        p = subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], capture_output=True, text=True)
        if p.returncode != 0:
            errs.append(f"codesign 校验失败：{p.stderr.strip()[:300]}")
    elif not errs:
        # 非 macOS 或无完整 .app 布局：至少用环境变量指向解包后的模型目录跑真实语义兜底。
        cli = ROOT / "target" / ("debug" if (ROOT / "target/debug/parse_demand_text").is_file() else "release") / ("parse_demand_text.exe" if sys.platform.startswith("win") else "parse_demand_text")
        if cli.is_file():
            with tempfile.TemporaryDirectory(prefix="ictwb-lm-home-") as home:
                env = clean_env(Path(home))
                bin_name, _ = platform_layout()
                env["ICTWB_LOCAL_MODEL_BIN"] = str(model_dir / "bin" / bin_name)
                env["ICTWB_LOCAL_MODEL_GGUF"] = str(model_dir / "share" / MODEL_GGUF_FILE)
                p = subprocess.run([str(cli), "--text", "7家连锁门店，每店6路摄像头需要传回总部上墙"], capture_output=True, text=True, env=env, timeout=120)
            if p.returncode != 0 or "【本地语义兜底】结果=已采用" not in p.stdout:
                errs.append(f"解包模型语义兜底失败：rc={p.returncode} stderr={p.stderr.strip()[:200]}")
    if errs:
        print("TAURI_LOCAL_MODEL_FAIL：" + "；".join(errs))
        return 1
    print(
        "TAURI_LOCAL_MODEL_OK：随包模型目录/权重锁点通过"
        + ("，干净环境语义兜底生效（7 门店 × 每店 6 路 → 42 路），codesign 通过" if sys.platform == "darwin" and not args.model_dir else "（解包目录校验）")
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())