#!/usr/bin/env swift
// M6 冷启动可重跑测量脚本（R-30 B1 解除用）。
//
// 口径（写死并在输出里回显）：
//   * 先结束同一 App 的旧主进程，保证冷启动；用 `/usr/bin/open -n <App>` 启动。
//   * process_appear_ms：脚本调用 open 前 t0 到通过 libproc 首次看到 App 主可执行
//     文件对应 PID 的墙钟耗时（含 `open` 进程启动开销）。
//   * window_create_ms：同一 t0 到 CGWindowList 首次看到该 PID 的 layer 0、
//     宽高均 ≥300 的主窗口；同时给 window_create_after_process_ms。
//   * 锁屏时只能观察窗口创建，不宣称窗口可交互 / 可见内容；输出 screen_locked。
//   * 解锁态：轮询 AX 树直到出现「型号规格」AXRadioButton，记录 ax_interactive_ready_ms；
//     随后对它执行 AXPress 并记录 ax_press_action_ok / ax_interactive_click_ms，
//     作为「原生窗口已可交互」的实测（不是仅窗口创建）。
//   * 采样后默认结束本次启动的实例（--keep-running 保留；解锁态会停在型号规格页）。
//   * 本脚本只读启动/观察进程与窗口，不改仓库与 App 业务文件。
//
// 用法：
//   swift scripts/m6_cold_start_probe.swift [--app PATH] [--keep-running]
// 输出：单行 JSON；退出码 0 表示主进程与主窗口均观察到。

import Foundation
import CoreGraphics
import ApplicationServices
import Darwin

let args = CommandLine.arguments
func opt(_ name: String, _ fallback: String) -> String {
    if let i = args.firstIndex(of: name), i + 1 < args.count { return args[i + 1] }
    return fallback
}
let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let defaultApp = root.appendingPathComponent("ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app").path
let appPath = opt("--app", defaultApp)
let keepRunning = args.contains("--keep-running")
let mainBinary = (appPath as NSString).appendingPathComponent("Contents/MacOS/ictwb-ui-tauri")

func nowMs() -> Double { Date().timeIntervalSince1970 * 1000.0 }
func alive(_ pid: pid_t) -> Bool { kill(pid, 0) == 0 || errno == EPERM }

func allPids() -> [pid_t] {
    var pids = [pid_t](repeating: 0, count: 8192)
    let bytes = pids.withUnsafeMutableBytes { buf in
        proc_listpids(UInt32(PROC_ALL_PIDS), 0, buf.baseAddress, Int32(buf.count))
    }
    let n = max(0, Int(bytes) / MemoryLayout<pid_t>.stride)
    return Array(pids.prefix(min(n, pids.count)))
}

func execPath(_ pid: pid_t) -> String? {
    var buf = [CChar](repeating: 0, count: 4096)
    let n = buf.withUnsafeMutableBytes { raw in
        proc_pidpath(pid, raw.baseAddress, UInt32(raw.count))
    }
    guard n > 0 else { return nil }
    return String(cString: buf)
}

func findPids(path: String) -> [pid_t] {
    allPids().filter { execPath($0) == path }
}

func screenLocked() -> Bool {
    if let d = CGSessionCopyCurrentDictionary() as? [String: Any] {
        if let v = d["CGSSessionScreenIsLocked"] as? NSNumber { return v.boolValue }
        if let v = d["CGSSessionScreenIsLocked"] as? Bool { return v }
        // 解锁态下该键通常直接不出现；CGSession 字典本身可用时按未锁屏处理，
        // 不再回退去跑 ioreg（本机实测 ioreg 在部分会话里会挂住等待）。
        return false
    }
    // 回退：解析 ioreg（与现有 shell 口径一致）；最多等 2 秒，超时即终止，避免挂死。
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/sbin/ioreg")
    p.arguments = ["-n", "Root", "-d1"]
    let pipe = Pipe()
    p.standardOutput = pipe
    try? p.run()
    let deadline = Date().addingTimeInterval(2.0)
    while p.isRunning && Date() < deadline { usleep(50_000) }
    if p.isRunning {
        p.terminate()
        usleep(100_000)
        if p.isRunning { kill(p.processIdentifier, SIGKILL) }
    }
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    if let s = String(data: data, encoding: .utf8) {
        return s.range(of: "\"CGSSessionScreenIsLocked\"\\s*=\\s*Yes", options: .regularExpression) != nil
    }
    return false
}

