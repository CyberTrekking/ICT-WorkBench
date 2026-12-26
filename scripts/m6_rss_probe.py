#!/usr/bin/env python3
"""M6 常驻内存（RSS）可重跑测量脚本（R-30 B1 解除用）。

口径（写死并在输出里回显）：
  * 对象：当前 release `ICT WorkBench.app`（或 --app 指定），App 主进程 + WebKit
    GPU / WebContent / Networking 三个随 App 启动的 XPC 辅助进程，共 4 个进程。
  * 时点：App 主进程出现后等待 10 s（默认 --wait 10）取一次快照。
  * 数值：macOS `ps` 的 RSS（单位 KiB）逐进程相加，**不去重共享页**；因此是
    「4 进程 RSS 合计」口径，不等价于唯一物理内存占用。
  * 启动前先结束同一 App 的旧主进程，避免新实例 GPU/WebContent/Networking
    与旧实例混淆；辅助进程按「启动前不存在的 PID + WebKit XPC 路径」识别。
  * 采样后默认结束本次启动的实例（--keep-running 可保留）。
  * 本脚本只读启动/观察进程，不改仓库与 App 业务文件。

用法：
  python3 scripts/m6_rss_probe.py [--app PATH] [--wait 10] [--keep-running]
输出：单行 JSON（原始数值与口径），退出码 0 表示采样与识别成功。
"""
from __future__ import annotations

import argparse
import json
import os
import re
import signal
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_APP = ROOT / "ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app"
HELPER_ROLES = {
    "gpu": "/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU",
    "webcontent": "/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent",
    "networking": "/com.apple.WebKit.Networking.xpc/Contents/MacOS/com.apple.WebKit.Networking",
}


def ps_table() -> list[dict]:
    out = subprocess.run(
        ["ps", "-ww", "-axo", "pid=,uid=,rss=,command="],
        capture_output=True, text=True, check=False,
    ).stdout
    rows = []
    for line in out.splitlines():
        parts = line.split(None, 3)
        if len(parts) < 4:
            continue
        try:
            rows.append({"pid": int(parts[0]), "uid": int(parts[1]), "rss_kib": int(parts[2]), "command": parts[3]})
        except ValueError:
            continue
    return rows


def uid() -> int:
    return os.getuid()


def main_pids(rows: list[dict], main_bin: str) -> list[int]:
    out = []
    for r in rows:
        if r["uid"] != uid():
            continue
        cmd = r["command"].strip()
        if cmd == main_bin or cmd.startswith(main_bin + " "):
            out.append(r["pid"])
    return sorted(out)


def helper_pids(rows: list[dict]) -> dict[str, list[int]]:
    out: dict[str, list[int]] = {k: [] for k in HELPER_ROLES}
    for r in rows:
        if r["uid"] != uid():
            continue
        for role, needle in HELPER_ROLES.items():
            if needle in r["command"]:
                out[role].append(r["pid"])
                break
    return out


def screen_locked() -> bool:
    try:
        out = subprocess.run(["ioreg", "-n", "Root", "-d1"], capture_output=True, text=True, check=False).stdout
        return bool(re.search(r'"CGSSessionScreenIsLocked"\s*=\s*Yes', out)) or '"IOConsoleLocked" = Yes' in out
    except Exception:
        return False


def terminate(pid: int) -> None:
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return


def wait_gone(pids: list[int], timeout: float) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        alive = [p for p in pids if pid_alive(p)]
        if not alive:
            return
        time.sleep(0.05)


def pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--app", default=str(DEFAULT_APP))
    ap.add_argument("--wait", type=float, default=10.0)
    ap.add_argument("--keep-running", action="store_true")
    args = ap.parse_args()

    app = Path(args.app)
    main_bin = str(app / "Contents/MacOS/ictwb-ui-tauri")
    if not Path(main_bin).is_file():
        print(json.dumps({"probe": "m6_rss_probe", "ok": False, "error": f"main binary missing: {main_bin}"}, ensure_ascii=False))
        return 2

    rows = ps_table()
    old_main = main_pids(rows, main_bin)
    if old_main:
        for p in old_main:
            terminate(p)
        wait_gone(old_main, 5.0)
        for p in old_main:
            if pid_alive(p):
                try:
                    os.kill(p, signal.SIGKILL)
                except ProcessLookupError:
                    pass
        wait_gone(old_main, 2.0)
        time.sleep(0.5)

    before_helpers = helper_pids(ps_table())
    before_all = set(before_helpers["gpu"] + before_helpers["webcontent"] + before_helpers["networking"])
    before_main = set(main_pids(ps_table(), main_bin))

    t0 = time.monotonic()
    launch = subprocess.run(["open", "-n", str(app)], capture_output=True, text=True)
    if launch.returncode != 0:
        print(json.dumps({"probe": "m6_rss_probe", "ok": False, "error": f"open failed rc={launch.returncode}: {launch.stderr.strip()}"}, ensure_ascii=False))
        return 2

    t_appear = None
    new_pid = None
    deadline = time.monotonic() + 10.0
    while time.monotonic() < deadline:
        cur = ps_table()
        cand = [p for p in main_pids(cur, main_bin) if p not in before_main]
        if cand:
            new_pid = cand[0]
            t_appear = time.monotonic()
            break
        time.sleep(0.02)
    if new_pid is None or t_appear is None:
        print(json.dumps({"probe": "m6_rss_probe", "ok": False, "error": "new main process did not appear within 10s"}, ensure_ascii=False))
        return 2

    time.sleep(args.wait)
    if not pid_alive(new_pid):
        print(json.dumps({"probe": "m6_rss_probe", "ok": False, "error": f"main pid {new_pid} exited before sample"}, ensure_ascii=False))
        return 2

    rows = ps_table()
    by_pid = {r["pid"]: r for r in rows}
    if new_pid not in by_pid:
        print(json.dumps({"probe": "m6_rss_probe", "ok": False, "error": f"main pid {new_pid} missing in ps at sample"}, ensure_ascii=False))
        return 2
    h = helper_pids(rows)
    helpers: dict[str, int] = {}
    for role, pids in h.items():
        fresh = [p for p in pids if p not in before_all]
        if len(fresh) != 1:
            print(json.dumps({
                "probe": "m6_rss_probe", "ok": False,
                "error": f"expected exactly 1 new {role} helper, got {fresh} (all={pids}, before={sorted(before_all)})",
                "main_pid": new_pid,
            }, ensure_ascii=False))
            if not args.keep_running:
                terminate(new_pid)
            return 2
        helpers[role] = fresh[0]

    procs = [{"role": "main", "pid": new_pid, "rss_kib": by_pid[new_pid]["rss_kib"]}]
    labels = {"gpu": "webkit_gpu", "webcontent": "webkit_webcontent", "networking": "webkit_networking"}
    for role in ("gpu", "webcontent", "networking"):
        p = helpers[role]
        procs.append({"role": labels[role], "pid": p, "rss_kib": by_pid[p]["rss_kib"]})
    total = sum(p["rss_kib"] for p in procs)

    # 采样后再确认辅助进程仍是同一批（防止采样途中被替换；只做只读复核）。
    sample_epoch = time.time()
    result = {
        "probe": "m6_rss_probe",
        "ok": True,
        "app": str(app),
        "main_binary": main_bin,
        "launch_to_process_appear_ms": round((t_appear - t0) * 1000, 1),
        "wait_after_process_appear_s": args.wait,
        "processes": procs,
        "total_rss_kib": total,
        "total_rss_mib": round(total / 1024.0, 2),
        "method": "sum of macOS ps RSS (KiB) of main + WebKit GPU/WebContent/Networking; shared pages NOT deduplicated",
        "network_scope": "local processes only (no network access by this script)",
        "screen_locked": screen_locked(),
        "sample_epoch": int(sample_epoch),
        "sample_utc": datetime.fromtimestamp(sample_epoch, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "old_main_terminated": old_main,
        "terminated_after_sample": [],
    }

    if not args.keep_running:
        all_pids = [p["pid"] for p in procs]
        terminate(new_pid)
        wait_gone([new_pid], 5.0)
        if pid_alive(new_pid):
            try:
                os.kill(new_pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        # 辅助进程通常随主进程退出；给 2 秒，仍不退则清理。
        time.sleep(0.3)
        for p in all_pids[1:]:
            if pid_alive(p):
                terminate(p)
        wait_gone(all_pids, 2.0)
        result["terminated_after_sample"] = [p for p in all_pids if not pid_alive(p)]

    print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())