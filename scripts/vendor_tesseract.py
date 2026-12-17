#!/usr/bin/env python3
"""M5 / D-778：把本机 Tesseract（程序 + 依赖动态库 + 语言包）装进应用包目录。

用法：
  python3 scripts/vendor_tesseract.py --out <DIR> [--source-bin PATH] [--langs chi_sim,eng]
  python3 scripts/vendor_tesseract.py --self-test

输出布局（core/ingest/src/ocr.rs::bundled_tesseract_bin 认这个布局）：
  <DIR>/bin/tesseract              （依赖改写为 @executable_path/../lib/*.dylib）
  <DIR>/lib/*.dylib                （互相引用 @loader_path/*.dylib）
  <DIR>/share/tessdata/*.traineddata

约束：无网络、无 Token；只做文件拷贝与 install_name_tool/codesign 本地改写。
"""
from __future__ import annotations

import argparse
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HOMEBREW_PREFIXES = ("/opt/homebrew/", "/usr/local/")


def _run(cmd: list[str]) -> str:
    p = subprocess.run(cmd, capture_output=True, text=True)
    if p.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd)} 失败：{p.stderr.strip()}")
    return p.stdout


def _deps(path: Path) -> list[str]:
    """列出需要随包的依赖引用（Homebrew 绝对路径 / @rpath / @loader_path）。"""
    out = _run(["otool", "-L", str(path)])
    deps: list[str] = []
    for line in out.splitlines()[1:]:
        s = line.strip()
        if not s or " (" not in s:
            continue
        p = s.split(" (", 1)[0].strip()
        if p.startswith(HOMEBREW_PREFIXES) or p.startswith(("@rpath/", "@loader_path/")):
            deps.append(p)
    return deps


def _resolve_dep(raw: str, referrer_real: Path) -> Path:
    if raw.startswith("/"):
        return Path(raw).resolve()
    # @rpath/xxx 或 @loader_path/xxx：Homebrew 同 lib 目录或 opt 链接目录
    rel = raw.split("/", 1)[1]
    cand = (referrer_real.parent / rel).resolve()
    if cand.exists():
        return cand
    raise RuntimeError(f"无法解析依赖 {raw}（来自 {referrer_real}）")


def _find_tessdata(source_bin: Path) -> Path:
    candidates = [
        source_bin.resolve().parent.parent / "share/tessdata",
        Path("/opt/homebrew/share/tessdata"),
        Path("/usr/local/share/tessdata"),
    ]
    for c in candidates:
        if c.is_dir():
            return c
    raise RuntimeError(f"找不到 tessdata 目录（试过 {[str(c) for c in candidates]}）")


def vendor(out_dir: Path, source_bin: Path, langs: list[str]) -> dict[str, int]:
    if not source_bin.is_file():
        raise RuntimeError(f"找不到 tesseract 可执行文件：{source_bin}")
    tessdata = _find_tessdata(source_bin)
    for lang in langs:
        f = tessdata / f"{lang}.traineddata"
        if not f.is_file():
            raise RuntimeError(f"缺少语言包：{f}")

    bin_dir, lib_dir, data_dir = out_dir / "bin", out_dir / "lib", out_dir / "share/tessdata"
    for d in (bin_dir, lib_dir, data_dir):
        d.mkdir(parents=True, exist_ok=True)
    dst_bin = bin_dir / "tesseract"
    shutil.copy2(source_bin.resolve(), dst_bin)
    dst_bin.chmod(0o755)

    # 收集依赖闭包（Homebrew 动态库）
    copied: dict[str, Path] = {}
    queue: list[Path] = [source_bin.resolve()]
    while queue:
        cur = queue.pop(0)
        for dep in _deps(cur):
            name = Path(dep).name
            if name in copied:
                continue
            real = _resolve_dep(dep, cur)
            dst = lib_dir / name
            shutil.copy2(real, dst)
            copied[name] = real
            queue.append(real)

    # 改写安装名（读原始引用：Homebrew 绝对路径 / @rpath）
    for old in _deps(source_bin.resolve()):
        name = Path(old).name
        _run(["install_name_tool", "-change", old, f"@executable_path/../lib/{name}", str(dst_bin)])
    for name, real in copied.items():
        dst = lib_dir / name
        for old in _deps(real):
            _run(["install_name_tool", "-change", old, f"@loader_path/{Path(old).name}", str(dst)])
        _run(["install_name_tool", "-id", f"@loader_path/{name}", str(dst)])
        _run(["codesign", "--force", "--sign", "-", str(dst)])
    _run(["codesign", "--force", "--sign", "-", str(dst_bin)])

    for lang in langs:
        shutil.copy2(tessdata / f"{lang}.traineddata", data_dir / f"{lang}.traineddata")

    return {"dylibs": len(copied), "langs": len(langs)}


def _self_test() -> int:
    src = shutil.which("tesseract")
    if not src:
        print("SELF_TEST_SKIP：本机没有 tesseract，跳过实际打包自测（结构断言仍生效）")
        src = None
    with tempfile.TemporaryDirectory(prefix="ictwb-vendor-ocr-") as td:
        out = Path(td) / "tesseract"
        # 负向：缺源文件必须报错，不产半成品
        try:
            vendor(out, Path(td) / "no-such-bin", ["eng"])
            raise AssertionError("缺源文件应报错")
        except RuntimeError:
            pass
        if src is None:
            print("VENDOR_TESSERACT_SELF_TEST_OK（结构负向 1 例）")
            return 0
        stats = vendor(out, Path(src), ["chi_sim", "eng"])
        assert (out / "bin/tesseract").is_file()
        assert (out / "share/tessdata/chi_sim.traineddata").is_file()
        assert (out / "share/tessdata/eng.traineddata").is_file()
        assert stats["dylibs"] >= 1, stats
        env = {"PATH": "/usr/bin:/bin", "TESSDATA_PREFIX": str(out / "share/tessdata")}
        p = subprocess.run([str(out / "bin/tesseract"), "--version"], capture_output=True, text=True, env=env)
        assert p.returncode == 0, p.stderr
        assert "tesseract" in p.stdout.lower(), p.stdout
        print(f"VENDOR_TESSERACT_SELF_TEST_OK：dylibs={stats['dylibs']} langs={stats['langs']}（脱 PATH 运行通过）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", help="输出目录（应用包 Resources 下目录）")
    ap.add_argument("--source-bin", default=shutil.which("tesseract") or "")
    ap.add_argument("--langs", default="chi_sim,eng")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return _self_test()
    if not a.out:
        ap.error("需要 --out 或 --self-test")
    if not a.source_bin:
        ap.error("找不到本机 tesseract，请传 --source-bin")
    stats = vendor(Path(a.out), Path(a.source_bin), [x for x in a.langs.split(",") if x])
    print(f"已装入 {a.out}：dylibs={stats['dylibs']} langs={stats['langs']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())