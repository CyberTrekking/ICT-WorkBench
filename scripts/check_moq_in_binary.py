#!/usr/bin/env python3
"""客户可见的编译产物里不许出现「最小提货量 / 起订量」——按**字节**判，不按源码文本。

为什么要有这一步（round 234 / 236 审查）：
源码里 `concat!("最小提货", "量")`、`"\\u{…}"` 转义、两段 const 拼起来，按行 grep 一个都看不见；
但编译器会把它拼成客户眼前那句话。文本扫描这条路的天花板就在这，所以再加一道字节兜底——
这段文本能不能到客户眼前，源码答不了，编译器答得了。

覆盖面按**判据**来，不按人记（round 236）：
`target/debug` 与 `target/release` 下的**每个可执行文件都必须登记**在 `REGISTRY` 里，
登记成 `customer`（要按字节查）或 `dealer`（代理商 / 工具侧，不查）。
出现未登记的可执行 → FAIL。将来 UI 出包那天不登记就红，不用等人想起来。
"""
from __future__ import annotations

import gzip
import io
import os
import sys
import zipfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# 自测时用 `--self-test` + MOQ_BIN_DIRS 指向影子目录；不给这个开关就**不认环境变量**，
# 免得平时跑 CI 时被人用一句 export 把整个扫描面换掉（round 238）。
SELF_TEST = "--self-test" in sys.argv
_env = os.environ.get("MOQ_BIN_DIRS") if SELF_TEST else None
BIN_DIRS = [Path(p) for p in _env.split(":")] if _env else [ROOT / "target" / "debug", ROOT / "target" / "release"]

# 只查客户眼前可能出现的中文句子；`min_order_qty` 是库表字段名，编译进 SQL 是正常的
NEEDLES = ["最小提货量", "起订量", "起订数"]

# dealer 类产物（工具/导入）不得含「只有出方案才打印」的串——用来抓「把客户产物错登记成 dealer」。
# 今天只有 plan_network 含这些串（对照：`不可交付` 4 次、`连接：` 1 次，其余 7 个产物 0 次）。
DEALER_FORBIDDEN = ["不可交付"]

# 产物 → 类别。新增任何可执行文件都必须在这里登记，否则本脚本直接 FAIL（不静默跳过）。
REGISTRY: dict[str, str] = {
    "plan_network": "customer",      # 出方案 CLI：客户看的方案与连接段都从这里出
    "plan_demo": "dealer",           # D-436 删源码后留在 target/ 的遗留产物，仅内部演示
    "apply_roles": "dealer",         # 角色分类工具
    "apply_substitution": "dealer",  # 替代关系工具
    "import_cases": "dealer",        # 案例导入
    "import_spec_dump": "dealer",    # 官网参数导入（导入层，代理商口径）
    "load_rule": "dealer",           # 规则导入
    "parse_demand_text": "dealer",   # 需求文本解析工具
    "normalize_text": "dealer",      # D-767 离线诊断/对拍工具（只输出改写句，不进客户面）
    "parse_doc_table": "customer",   # 内部 CLI，输出直通客户面，按 customer 从严查（上传入口尚未接）
    "backfill_spec_queue": "dealer",  # 存量补参回填（运维侧，不进客户界面）
    "libictwb_ffi.dylib": "customer",  # M5 B 版单壳使用的核心 FFI 库（随 B 版包出，按 customer 从严查）
    "uniffi-bindgen": "dealer",       # M5 绑定生成工具（开发期，不进客户界面）
}


# 交付到客户眼前的字节里，同一句中文可能以三种编码躺着：
# UTF-8（`.strings` / `.json` 常态）、UTF-16LE / UTF-16BE（binary plist、`.nib`、部分 `.strings`）。
# round 241：审查方把同一句话分别写成 binary plist、UTF-16 存盘的 `.strings`、storyboard 的 `.nib`，
# 三次都静默放过——判据挂在「UTF-8 字节」上，就等于要求攻击者只用一种写法。
ENCODINGS = ("utf-8", "utf-16-le", "utf-16-be")


