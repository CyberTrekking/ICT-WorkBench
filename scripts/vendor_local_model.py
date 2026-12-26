#!/usr/bin/env python3
"""D-876：把本地离线语义模型运行时（llama.cpp）与 GGUF 权重装进应用包目录。

用法：
  python3 scripts/vendor_local_model.py --out <DIR> --llama-dir <解压后的 llama-bXXXX 目录> --gguf <路径>
  python3 scripts/vendor_local_model.py --self-test

输出布局（core/ingest/src/semantic.rs 认这个布局）：
  <DIR>/bin/llama-cli                       可执行文件（依赖改写为 @executable_path/../lib/*.dylib）
  <DIR>/lib/*.dylib                         llama.cpp 依赖动态库（@loader_path/*.dylib）
  <DIR>/share/qwen3.5-0.8b-q4_k_m.gguf      固定权重（字节数与 SHA-256 锁点）
  <DIR>/share/manifest.yaml                 版本 / 哈希 / 许可证记录
  <DIR>/LICENSE-llama.cpp                   llama.cpp MIT 许可证

约束：无网络、无 Token；只做本地拷贝、install_name_tool 与 codesign 改写。
权重来源：Qwen3.5-0.8B（基座 Apache-2.0）经 D-890 窄域 LoRA 合并转换为 GGUF Q4_K_M（生产锁点）；
运行时来源：ggml-org/llama.cpp 官方 macOS arm64 发布包（b13547，MIT）。
"""
from __future__ import annotations

import argparse
import hashlib
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

MODEL_VERSION = "qwen3.5-0.8b-q4_k_m"
MODEL_GGUF_FILE = "qwen3.5-0.8b-q4_k_m.gguf"
MODEL_BYTES = 529303168
MODEL_SHA256 = "4f1ef60bb186bb177b06a50191c4108d6cda6fb53d9f1d5eb57d31f7fe10bb93"
RUNTIME_VERSION = "llama.cpp b13547"
RUNTIME_LICENSE = "MIT"
MODEL_LICENSE = "Apache-2.0"


def _run(cmd: list[str]) -> str:
    p = subprocess.run(cmd, capture_output=True, text=True)
    if p.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd)} 失败：{p.stderr.strip()}")
    return p.stdout


def _sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def _deps(path: Path) -> list[str]:
    out = _run(["otool", "-L", str(path)])
    deps: list[str] = []
    for line in out.splitlines()[1:]:
        s = line.strip()
        if not s or " (" not in s:
            continue
        p = s.split(" (", 1)[0].strip()
        if p.startswith("@rpath/") or p.startswith("@loader_path/") or p.startswith("/opt/homebrew/") or p.startswith("/usr/local/"):
            deps.append(p)
    return deps


def _resolve_dep(raw: str, source_dir: Path, referrer_real: Path) -> Path:
    name = Path(raw).name
    if raw.startswith(("@rpath/", "@loader_path/")):
        for cand in (source_dir / name, referrer_real.parent / name):
            if cand.exists():
                return cand.resolve()
        raise RuntimeError(f"无法解析依赖 {raw}（来源 {referrer_real}）")
    p = Path(raw)
    if p.exists():
        return p.resolve()
    raise RuntimeError(f"无法解析依赖 {raw}（来源 {referrer_real}）")