struct WinInfo {
    let number: Int
    let bounds: [Int]
}

func windowInfo(pid: pid_t) -> WinInfo? {
    let opts = CGWindowListOption(arrayLiteral: .optionAll, .excludeDesktopElements)
    guard let list = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] else { return nil }
    for w in list {
        guard let owner = (w[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value, owner == pid else { continue }
        guard let layer = (w[kCGWindowLayer as String] as? NSNumber)?.intValue, layer == 0 else { continue }
        guard let b = w[kCGWindowBounds as String] as? [String: Any] else { continue }
        let x = (b["X"] as? NSNumber)?.doubleValue ?? 0
        let y = (b["Y"] as? NSNumber)?.doubleValue ?? 0
        let width = (b["Width"] as? NSNumber)?.doubleValue ?? 0
        let height = (b["Height"] as? NSNumber)?.doubleValue ?? 0
        if width >= 300 && height >= 300 {
            let num = (w[kCGWindowNumber as String] as? NSNumber)?.intValue ?? 0
            return WinInfo(number: num, bounds: [Int(x), Int(y), Int(width), Int(height)])
        }
    }
    return nil
}

func axString(_ el: AXUIElement, _ attr: String) -> String {
    var v: CFTypeRef?
    guard AXUIElementCopyAttributeValue(el, attr as CFString, &v) == .success else { return "" }
    if let s = v as? String { return s }
    return ""
}

// 在 App 的 AX 树里按 role + 标题/描述/值找目标控件（用 kAXChildrenAttribute 广度优先，限深限节点数）。
func findAxElement(pid: pid_t, title: String, role: String, maxNodes: Int = 2500) -> AXUIElement? {
    let appEl = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(appEl, 1.0)
    var queue: [(AXUIElement, Int)] = [(appEl, 0)]
    var head = 0
    while head < queue.count && head < maxNodes {
        let (el, depth) = queue[head]
        head += 1
        let r = axString(el, kAXRoleAttribute as String)
        let t = axString(el, kAXTitleAttribute as String)
        let d = axString(el, kAXDescriptionAttribute as String)
        let v = axString(el, kAXValueAttribute as String)
        if (role.isEmpty || r == role) && (t == title || d == title || v == title) { return el }
        if depth < 14 {
            var childs: CFTypeRef?
            if AXUIElementCopyAttributeValue(el, kAXChildrenAttribute as CFString, &childs) == .success,
               let arr = childs as? [AXUIElement] {
                for c in arr { queue.append((c, depth + 1)) }
            }
        }
    }
    return nil
}

func emit(_ obj: [String: Any], code: Int32) -> Never {
    if let data = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]),
       let s = String(data: data, encoding: .utf8) {
        print(s)
    } else {
        print("{\"probe\":\"m6_cold_start_probe\",\"ok\":false,\"error\":\"json encode failed\"}")
    }
    exit(code)
}

guard FileManager.default.isExecutableFile(atPath: mainBinary) else {
    emit(["probe": "m6_cold_start_probe", "ok": false, "error": "main binary missing: \(mainBinary)"], code: 2)
}

// 1) 结束旧主进程，保证冷启动测量对象唯一。
let oldMain = findPids(path: mainBinary)
for p in oldMain { kill(p, SIGTERM) }
let killDeadline = nowMs() + 5000
while nowMs() < killDeadline && oldMain.contains(where: { alive($0) }) { usleep(50_000) }
for p in oldMain where alive(p) { kill(p, SIGKILL) }
let killDeadline2 = nowMs() + 2000
while nowMs() < killDeadline2 && oldMain.contains(where: { alive($0) }) { usleep(50_000) }
usleep(500_000)