# 解压内容的读取上限（round 244）：299 KB 的高压缩比 zlib 能解出 300 MB，进程峰值 RSS 近 1 GB，
# 一条 CI 判据不该把机器吃成那样。超过上限的部分不查——写进「不覆盖」。
INFLATE_LIMIT = 64 << 20


def _bounded_gzip(blob: bytes) -> bytes:
    try:
        with gzip.GzipFile(fileobj=io.BytesIO(blob)) as fh:
            return fh.read(INFLATE_LIMIT)
    except (OSError, EOFError):
        return b""


def _bounded_zlib(blob: bytes) -> bytes:
    try:
        return zlib.decompressobj().decompress(blob, INFLATE_LIMIT)
    except zlib.error:
        return b""


def _count_plain(blob: bytes, needle: str) -> int:
    return sum(blob.count(needle.encode(enc)) for enc in ENCODINGS)


def count_needle(blob: bytes, needle: str) -> int:
    """一句话在字节里的出现次数：三编码求和；压缩容器先就地解一层再数（round 242 E3）。

    gzip / zlib 是标准库，成本≈0；brotli 非标准库，写进「不覆盖」。
    压缩后的资源在包内是 opaque 字节，不解压就是永远绿——这不是判据严不严的问题，是根本没看。
    """
    n = _count_plain(blob, needle)
    if blob[:2] == b"\x1f\x8b":
        n += _count_plain(_bounded_gzip(blob), needle)
    # zlib 头不看第二字节，看 FCHECK：CMF 低 4 位 == 8（deflate），且前两字节拼起来能被 31 整除。
    # round 243：原来只认 `78 01`（level 1 最快档），默认档 6 是 `78 9c`、level 9 是 `78 da`，全漏。
    if len(blob) >= 2 and (blob[0] & 0x0F) == 8 and (blob[0] * 256 + blob[1]) % 31 == 0:
        n += _count_plain(_bounded_zlib(blob), needle)
    # zip：`zipfile` 是标准库（`measure_r.py` 已在用），逐成员读出来数（round 243）
    if blob[:2] == b"PK":
        try:
            with zipfile.ZipFile(io.BytesIO(blob)) as zf:
                for name in zf.namelist():
                    try:
                        with zf.open(name) as fh:
                            n += _count_plain(fh.read(INFLATE_LIMIT), needle)
                    except (KeyError, RuntimeError, OSError, zlib.error):
                        continue
        except zipfile.BadZipFile:
            pass
    return n


def bundle_files() -> list[tuple[Path, str]]:
    """`.app` 包内的**全部**文件（round 241）。

    round 240 只按「后缀白名单 + UTF-8 + `.app/Contents/` 前缀」扫，三个维度各漏一次：
    编码一变（binary plist / UTF-16）、后缀不在名单（`.nib`）、位置换一下（`target/debug/resources/`）。
    后缀白名单一律去掉——`.app` 里任何字节都可能被系统渲染到客户眼前（`.nib`、`.car`、`.lproj` 里的任意文件），
    没有「这个后缀不会显示」的可靠判断，也就不做这个判断。
    """
    out: list[tuple[Path, str]] = []
    for d in BIN_DIRS:
        if not d.is_dir():
            continue
        for p in sorted(d.rglob("*")):
            if not p.is_file() or _is_os_metadata(p):
                continue
            rel = p.relative_to(d).as_posix()
            if ".app/" in rel:
                out.append((p, rel))
    return out


# `target/{debug,release}` 顶层里已知的构建中间物（不是出货产物）。
KNOWN_INTERMEDIATE_SUFFIXES = (".d", ".rlib", ".rmeta")
KNOWN_INTERMEDIATE_NAMES = {
    ".cargo-artifact-lock", ".cargo-build-lock", ".cargo-lock", ".rustc_info.json", "CACHEDIR.TAG",
}

