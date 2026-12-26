// M6 原生窗口滚动帧率探针（解锁态、macOS）
//
// 用途：测量真实原生 App 窗口（Tauri / WKWebView）在连续滚动 537 行“型号规格”表时的
// 画面更新帧率，作为旧 §10.4「滚动帧率 ≥55 FPS」解锁后可复跑的证据。不是无头渲染代理。
//
// 方法：
//   * ScreenCaptureKit 采集目标窗口的 32BGRA 帧（不采集鼠标），只对表格内容区域
//     （窗口宽 28%–92%、高 18%–88%）按固定步长采样像素并做 FNV 哈希；
//   * 相邻采集帧哈希变化才计入 changedFrames，changeFps = changedFrames / 实测时长；
//   * 通过 CGEvent 在窗口内表格位置注入连续像素滚轮事件（began → changed → ended，
//     默认每 8.333 ms 一次、600 px/s），事件期间临时移动鼠标到该点，结束后恢复；
//   * 先测 0.4 s 静止窗口作为 idleChangedFrames 基线，再开始滚轮注入；稳态帧率剔除
//     开始后 0.4 s 与结束前 0.1 s。
//   * 负 --speed 表示向上滚（可用于滚回顶部，例如 --speed -5000 --seconds 6；表长约 22,000 px）。
//   * 默认采集逻辑分辨率（--capture-scale 1.0），避免 Retina 2x 采集自身叠加负载压低约 3–5 FPS；
//     --cursor-x/--cursor-y 可指定屏幕坐标光标的固定注入点（默认窗口中心偏右）。
//   * 首次遍历未缓存区段时首个 4 s 仍可能出现瓦片首次栅格化掉帧；复访同区段会恢复，报告须单列。
//
// 依赖：进程需有屏幕录制与辅助功能权限（CGPreflightScreenCaptureAccess /
// AXIsProcessTrusted）；需先解锁屏幕并把 App 打开到「型号规格」页且表格未在底部。
// 局限：测得的是“原生窗口可见画面更新率”，不是 JS requestAnimationFrame 计数；
// 时间戳取 CMSampleBuffer PTS；系统采集管线可能略低于显示器物理刷新率。
//
// 用法：
//   swift scripts/m6_native_scroll_fps_probe.swift --pid <PID> --seconds 4 --speed 600 --interval-ms 8.333
//   （省略 --pid 时按 bundle id com.cybertrekking.ictworkbench 取运行中主进程）
// 输出：单行 JSON；退出码 0 表示测量完成。

import Foundation
import AppKit
import CoreGraphics
import CoreVideo
import ScreenCaptureKit

final class Output: NSObject, SCStreamOutput, @unchecked Sendable {
    private let lock = NSLock()
    private var samples: [(time: UInt64, changed: Bool)] = []
    private var lastHash: UInt64 = 0
    private var frames = 0
    private var region: (x0: Int, y0: Int, x1: Int, y1: Int)
    private var surfaceInfo = ""
    init(x0: Int, y0: Int, x1: Int, y1: Int) { region = (x0, y0, x1, y1) }
    func reset() { lock.lock(); samples.removeAll(); frames = 0; lock.unlock() }
    func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sb.isValid, let pb = CMSampleBufferGetImageBuffer(sb) else { return }
        let pts = CMSampleBufferGetPresentationTimeStamp(sb)
        let now = UInt64(max(0, CMTimeGetSeconds(pts)) * 1_000_000_000.0)
        CVPixelBufferLockBaseAddress(pb, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
        let w = CVPixelBufferGetWidth(pb), h = CVPixelBufferGetHeight(pb), bpr = CVPixelBufferGetBytesPerRow(pb)
        guard let base = CVPixelBufferGetBaseAddress(pb) else { return }
        let p = base.assumingMemoryBound(to: UInt8.self)
        let x0 = max(0, min(region.x0, w - 1)), x1 = max(0, min(region.x1, w))
        let y0 = max(0, min(region.y0, h - 1)), y1 = max(0, min(region.y1, h))
        var hsh: UInt64 = 1469598103934665603
        var y = y0
        while y < y1 {
            let row = p + y * bpr
            var x = x0
            while x < x1 {
                let v = row.withMemoryRebound(to: UInt32.self, capacity: w) { $0[x] }
                hsh ^= UInt64(v); hsh = hsh &* 1099511628211
                x += 8
            }
            y += 6
        }
        lock.lock(); defer { lock.unlock() }
        if surfaceInfo.isEmpty { surfaceInfo = "w=\(w) h=\(h) bpr=\(bpr)" }
        frames += 1
        let changed = hsh != lastHash
        if changed { lastHash = hsh }
        samples.append((now, changed))
    }
    func snapshot() -> (samples: [(time: UInt64, changed: Bool)], frames: Int, surfaceInfo: String) {
        lock.lock(); defer { lock.unlock() }
        return (samples, frames, surfaceInfo)
    }
}