// 2) 启动并测量。
let beforeMain = Set(findPids(path: mainBinary))
let t0 = nowMs()
let openProc = Process()
openProc.executableURL = URL(fileURLWithPath: "/usr/bin/open")
openProc.arguments = ["-n", appPath]
openProc.standardOutput = FileHandle.nullDevice
openProc.standardError = FileHandle.nullDevice
do {
    try openProc.run()
} catch {
    emit(["probe": "m6_cold_start_probe", "ok": false, "error": "open failed: \(error)"], code: 2)
}

var mainPid: pid_t = 0
var appearAt = 0.0
let appearDeadline = nowMs() + 10000
while nowMs() < appearDeadline {
    if let p = findPids(path: mainBinary).first(where: { !beforeMain.contains($0) }) {
        mainPid = p
        appearAt = nowMs()
        break
    }
    usleep(2_000)
}
if mainPid == 0 {
    emit(["probe": "m6_cold_start_probe", "ok": false, "error": "main process did not appear within 10s"], code: 2)
}

var win: WinInfo? = nil
var winAt = 0.0
let winDeadline = nowMs() + 10000
while nowMs() < winDeadline {
    if let w = windowInfo(pid: mainPid) {
        win = w
        winAt = nowMs()
        break
    }
    usleep(3_000)
}
if openProc.isRunning { openProc.waitUntilExit() }

let locked = screenLocked()
if win == nil {
    if !keepRunning { kill(mainPid, SIGTERM) }
    emit([
        "probe": "m6_cold_start_probe", "ok": false,
        "error": "main window did not appear in CGWindowList within 10s",
        "app": appPath, "main_binary": mainBinary, "main_pid": Int(mainPid),
        "process_appear_ms": (appearAt - t0).rounded(),
        "screen_locked": locked,
        "old_main_terminated": oldMain.map { Int($0) }
    ], code: 2)
}

// 解锁态：等到 AX 树出现「型号规格」radio button（说明 WebView 界面已可交互），再执行 AXPress 验证可点击。
var axReadyAt = 0.0
var axPressAt = 0.0
var axPressOk: Bool? = nil
if !locked {
    let axDeadline = nowMs() + 10000
    while nowMs() < axDeadline {
        if let el = findAxElement(pid: mainPid, title: "型号规格", role: "AXRadioButton") {
            axReadyAt = nowMs()
            let err = AXUIElementPerformAction(el, kAXPressAction as CFString)
            axPressOk = (err == .success)
            axPressAt = nowMs()
            break
        }
        usleep(10_000)
    }
}

var terminated: [Int] = []
if !keepRunning {
    kill(mainPid, SIGTERM)
    let d = nowMs() + 4000
    while nowMs() < d && alive(mainPid) { usleep(30_000) }
    if alive(mainPid) { kill(mainPid, SIGKILL) }
    if !alive(mainPid) { terminated.append(Int(mainPid)) }
}

let axReadyVal: Any = axReadyAt > 0 ? (axReadyAt - t0).rounded() : NSNull()
let axPressVal: Any = axPressAt > 0 ? (axPressAt - t0).rounded() : NSNull()
let axPressAny: Any = axPressOk ?? NSNull()
let result: [String: Any] = [
    "probe": "m6_cold_start_probe",
    "ok": true,
    "app": appPath,
    "main_binary": mainBinary,
    "main_pid": Int(mainPid),
    "process_appear_ms": (appearAt - t0).rounded(),
    "window_create_ms": (winAt - t0).rounded(),
    "window_create_after_process_ms": (winAt - appearAt).rounded(),
    "window_bounds_xywh": win!.bounds,
    "window_number": win!.number,
    "screen_locked": locked,
    "ax_interactive_ready_ms": axReadyVal,
    "ax_press_action_ok": axPressAny,
    "ax_interactive_click_ms": axPressVal,
    "method": "t0 immediately before running /usr/bin/open -n; process appear via libproc proc_pidpath polling; main window via CGWindowListCopyWindowInfo (owner pid, layer 0, w>=300, h>=300); lock screen => window creation only, not interactive; unlocked => wait AXRadioButton title 型号规格 in AX tree then AXPress (ax_interactive_ready_ms / ax_press_action_ok / ax_interactive_click_ms)",
    "old_main_terminated": oldMain.map { Int($0) },
    "terminated_after_sample": terminated
]
emit(result, code: 0)