# 操作系统自己写进去的元数据，不是谁放的产物（review 290 P3）。
# macOS 只要进过一次 `target/debug` 就可能重写 `.DS_Store`，删了下次构建又长出来——
# 这类红会把人训练成「红了就删了重跑」，真正的未登记产物就跟着被忽略。
OS_METADATA_NAMES = {".DS_Store", "Thumbs.db", "desktop.ini"}
OS_METADATA_SUFFIXES = (".localized",)


def _is_os_metadata(p: Path) -> bool:
    return p.name in OS_METADATA_NAMES or p.suffix in OS_METADATA_SUFFIXES
# `bundle` **不在**这里（round 242 E2）：它恰恰是出包目录，一个 `bundle/dmg/App.dmg` 就躺在里面。
# `.app` 内的内容归 `bundle_files()`；`.app` 以外的条目必须进 `SIDE_REGISTRY`，否则 FAIL。
KNOWN_INTERMEDIATE_DIRS = {
    "build", "examples", "incremental", ".fingerprint", "deps",
    "doc", "coverage", "tmp",  # rustdoc / tarpaulin / mmap 临时目录，同样不是出货物
}

# 非 `.app`、又会被出包脚本一起发给客户的东西（sidecar、外置资源目录……）显式登记在这里。
# 键是相对 `target/{debug,release}` 的路径；值是类别。**没登记就 FAIL**——
# round 241 A2/A3：`resources/zh.json` 与 +x 的 `sidecar.js` 两层都不管，就是因为没人登记。
SIDE_REGISTRY: dict[str, str] = {
    "libictwb_ffi.a": "customer",  # M5 core FFI 静态库：链接进 B 版壳的客户产物，按 customer 从严查
}
# 键可以是顶层名字（`sidecar.js`）、完整相对路径（`bundle/dmg/App.dmg`）或目录（`bundle/dmg`）；
# 登记目录等于登记其下全部文件，登记单个文件只放行那一个。
# 自测专用：同理只在 `--self-test` 下认，用来验证「登记过的同级产物确实被按字节扫」（round 241）。
_side = os.environ.get("MOQ_BIN_SIDE") if SELF_TEST else None
if _side:
    for item in _side.split(","):
        name, _, kind = item.partition(":")
        SIDE_REGISTRY[name] = kind or "customer"


def _side_registered(rel: str, name: str) -> bool:
    """顶层名字、完整相对路径、或 `xxx/` 目录前缀任一命中即算已登记。"""
    if name in SIDE_REGISTRY or rel in SIDE_REGISTRY:
        return True
    # 登记了目录名（`resources` / `bundle/dmg`）等于登记其下全部文件
    if rel.split("/")[0] in SIDE_REGISTRY:
        return True
    return any(rel == k or rel.startswith(k + "/") for k in SIDE_REGISTRY)


def side_products() -> tuple[list[tuple[Path, str]], list[str]]:
    """顶层里既非可执行、又非构建中间物的条目。

    round 241：`target/debug/resources/zh.json`、`target/debug/sidecar.js`（带 +x 但后缀被当资源排除、
    又不在 `.app` 内）两层都看不见。出货脚本会把这类同级产物一起发给客户，
    所以「有没有这类东西」必须显式回答：登记过的按字节扫，没登记的 FAIL。
    """
    found: list[tuple[Path, str]] = []
    unregistered: list[str] = []
    for d in BIN_DIRS:
        if not d.is_dir():
            continue
        for p in sorted(d.iterdir()):
            if p.name in REGISTRY or p.name in KNOWN_INTERMEDIATE_NAMES:
                continue
            if _is_os_metadata(p):
                continue
            if p.is_file() and p.suffix in KNOWN_INTERMEDIATE_SUFFIXES:
                continue
            if p.is_dir() and p.name in KNOWN_INTERMEDIATE_DIRS:
                continue
            if not p.is_dir():
                if _side_registered(p.name, p.name):
                    found.append((p, p.name))
                else:
                    unregistered.append(f"{d.name}/{p.name}（未登记）")
                continue
            # 目录：逐文件判（`bundle/` 走这条，`.app` 内的跳过，其余必须登记）
            for q in sorted(p.rglob("*")):
                if not q.is_file() or _is_os_metadata(q):
                    continue
                rel = q.relative_to(d).as_posix()
                if ".app/" in rel:
                    continue  # `.app` 内容归 bundle_files()
                if _side_registered(rel, q.name):
                    found.append((q, rel))
                else:
                    unregistered.append(f"{d.name}/{rel}（未登记）")
    return found, unregistered