def vendor(out_dir: Path, llama_dir: Path, gguf: Path) -> dict[str, int | str]:
    cli_src = llama_dir / "llama-cli"
    if not cli_src.is_file():
        raise RuntimeError(f"找不到 llama-cli：{cli_src}")
    if not gguf.is_file():
        raise RuntimeError(f"找不到 GGUF 权重：{gguf}")
    size = gguf.stat().st_size
    if size != MODEL_BYTES:
        raise RuntimeError(f"GGUF 大小不符：期望 {MODEL_BYTES}，实际 {size}")
    digest = _sha256(gguf)
    if digest != MODEL_SHA256:
        raise RuntimeError(f"GGUF SHA-256 不符：期望 {MODEL_SHA256}，实际 {digest}")

    bin_dir, lib_dir, share_dir = out_dir / "bin", out_dir / "lib", out_dir / "share"
    for d in (bin_dir, lib_dir, share_dir):
        d.mkdir(parents=True, exist_ok=True)
    dst_bin = bin_dir / "llama-cli"
    shutil.copy2(cli_src.resolve(), dst_bin)
    dst_bin.chmod(0o755)

    # 收集依赖闭包（官方发布包为 @rpath + 同目录 dylib）
    copied: dict[str, Path] = {}
    queue: list[tuple[Path, Path]] = [(cli_src.resolve(), cli_src.resolve())]
    while queue:
        real, referrer = queue.pop(0)
        for dep in _deps(real):
            name = Path(dep).name
            if name in copied:
                continue
            dep_real = _resolve_dep(dep, llama_dir, referrer)
            dst = lib_dir / name
            shutil.copy2(dep_real, dst)
            copied[name] = dep_real
            queue.append((dep_real, dst))

    # 二进制：@rpath -> @executable_path/../lib/<name>
    for old in _deps(cli_src.resolve()):
        name = Path(old).name
        if name not in copied:
            continue
        _run(["install_name_tool", "-change", old, f"@executable_path/../lib/{name}", str(dst_bin)])
    # 依赖库：互相引用 -> @loader_path/<name>，并重设自身 id
    for name, real in copied.items():
        dst = lib_dir / name
        for old in _deps(real):
            dep_name = Path(old).name
            if dep_name in copied:
                _run(["install_name_tool", "-change", old, f"@loader_path/{dep_name}", str(dst)])
        _run(["install_name_tool", "-id", f"@loader_path/{name}", str(dst)])
        _run(["codesign", "--force", "--sign", "-", str(dst)])
    _run(["codesign", "--force", "--sign", "-", str(dst_bin)])

    shutil.copy2(gguf, share_dir / MODEL_GGUF_FILE)
    lic = llama_dir / "LICENSE"
    if lic.is_file():
        shutil.copy2(lic, out_dir / "LICENSE-llama.cpp")
    manifest = (
        f"model_id: {MODEL_VERSION}\n"
        f"model_version: {MODEL_VERSION}\n"
        f"kind: local_semantic_fallback\n"
        f"artifact: share/{MODEL_GGUF_FILE}\n"
        f"bytes: {MODEL_BYTES}\n"
        f"sha256: {MODEL_SHA256}\n"
        f"runtime: {RUNTIME_VERSION}\n"
        f"runtime_license: {RUNTIME_LICENSE}\n"
        f"model_license: {MODEL_LICENSE}\n"
        f"offline: true\n"
        f"offline_scope: \"无外网连接、无 Token 凭据；llama-cli 启动时绑定 127.0.0.1 临时回环端口（严格 sandbox-exec deny network* 下无法启动；允许本机回环但拒绝外网的沙箱可运行）\"\n"
        f"network_calls: false  # 不含本地回环监听（llama-cli CLI 模式启动时绑定 127.0.0.1 临时回环端口）\n"
        f"loopback_port_bind: true\n"
        f"token_or_credential_fields: false\n"
        f"shared_by_both_uis_via_core: false\n"
        f"single_ui_via_core: true\n"
    )
    (share_dir / "manifest.yaml").write_text(manifest, encoding="utf-8")
    return {"dylibs": len(copied), "model_bytes": size, "model_sha256": digest}


def _self_test() -> int:
    # 脚本里的锁点必须与 Rust core 常量一致（防两处漂移）。
    sem = Path(__file__).resolve().parent.parent / "core/ingest/src/semantic.rs"
    if sem.is_file():
        text = sem.read_text(encoding="utf-8")
        assert f'MODEL_SHA256: &str = "{MODEL_SHA256}"' in text, "MODEL_SHA256 与 semantic.rs 不一致"
        assert f'MODEL_GGUF_FILE: &str = "{MODEL_GGUF_FILE}"' in text, "MODEL_GGUF_FILE 与 semantic.rs 不一致"
        assert f'MODEL_VERSION: &str = "{MODEL_VERSION}"' in text, "MODEL_VERSION 与 semantic.rs 不一致"
    with tempfile.TemporaryDirectory(prefix="ictwb-vendor-model-") as td:
        base = Path(td)
        try:
            vendor(base / "out", base / "no-llama", base / "no.gguf")
            raise AssertionError("缺输入必须报错")
        except RuntimeError:
            pass
        # 大小不符必须拒绝且不产出半成品 manifest
        fake_dir = base / "llama"
        fake_dir.mkdir()
        (fake_dir / "llama-cli").write_text("#!/bin/sh\necho fake\n")
        fake_gguf = base / "fake.gguf"
        fake_gguf.write_bytes(b"not-the-model")
        try:
            vendor(base / "out2", fake_dir, fake_gguf)
            raise AssertionError("错误大小/哈希必须报错")
        except RuntimeError:
            pass
        assert not (base / "out2/share/manifest.yaml").exists(), "失败不得留下 manifest"
    print("VENDOR_LOCAL_MODEL_SELF_TEST_OK（锁点一致 + 负向 2 例）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", help="输出目录（应用包 Resources/local-model）")
    ap.add_argument("--llama-dir", help="官方 llama.cpp macOS arm64 发布包解压目录")
    ap.add_argument("--gguf", help="Qwen3.5-0.8B-Q4_K_M.gguf 路径")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return _self_test()
    if not a.out or not a.llama_dir or not a.gguf:
        ap.error("需要 --out、--llama-dir、--gguf（或 --self-test）")
    stats = vendor(Path(a.out), Path(a.llama_dir), Path(a.gguf))
    print(f"VENDOR_LOCAL_MODEL_OK：dylibs={stats['dylibs']} model_bytes={stats['model_bytes']} sha256={stats['model_sha256']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