let args = CommandLine.arguments
func arg(_ name: String, _ def: Double) -> Double { if let i = args.firstIndex(of: name), i + 1 < args.count, let v = Double(args[i+1]) { return v }; return def }
var pid = pid_t(arg("--pid", 0))
if pid <= 0 {
    pid = NSRunningApplication.runningApplications(withBundleIdentifier: "com.cybertrekking.ictworkbench").first?.processIdentifier ?? 0
}
guard pid > 0 else { print("{\"ok\":false,\"error\":\"pid_not_found\"}"); exit(2) }
let duration = arg("--seconds", 4.0)
let delay = arg("--delay", 0.8)
let speed = arg("--speed", 600.0) // px/s，正数向下滚、负数向上滚
let intervalMs = arg("--interval-ms", 8.333)
let captureScale = arg("--capture-scale", 1.0) // 1 = 逻辑尺寸（默认，降低采集开销）；2 = Retina 像素尺寸
let cursorX = arg("--cursor-x", 0.0) // >0 时使用屏幕坐标 x，否则用窗口内默认位置
let cursorY = arg("--cursor-y", 0.0) // >0 时使用屏幕坐标 y，否则用窗口内默认位置
let idleWindowS = 0.4

let sem = DispatchSemaphore(value: 0)
var content: SCShareableContent?
Task {
    do { content = try await SCShareableContent.current } catch { FileHandle.standardError.write("SCK_ERROR \(error)\n".data(using: .utf8)!) }
    sem.signal()
}
_ = sem.wait(timeout: .now() + 10)
guard let content else { print("{\"ok\":false,\"error\":\"sck_content_failed\"}"); exit(2) }
guard let win = content.windows.filter({ $0.owningApplication?.processID == pid && $0.frame.width > 600 && $0.frame.height > 400 }).sorted(by: { $0.frame.width * $0.frame.height > $1.frame.width * $1.frame.height }).first else {
    print("{\"ok\":false,\"error\":\"window_not_found\"}"); exit(2)
}
let wb = win.frame
let scale = NSScreen.main?.backingScaleFactor ?? 2.0
let cfg = SCStreamConfiguration()
cfg.width = Int(wb.width * captureScale); cfg.height = Int(wb.height * captureScale)
cfg.minimumFrameInterval = CMTime(value: 1, timescale: 120)
cfg.pixelFormat = kCVPixelFormatType_32BGRA
cfg.showsCursor = false
cfg.queueDepth = 8
let x0 = Int(CGFloat(cfg.width) * 0.28), x1 = Int(CGFloat(cfg.width) * 0.92)
let y0 = Int(CGFloat(cfg.height) * 0.18), y1 = Int(CGFloat(cfg.height) * 0.88)
let out = Output(x0: x0, y0: y0, x1: x1, y1: y1)
let filter = SCContentFilter(desktopIndependentWindow: win)
let stream = SCStream(filter: filter, configuration: cfg, delegate: nil)
do { try stream.addStreamOutput(out, type: .screen, sampleHandlerQueue: DispatchQueue(label: "sck.frames", qos: .userInteractive)) } catch { print("{\"ok\":false,\"error\":\"add_output_failed \(error)\"}"); exit(2) }
let sem2 = DispatchSemaphore(value: 3)
Task {
    do { try await stream.startCapture(); sem2.signal() } catch { FileHandle.standardError.write("START_ERROR \(error)\n".data(using: .utf8)!); exit(3) }
}
_ = sem2.wait(timeout: .now() + 10)
Thread.sleep(forTimeInterval: delay)
out.reset()
Thread.sleep(forTimeInterval: idleWindowS)
let idleSnap = out.snapshot()
let idleChangedFrames = idleSnap.samples.filter { $0.changed }.count
out.reset()
let scrollStart = DispatchTime.now().uptimeNanoseconds
let timerQ = DispatchQueue(label: "scroll.timer", qos: .userInteractive)
let timer = DispatchSource.makeTimerSource(queue: timerQ)
let tickNs = UInt64(intervalMs * 1_000_000)
let delta = -Int32((speed * intervalMs / 1000.0).rounded())
let src = CGEventSource(stateID: .hidSystemState)
let loc = CGPoint(x: cursorX > 0 ? cursorX : wb.midX + wb.width * 0.1, y: cursorY > 0 ? cursorY : wb.midY)
let origCursor = CGEvent(source: nil)?.location ?? loc
CGWarpMouseCursorPosition(loc)
if let mv = CGEvent(mouseEventSource: CGEventSource(stateID: .hidSystemState), mouseType: .mouseMoved, mouseCursorPosition: loc, mouseButton: .left) { mv.post(tap: .cghidEventTap) }
var phase: Int64 = 1
timer.schedule(deadline: .now(), repeating: .nanoseconds(Int(tickNs)), leeway: .nanoseconds(300_000))
timer.setEventHandler {
    guard let e = CGEvent(scrollWheelEvent2Source: src, units: .pixel, wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0) else { return }
    e.location = loc
    e.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
    if phase == 1 { e.setIntegerValueField(.scrollWheelEventScrollPhase, value: 1); phase = 2 }
    else { e.setIntegerValueField(.scrollWheelEventScrollPhase, value: 2) }
    e.post(tap: .cghidEventTap)
}
timer.resume()
Thread.sleep(forTimeInterval: duration)
timer.cancel()
if let endEvent = CGEvent(scrollWheelEvent2Source: src, units: .pixel, wheelCount: 1, wheel1: 0, wheel2: 0, wheel3: 0) {
    endEvent.location = loc
    endEvent.setIntegerValueField(.scrollWheelEventScrollPhase, value: 4)
    endEvent.post(tap: .cghidEventTap)
}
let scrollEnd = DispatchTime.now().uptimeNanoseconds
Thread.sleep(forTimeInterval: 0.35)
Task { try? await stream.stopCapture(); sem2.signal() }
_ = sem2.wait(timeout: .now() + 5)
CGWarpMouseCursorPosition(origCursor)
let snap = out.snapshot()
let totalS = Double(scrollEnd - scrollStart) / 1e9
let inRange = snap.samples.filter { $0.time >= scrollStart && $0.time <= scrollEnd }
let changes = inRange.filter { $0.changed }.map { $0.time }
let gaps = zip(changes.dropFirst(), changes).map { Double($0.0 - $0.1) / 1e6 }
let sorted = gaps.sorted()
func pct(_ p: Double) -> Double { sorted.isEmpty ? 0 : sorted[min(sorted.count - 1, Int(Double(sorted.count - 1) * p))] }
func r1(_ v: Double) -> Double { (v * 10).rounded() / 10 }
let steadyStart = scrollStart + 400_000_000
let steadyEnd = scrollEnd > 100_000_000 ? scrollEnd - 100_000_000 : scrollEnd
let steadyChanges = changes.filter { $0 >= steadyStart && $0 <= steadyEnd }
let steadyGaps = zip(steadyChanges.dropFirst(), steadyChanges).map { Double($0.0 - $0.1) / 1e6 }
let steadyDur = Double(steadyEnd - steadyStart) / 1e9
let buckets: [(String, Double, Double)] = [("<10", 0, 10), ("10-17", 10, 17), ("17-20", 17, 20), ("20-25", 20, 25), ("25-35", 25, 35), (">=35", 35, 1e9)]
var hist: [String: Int] = [:]
for b in buckets { hist[b.0] = gaps.filter { $0 >= b.1 && $0 < b.2 }.count }
struct Out: Codable {
    let probe: String; let ok: Bool; let pid: Int; let durationS: Double; let speedPxPerSec: Double; let intervalMs: Double
    let method: String; let limitation: String
    let idleWindowS: Double; let idleSamples: Int; let idleChangedFrames: Int
    let displayScale: Double; let captureScale: Double; let windowPointRect: [Double]; let capturePx: [Int]; let sampleRectPx: [Int]
    let surface: String; let samplesInWindow: Int; let sampleFps: Double
    let changedFrames: Int; let changeFps: Double; let minGapMs: Double; let medianGapMs: Double; let p95GapMs: Double; let maxGapMs: Double
    let gapOver20ms: Int; let gapOver34ms: Int; let framesPerChange: Double
    let steadyDurationS: Double; let steadyChangedFrames: Int; let steadyChangeFps: Double
    let steadyGapOver20Ms: Int; let steadyMaxGapMs: Double; let gapHistogramMs: [String: Int]
}
let method = "ScreenCaptureKit window frames (32BGRA, showsCursor=false) + sampled pixel FNV hash dedup on central table region; CGEvent continuous pixel scroll (phase began/changed/ended, \(intervalMs) ms interval, \(speed) px/s) injected at window table area; cursor warped and restored; frame rate = changedFrames / elapsed using CMSampleBuffer PTS"
let limitation = "measures visible native-window content update rate, not JS requestAnimationFrame; capture pipeline may be slightly below physical display refresh; requires screen recording + accessibility permissions, unlocked screen, app open on 型号规格 table not at bottom"
let o = Out(probe: "m6_native_scroll_fps_probe", ok: true, pid: Int(pid), durationS: r1(totalS * 1000) / 1000, speedPxPerSec: speed, intervalMs: intervalMs,
            method: method, limitation: limitation, idleWindowS: idleWindowS, idleSamples: idleSnap.samples.count, idleChangedFrames: idleChangedFrames,
            displayScale: scale, captureScale: captureScale, windowPointRect: [wb.minX, wb.minY, wb.width, wb.height], capturePx: [cfg.width, cfg.height], sampleRectPx: [x0, y0, x1, y1],
            surface: snap.surfaceInfo, samplesInWindow: inRange.count, sampleFps: r1(Double(inRange.count) / totalS),
            changedFrames: changes.count, changeFps: r1(Double(changes.count) / totalS), minGapMs: r1(sorted.first ?? 0),
            medianGapMs: r1(pct(0.5)), p95GapMs: r1(pct(0.95)), maxGapMs: r1(sorted.last ?? 0),
            gapOver20ms: gaps.filter { $0 > 20 }.count, gapOver34ms: gaps.filter { $0 > 34 }.count,
            framesPerChange: changes.isEmpty ? 0 : r1(Double(inRange.count) / Double(changes.count)),
            steadyDurationS: r1(steadyDur * 1000) / 1000, steadyChangedFrames: steadyChanges.count,
            steadyChangeFps: r1(Double(steadyChanges.count) / steadyDur), steadyGapOver20Ms: steadyGaps.filter { $0 > 20 }.count,
            steadyMaxGapMs: r1(steadyGaps.max() ?? 0), gapHistogramMs: hist)
let data = try! JSONEncoder().encode(o)
print(String(data: data, encoding: .utf8)!)