def executables() -> list[tuple[Path, str]]:
    """递归找可执行文件，返回 (路径, 相对 bin 目录的路径)。

    round 238：`iterdir()` 只看顶层，`.app` bundle（`bundle/macos/X.app/Contents/MacOS/X`）
    整片看不见；UI 出包正是这个形状。改成 rglob，并按**相对路径**登记。
    """
    out: list[tuple[Path, str]] = []
    for d in BIN_DIRS:
        if not d.is_dir():
            continue
        for p in sorted(d.rglob("*")):
            if not (p.is_file() and p.suffix != ".d" and p.stat().st_mode & 0o111):
                continue
            rel = p.relative_to(d).as_posix()
            # `.app` 包里只有 `Contents/MacOS/` 下的是可执行；其余（资源、nib、lproj）内容交给 bundle_files()
            if ".app/" in rel and ".app/Contents/MacOS/" not in rel:
                continue
            # 顶层产物；`build/`、`examples/`、`deps/` 是构建中间物，不是出货产物
            if "/" in rel and not rel.startswith("bundle/"):
                continue
            out.append((p, rel))
    return out


def main() -> int:
    bins = executables()
    if not bins:
        print("MOQ_BIN_FAIL：target/{debug,release} 下没有可执行产物——先构建，别让这条静默跳过")
        return 1

    unknown = [rel for _, rel in bins if rel not in REGISTRY]
    if unknown:
        print("MOQ_BIN_FAIL：这些可执行产物没登记类别（客户可见与否必须显式说清，不能默认）")
        for n in unknown:
            print(f"  {n} —— 在 scripts/check_moq_in_binary.py 的 REGISTRY 里登记 customer/dealer")
        return 1

    bad = 0
    for b, rel in bins:
        kind = REGISTRY[rel]
        blob = b.read_bytes()
        if kind == "customer":
            for needle in NEEDLES:
                n = count_needle(blob, needle)
                if n:
                    bad += n
                    print(f"MOQ_BIN_FAIL：{b} 里出现「{needle}」× {n}——这句能到客户眼前")
        else:
            for needle in DEALER_FORBIDDEN:
                n = count_needle(blob, needle)
                if n:
                    bad += n
                    print(f"MOQ_BIN_FAIL：dealer 产物 {b} 里出现出方案专有串「{needle}」× {n}——是不是登记错了？")
    if bad:
        return 1

    sides, unregistered = side_products()
    if unregistered:
        print("MOQ_BIN_FAIL：这些顶层东西既不是可执行、也不是构建中间物，属于要跟包发给客户的产物，但没登记")
        for n in unregistered:
            print(f"  {n} —— 在 SIDE_REGISTRY 里登记；或确认它确实不该发货")
        return 1

    for p, rel in bundle_files() + sides:
        blob = p.read_bytes()
        for needle in NEEDLES:
            n = count_needle(blob, needle)
            if n:
                bad += n
                print(f"MOQ_BIN_FAIL：{rel} 里出现「{needle}」× {n}——客户装包就能看到")
    if bad:
        return 1

    checked = [rel for _, rel in bins if REGISTRY[rel] == "customer"]
    print(f"MOQ_BIN_OK：客户可见产物（{'、'.join(checked)}）里没有「最小提货量 / 起订量」字样")
    return 0


if __name__ == "__main__":
    sys.exit(main())
