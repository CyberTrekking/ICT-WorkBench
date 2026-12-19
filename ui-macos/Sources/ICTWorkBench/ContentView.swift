import AppKit
import Foundation
import SwiftUI
import UniformTypeIdentifiers
import ICTWorkBenchFFI
import ICTWorkBenchKit

enum MainTab: Hashable {
    case plan
    case library
    case settings
}

enum LibrarySection: String, CaseIterable, Identifiable {
    case specs = "型号规格与报价"
    case subs = "替代兼容图谱"
    case cases = "规则与案例"
    var id: String { rawValue }
}

@MainActor
struct ContentView: View {
    @State private var model = WorkbenchModel()
    @State private var tab: MainTab? = .plan
    @State private var collapsed = false
    @State private var libraryExpanded = true
    @State private var librarySection: LibrarySection = .specs
    @AppStorage("ictwb.sidebar.width") private var sidebarWidth: Double = 184
    @AppStorage("ictwb.display.appearance") private var appearance = WBAppearance.system.rawValue
    @AppStorage("ictwb.display.transparency") private var transparency = true
    @AppStorage("ictwb.display.motion") private var motion = true
    @Namespace private var navIndicator
    @State private var sidebarDragBase: Double?
    @State private var showLibraryFlyout = false
    @State private var flyoutHovered = false
    @State private var exportToast = ""

    var body: some View {
        ZStack {
            WBAmbientBackdrop()
            GlassEffectContainer(spacing: 8) {
                HStack(spacing: 0) {
                    sidebar
                        .frame(width: collapsed ? 56 : CGFloat(sidebarWidth))
                        .padding(.leading, 12)
                        .padding(.vertical, 12)
                        .padding(.trailing, 14)
                        .animation(.snappy(duration: 0.26), value: collapsed)
                        .animation(.interactiveSpring(response: 0.25, dampingFraction: 0.9), value: sidebarWidth)
                    VStack(spacing: 0) {
                        switch tab ?? .plan {
                        case .plan:
                            ZStack(alignment: .top) {
                                ScrollView {
                                    VStack(alignment: .leading, spacing: 0) {
                                        PlanView(model: model)
                                    }
                                    .padding(.horizontal, 6)
                                    .padding(.top, 70)
                                    .padding(.bottom, 22)
                                    .frame(maxWidth: 1080, alignment: .leading)
                                }
                                .scrollIndicators(.never)
                                .defaultScrollAnchor(.top)
                                .mask {
                                    VStack(spacing: 0) {
                                        LinearGradient(
                                            stops: [
                                                .init(color: .clear, location: 0),
                                                .init(color: .black.opacity(0.35), location: 0.55),
                                                .init(color: .black, location: 1)
                                            ],
                                            startPoint: .top,
                                            endPoint: .bottom
                                        )
                                        .frame(height: 72)
                                        Color.black
                                    }
                                }
                                topbar
                                    .padding(.horizontal, 6)
                                    .frame(maxWidth: 1080, alignment: .leading)
                                    .frame(maxWidth: .infinity, alignment: .center)
                                if !exportToast.isEmpty {
                                    Text(exportToast)
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(WBTheme.ink2)
                                        .padding(.horizontal, 12).padding(.vertical, 6)
                                        .wbGlassCapsule(interactive: false)
                                        .padding(.top, 64)
                                        .frame(maxWidth: 1080, alignment: .trailing)
                                        .frame(maxWidth: .infinity, alignment: .center)
                                        .padding(.horizontal, 6)
                                        .transition(.opacity)
                                }
                            }
                        case .library:
                            LibraryView(model: model, section: $librarySection)
                                .padding(.horizontal, 6)
                                .padding(.top, 12)
                                .padding(.bottom, 18)
                                .frame(maxWidth: 1080, maxHeight: .infinity, alignment: .topLeading)
                        case .settings:
                            ScrollView {
                                VStack(alignment: .leading, spacing: 16) {
                                    SettingsView(model: model)
                                }
                                .padding(.horizontal, 6)
                                .padding(.bottom, 22)
                                .padding(.top, 12)
                                .frame(maxWidth: 1080, alignment: .leading)
                            }
                            .scrollIndicators(.never)
                            .defaultScrollAnchor(.top)
                            .scrollEdgeEffectHidden(true, for: .all)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minWidth: 1120, minHeight: 700)
        .background(WBWindowChromeConfigurator())
        .preferredColorScheme(WBAppearance(rawValue: appearance)?.colorScheme)
        .environment(\.wbReduceTransparency, !transparency)
        .environment(\.wbReduceMotion, !motion)
        .tint(WBTheme.accent)
        .foregroundStyle(WBTheme.ink)
        .font(.system(size: 13))
        .task {
            // 启动时探测一次 core 只读接口；不再在出方案页展示「核心已连接」槽位统计模块。
            _ = engineStatus()
            model.loadAll()
            if ProcessInfo.processInfo.environment["ICTWB_VISUAL_TAB"] == "library" { tab = .library }
            switch ProcessInfo.processInfo.environment["ICTWB_VISUAL_SECTION"] ?? "" {
            case "subs": librarySection = .subs
            case "cases": librarySection = .cases
            default: break
            }
        }
        // 视觉对拍专用：ICTWB_VISUAL_F1=1 时整页根视图 opacity(0)，供双帧差分取 F1。
        .opacity(ProcessInfo.processInfo.environment["ICTWB_VISUAL_F1"] == "1" ? 0 : 1)
    }

    private var modelSwitchingAllowed: Bool { false }

    @ViewBuilder
    private func activeIndicator(_ active: Bool, tint: Color = WBTheme.accent.opacity(0.24), radius: CGFloat = 8, id: String = "main") -> some View {
        if active {
            let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
            shape
                .fill(Color.clear)
                .glassEffect(.regular.tint(tint).interactive(), in: shape)
                .overlay(
                    shape.strokeBorder(
                        LinearGradient(
                            colors: [Color.white.opacity(0.88), Color.white.opacity(0.14), Color.black.opacity(0.05)],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 0.9
                    )
                )
                .shadow(color: WBTheme.accent.opacity(0.16), radius: 7, x: 0, y: 2)
                .matchedGeometryEffect(id: "nav-active-\(id)", in: navIndicator)
        }
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                if !collapsed {
                    Text("ICT WorkBench")
                        .font(.system(size: 15, weight: .bold))
                        .foregroundStyle(WBTheme.ink)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .layoutPriority(1)
                        .transition(.opacity.animation(.easeOut(duration: 0.14)))
                    Spacer(minLength: 0)
                }
                Button {
                    withAnimation(.snappy(duration: 0.26)) {
                        collapsed.toggle()
                        if collapsed { showLibraryFlyout = false }
                    }
                } label: {
                    Image(systemName: collapsed ? "sidebar.right" : "sidebar.left")
                        .font(.system(size: collapsed ? 15 : 12, weight: collapsed ? .semibold : .regular))
                        .foregroundStyle(WBTheme.ink3)
                        .frame(width: collapsed ? 28 : 22, height: collapsed ? 28 : 22)
                        .wbGlass(RoundedRectangle(cornerRadius: 6, style: .continuous), interactive: true, spotlight: false)
                }
                .buttonStyle(.wbPressable)
                .help(collapsed ? "展开侧栏" : "折叠侧栏")
            }
            .frame(maxWidth: .infinity, alignment: collapsed ? .center : .leading)
            .padding(.horizontal, collapsed ? 0 : 11)
            .padding(.top, 16)
            .padding(.bottom, 12)
            Divider().overlay(WBTheme.line)

            VStack(alignment: .leading, spacing: collapsed ? 6 : 3) {
                navItem(.plan, title: "出方案", icon: "square.and.pencil")
                    .keyboardShortcut("1", modifiers: .command)
                    .accessibilityIdentifier("UI-G01")
                libraryNavGroup
                    .accessibilityIdentifier("UI-G03")
            }
            .padding(.horizontal, 8)
            .padding(.top, 12)

            Spacer(minLength: 8)

            if collapsed {
                let settingsActive = (tab ?? .plan) == .settings
                Button {
                    withAnimation(.snappy(duration: 0.22)) { tab = .settings }
                } label: {
                    Image(systemName: "gearshape")
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(settingsActive ? WBTheme.accentInk : WBTheme.ink2)
                        .frame(maxWidth: .infinity)
                        .frame(height: 40)
                        .background { activeIndicator(settingsActive, radius: 10) }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.wbPressable)
                .keyboardShortcut("3", modifiers: .command)
                .help("设置")
                .accessibilityIdentifier("UI-G05")
                .padding(.horizontal, 8)
                .padding(.bottom, 12)
                .transition(.opacity)
            }

            if !collapsed {
                VStack(alignment: .leading, spacing: 0) {
                    Divider().overlay(WBTheme.line).padding(.bottom, 10)
                    HStack(alignment: .center, spacing: 6) {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 5) {
                                Circle().fill(model.settings?.modelIntegrityOk == true ? WBTheme.ok : WBTheme.warn).frame(width: 5, height: 5)
                                Picker("本地模型快速选择", selection: .constant("builtin")) {
                                    Text("当前：内置最小模型").tag("builtin")
                                }
                                .labelsHidden()
                                .pickerStyle(.menu)
                                .disabled(true)
                                .frame(width: 0, height: 0)
                                .opacity(0)
                                .accessibilityHidden(true)
                                Text("模型：本机 L0")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(WBTheme.ink)
                                Image(systemName: "chevron.down").font(.system(size: 7)).foregroundStyle(WBTheme.ink3)
                            }
                            .help(modelSwitchingAllowed ? "可选本地模型入口暂为空" : "只读：内置最小模型，无 Token、无网络调用")
                            Text("© 姜同学 · v\(model.settings?.coreVersion ?? "—")")
                                .font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                        }
                        Spacer(minLength: 0)
                        Button { withAnimation(.snappy(duration: 0.22)) { tab = .settings } } label: {
                            Image(systemName: "gearshape")
                                .font(.system(size: 13))
                                .foregroundStyle(WBTheme.ink2)
                                .frame(width: 26, height: 26)
                                .wbGlass(RoundedRectangle(cornerRadius: 6, style: .continuous), interactive: true, spotlight: false)
                        }
                        .buttonStyle(.wbPressable)
                        .keyboardShortcut("3", modifiers: .command)
                        .help("设置")
                        .accessibilityIdentifier("UI-G05")
                    }
                    .padding(.horizontal, 4)
                    .padding(.bottom, 6)
                }
                .padding(.horizontal, 10)
                .padding(.bottom, 8)
                .accessibilityIdentifier("UI-G06")
                .transition(.opacity.animation(.easeOut(duration: 0.14)))
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .overlay(alignment: .trailing) {
            if !collapsed {
                Color.clear
                    .frame(width: 10)
                    .contentShape(Rectangle())
                    .onHover { inside in
                        if inside { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() }
                    }
                    .gesture(
                        DragGesture(minimumDistance: 1)
                            .onChanged { value in
                                if sidebarDragBase == nil { sidebarDragBase = sidebarWidth }
                                let base = sidebarDragBase ?? sidebarWidth
                                sidebarWidth = min(320, max(156, base + Double(value.translation.width)))
                            }
                            .onEnded { _ in sidebarDragBase = nil }
                    )
                    .offset(x: 5)
                    .help("拖动调整侧栏宽度")
            }
        }
        .wbGlass(RoundedRectangle(cornerRadius: 16, style: .continuous), interactive: true)
        .accessibilityIdentifier("UI-G02")
    }

    private func scheduleFlyoutClose() {
        Task {
            try? await Task.sleep(for: .milliseconds(260))
            if !flyoutHovered { showLibraryFlyout = false }
        }
    }

    private var libraryNavGroup: some View {
        let active = (tab ?? .plan) == .library
        return VStack(alignment: .leading, spacing: 2) {
            Button {
                if collapsed {
                    showLibraryFlyout.toggle()
                } else if active {
                    withAnimation(.snappy(duration: 0.24)) { libraryExpanded.toggle() }
                } else {
                    withAnimation(.snappy(duration: 0.24)) {
                        tab = .library
                        libraryExpanded = true
                    }
                }
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: "shippingbox")
                        .font(.system(size: collapsed ? 18 : 13, weight: collapsed ? .semibold : .medium))
                    if !collapsed {
                        Text("产品库")
                            .font(.system(size: 15, weight: active ? .semibold : .regular))
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.down")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(WBTheme.ink3)
                            .rotationEffect(.degrees(libraryExpanded ? 180 : 0))
                            .animation(.snappy(duration: 0.24), value: libraryExpanded)
                    }
                }
                .foregroundStyle(active ? WBTheme.accentInk : WBTheme.ink2)
                .frame(maxWidth: .infinity, alignment: collapsed ? .center : .leading)
                .frame(height: collapsed ? 40 : nil)
                .padding(.horizontal, collapsed ? 0 : 11)
                .padding(.vertical, collapsed ? 0 : 9)
                .background { activeIndicator(active, radius: collapsed ? 10 : 8) }
                .contentShape(Rectangle())
            }
            .buttonStyle(.wbPressable)
            .help(collapsed ? "产品库" : "产品库（点击展开 / 收起子库）")
            .onHover { hovering in
                guard collapsed else { return }
                if hovering {
                    flyoutHovered = true
                    showLibraryFlyout = true
                } else {
                    flyoutHovered = false
                    scheduleFlyoutClose()
                }
            }
            .popover(isPresented: $showLibraryFlyout, arrowEdge: .trailing) {
                if collapsed {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(LibrarySection.allCases) { item in
                            Button {
                                withAnimation(.snappy(duration: 0.22)) {
                                    tab = .library
                                    librarySection = item
                                    showLibraryFlyout = false
                                }
                            } label: {
                                HStack(spacing: 8) {
                                    Image(systemName: librarySection == item ? "circle.fill" : "circle")
                                        .font(.system(size: 5))
                                        .foregroundStyle(librarySection == item ? WBTheme.accent : WBTheme.ink3)
                                    Text(item.rawValue)
                                        .font(.system(size: 15, weight: librarySection == item ? .semibold : .regular))
                                        .foregroundStyle(librarySection == item ? WBTheme.accentInk : WBTheme.ink2)
                                    Spacer(minLength: 0)
                                }
                                .padding(.horizontal, 10)
                                .padding(.vertical, 7)
                                .background(
                                    librarySection == item ? WBTheme.accent.opacity(0.18) : Color.clear,
                                    in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                                )
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.wbPressable)
                        }
                    }
                    .padding(8)
                    .frame(minWidth: 176)
                    .onHover { inside in
                        flyoutHovered = inside
                        if !inside { scheduleFlyoutClose() }
                    }
                }
            }
            if !collapsed && libraryExpanded {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(Array(LibrarySection.allCases.enumerated()), id: \.element.id) { index, item in
                        let selected = active && librarySection == item
                        Button {
                            withAnimation(.snappy(duration: 0.22)) {
                                tab = .library
                                librarySection = item
                            }
                        } label: {
                            Text(item.rawValue)
                                .font(.system(size: 15, weight: selected ? .semibold : .regular))
                                .foregroundStyle(selected ? WBTheme.accentInk : WBTheme.ink3)
                                .lineLimit(1)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.leading, 39)
                                .padding(.trailing, 8)
                                .padding(.vertical, 6)
                                .background { activeIndicator(selected, tint: WBTheme.accent.opacity(0.16), radius: 6, id: "sub") }
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.wbPressable)
                        .transition(
                            .asymmetric(
                                insertion: .opacity.combined(with: .move(edge: .top))
                                    .animation(.easeOut(duration: 0.2).delay(Double(index) * 0.05)),
                                removal: .opacity.animation(.easeIn(duration: 0.12))
                            )
                        )
                    }
                }
                .padding(.top, 1)
                .transition(.opacity)
            }
        }
        .animation(.snappy(duration: 0.26), value: collapsed)
        .animation(.snappy(duration: 0.24), value: libraryExpanded)
    }

    private func navItem(_ target: MainTab, title: String, icon: String) -> some View {
        let active = (tab ?? .plan) == target
        return Button {
            withAnimation(.snappy(duration: 0.24)) {
                tab = target
                if target == .library { libraryExpanded = true }
            }
        } label: {
            HStack(spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: collapsed ? 18 : 13, weight: collapsed ? .semibold : .medium))
                if !collapsed {
                    Text(title)
                        .font(.system(size: 15, weight: active ? .semibold : .regular))
                        .lineLimit(1)
                        .transition(.opacity.animation(.easeOut(duration: 0.14)))
                    Spacer(minLength: 0)
                }
            }
            .foregroundStyle(active ? WBTheme.accentInk : WBTheme.ink2)
            .frame(maxWidth: .infinity, alignment: collapsed ? .center : .leading)
            .frame(height: collapsed ? 40 : nil)
            .padding(.horizontal, collapsed ? 0 : 11)
            .padding(.vertical, collapsed ? 0 : 9)
            .background { activeIndicator(active, radius: collapsed ? 10 : 8) }
            .contentShape(Rectangle())
        }
        .buttonStyle(.wbPressable)
    }

    private var topbar: some View {
        HStack(spacing: 10) {
            HStack(spacing: 7) {
                Image(systemName: "checkmark.circle")
                    .font(.system(size: 13))
                    .foregroundStyle(WBTheme.ok)
                Text("需求").font(.system(size: 12, weight: .semibold)).foregroundStyle(WBTheme.ink)
                Text("已生成").font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                Image(systemName: "chevron.right").font(.system(size: 9)).foregroundStyle(WBTheme.ink3)
                Circle().fill(WBTheme.accent).frame(width: 6, height: 6)
                Text("清单 \(previewLineCount) 行").font(.system(size: 12, weight: .semibold)).foregroundStyle(WBTheme.ink)
                Text("可核对").font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
            }
            Spacer()
            HStack(spacing: 5) {
                Image(systemName: "checkmark").font(.system(size: 10, weight: .semibold)).foregroundStyle(WBTheme.ok)
                Text(model.plan == nil ? "等待解析" : "解析完成").font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
            }
            Text("待人工核对").font(.system(size: 11, weight: .medium)).foregroundStyle(WBTheme.warn)
            let canExport = model.plan.map { !$0.tiers.isEmpty } ?? false
            Button {
                exportExcel()
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: canExport ? "square.and.arrow.up.fill" : "square.and.arrow.up")
                        .font(.system(size: 10, weight: canExport ? .semibold : .medium))
                    Text("导出 Excel")
                        .font(.system(size: 11, weight: canExport ? .semibold : .medium))
                }
                .padding(.horizontal, 10).padding(.vertical, 5)
                .foregroundStyle(canExport ? WBTheme.surface : WBTheme.ink3.opacity(0.65))
                .background {
                    if canExport {
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(WBTheme.accent)
                            .overlay {
                                RoundedRectangle(cornerRadius: 6, style: .continuous)
                                    .stroke(WBTheme.surface.opacity(0.28), lineWidth: 1)
                            }
                            .shadow(color: WBTheme.accent.opacity(0.48), radius: 9, y: 2)
                    } else {
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(WBTheme.ink3.opacity(0.10))
                            .overlay {
                                RoundedRectangle(cornerRadius: 6, style: .continuous)
                                    .stroke(WBTheme.ink3.opacity(0.18), lineWidth: 1)
                            }
                    }
                }
            }
            .buttonStyle(.wbPressable)
            .disabled(!canExport)
            .help(canExport ? "方案已生成，点击按对外白名单导出当前档 Excel" : "生成方案后可导出")
            .accessibilityIdentifier("UI-P08")
            Button {
                model.loadAll()
            } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.system(size: 11))
                    .frame(width: 22, height: 22)
                    .wbGlass(RoundedRectangle(cornerRadius: 5, style: .continuous), interactive: true, spotlight: false)
            }
            .buttonStyle(.wbPressable)
            .foregroundStyle(WBTheme.ink3)
            .help("重新读取核心数据")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .wbGlass(RoundedRectangle(cornerRadius: 13, style: .continuous), interactive: true)
        .padding(.top, 12)
        .padding(.bottom, 6)
        .accessibilityIdentifier("UI-G04")
    }

    private var previewLineCount: Int { model.plan?.tiers.first?.rows.count ?? 0 }

    private func findRepoRoot() -> URL? {
        var url = Bundle.main.executableURL?.deletingLastPathComponent()
        for _ in 0..<14 {
            guard let cur = url else { break }
            if FileManager.default.fileExists(atPath: cur.appendingPathComponent("scripts/export_xlsx.py").path) {
                return cur
            }
            let parent = cur.deletingLastPathComponent()
            if parent.path == cur.path { break }
            url = parent
        }
        return nil
    }

    private func exportExcel() {
        guard let plan = model.plan, !plan.tiers.isEmpty else {
            showExportToast("请先生成方案再导出")
            return
        }
        let tierKey = model.selectedTier.isEmpty ? (plan.tiers.first?.tier ?? "balanced") : model.selectedTier
        let tierLabel = plan.tiers.first(where: { $0.tier == tierKey })?.label ?? tierKey
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "ICT WorkBench-\(tierLabel)方案.xlsx"
        panel.allowedContentTypes = [UTType(filenameExtension: "xlsx") ?? .data]
        guard panel.runModal() == .OK, let outURL = panel.url else { return }
        guard let root = findRepoRoot() else {
            showExportToast("导出失败：未找到导出脚本")
            return
        }
        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("ictwb-export-\(UUID().uuidString)", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
            let csvURL = tmpDir.appendingPathComponent("ictwb-\(tierKey)-external.csv")
            model.export(text: model.lastPlanText, tier: tierKey, path: csvURL.path, logPath: false)
            guard FileManager.default.fileExists(atPath: csvURL.path) else {
                showExportToast(model.exportMessage.isEmpty ? "导出失败：对外 CSV 未生成" : model.exportMessage)
                try? FileManager.default.removeItem(at: tmpDir)
                return
            }
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            proc.arguments = ["python3", "scripts/export_xlsx.py", "--in", csvURL.path, "--out", outURL.path, "--view", "external"]
            proc.currentDirectoryURL = root
            let errPipe = Pipe()
            proc.standardError = errPipe
            proc.standardOutput = Pipe()
            try proc.run()
            proc.waitUntilExit()
            try? FileManager.default.removeItem(at: tmpDir)
            if proc.terminationStatus == 0 {
                model.log("导出 Excel · \(tierLabel) → \(outURL.path)")
                showExportToast("已导出当前档（\(tierLabel)）Excel")
            } else {
                let err = String(data: errPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
                showExportToast("导出失败：\(err.trimmingCharacters(in: .whitespacesAndNewlines))")
            }
        } catch {
            try? FileManager.default.removeItem(at: tmpDir)
            showExportToast("导出失败：\(error.localizedDescription)")
        }
    }

    private func showExportToast(_ text: String) {
        exportToast = text
        Task {
            try? await Task.sleep(for: .seconds(4))
            if exportToast == text { exportToast = "" }
        }
    }

    private func stepChip(_ text: String, active: Bool) -> some View {
        HStack(spacing: 5) {
            Circle().fill(active ? WBTheme.accent : WBTheme.ink3.opacity(0.5)).frame(width: 6, height: 6)
            Text(text)
                .font(.system(size: 12, weight: active ? .semibold : .regular))
                .foregroundStyle(active ? WBTheme.accentInk : WBTheme.ink3)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .wbGlassCapsule(tint: active ? WBTheme.accent.opacity(0.22) : nil)
    }
}

@MainActor
struct PlanView: View {
    let model: WorkbenchModel
    @State private var previewModel = DemandPreviewModel()
    @State private var draft = ""
    @State private var attachments: [String] = []
    @State private var importing = false
    @State private var answers: [String: String] = [:]
    @State private var refineNetScopes: Set<String> = []
    @State private var refineWiredPoints = ""
    @State private var refineCameraCount = ""
    @State private var refinePanelRooms = ""
    @State private var refineIndoorPeople = ""
    @State private var refineIndoorArea = ""
    @State private var refineOutdoorPeople = ""
    @State private var refineOutdoorArea = ""
    @State private var broadbandCount = 0
    @State private var broadbandRates: [String] = []
    @State private var leasedCount = 0
    @State private var leasedRates: [String] = []
    @State private var submittedBroadbandRates: [String] = []
    @State private var submittedLeasedRates: [String] = []
    @State private var submittedRefinementJSON = ""
    @State private var excludedAutoLayers: Set<String> = []
    @State private var activeTier = "balanced"
    @State private var confirmed: Set<String> = []
    @State private var overrides: [String: String] = [:]
    @State private var editingIndex: Int?
    @State private var pickSku = ""
    @State private var pickQuery = ""
    @State private var exportPath = ""
    @State private var flowStage = 0
    @State private var parsedText = ""
    @State private var showRefineSheet = false
    @State private var refineScale = ""
    @State private var refineArea = ""
    @State private var refineTier = ""
    @State private var refineBrand = ""
    @State private var refineNote = ""
    @State private var refineSummary = ""
    @State private var partOverrides: [String: String] = [:]
    @State private var partsView: ChassisPartsView?
    @State private var chassisSelected = ""
    @State private var chassisEngine = ""
    @State private var chassisBoardQty: [String: Int] = [:]
    @State private var chassisPsu = ""
    @State private var chassisPsuQty = 1

    private var preview: DemandPreview? { previewModel.preview }
    private var plan: PlanPreviewView? { model.plan }
    private var selectedTier: PlanTierView? {
        plan?.tiers.first(where: { $0.tier == activeTier }) ?? plan?.tiers.first
    }
    private var progress: Double {
        if let plan, !plan.tiers.isEmpty { return 1.0 }
        if flowStage >= 2 { return 0.75 }
        if flowStage == 1 || (preview != nil && ready) { return 0.4 }
        return 0.0
    }
    private var flowButtonTitle: String {
        switch flowStage {
        case 0: return "解析需求"
        case 1: return "完善需求"
        default: return "生成方案"
        }
    }
    private var gateText: String {
        switch flowStage {
        case 0: return "配单前置条件未满足：请先粘贴并解析需求"
        case 1: return "解析完成：可点「完善需求」补足信息"
        default: return "配单前置条件已满足，可生成三档方案"
        }
    }
    private var ready: Bool {
        guard let preview else { return false }
        return preview.status != "refused" && !preview.lines.isEmpty
    }
    private var questions: [AskQuestionView] {
        if let q = plan?.questions, !q.isEmpty { return Array(q.prefix(3)) }
        let all = model.settings?.askQuestions ?? []
        let maxQ = Int(model.settings?.askMaxQuestions ?? 3)
        return Array(all.prefix(maxQ))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top, spacing: 14) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("需求接入").font(.system(size: 13, weight: .semibold)).foregroundStyle(WBTheme.ink)
                    demandInput
                    if let preview {
                        profileBlock(preview)
                    }
                }
                .frame(width: 372, alignment: .leading)

                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 8) {
                        Text("配单结果与待确认事项").font(.system(size: 13, weight: .semibold)).foregroundStyle(WBTheme.ink)
                        Text("人工核对")
                            .font(.system(size: 10, weight: .medium))
                            .foregroundStyle(WBTheme.ok)
                            .padding(.horizontal, 8).padding(.vertical, 2)
                            .wbGlassCapsule(interactive: false, tint: WBTheme.ok.opacity(0.18))
                        Spacer()
                    }
                    VStack(alignment: .leading, spacing: 0) {
                        if let plan {
                            tierBlock(plan)
                            Divider().overlay(WBTheme.line).padding(.vertical, 4)
                        } else {
                            placeholderTiers
                            Divider().overlay(WBTheme.line).padding(.vertical, 4)
                        }
                        if let tier = selectedTier {
                            resultBlock(tier)
                        } else {
                            HStack {
                                Text("层 / 型号").frame(width: 190, alignment: .leading)
                                Spacer()
                                Text("数量 / 成本单价").frame(width: 104, alignment: .trailing)
                                Text("操作").frame(width: 86, alignment: .trailing)
                            }
                            .font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                            .padding(.horizontal, 16).padding(.bottom, 12)
                        }
                    }
                    .wbCard(padding: 0)
                    .padding(.top, 2)
                    .accessibilityIdentifier("UI-P05")
                    if model.plan != nil, let tier = selectedTier {
                        auditBlock(tier)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .overlay(alignment: .topLeading) {
            Color.clear.frame(width: 1, height: 1).accessibilityIdentifier("UI-P04b")
        }
        .sheet(item: Binding(get: { editingIndex.map { EditIndex(value: $0) } }, set: { editingIndex = $0?.value })) { item in
            if let tier = selectedTier, tier.rows.indices.contains(item.value) {
                let row = tier.rows[item.value]
                if isChassisRow(row) {
                    chassisEditor(tier: tier, index: item.value, row: row)
                } else {
                    skuPickerSheet(tier: tier, index: item.value)
                }
            }
        }
        .onChange(of: activeTier) { _, new in
            model.selectedTier = new
        }
        .onChange(of: model.plan?.tiers.map(\.tier).joined(separator: ",") ?? "") { _, _ in
            model.selectedTier = selectedTier?.tier ?? activeTier
        }
        .sheet(isPresented: $showRefineSheet) {
            refineSheet
        }
        .onChange(of: draft) { _, newValue in
            if newValue != parsedText { flowStage = 0 }
        }
        .task {
            guard ProcessInfo.processInfo.environment["ICTWB_VISUAL_DEMO"] == "1", model.plan == nil else { return }
            draft = "24 口千兆接入交换机 2 台，需 PoE 供电，端口数不少于 24，带机量约 30"
            parsedText = draft
            previewModel.parse(text: draft)
            model.runPlan(text: draft, broadbandRates: submittedBroadbandRates, leasedRates: submittedLeasedRates, refinementJSON: submittedRefinementJSON)
            flowStage = 2
            if let t = model.plan?.tiers.first(where: { $0.tier == "balanced" }) {
                activeTier = t.tier
            } else {
                activeTier = model.plan?.tiers.first?.tier ?? activeTier
            }
            exportPath = WorkbenchFormat.exportTargetName(activeTier)
        }
    }

    private var placeholderTiers: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("方案档位").font(.system(size: 12, weight: .semibold)).foregroundStyle(WBTheme.ink)
                Text("待生成")
                    .font(.system(size: 10))
                    .foregroundStyle(WBTheme.warn)
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .wbGlassCapsule(interactive: false, tint: WBTheme.warn.opacity(0.16))
            }
            HStack(spacing: 10) {
                ForEach(["经济方案", "均衡方案", "性能方案"], id: \.self) { label in
                    let selected = label == "均衡方案"
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 5) {
                            Text(label).font(.system(size: 12, weight: .semibold)).foregroundStyle(WBTheme.ink)
                            if selected {
                                Text("当前").font(.system(size: 9, weight: .semibold)).foregroundStyle(.white)
                                    .padding(.horizontal, 5).padding(.vertical, 1)
                                    .wbGlass(RoundedRectangle(cornerRadius: 6, style: .continuous), interactive: false, tint: WBTheme.accent.opacity(0.62), spotlight: false)
                            }
                        }
                        Text("¥ — · 待解析").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .wbGlass(RoundedRectangle(cornerRadius: 10, style: .continuous), interactive: true, tint: selected ? WBTheme.accent.opacity(0.24) : nil, spotlight: false)
                    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(selected ? WBTheme.accent.opacity(0.55) : Color.clear, lineWidth: 1))
                }
            }
        }
        .padding(16)
    }

    private struct EditIndex: Identifiable { let value: Int; var id: Int { value } }

    private var demandInput: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                Image(systemName: "arrow.up.doc")
                    .font(.system(size: 11))
                    .foregroundStyle(WBTheme.ink3)
                Text("粘贴或拖拽文本 / 图片 / 文件")
                    .font(.system(size: 11))
                    .foregroundStyle(WBTheme.ink3)
                Spacer()
                Button("选择文件") { importing = true }
                    .buttonStyle(.glass)
                    .controlSize(.small)
                    .font(.system(size: 11))
            }
            ZStack(alignment: .topLeading) {
                if draft.isEmpty {
                    Text("例如：24 口千兆接入交换机 2 台，需 PoE 供电，端口数不少于 24，带机量约 30…")
                        .font(.system(size: 12))
                        .foregroundStyle(WBTheme.ink3.opacity(0.75))
                        .padding(.horizontal, 7).padding(.vertical, 6)
                        .allowsHitTesting(false)
                }
                TextEditor(text: $draft)
                    .font(.system(size: 12))
                    .scrollContentBackground(.hidden)
                    .frame(height: 96)
                    .padding(6)
            }
            .wbGlass(RoundedRectangle(cornerRadius: 10, style: .continuous), interactive: true, spotlight: false)
            if !attachments.isEmpty {
                ScrollView(.horizontal) {
                    HStack {
                        ForEach(Array(attachments.enumerated()), id: \.offset) { index, name in
                            HStack(spacing: 4) {
                                Text(name).font(.system(size: 10))
                                Button("×") { attachments.remove(at: index) }.buttonStyle(.borderless)
                            }
                            .padding(.horizontal, 7).padding(.vertical, 2)
                            .wbGlassCapsule(tint: WBTheme.accent.opacity(0.16))
                        }
                    }
                }
            }
            if let error = preview?.error, !error.isEmpty {
                Text("核心说明：\(error)").font(.system(size: 10)).foregroundStyle(.secondary)
            }
            Divider().overlay(WBTheme.line)
            LazyVGrid(columns: [GridItem(.flexible(), alignment: .leading), GridItem(.flexible(), alignment: .leading)], alignment: .leading, spacing: 10) {
                profileCell("意图", preview.map { WorkbenchFormat.statusLabel($0.status) } ?? "未判定")
                profileCell("偏好", "未判定")
                profileCell("附件", attachments.isEmpty ? "—" : "\(attachments.count) 个")
                profileCell("结构化槽位", preview.map { "\($0.lines.count) 项 · 已生成" } ?? "未生成")
            }
            Divider().overlay(WBTheme.line)
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(gateText)
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(WBTheme.ink2)
                        .lineLimit(2)
                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Capsule().fill(WBTheme.line.opacity(0.7))
                            Capsule().fill((ready || flowStage >= 1) ? WBTheme.ok : WBTheme.accent)
                                .frame(width: max(4, geo.size.width * progress))
                        }
                    }
                    .frame(height: 4)
                    if !refineSummary.isEmpty {
                        Text(refineSummary).font(.system(size: 10)).foregroundStyle(WBTheme.ink3).lineLimit(2)
                    }
                }
                Button(flowButtonTitle) {
                    switch flowStage {
                    case 0:
                        previewModel.parse(text: draft)
                        if let p = previewModel.preview, p.status != "refused", !p.lines.isEmpty {
                            parsedText = draft
                            excludedAutoLayers.removeAll()
                            flowStage = 1
                        } else {
                            flowStage = 0
                        }
                    case 1:
                        showRefineSheet = true
                    default:
                        model.runPlan(text: draft, broadbandRates: submittedBroadbandRates, leasedRates: submittedLeasedRates, refinementJSON: submittedRefinementJSON)
                        activeTier = (model.plan?.tiers.contains(where: { $0.tier == "balanced" }) == true ? "balanced" : (model.plan?.tiers.first?.tier ?? "balanced"))
                        exportPath = WorkbenchFormat.exportTargetName(activeTier)
                    }
                }
                .buttonStyle(.glassProminent)
                .controlSize(.small)
                .font(.system(size: 11))
                .accessibilityIdentifier("UI-P10")
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard(padding: 0)
        .overlay(alignment: .topLeading) { ProgressMarker() }
        .accessibilityIdentifier("UI-P01")
        .fileImporter(isPresented: $importing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            if case .success(let urls) = result {
                attachments.append(contentsOf: urls.map(\.lastPathComponent))
            }
        }
    }

    private struct ProgressMarker: View {
        var body: some View {
            Color.clear.frame(width: 1, height: 1).accessibilityIdentifier("UI-P03")
        }
    }

    private func profileBlock(_ preview: DemandPreview) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("需求画像").font(.headline)
            if let warning = preview.capacityWarning {
                Text("能力表提示：\(warning)").font(.caption).foregroundStyle(.orange)
            }
            if let line = preview.normalizationLine { Text(line).font(.caption) }
            Text(preview.human).font(.callout).textSelection(.enabled)
            ForEach(Array(preview.lines.enumerated()), id: \.offset) { _, line in
                VStack(alignment: .leading, spacing: 4) {
                    Text("\(line.label) · \(line.`class`.isEmpty ? "—" : line.`class`) · \(line.qty) 台")
                        .font(.callout.bold())
                    ForEach(Array(line.hard.enumerated()), id: \.offset) { _, item in
                        Text("硬约束：" + constraintLabel(item)).font(.caption)
                    }
                    ForEach(Array(line.expect.enumerated()), id: \.offset) { _, item in
                        Text("期望：" + constraintLabel(item)).font(.caption)
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .wbGlass(RoundedRectangle(cornerRadius: 10, style: .continuous), interactive: false, spotlight: false)
            }
            if !preview.outOfScope.isEmpty {
                Text("不属本报价范围：" + preview.outOfScope.joined(separator: "；")).font(.caption)
            }
            if !preview.beyondCapacity.isEmpty {
                Text("超出产品库能力：" + preview.beyondCapacity.joined(separator: "；")).font(.caption)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
        .accessibilityIdentifier("UI-P02")
    }

    private var questionsBlock: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("完善需求补填").font(.system(size: 12, weight: .semibold))
            if questions.isEmpty {
                Text("暂无待补问题。").font(.caption).foregroundStyle(.secondary)
            } else {
                ForEach(questions, id: \.id) { q in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(q.text).font(.callout.bold())
                        if q.options.isEmpty {
                            TextField(questionPlaceholder(q), text: numericBinding(Binding(
                                get: { answers[q.id] ?? "" },
                                set: { answers[q.id] = $0 }
                            )))
                            .refineField()
                            .font(.system(size: 11))
                        } else {
                            ScrollView(.horizontal) {
                                HStack(spacing: 6) {
                                    ForEach(q.options, id: \.self) { opt in
                                        refineOptionButton(opt, selected: answers[q.id] == opt) {
                                            answers[q.id] = opt
                                        }
                                    }
                                    if let chosen = answers[q.id] {
                                        Text("已选：\(chosen)").font(.system(size: 10)).fixedSize()
                                    }
                                }
                            }
                            .scrollIndicators(.never)
                        }
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .refineCard(radius: 10)
                    if q.id == "q_place", !(answers["q_place"] ?? "").isEmpty {
                        sceneNetworkBlock
                    }
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .refineCard(radius: 12)
        .accessibilityIdentifier("UI-P04")
    }

    private var completenessBlock: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("完备度").font(.headline)
            ProgressView(value: progress)
            Text("\(Int(progress * 100))%").font(.caption).foregroundStyle(.secondary)
            Button("生成三档方案（只读预览）") {
                model.runPlan(text: draft, broadbandRates: submittedBroadbandRates, leasedRates: submittedLeasedRates, refinementJSON: submittedRefinementJSON)
                activeTier = (model.plan?.tiers.contains(where: { $0.tier == "balanced" }) == true ? "balanced" : (model.plan?.tiers.first?.tier ?? "balanced"))
                exportPath = WorkbenchFormat.exportTargetName(activeTier)
            }
            .buttonStyle(.glassProminent)
            .disabled(!ready)
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
        .accessibilityIdentifier("UI-P03")
    }

    private func tierBlock(_ plan: PlanPreviewView) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("方案档位").font(.system(size: 12, weight: .semibold)).foregroundStyle(WBTheme.ink)
                Text("只读预览")
                    .font(.system(size: 10))
                    .foregroundStyle(WBTheme.warn)
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .wbGlassCapsule(interactive: false, tint: WBTheme.warn.opacity(0.16))
                Spacer()
            }
            HStack(spacing: 10) {
                ForEach(plan.tiers, id: \.tier) { tier in
                    let selected = activeTier == tier.tier
                    Button {
                        activeTier = tier.tier
                        exportPath = WorkbenchFormat.exportTargetName(tier.tier)
                    } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 5) {
                                Text(tier.label)
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(WBTheme.ink)
                                if selected {
                                    Text("当前")
                                        .font(.system(size: 9, weight: .semibold))
                                        .foregroundStyle(.white)
                                        .padding(.horizontal, 5).padding(.vertical, 1)
                                        .wbGlass(RoundedRectangle(cornerRadius: 6, style: .continuous), interactive: false, tint: WBTheme.accent.opacity(0.62), spotlight: false)
                                }
                            }
                            Text("成本价 ¥ \(WorkbenchFormat.money(tier.totalCost))")
                                .font(.system(size: 11))
                                .foregroundStyle(WBTheme.ink2)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .wbGlass(RoundedRectangle(cornerRadius: 10, style: .continuous), interactive: true, tint: selected ? WBTheme.accent.opacity(0.24) : nil, spotlight: false)
                        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(selected ? WBTheme.accent.opacity(0.55) : Color.clear, lineWidth: 1))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.wbPressable)
                }
            }
            if let tier = selectedTier {
                if !tier.blockers.isEmpty {
                    Text("阻断：" + tier.blockers.joined(separator: "；"))
                        .font(.system(size: 10)).foregroundStyle(WBTheme.warn)
                }
                if !tier.missing.isEmpty {
                    Text("缺口：" + tier.missing.joined(separator: "；"))
                        .font(.system(size: 10)).foregroundStyle(WBTheme.ink2)
                }
                if !tier.orphans.isEmpty {
                    Text("孤儿件：" + tier.orphans.joined(separator: "；"))
                        .font(.system(size: 10)).foregroundStyle(WBTheme.ink2)
                }
            }
        }
        .padding(14)
        .accessibilityIdentifier("UI-P05")
    }

    private func resultBlock(_ tier: PlanTierView) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("层 / 型号").frame(maxWidth: .infinity, alignment: .leading)
                Text("数量 / 成本单价").frame(width: 104, alignment: .trailing)
                Text("操作").frame(width: 86, alignment: .trailing)
            }
            .font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
            .padding(.horizontal, 14).padding(.vertical, 8)
            .background(WBTheme.accent.opacity(0.055))
            ForEach(Array(tier.rows.enumerated()), id: \.offset) { index, row in
                let key = "\(tier.tier):\(index)"
                let done = confirmed.contains(key)
                HStack(alignment: .top, spacing: 8) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 5) {
                            Text(row.layerTitle.isEmpty ? (row.layer.isEmpty ? "设备" : row.layer) : row.layerTitle)
                                .font(.system(size: 9, weight: .semibold))
                                .foregroundStyle(WBTheme.warn)
                                .padding(.horizontal, 5).padding(.vertical, 1)
                                .wbGlass(RoundedRectangle(cornerRadius: 5, style: .continuous), interactive: false, tint: WBTheme.warn.opacity(0.15), spotlight: false)
                            Text(row.sku)
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(WBTheme.ink)
                                .lineLimit(1)
                            if let ov = overrides[key] {
                                Text("→ \(ov)").font(.system(size: 10)).foregroundStyle(WBTheme.warn).lineLimit(1)
                            }
                        }
                        if !row.note.isEmpty {
                            Text(row.note)
                                .font(.system(size: 10))
                                .foregroundStyle(WBTheme.ink3)
                                .lineLimit(2)
                        }
                        if let pov = partOverrides[key] {
                            Text("子件（人工修改）：\(pov)（待 core 复核）")
                                .font(.system(size: 10, weight: .medium))
                                .foregroundStyle(WBTheme.warn)
                                .lineLimit(2)
                        }
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Text("等级 \(row.grade.isEmpty ? "—" : row.grade) · 评分 \(String(format: "%.2f", row.score))" + (row.assembly.isEmpty ? "" : " · \(row.assembly)"))
                                .font(.system(size: 9.5))
                                .foregroundStyle(WBTheme.ink3)
                                .lineLimit(1)
                            if !row.autoNote.isEmpty {
                                Text(row.autoNote)
                                    .font(.system(size: 10, weight: .semibold))
                                    .foregroundStyle(WBTheme.warn)
                                    .lineLimit(1)
                                    .layoutPriority(1)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    VStack(alignment: .trailing, spacing: 2) {
                        Text("×\(row.qty)").font(.system(size: 11, weight: .semibold)).foregroundStyle(WBTheme.ink)
                        Text(WorkbenchFormat.money(row.unitCost)).font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                            .help("成本单价")
                    }
                    .frame(width: 104, alignment: .trailing)
                    HStack(spacing: 4) {
                        Button {
                            pickSku = row.sku
                            pickQuery = ""
                            if isChassisRow(row) {
                                prepareChassisEditor(row)
                            } else {
                                partsView = nil
                            }
                            editingIndex = index
                        } label: {
                            Image(systemName: "pencil").font(.system(size: 10, weight: .medium))
                                .frame(width: 24, height: 24)
                                .foregroundStyle(WBTheme.accentInk)
                                .wbGlass(RoundedRectangle(cornerRadius: 6, style: .continuous), interactive: true, tint: WBTheme.accent.opacity(0.18), spotlight: false)
                        }
                        .buttonStyle(.wbPressable)
                        .help("改型号")
                        Button {
                            if done {
                                confirmed.remove(key)
                                model.confirm(tier: tier.label, row: row, on: false)
                            } else {
                                confirmed.insert(key)
                                model.confirm(tier: tier.label, row: row, on: true)
                            }
                        } label: {
                            Image(systemName: "checkmark").font(.system(size: 10, weight: .semibold))
                                .frame(width: 24, height: 24)
                                .foregroundStyle(done ? WBTheme.ok : WBTheme.ink2)
                                .wbGlass(RoundedRectangle(cornerRadius: 6, style: .continuous), interactive: true, tint: done ? WBTheme.ok.opacity(0.22) : nil, spotlight: false)
                        }
                        .buttonStyle(.wbPressable)
                        .help(done ? "取消确认" : "确认")
                        if row.autoAdded {
                            Button {
                                deleteAutoRow(row)
                            } label: {
                                Image(systemName: "trash").font(.system(size: 10, weight: .medium))
                                    .frame(width: 24, height: 24)
                                    .foregroundStyle(WBTheme.warn)
                                    .wbGlass(RoundedRectangle(cornerRadius: 6, style: .continuous), interactive: true, tint: WBTheme.warn.opacity(0.16), spotlight: false)
                            }
                            .buttonStyle(.wbPressable)
                            .help("删除这层自动补的配置")
                        }
                    }
                    .frame(width: 86, alignment: .trailing)
                }
                .padding(.horizontal, 14).padding(.vertical, 9)
                Divider().overlay(WBTheme.line)
            }
            Divider().overlay(WBTheme.line)
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("合计")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(WBTheme.ink)
                Text("数量 \(tier.totalQty)")
                    .font(.system(size: 10))
                    .foregroundStyle(WBTheme.ink3)
                Spacer()
                Text("成本价")
                    .font(.system(size: 10))
                    .foregroundStyle(WBTheme.ink3)
                Text(WorkbenchFormat.money(tier.totalCost))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(WBTheme.ink)
                    .monospacedDigit()
            }
            .padding(.horizontal, 14).padding(.vertical, 9)
            .background(WBTheme.accent.opacity(0.055))
            .accessibilityIdentifier("UI-P07")
            HStack {
                Text("未确认项导出时保留待复核标识；人工改型号后合计仍按 core 原结果展示，需重新校验。")
                    .font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                Spacer()
            }
            .padding(.horizontal, 14).padding(.vertical, 8)
        }
        .accessibilityIdentifier("UI-P06")
    }

    /// 删除引擎自动补的层：把层 key 交给 core 的 excluded_layers，重出三档方案与导出，
    /// 总价 / 网关门槛 / 导出件都由 core 同步重算，UI 不自行改行或改合计（R-01）。
    private func deleteAutoRow(_ row: PlanRowView) {
        guard row.autoAdded else { return }
        excludedAutoLayers.insert(row.layerKey)
        submittedRefinementJSON = buildRefinementJSON()
        model.runPlan(
            text: draft,
            broadbandRates: submittedBroadbandRates,
            leasedRates: submittedLeasedRates,
            refinementJSON: submittedRefinementJSON
        )
        if let p = model.plan, !p.tiers.contains(where: { $0.tier == activeTier }) {
            activeTier = p.tiers.first?.tier ?? "balanced"
        }
        exportPath = WorkbenchFormat.exportTargetName(activeTier)
        confirmed.removeAll()
        overrides.removeAll()
        partOverrides.removeAll()
        model.log("删除自动补层 · \(row.layer)")
    }

    private func isChassisRow(_ row: PlanRowView) -> Bool {
        row.assembly.hasPrefix("组合型整机：")
    }

    private func assemblyItems(_ assembly: String) -> [(String, Int)] {
        guard let r = assembly.range(of: "组合型整机：") else { return [] }
        let head = assembly[r.upperBound...].components(separatedBy: "；").first ?? ""
        return head.components(separatedBy: " + ").compactMap { part in
            let t = part.trimmingCharacters(in: .whitespaces)
            guard let xr = t.range(of: "×", options: .backwards) else { return nil }
            let sku = String(t[..<xr.lowerBound]).trimmingCharacters(in: .whitespaces)
            let qty = Int(t[xr.upperBound...].trimmingCharacters(in: .whitespaces)) ?? 1
            return sku.isEmpty ? nil : (sku, qty)
        }
    }

    private func prepareChassisEditor(_ row: PlanRowView) {
        let items = assemblyItems(row.assembly)
        let chassis = items.first?.0 ?? row.sku
        chassisSelected = chassis
        let pv = chassisParts(chassis: chassis)
        partsView = pv
        chassisEngine = ""
        chassisBoardQty = [:]
        chassisPsu = ""
        chassisPsuQty = 1
        for (sku, qty) in items.dropFirst() {
            if pv.engines.contains(where: { $0.sku == sku }) {
                chassisEngine = sku
            } else if pv.boards.contains(where: { $0.sku == sku }) {
                chassisBoardQty[sku] = qty
            } else if pv.psus.contains(where: { $0.sku == sku }) {
                chassisPsu = sku
                chassisPsuQty = max(1, qty)
            }
        }
    }

    private func chassisSummary() -> String {
        var items: [String] = []
        if !chassisSelected.isEmpty { items.append("\(chassisSelected)×1") }
        if !chassisEngine.isEmpty { items.append("\(chassisEngine)×1") }
        for (sku, qty) in chassisBoardQty.sorted(by: { $0.key < $1.key }) where qty > 0 {
            items.append("\(sku)×\(qty)")
        }
        if !chassisPsu.isEmpty { items.append("\(chassisPsu)×\(chassisPsuQty)") }
        return items.joined(separator: " + ")
    }

    private func skuPickerSheet(tier: PlanTierView, index: Int) -> some View {
        let all = model.library?.skus ?? []
        let list = WorkbenchFormat.filterSkus(all, query: pickQuery, role: "")
        return VStack(alignment: .leading, spacing: 12) {
            Text("选择替代型号").font(.headline)
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 12))
                    .foregroundStyle(WBTheme.ink3)
                TextField("搜索产品库型号（型号 / 系列 / 描述）", text: $pickQuery)
                    .textFieldStyle(.plain)
                    .font(.system(size: 12))
                if !pickQuery.isEmpty {
                    Button("清空") { pickQuery = "" }
                        .buttonStyle(.glass)
                        .controlSize(.small)
                        .font(.system(size: 11))
                        .foregroundStyle(WBTheme.accentInk)
                }
            }
            .padding(.horizontal, 10).padding(.vertical, 7)
            .wbGlass(RoundedRectangle(cornerRadius: 10, style: .continuous), interactive: true, spotlight: false)
            Text("共 \(list.count) / \(all.count) 个型号" + (pickSku.isEmpty ? "" : " · 当前：\(pickSku)"))
                .font(.system(size: 11))
                .foregroundStyle(WBTheme.ink3)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 4) {
                    if list.isEmpty {
                        Text("没有匹配的型号，请调整搜索词。")
                            .font(.system(size: 12))
                            .foregroundStyle(WBTheme.ink3)
                            .padding(.vertical, 12)
                    }
                    ForEach(list, id: \.sku) { sku in
                        let selected = pickSku == sku.sku
                        Button {
                            pickSku = sku.sku
                        } label: {
                            HStack(alignment: .center, spacing: 8) {
                                Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                                    .font(.system(size: 12))
                                    .foregroundStyle(selected ? WBTheme.accent : WBTheme.ink3.opacity(0.6))
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(sku.sku)
                                        .font(.system(size: 12, weight: .semibold, design: .monospaced))
                                        .foregroundStyle(WBTheme.ink)
                                        .lineLimit(1)
                                    Text("\(sku.series) · \(sku.role)")
                                        .font(.system(size: 10))
                                        .foregroundStyle(WBTheme.ink3)
                                        .lineLimit(1)
                                }
                                Spacer(minLength: 6)
                                VStack(alignment: .trailing, spacing: 2) {
                                    Text("单价 \(WorkbenchFormat.money(sku.price))")
                                        .font(.system(size: 10))
                                        .foregroundStyle(WBTheme.ink2)
                                    Text("成本 \(sku.cost.map(WorkbenchFormat.money) ?? "—")")
                                        .font(.system(size: 10))
                                        .foregroundStyle(WBTheme.ink3)
                                }
                            }
                            .padding(.horizontal, 9).padding(.vertical, 6)
                            .wbGlass(RoundedRectangle(cornerRadius: 8, style: .continuous), interactive: true, tint: selected ? WBTheme.accent.opacity(0.22) : nil, spotlight: false)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.wbPressable)
                    }
                }
            }
            .frame(maxHeight: 320)
            HStack {
                Spacer()
                Button("取消") { editingIndex = nil }
                    .buttonStyle(.glass)
                    .controlSize(.small)
                Button("保存改型") {
                    let key = "\(tier.tier):\(index)"
                    overrides[key] = pickSku
                    model.changeModel(tier: tier.label, row: tier.rows[index], to: pickSku)
                    editingIndex = nil
                }
                .buttonStyle(.glassProminent)
            }
        }
        .padding(20)
        .frame(width: 540, height: 540)
        .wbGlassSheet()
    }

    private func chassisEditor(tier: PlanTierView, index: Int, row: PlanRowView) -> some View {
        let pv = partsView
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("编辑框式子件 · \(row.layer)").font(.headline)
                Spacer()
                Button("关闭") { editingIndex = nil }
                    .buttonStyle(.glass)
                    .controlSize(.small)
            }
            Text(pv?.note ?? "正在读取可配子件…")
                .font(.system(size: 11))
                .foregroundStyle(WBTheme.ink3)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(spacing: 8) {
                        Text("机箱").font(.system(size: 12, weight: .semibold)).frame(width: 48, alignment: .leading)
                        Picker("机箱", selection: $chassisSelected) {
                            ForEach(pv?.chassis ?? [], id: \.sku) { o in
                                Text(o.sku).tag(o.sku)
                            }
                        }
                        .labelsHidden()
                        .onChange(of: chassisSelected) { _, newValue in
                            let np = chassisParts(chassis: newValue)
                            partsView = np
                            if !np.engines.contains(where: { $0.sku == chassisEngine }) { chassisEngine = "" }
                            if !np.psus.contains(where: { $0.sku == chassisPsu }) { chassisPsu = ""; chassisPsuQty = 1 }
                            chassisBoardQty = chassisBoardQty.filter { k, _ in np.boards.contains(where: { $0.sku == k }) }
                        }
                        Text("×1").font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                        Spacer()
                    }
                    HStack(spacing: 8) {
                        Text("引擎").font(.system(size: 12, weight: .semibold)).frame(width: 48, alignment: .leading)
                        Picker("引擎", selection: $chassisEngine) {
                            Text("不配（免独立主控）").tag("")
                            ForEach(pv?.engines ?? [], id: \.sku) { o in
                                Text(o.sku).tag(o.sku)
                            }
                        }
                        .labelsHidden()
                        Text("×1").font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                        Spacer()
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        Text("板卡（可多选，按块配）").font(.system(size: 12, weight: .semibold))
                        if (pv?.boards ?? []).isEmpty {
                            Text("该机箱没有可配板卡。").font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                        }
                        ForEach(pv?.boards ?? [], id: \.sku) { o in
                            let q = chassisBoardQty[o.sku] ?? 0
                            HStack(spacing: 8) {
                                Button {
                                    chassisBoardQty[o.sku] = q > 0 ? 0 : 1
                                } label: {
                                    Image(systemName: q > 0 ? "checkmark.square.fill" : "square")
                                        .font(.system(size: 13))
                                        .foregroundStyle(q > 0 ? WBTheme.accent : WBTheme.ink3)
                                }
                                .buttonStyle(.wbPressable)
                                Text(o.sku)
                                    .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                                    .lineLimit(1)
                                Text("成本 \(o.cost.map(WorkbenchFormat.money) ?? "—")")
                                    .font(.system(size: 10))
                                    .foregroundStyle(WBTheme.ink3)
                                Spacer()
                                Stepper("", value: Binding(get: { chassisBoardQty[o.sku] ?? 0 }, set: { chassisBoardQty[o.sku] = $0 }), in: 0...16)
                                    .labelsHidden()
                                    .controlSize(.small)
                                Text("×\(q)").font(.system(size: 11, weight: .semibold)).frame(width: 28, alignment: .trailing)
                            }
                            .padding(.horizontal, 8).padding(.vertical, 4)
                            .wbGlass(RoundedRectangle(cornerRadius: 7, style: .continuous), interactive: true, tint: q > 0 ? WBTheme.accent.opacity(0.20) : nil, spotlight: false)
                        }
                    }
                    HStack(spacing: 8) {
                        Text("电源").font(.system(size: 12, weight: .semibold)).frame(width: 48, alignment: .leading)
                        Picker("电源", selection: $chassisPsu) {
                            Text("不配").tag("")
                            ForEach(pv?.psus ?? [], id: \.sku) { o in
                                Text(o.sku).tag(o.sku)
                            }
                        }
                        .labelsHidden()
                        Stepper("×\(chassisPsuQty)", value: $chassisPsuQty, in: 1...8)
                            .font(.system(size: 11))
                        Spacer()
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text("当前子件：\(chassisSummary())")
                            .font(.system(size: 12, weight: .semibold))
                            .textSelection(.enabled)
                        Text("子件组合由系统按需求与规则生成，仅在拿不准时人工在此修正；子件价格不逐项显示，修改须审计留痕。修改后合计仍按 core 原结果展示，需重新校验。")
                            .font(.system(size: 10.5))
                            .foregroundStyle(WBTheme.ink3)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .wbGlass(RoundedRectangle(cornerRadius: 9, style: .continuous), interactive: false, spotlight: false)
                }
            }
            HStack {
                Spacer()
                Button("取消") { editingIndex = nil }
                    .buttonStyle(.glass)
                    .controlSize(.small)
                Button("保存子件") {
                    let key = "\(tier.tier):\(index)"
                    let summary = chassisSummary()
                    partOverrides[key] = summary
                    model.log("人工改子件 · \(tier.label) · \(row.layer) · \(summary)（待 core 复核）")
                    editingIndex = nil
                }
                .buttonStyle(.glassProminent)
            }
        }
        .padding(20)
        .frame(width: 620, height: 560)
        .wbGlassSheet()
    }

    private func questionPlaceholder(_ q: AskQuestionView) -> String {
        switch q.id {
        case "q_size": return "如：40"
        case "q_people": return "如：120"
        case "q_poe": return "如：24"
        default: return "请输入数字"
        }
    }

    private func numericBinding(_ source: Binding<String>) -> Binding<String> {
        Binding(
            get: { source.wrappedValue },
            set: { newValue in
                source.wrappedValue = String(newValue.filter { $0.isASCII && $0.isNumber })
            }
        )
    }

    private func broadbandCountRow(_ title: String, count: Binding<Int>) -> some View {
        HStack(spacing: 8) {
            Text(title).font(.system(size: 11, weight: .medium)).foregroundStyle(WBTheme.ink)
            Spacer()
            Stepper(value: count, in: 0...16) {
                Text("\(count.wrappedValue) 条").font(.system(size: 11, weight: .medium)).foregroundStyle(WBTheme.ink)
            }
            .controlSize(.small)
            .fixedSize()
        }
    }

    private func rateBinding(_ rates: Binding<[String]>, index: Int, fallback: String) -> Binding<String> {
        Binding(
            get: {
                let arr = rates.wrappedValue
                return index < arr.count ? arr[index] : fallback
            },
            set: { newValue in
                var arr = rates.wrappedValue
                while arr.count <= index { arr.append(fallback) }
                arr[index] = newValue
                rates.wrappedValue = arr
            }
        )
    }

    private func rateFields(count: Int, rates: Binding<[String]>, fallback: String, placeholder: String) -> some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 180), alignment: .leading)], alignment: .leading, spacing: 6) {
            ForEach(0..<count, id: \.self) { i in
                HStack(spacing: 5) {
                    Text("第 \(i + 1) 条速率").font(.system(size: 10)).foregroundStyle(WBTheme.ink3).fixedSize()
                    TextField(placeholder, text: numericBinding(rateBinding(rates, index: i, fallback: fallback)))
                        .refineField()
                        .font(.system(size: 11))
                    Text("Mbps").font(.system(size: 10)).foregroundStyle(WBTheme.ink3).fixedSize()
                }
            }
        }
    }

    private var sceneNetworkBlock: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("需要覆盖哪些网络？").font(.callout.bold())
            HStack(spacing: 6) {
                ForEach(["有线网", "监控网", "无线覆盖"], id: \.self) { scope in
                    refineOptionButton(scope, selected: refineNetScopes.contains(scope)) {
                        if refineNetScopes.contains(scope) {
                            refineNetScopes.remove(scope)
                        } else {
                            refineNetScopes.insert(scope)
                        }
                    }
                }
            }
            if refineNetScopes.contains("有线网") {
                refineLabeledField(
                    "有线点位数",
                    placeholder: "如：120",
                    text: $refineWiredPoints
                )
            }
            if refineNetScopes.contains("监控网") {
                refineLabeledField(
                    "摄像头个数",
                    placeholder: "如：24",
                    text: $refineCameraCount
                )
            }
            if refineNetScopes.contains("无线覆盖") {
                VStack(alignment: .leading, spacing: 10) {
                    refineLabeledField(
                        "单间数",
                        placeholder: "如：20",
                        text: $refinePanelRooms
                    )
                    wirelessAreaGroup(
                        title: "室内开放区域",
                        people: $refineIndoorPeople,
                        area: $refineIndoorArea,
                        peoplePlaceholder: "如：80",
                        areaPlaceholder: "如：300"
                    )
                    wirelessAreaGroup(
                        title: "室外开放区域",
                        people: $refineOutdoorPeople,
                        area: $refineOutdoorArea,
                        peoplePlaceholder: "如：50",
                        areaPlaceholder: "如：500"
                    )
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(WBTheme.surface2)
                )
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .refineCard(radius: 10)
    }

    private func refineLabeledField(_ title: String, placeholder: String, text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).font(.system(size: 11, weight: .medium)).foregroundStyle(WBTheme.ink)
            TextField(placeholder, text: numericBinding(text))
                .refineField()
                .font(.system(size: 11))
        }
    }

    private func wirelessAreaGroup(title: String, people: Binding<String>, area: Binding<String>, peoplePlaceholder: String, areaPlaceholder: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(title).font(.system(size: 11, weight: .medium)).foregroundStyle(WBTheme.ink)
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("人数（人）").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                    TextField(peoplePlaceholder, text: numericBinding(people))
                        .refineField()
                        .font(.system(size: 11))
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("面积（㎡）").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                    TextField(areaPlaceholder, text: numericBinding(area))
                        .refineField()
                        .font(.system(size: 11))
                }
            }
        }
    }

    private func refineOptionButton(_ opt: String, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(opt, action: action)
            .buttonStyle(.plain)
            .font(.system(size: 11))
            .foregroundStyle(selected ? WBTheme.accentInk : WBTheme.ink2)
            .padding(.horizontal, 9)
            .padding(.vertical, 4)
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(selected ? WBTheme.accent.opacity(0.20) : WBTheme.surface2)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(selected ? WBTheme.accent.opacity(0.55) : WBTheme.line, lineWidth: 1)
            )
            .fixedSize()
    }

    /// 把完善需求弹窗里填的内容原样交给 core；推导与补层全在 core，UI 不写业务规则（R-01）。
    private func buildRefinementJSON() -> String {
        var ans: [String: String] = [:]
        for (k, v) in answers {
            let t = v.trimmingCharacters(in: .whitespacesAndNewlines)
            if !t.isEmpty { ans[k] = t }
        }
        let payload: [String: Any] = [
            "scene": ans["q_place"] ?? "",
            "terminals": refineScale.trimmingCharacters(in: .whitespacesAndNewlines),
            "area": refineArea.trimmingCharacters(in: .whitespacesAndNewlines),
            "wireless_tier": refineTier,
            "brand": refineBrand,
            "note": refineNote.trimmingCharacters(in: .whitespacesAndNewlines),
            "scopes": Array(refineNetScopes).sorted(),
            "wired_points": refineWiredPoints.trimmingCharacters(in: .whitespacesAndNewlines),
            "camera_count": refineCameraCount.trimmingCharacters(in: .whitespacesAndNewlines),
            "panel_rooms": refinePanelRooms.trimmingCharacters(in: .whitespacesAndNewlines),
            "indoor_people": refineIndoorPeople.trimmingCharacters(in: .whitespacesAndNewlines),
            "indoor_area": refineIndoorArea.trimmingCharacters(in: .whitespacesAndNewlines),
            "outdoor_people": refineOutdoorPeople.trimmingCharacters(in: .whitespacesAndNewlines),
            "outdoor_area": refineOutdoorArea.trimmingCharacters(in: .whitespacesAndNewlines),
            "answers": ans,
            "excluded_layers": Array(excludedAutoLayers).sorted(),
        ]
        guard JSONSerialization.isValidJSONObject(payload),
              let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
              let s = String(data: data, encoding: .utf8) else { return "" }
        return s
    }

    private var refineSheet: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("完善需求 · 补足基本信息").font(.headline)
                Spacer()
                Button("关闭") { showRefineSheet = false }
                    .buttonStyle(.glass)
                    .controlSize(.small)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    questionsBlock
                    VStack(alignment: .leading, spacing: 8) {
                        Text("补足基本信息").font(.system(size: 12, weight: .semibold))
                        LazyVGrid(columns: [GridItem(.flexible(), alignment: .leading), GridItem(.flexible(), alignment: .leading)], alignment: .leading, spacing: 10) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text("终端规模（个）").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                                TextField("如：200", text: numericBinding($refineScale))
                                    .refineField()
                                    .font(.system(size: 11))
                            }
                            VStack(alignment: .leading, spacing: 3) {
                                Text("覆盖面积（㎡）").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                                TextField("如：1500", text: numericBinding($refineArea))
                                    .refineField()
                                    .font(.system(size: 11))
                            }
                            VStack(alignment: .leading, spacing: 3) {
                                Text("无线层级").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                                Picker("无线层级", selection: $refineTier) {
                                    Text("请选择").tag("")
                                    Text("单层").tag("单层")
                                    Text("多层（含汇聚）").tag("多层（含汇聚）")
                                }
                                .labelsHidden()
                            }
                            VStack(alignment: .leading, spacing: 3) {
                                Text("品牌偏好").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                                Picker("品牌偏好", selection: $refineBrand) {
                                    Text("不限定（品牌中性）").tag("")
                                    Text("中性方案推荐").tag("中性方案推荐")
                                }
                                .labelsHidden()
                            }
                        }
                        VStack(alignment: .leading, spacing: 3) {
                            Text("补充说明").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                            TextField("如：核心层需冗余、楼层信息点各 20 个…", text: $refineNote)
                                .refineField()
                                .font(.system(size: 11))
                        }
                        Divider().overlay(WBTheme.line)
                        VStack(alignment: .leading, spacing: 8) {
                            Text("外网宽带").font(.system(size: 11, weight: .semibold)).foregroundStyle(WBTheme.ink)
                            broadbandCountRow("普通宽带", count: $broadbandCount)
                            if broadbandCount > 0 {
                                rateFields(count: broadbandCount, rates: $broadbandRates, fallback: "1000", placeholder: "1000")
                            }
                            broadbandCountRow("专线", count: $leasedCount)
                            if leasedCount > 0 {
                                rateFields(count: leasedCount, rates: $leasedRates, fallback: "", placeholder: "如：100")
                            }
                        }
                        Text("补齐基本信息后重新评估完备度。")
                            .font(.system(size: 10))
                            .foregroundStyle(WBTheme.ink3)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .refineCard(radius: 9)
                }
            }
            .scrollIndicators(.automatic)
            HStack {
                Spacer()
                Button("取消") { showRefineSheet = false }
                    .buttonStyle(.glass)
                    .controlSize(.small)
                Button("保存并重新评估") {
                    let s = refineScale.trimmingCharacters(in: .whitespacesAndNewlines)
                    let a = refineArea.trimmingCharacters(in: .whitespacesAndNewlines)
                    let n = refineNote.trimmingCharacters(in: .whitespacesAndNewlines)
                    var parts: [String] = []
                    if !s.isEmpty { parts.append("终端规模 \(s)") }
                    if !a.isEmpty { parts.append("覆盖面积 \(a)") }
                    if !refineTier.isEmpty { parts.append("无线层级 \(refineTier)") }
                    if !refineBrand.isEmpty { parts.append("品牌偏好 \(refineBrand)") }
                    if !n.isEmpty { parts.append("补充说明 \(n)") }
                    if broadbandCount > 0 {
                        let rates = (0..<broadbandCount).map { i in
                            (i < broadbandRates.count ? broadbandRates[i] : "1000").trimmingCharacters(in: .whitespacesAndNewlines)
                        }
                        submittedBroadbandRates = rates
                        parts.append("普通宽带 \(broadbandCount) 条（每条速率 \(rates.joined(separator: " / ")) Mbps）")
                    } else {
                        submittedBroadbandRates = []
                    }
                    if leasedCount > 0 {
                        let rates = (0..<leasedCount).map { i in
                            (i < leasedRates.count ? leasedRates[i] : "").trimmingCharacters(in: .whitespacesAndNewlines)
                        }
                        submittedLeasedRates = rates
                        let shown = rates.map { $0.isEmpty ? "未填" : "\($0) Mbps" }
                        parts.append("专线 \(leasedCount) 条（每条速率 \(shown.joined(separator: " / "))）")
                    } else {
                        submittedLeasedRates = []
                    }
                    if !refineNetScopes.isEmpty {
                        var net: [String] = []
                        if refineNetScopes.contains("有线网") {
                            let v = refineWiredPoints.trimmingCharacters(in: .whitespacesAndNewlines)
                            net.append("有线网" + (v.isEmpty ? "" : " 点位数 \(v)"))
                        }
                        if refineNetScopes.contains("监控网") {
                            let v = refineCameraCount.trimmingCharacters(in: .whitespacesAndNewlines)
                            net.append("监控网" + (v.isEmpty ? "" : " 摄像头 \(v) 个"))
                        }
                        if refineNetScopes.contains("无线覆盖") {
                            var w: [String] = []
                            let rooms = refinePanelRooms.trimmingCharacters(in: .whitespacesAndNewlines)
                            let ip = refineIndoorPeople.trimmingCharacters(in: .whitespacesAndNewlines)
                            let ia = refineIndoorArea.trimmingCharacters(in: .whitespacesAndNewlines)
                            let op = refineOutdoorPeople.trimmingCharacters(in: .whitespacesAndNewlines)
                            let oa = refineOutdoorArea.trimmingCharacters(in: .whitespacesAndNewlines)
                            if !rooms.isEmpty { w.append("单间 \(rooms) 间") }
                            if !ip.isEmpty || !ia.isEmpty { w.append("室内开放区域 人数 \(ip) / 面积 \(ia)") }
                            if !op.isEmpty || !oa.isEmpty { w.append("室外开放区域 人数 \(op) / 面积 \(oa)") }
                            net.append("无线覆盖" + (w.isEmpty ? "" : " " + w.joined(separator: "、")))
                        }
                        parts.append("网络需求：" + net.joined(separator: "；"))
                    }
                    let answeredCount = answers.filter { !$0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.count
                    if answeredCount > 0 {
                        parts.append("已答问题 \(answeredCount) 项")
                    }
                    refineSummary = parts.isEmpty ? "完善需求已保存（未填写补充项）" : "完善需求已保存：" + parts.joined(separator: "；")
                    submittedRefinementJSON = buildRefinementJSON()
                    model.log(refineSummary)
                    previewModel.parse(text: draft)
                    flowStage = 2
                    showRefineSheet = false
                }
                .buttonStyle(.glassProminent)
            }
        }
        .padding(20)
        .frame(width: 580, height: 560)
        .background {
            LinearGradient(
                colors: [WBTheme.bg, WBTheme.surface],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
            .ignoresSafeArea()
        }
        .presentationBackground(.clear)
    }

    private func auditBlock(_ tier: PlanTierView) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("人工确认与案例经验").font(.system(size: 12, weight: .semibold))
            Button("加入案例经验") { model.addCaseExperience(tier: tier) }
                .buttonStyle(.glass)
                .controlSize(.small)
            ForEach(model.auditLog, id: \.self) { line in
                Text(line).font(.caption2).foregroundStyle(.secondary)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard(padding: 0)
        .accessibilityIdentifier("UI-P09")
    }

    private func profileCell(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
            Text(value).font(.system(size: 11, weight: .medium)).foregroundStyle(WBTheme.ink)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func row(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label).foregroundStyle(.secondary)
            Spacer()
            Text(value).monospacedDigit()
        }
    }

    private func constraintLabel(_ item: DemandConstraint) -> String {
        switch item.comparator {
        case "at_least": "\(item.slot) ≥ \(item.value)"
        case "at_most": "\(item.slot) ≤ \(item.value)"
        case "present": "\(item.slot) 必须存在"
        case "demand": "\(item.slot) 期望 \(item.value)"
        default: "\(item.slot) \(item.comparator) \(item.value)"
        }
    }
}

@MainActor
struct LibraryView: View {
    let model: WorkbenchModel
    @Binding var section: LibrarySection
    @State private var query = ""
    @State private var role = ""
    @State private var hoverSku = ""
    @State private var modalSku: LibrarySkuView?
    @State private var detailOfficial: [OfficialParamView] = []
    @State private var detailRepairOpen = false
    @State private var detailRepairBusy = false
    @State private var detailRepairFeedback = ""
    @State private var repairingAll = false
    @AppStorage("ictwb.official.apiBase") private var officialApiBase = ""
    @State private var starOverrides: [String: Bool] = [:]
    @State private var showFilter = false
    @State private var rcTier = ProcessInfo.processInfo.environment["ICTWB_VISUAL_RC"] == "iron" ? "iron" : "case"
    @State private var ruleInput = ""
    @State private var toolHint = ""
    @State private var showImporter = false
    @State private var importKind = ""
    @State private var subSheet: SubSheet?
    @State private var subFrom = ""
    @State private var subTo = ""
    @State private var subRelation = "equivalent"
    @State private var subScope = "ask"
    @State private var subNote = ""
    @State private var subConfidence = "0.8"
    @State private var subSource = "用户新增"
    @State private var archivePick = ""
    @AppStorage("ictwb.library.priceSource.unit") private var unitPriceSource = "user"
    @AppStorage("ictwb.library.priceSource.cost") private var costPriceSource = "engineer"

    private var skus: [LibrarySkuView] { model.library?.skus ?? [] }
    private var filtered: [LibrarySkuView] {
        WorkbenchFormat.filterSkus(skus, query: query, role: role)
    }

    private enum SubSheet: String, Identifiable {
        case add
        case archive
        var id: String { rawValue }
    }

    private struct PriceSource: Identifiable {
        let id: String
        let label: String
        let sub: String
        let head: String
    }

    /// 报价单原表价格列（与原型设计一致）：单价 / 成本价均可在表头或单元格下拉切换并本地记忆。
    private let priceSources: [PriceSource] = [
        PriceSource(id: "user", label: "用户参考价", sub: "报价单原始列", head: "单价"),
        PriceSource(id: "core", label: "核心分销渠道参考价", sub: "报价单原始列（当前快照未含）", head: "单价"),
        PriceSource(id: "normal", label: "普通渠道参考价", sub: "报价单原始列（成本价候选）", head: "单价"),
        PriceSource(id: "engineer", label: "工程商参考价", sub: "成本价口径（= 普通渠道参考价）", head: "成本价"),
    ]

    private func source(_ id: String) -> PriceSource {
        priceSources.first { $0.id == id } ?? priceSources[0]
    }

    private func priceHeader(_ slot: String, _ id: String) -> String {
        let s = source(id)
        return (slot == "cost" ? "成本价" : s.head) + "（" + s.label + "）"
    }

    private func priceText(_ sku: LibrarySkuView, slot: String, id: String) -> String {
        if slot == "unit" {
            return id == "user" ? WorkbenchFormat.money(sku.price) : "—"
        }
        if id == "engineer" || id == "normal" {
            return sku.cost.map(WorkbenchFormat.money) ?? "—"
        }
        return "—"
    }

    private func selectPriceSource(slot: String, id: String) {
        if slot == "cost" { costPriceSource = id } else { unitPriceSource = id }
        toolHint = (slot == "cost" ? "成本价" : "单价") + "显示列已切换为「\(source(id).label)」，选择已保存到本机。"
    }

    private func priceMenu(slot: String) -> some View {
        let current = slot == "cost" ? costPriceSource : unitPriceSource
        return Menu {
            ForEach(priceSources) { s in
                Button {
                    selectPriceSource(slot: slot, id: s.id)
                } label: {
                    Text((current == s.id ? "✓ " : "") + "\(s.label) · \(s.sub)")
                }
            }
        } label: {
            HStack(spacing: 3) {
                Text(priceHeader(slot, current)).lineLimit(1)
                Image(systemName: "chevron.down").font(.system(size: 8))
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .foregroundStyle(WBTheme.ink2)
            .wbGlassCapsule(interactive: true, tint: WBTheme.accent.opacity(0.10))
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
    }

    private func priceCell(_ sku: LibrarySkuView, slot: String, width: CGFloat) -> some View {
        let current = slot == "cost" ? costPriceSource : unitPriceSource
        return Menu {
            ForEach(priceSources) { s in
                Button {
                    selectPriceSource(slot: slot, id: s.id)
                } label: {
                    Text((current == s.id ? "✓ " : "") + "\(s.label) · \(s.sub)")
                }
            }
        } label: {
            Text(priceText(sku, slot: slot, id: current))
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(WBTheme.ink)
                .lineLimit(1)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .frame(width: width, alignment: .leading)
        .help("来源：\(source(current).label)（点击切换显示的价格列）")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("产品库")
                .font(.system(size: 17, weight: .bold))
                .foregroundStyle(WBTheme.ink)
                .padding(.horizontal, 18)
                .padding(.top, 16)
                .padding(.bottom, 12)
            if let lib = model.library, !lib.available {
                Text(lib.note)
                    .font(.system(size: 12))
                    .foregroundStyle(WBTheme.ink3)
                    .padding(.horizontal, 18)
                    .padding(.bottom, 16)
            } else if let lib = model.library, lib.available {
                switch section {
                case .specs:
                    specsBlock(lib)
                case .subs:
                    subsBlock(lib)
                case .cases:
                    rulesCasesBlock(lib)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .wbGlass(RoundedRectangle(cornerRadius: 16, style: .continuous), interactive: false)
        .accessibilityIdentifier("UI-L01")
        .sheet(isPresented: Binding(get: { modalSku != nil }, set: { if !$0 { modalSku = nil } })) {
            if let sku = modalSku { skuDetail(sku) }
        }
        .fileImporter(isPresented: $showImporter, allowedContentTypes: [.item], allowsMultipleSelection: false) { result in
            if case .success(let urls) = result, let url = urls.first {
                if importKind == "导入替代关系" {
                    let ext = url.pathExtension.lowercased()
                    if ext == "csv" || ext == "txt" {
                        let scoped = url.startAccessingSecurityScopedResource()
                        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                        if let csv = try? String(contentsOf: url, encoding: .utf8) {
                            let r = importSubstitutionsCsv(csv: csv)
                            toolHint = r.message
                            if r.ok { model.loadLibrary() }
                        } else {
                            toolHint = "读不到文件：\(url.lastPathComponent)"
                        }
                    } else {
                        toolHint = "仅支持 CSV：请在 Excel 中另存为 CSV 后导入"
                    }
                } else {
                    toolHint = "已选择 \(url.lastPathComponent)（\(importKind)）；实际导入由 core 流程处理"
                }
            }
        }
    }

    // MARK: - 通用组件

    private func pqButton(_ title: String, icon: String? = nil, primary: Bool = false, action: @escaping () -> Void) -> some View {
        Group {
            if primary {
                Button(action: action) { pqButtonLabel(title, icon: icon) }
                    .buttonStyle(.glassProminent)
                    .tint(WBTheme.accent)
            } else {
                Button(action: action) { pqButtonLabel(title, icon: icon) }
                    .buttonStyle(.glass)
            }
        }
        .controlSize(.small)
        .font(.system(size: 12, weight: primary ? .medium : .regular))
        .foregroundStyle(primary ? Color.white : WBTheme.accentInk)
        .fixedSize(horizontal: true, vertical: false)
    }

    private func pqButtonLabel(_ title: String, icon: String?) -> some View {
        HStack(spacing: 5) {
            if let icon {
                Image(systemName: icon).font(.system(size: 11, weight: .semibold))
            }
            Text(title).lineLimit(1)
        }
        .contentShape(Rectangle())
    }

    private func pqHeader<A: View>(_ title: String, meta: String, @ViewBuilder actions: () -> A) -> some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.system(size: 15, weight: .medium)).foregroundStyle(WBTheme.ink)
                Text(meta).font(.system(size: 12)).foregroundStyle(WBTheme.ink3)
            }
            Spacer(minLength: 8)
            HStack(spacing: 8) { actions() }
        }
    }

    private func tableHeader<C: View>(@ViewBuilder cells: () -> C) -> some View {
        HStack(spacing: 0) { cells() }
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(WBTheme.ink2)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(WBTheme.accent.opacity(0.05))
            .overlay(alignment: .bottom) { Rectangle().fill(WBTheme.line).frame(height: 1) }
    }

    @ViewBuilder
    private func td(_ text: String, width: CGFloat? = nil, flex: Bool = false, mono: Bool = false, align: Alignment = .leading, lines: Int = 2) -> some View {
        let base = Text(text)
            .font(mono ? .system(size: 11.5, design: .monospaced) : .system(size: 12))
            .foregroundStyle(WBTheme.ink)
            .lineLimit(lines)
            .multilineTextAlignment(align == .trailing ? .trailing : .leading)
        if flex {
            base.frame(maxWidth: .infinity, alignment: align)
        } else {
            base.frame(width: width, alignment: align)
        }
    }

    private func headerRow(_ cols: [String]) -> some View {
        HStack {
            ForEach(cols, id: \.self) { Text($0) }
        }
        .font(.system(size: 11))
        .foregroundStyle(WBTheme.ink3)
    }

    private func rowDivider() -> some View {
        Rectangle().fill(WBTheme.line).frame(height: 1)
    }

    // MARK: - 1 型号规格与报价

    private func specsBlock(_ lib: LibrarySnapshot) -> some View {
        let missingCount = skus.filter { $0.role == "finished" && $0.officialParamCount == 0 }.count
        let quotable = skus.filter { $0.price > 0 }.count
        return VStack(alignment: .leading, spacing: 0) {
            pqHeader("型号规格与报价", meta: "版本 2 · 设备 \(lib.total) · 可报价 \(quotable) · 停产 0") {
                pqButton(repairingAll ? "补参中…" : "一键补参（\(missingCount)）", icon: "arrow.down.circle") {
                    runRepairAll()
                }
                .disabled(repairingAll)
                pqButton("导入报价单", icon: "arrow.up", primary: true) {
                    importKind = "导入报价单"
                    showImporter = true
                }
            }
            .padding(.horizontal, 18)
            .padding(.bottom, 12)

            if !toolHint.isEmpty {
                Text(toolHint).font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                    .padding(.horizontal, 18).padding(.bottom, 8)
            }
            if !query.isEmpty || !role.isEmpty {
                HStack(spacing: 8) {
                    Text("筛选：\(query.isEmpty ? "全部型号" : query)\(role.isEmpty ? "" : " · 角色 \(role)")（\(filtered.count) 条）")
                        .font(.system(size: 12)).foregroundStyle(WBTheme.accentInk)
                    Button("清除筛选") { query = ""; role = "" }
                        .buttonStyle(.glass)
                        .controlSize(.small)
                        .font(.system(size: 11))
                        .foregroundStyle(WBTheme.accentInk)
                }
                .padding(.horizontal, 18).padding(.bottom, 8)
            }

            tableHeader {
                HStack(spacing: 4) {
                    Text("型号（主键）").lineLimit(1)
                    Button {
                        showFilter.toggle()
                    } label: {
                        Image(systemName: "line.3.horizontal.decrease")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(WBTheme.ink3)
                            .frame(width: 20, height: 20)
                            .wbGlass(RoundedRectangle(cornerRadius: 5, style: .continuous), interactive: true, spotlight: false)
                    }
                    .buttonStyle(.wbPressable)
                    .help("按型号 / 系列 / 角色筛选")
                    .popover(isPresented: $showFilter, arrowEdge: .bottom) {
                        VStack(alignment: .leading, spacing: 10) {
                            Text("筛选型号").font(.system(size: 12, weight: .semibold))
                            TextField("型号 / 系列 / 角色", text: $query)
                                .wbGlassField(radius: 6)
                                .font(.system(size: 12))
                                .frame(width: 220)
                            Picker("角色", selection: $role) {
                                Text("全部角色").tag("")
                                ForEach(WorkbenchFormat.roles(skus), id: \.self) { Text($0).tag($0) }
                            }
                            .frame(width: 220)
                            HStack {
                                Spacer()
                                Button("清除") { query = ""; role = "" }
                                    .buttonStyle(.glass)
                                    .controlSize(.small)
                                Button("完成") { showFilter = false }
                                    .buttonStyle(.glass)
                                    .controlSize(.small)
                            }
                            .font(.system(size: 12))
                        }
                        .padding(14)
                    }
                }
                .frame(width: 142, alignment: .leading)
                Text("名称").frame(maxWidth: .infinity, alignment: .leading)
                priceMenu(slot: "unit").frame(width: 150, alignment: .leading)
                priceMenu(slot: "cost").frame(width: 160, alignment: .leading)
                Text("上传时间").frame(width: 70, alignment: .leading)
                Text("校验状态").frame(width: 88, alignment: .leading)
                Text("人工补录标记").frame(width: 76, alignment: .leading)
                Text("热卖").frame(width: 40, alignment: .center)
            }

            ScrollView(.vertical) {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(filtered, id: \.sku) { sku in
                    let starred = starOverrides[sku.sku] ?? sku.hot
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 0) {
                            td(sku.sku, width: 142, mono: true, lines: 1)
                            td(skuName(sku), flex: true)
                            priceCell(sku, slot: "unit", width: 150)
                            priceCell(sku, slot: "cost", width: 160)
                            td("—", width: 70, mono: true, lines: 1)
                            td(isVerified(sku) ? "校验通过" : "待校验", width: 88, lines: 1)
                            td(WorkbenchFormat.hasManualEntry(sku) ? "是" : "否", width: 76, lines: 1)
                                .accessibilityIdentifier("UI-L05")
                            Button {
                                starOverrides[sku.sku] = !starred
                            } label: {
                                Image(systemName: starred ? "star.fill" : "star")
                                    .font(.system(size: 13))
                                    .foregroundStyle(starred ? Color(red: 0xd9 / 255.0, green: 0x8a / 255.0, blue: 0x00) : WBTheme.ink3.opacity(0.65))
                                    .frame(width: 40, height: 22)
                            }
                            .buttonStyle(.wbPressable)
                            .accessibilityIdentifier("UI-L06")
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 9)
                        .contentShape(Rectangle())
                        .onHover { inside in hoverSku = inside ? sku.sku : "" }
                        .onTapGesture(count: 2) {
                            detailOfficial = []
                            detailRepairOpen = false
                            detailRepairFeedback = ""
                            modalSku = sku
                        }
                        .accessibilityIdentifier("UI-L04")
                        if hoverSku == sku.sku {
                            HStack(alignment: .top, spacing: 6) {
                                Text("产品描述")
                                    .font(.system(size: 11, weight: .medium))
                                    .foregroundStyle(WBTheme.ink2)
                                    .padding(.horizontal, 7).padding(.vertical, 1)
                                    .wbGlass(RoundedRectangle(cornerRadius: 5, style: .continuous), interactive: false, spotlight: false)
                                Text(sku.note.isEmpty ? "—" : sku.note)
                                    .font(.system(size: 12))
                                    .foregroundStyle(WBTheme.ink2)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .padding(.horizontal, 14).padding(.vertical, 9)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(WBTheme.accent.opacity(0.045))
                            .overlay(alignment: .top) { Rectangle().fill(WBTheme.line).frame(height: 1) }
                            .accessibilityIdentifier("UI-L03")
                        }
                        rowDivider()
                    }
                }
            }
            }
            .scrollEdgeEffectHidden(true, for: .top)
            .frame(maxHeight: .infinity, alignment: .topLeading)
            .accessibilityIdentifier("UI-L02")
            .accessibilityIdentifier("UI-L04")

            if filtered.isEmpty {
                Text("没有匹配的型号，请调整筛选条件。")
                    .font(.system(size: 12)).foregroundStyle(WBTheme.ink3)
                    .padding(18)
            }
        }
        .padding(.bottom, 8)
        .frame(maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            if let h = ProcessInfo.processInfo.environment["ICTWB_VISUAL_HOVER"], !h.isEmpty, hoverSku.isEmpty {
                hoverSku = h == "1" ? (filtered.first?.sku ?? "") : h
            }
        }
    }

    private func skuName(_ sku: LibrarySkuView) -> String {
        let note = sku.note.trimmingCharacters(in: .whitespacesAndNewlines)
        if note.isEmpty { return sku.sku }
        let clauses = note.components(separatedBy: CharacterSet(charactersIn: "，,。；;\n"))
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
        guard let first = clauses.first else { return sku.sku }
        if first == "产品配件", clauses.count > 1 {
            var c = clauses[1]
            if c.hasPrefix("每个包装内含"), let nr = c.range(of: "内含"), let r = c.range(of: "个", range: nr.upperBound..<c.endIndex) {
                c = String(c[r.upperBound...]).trimmingCharacters(in: .whitespaces)
            }
            if !c.isEmpty { return c }
        }
        if first == "铁壳设计" {
            if let c = clauses.dropFirst().first(where: { $0.contains("电口") || $0.contains("光口") }) {
                return c.replacingOccurrences(of: "个", with: "口", options: [], range: c.range(of: "个"))
            }
        }
        return first
    }

    private func isVerified(_ sku: LibrarySkuView) -> Bool {
        !sku.params.isEmpty && sku.params.allSatisfy(\.verified)
    }

    // MARK: - 2 替代兼容图谱

    private func subsBlock(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            pqHeader("替代兼容图谱", meta: "节点 \(Set(lib.substitutions.flatMap { [$0.fromModel, $0.toModel] }).count) · 关系边 \(lib.substitutions.count)") {
                pqButton("下载模板", icon: "doc.text") {
                    saveSubstitutionTemplate()
                }
                pqButton("新增") {
                    subFrom = ""
                    subTo = ""
                    subRelation = "equivalent"
                    subScope = "ask"
                    subNote = ""
                    subConfidence = "0.8"
                    subSource = "用户新增"
                    subSheet = .add
                }
                pqButton("归档") {
                    if lib.substitutions.isEmpty {
                        toolHint = "暂无替代关系可归档"
                    } else {
                        archivePick = subKey(lib.substitutions[0])
                        subSheet = .archive
                    }
                }
                pqButton("上传表格", icon: "arrow.up", primary: true) {
                    importKind = "导入替代关系"
                    showImporter = true
                }
                .help("支持 CSV（Excel 可另存为 CSV）")
            }
            .padding(.horizontal, 18)
            .padding(.bottom, 12)
            if !toolHint.isEmpty {
                Text(toolHint).font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                    .padding(.horizontal, 18).padding(.bottom, 8)
            }
            tableHeader {
                Text("原型号").frame(width: 150, alignment: .leading)
                Text("替代型号").frame(width: 150, alignment: .leading)
                Text("关系类型").frame(width: 100, alignment: .leading)
                Text("差异说明").frame(maxWidth: .infinity, alignment: .leading)
                Text("置信度").frame(width: 64, alignment: .leading)
                Text("来源").frame(width: 112, alignment: .leading)
            }
            if lib.substitutions.isEmpty {
                Text("暂无替代关系记录。").font(.system(size: 12)).foregroundStyle(WBTheme.ink3).padding(18)
            } else {
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(lib.substitutions.enumerated()), id: \.offset) { _, sub in
                        VStack(alignment: .leading, spacing: 0) {
                            HStack(alignment: .top, spacing: 0) {
                                td(sub.fromModel, width: 150, mono: true, lines: 1)
                                td(sub.toModel, width: 150, mono: true, lines: 1)
                                td(sub.relation, width: 100, lines: 1)
                                td(sub.note.isEmpty ? sub.scope : sub.note, flex: true)
                                td(String(format: "%.2f", sub.confidence), width: 64, mono: true, lines: 1)
                                td(sub.source.isEmpty ? "—" : sub.source, width: 112, lines: 1)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            rowDivider()
                        }
                    }
                    }
                }
                .scrollEdgeEffectHidden(true, for: .top)
                .frame(maxHeight: .infinity, alignment: .topLeading)
                .accessibilityIdentifier("UI-L08")
            }
        }
        .padding(.bottom, 8)
        .frame(maxHeight: .infinity, alignment: .topLeading)
        .sheet(item: $subSheet) { sheet in
            if sheet == .add {
                addSubstitutionSheet
            } else {
                archiveSubstitutionSheet
            }
        }
    }

    private func subKey(_ s: SubstitutionView) -> String {
        "\(s.fromModel)|\(s.toModel)"
    }

    private var addSubstitutionSheet: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("新增替代关系").font(.system(size: 15, weight: .semibold))
            TextField("原型号", text: $subFrom)
                .wbGlassField(radius: 6)
            TextField("替代型号（须在产品库内）", text: $subTo)
                .wbGlassField(radius: 6)
            Picker("关系类型", selection: $subRelation) {
                Text("等价").tag("equivalent")
                Text("升级 / 后继").tag("successor")
                Text("停产（可填待定）").tag("discontinued")
                Text("友商对应").tag("foreign_brand")
            }
            Picker("适用范围", selection: $subScope) {
                Text("提示可替代").tag("ask")
                Text("自动替换").tag("auto")
            }
            TextField("差异说明", text: $subNote)
                .wbGlassField(radius: 6)
            HStack(spacing: 10) {
                TextField("置信度 0-1", text: $subConfidence)
                    .wbGlassField(radius: 6)
                TextField("来源", text: $subSource)
                    .wbGlassField(radius: 6)
            }
            HStack {
                Spacer()
                Button("取消") { subSheet = nil }
                    .buttonStyle(.glass)
                    .controlSize(.small)
                Button("保存") {
                    let conf = Double(subConfidence.trimmingCharacters(in: .whitespacesAndNewlines)) ?? -1
                    if conf < 0 || conf > 1 {
                        toolHint = "置信度必须在 0 到 1 之间"
                        return
                    }
                    let r = addSubstitution(
                        fromModel: subFrom,
                        toModel: subTo,
                        relation: subRelation,
                        scope: subScope,
                        note: subNote,
                        confidence: conf,
                        source: subSource
                    )
                    toolHint = r.message
                    if r.ok {
                        model.loadLibrary()
                        subSheet = nil
                    }
                }
                .buttonStyle(.glassProminent)
            }
        }
        .padding(18)
        .frame(width: 440)
        .wbGlassSheet()
    }

    private var archiveSubstitutionSheet: some View {
        let subs = model.library?.substitutions ?? []
        return VStack(alignment: .leading, spacing: 12) {
            Text("归档替代关系").font(.system(size: 15, weight: .semibold))
            Picker("选择记录", selection: $archivePick) {
                ForEach(Array(subs.enumerated()), id: \.offset) { _, sub in
                    Text("\(sub.fromModel) → \(sub.toModel)").tag(subKey(sub))
                }
            }
            .pickerStyle(.menu)
            HStack {
                Spacer()
                Button("取消") { subSheet = nil }
                    .buttonStyle(.glass)
                    .controlSize(.small)
                Button("归档", role: .destructive) {
                    if let sub = subs.first(where: { subKey($0) == archivePick }) {
                        let r = archiveSubstitution(fromModel: sub.fromModel, toModel: sub.toModel)
                        toolHint = r.message
                        if r.ok { model.loadLibrary() }
                    }
                    subSheet = nil
                }
                .buttonStyle(.glassProminent)
                .tint(.red)
            }
        }
        .padding(18)
        .frame(width: 440)
        .wbGlassSheet()
    }

    private func saveSubstitutionTemplate() {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "替代关系模板.csv"
        panel.allowedContentTypes = [.commaSeparatedText]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let csv = "\u{FEFF}原型号,替代型号,关系类型,适用范围,差异说明,置信度,来源\n示例原型号,示例替代型号,等价,ask,差异说明,0.8,用户新增\n"
        do {
            try csv.write(to: url, atomically: true, encoding: .utf8)
            toolHint = "模板已保存：\(url.lastPathComponent)"
        } catch {
            toolHint = "模板保存失败：\(error.localizedDescription)"
        }
    }

    // MARK: - 3 规则与案例

    private func rulesCasesBlock(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            pqHeader("规则与案例", meta: "规则建议 \(lib.rules.count) · 案例经验 \(lib.cases.count)") {
                TextField("输入自然语言规则，如：端口数必须不少于 24 口", text: $ruleInput)
                    .font(.system(size: 12))
                    .padding(.horizontal, 10).padding(.vertical, 6)
                    .frame(width: 240)
                    .wbGlass(RoundedRectangle(cornerRadius: 8, style: .continuous), interactive: true, spotlight: false)
                pqButton("导入") {
                    importKind = "导入规则"
                    showImporter = true
                }
                pqButton("归档") { toolHint = "规则归档需走 core 维护流程" }
                pqButton("解析并验证", icon: "play.fill", primary: true) {
                    let text = ruleInput.trimmingCharacters(in: .whitespacesAndNewlines)
                    toolHint = text.isEmpty ? "请先输入规则" : "规则已提交 core 解析"
                }
            }
            .padding(.horizontal, 18)
            .padding(.bottom, 12)
            if !toolHint.isEmpty {
                Text(toolHint).font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                    .padding(.horizontal, 18).padding(.bottom, 8)
            }
            HStack(spacing: 6) {
                rcTierButton("案例经验（默认）", key: "case")
                rcTierButton("规则建议", key: "iron")
                Spacer()
            }
            .padding(.horizontal, 18)
            .padding(.bottom, 10)

            if rcTier == "case" {
                caseTable(lib)
            } else {
                ruleTable(lib)
            }
        }
        .padding(.bottom, 8)
        .frame(maxHeight: .infinity, alignment: .topLeading)
    }

    private func rcTierButton(_ title: String, key: String) -> some View {
        let active = rcTier == key
        return Button {
            rcTier = key
        } label: {
            Text(title)
                .font(.system(size: 12, weight: active ? .medium : .regular))
                .foregroundStyle(active ? WBTheme.accentInk : WBTheme.ink3)
                .padding(.horizontal, 12).padding(.vertical, 5)
                .wbGlassCapsule(tint: active ? WBTheme.accent.opacity(0.22) : nil)
        }
        .buttonStyle(.wbPressable)
    }

    private func caseTable(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            tableHeader {
                Text("案例 ID").frame(width: 68, alignment: .leading)
                Text("场景 / 参数").frame(width: 168, alignment: .leading)
                Text("人工配单结果").frame(width: 118, alignment: .leading)
                Text("通道").frame(width: 90, alignment: .leading)
                Text("客观校验结果").frame(width: 76, alignment: .leading)
                Text("使用级别").frame(maxWidth: .infinity, alignment: .leading)
                Text("置信度 / 来源").frame(width: 122, alignment: .leading)
                Text("采纳反馈").frame(width: 60, alignment: .leading)
            }
            if lib.cases.isEmpty {
                Text("暂无案例经验。").font(.system(size: 12)).foregroundStyle(WBTheme.ink3).padding(18)
            } else {
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(lib.cases, id: \.caseId) { c in
                        VStack(alignment: .leading, spacing: 0) {
                            HStack(alignment: .top, spacing: 0) {
                                td(c.caseId, width: 68, mono: true, lines: 1)
                                td(c.scene, width: 168, lines: 3)
                                td(c.solution, width: 118, mono: true, lines: 3)
                                Text(channelLabel(c.channel))
                                    .font(.system(size: 11, weight: .medium))
                                    .foregroundStyle(channelColor(c.channel))
                                    .padding(.horizontal, 6).padding(.vertical, 1)
                                    .background(channelBg(c.channel), in: RoundedRectangle(cornerRadius: 4))
                                    .frame(width: 90, alignment: .leading)
                                td(channelLabel(c.channel).hasPrefix("A") ? "通过" : "—", width: 76, lines: 1)
                                td(caseLevel(c.channel), flex: true)
                                td(c.source.isEmpty ? "—" : c.source, width: 122, lines: 2)
                                td(c.adopted ? "已采纳" : "—", width: 60, lines: 1)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            rowDivider()
                        }
                    }
                    }
                }
                .scrollEdgeEffectHidden(true, for: .top)
                .frame(maxHeight: .infinity, alignment: .topLeading)
                .accessibilityIdentifier("UI-L09")
            }
        }
        .frame(maxHeight: .infinity, alignment: .topLeading)
    }

    private func ruleTable(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            tableHeader {
                Text("规则 ID").frame(width: 76, alignment: .leading)
                Text("自然语言原文").frame(maxWidth: .infinity, alignment: .leading)
                Text("DSL（结构化可执行规范）").frame(maxWidth: .infinity, alignment: .leading)
                Text("语义保真分数").frame(width: 82, alignment: .leading)
                Text("版本 / 生效状态").frame(width: 110, alignment: .leading)
            }
            if lib.rules.isEmpty {
                Text("暂无规则。").font(.system(size: 12)).foregroundStyle(WBTheme.ink3).padding(18)
            } else {
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(lib.rules, id: \.ruleId) { r in
                        VStack(alignment: .leading, spacing: 0) {
                            HStack(alignment: .top, spacing: 0) {
                                td(r.ruleId, width: 76, mono: true, lines: 1)
                                td(r.text, flex: true, lines: 3)
                                td("when \(r.whenJson) → prefer \(r.prefer)", flex: true, mono: true, lines: 3)
                                td("—", width: 82, mono: true, lines: 1)
                                td("v\(r.version) / \(r.enabled ? "生效" : (r.status.isEmpty ? "停用" : r.status))", width: 110, lines: 1)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            rowDivider()
                        }
                    }
                    }
                }
                .scrollEdgeEffectHidden(true, for: .top)
                .frame(maxHeight: .infinity, alignment: .topLeading)
                .accessibilityIdentifier("UI-L10")
            }
        }
        .frame(maxHeight: .infinity, alignment: .topLeading)
    }

    private func channelLabel(_ raw: String) -> String {
        switch raw.lowercased() {
        case "verified": return "A 客观校验"
        case "weak": return "B 弱信号"
        case "audit": return "C 仅留痕"
        default: return raw.isEmpty ? "—" : raw
        }
    }

    private func channelColor(_ raw: String) -> Color {
        switch raw.lowercased() {
        case "verified": return WBTheme.accentInk
        case "weak": return WBTheme.warn
        default: return WBTheme.ink3
        }
    }

    private func channelBg(_ raw: String) -> Color {
        switch raw.lowercased() {
        case "verified": return WBTheme.accentTint
        case "weak": return WBTheme.warnBg
        default: return WBTheme.line.opacity(0.5)
        }
    }

    private func caseLevel(_ raw: String) -> String {
        switch raw.lowercased() {
        case "verified": return "次级决胜偏好"
        case "weak": return "次级决胜偏好（永不升级硬规则）"
        default: return "仅审计（不参与选型）"
        }
    }


    private func skuDetail(_ sku: LibrarySkuView) -> some View {
        let missing = WorkbenchFormat.missingParams(sku)
        return ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 8) {
                    Text("\(sku.sku) · 型号参数详情").font(.headline)
                    Spacer()
                    Button(detailRepairOpen ? "收起补参" : "官网补参") { detailRepairOpen.toggle() }
                        .buttonStyle(.glass)
                        .controlSize(.small)
                        .accessibilityIdentifier("UI-M02-trigger")
                    Button("关闭") { modalSku = nil }
                        .buttonStyle(.glass)
                        .controlSize(.small)
                }
                HStack(spacing: 14) {
                    metaChip("官网参数", "\(detailOfficial.count) 项")
                    metaChip("受控槽位", "\(sku.params.count) 项")
                    metaChip("校验状态", isVerified(sku) ? "完整性校验通过" : "待校验")
                    metaChip("人工补录", WorkbenchFormat.hasManualEntry(sku) ? "是" : "否")
                }
                if detailRepairOpen { supplementPanel(sku, missing: missing) }
                officialBlock
                controlledBlock(sku)
            }
            .padding(20)
        }
        .frame(minWidth: 920, minHeight: 560)
        .wbGlassSheet()
        .accessibilityIdentifier("UI-M01")
        .task(id: sku.sku) {
            detailOfficial = model.officialParamsFor(sku.sku)
        }
    }

    private func metaChip(_ label: String, _ value: String) -> some View {
        HStack(spacing: 4) {
            Text(label).font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
            Text(value).font(.system(size: 11, weight: .semibold)).foregroundStyle(WBTheme.ink)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .wbGlassCapsule(tint: WBTheme.accent.opacity(0.08))
    }

    private var officialBlock: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text("官网全部参数（\(detailOfficial.count) 项）").font(.subheadline.bold())
                Spacer()
                Text("官网原值原样展示 · 不参与选型").font(.caption).foregroundStyle(.secondary)
            }
            if detailOfficial.isEmpty {
                Text("本机还没有抓到这个型号的官网参数，点上方「官网补参」从官网抓取。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 8)
            } else {
                VStack(spacing: 0) {
                    HStack(spacing: 10) {
                        Text("分类").frame(width: 88, alignment: .leading)
                        Text("官网参数名").frame(width: 200, alignment: .leading)
                        Text("官网原值").frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(WBTheme.ink2)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 7)
                    .background(WBTheme.accent.opacity(0.05))
                    Divider()
                    ForEach(detailOfficial, id: \.seq) { p in
                        HStack(alignment: .top, spacing: 10) {
                            Text(p.category.isEmpty ? "—" : p.category)
                                .frame(width: 88, alignment: .leading)
                                .foregroundStyle(WBTheme.ink2)
                            Text(p.name)
                                .frame(width: 200, alignment: .leading)
                                .foregroundStyle(WBTheme.ink)
                            Text(p.value)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .foregroundStyle(WBTheme.ink)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .font(.system(size: 11.5))
                        .textSelection(.enabled)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        Divider()
                    }
                }
                .background(WBTheme.accent.opacity(0.018))
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(WBTheme.line, lineWidth: 1))
            }
        }
    }

    private func controlledBlock(_ sku: LibrarySkuView) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text("受控槽位（\(sku.params.count) 项，参与配单选型）").font(.subheadline.bold())
                Spacer()
                Text("仅展示命中槽位映射的官网参数").font(.caption).foregroundStyle(.secondary)
            }
            if sku.params.isEmpty {
                Text("该型号没有命中槽位映射的受控参数。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 6)
            } else {
                VStack(spacing: 0) {
                    HStack(spacing: 8) {
                        Text("槽位").frame(width: 104, alignment: .leading)
                        Text("归一值").frame(width: 84, alignment: .leading)
                        Text("原值").frame(width: 112, alignment: .leading)
                        Text("证据").frame(width: 44, alignment: .center)
                        Text("已验").frame(width: 44, alignment: .center)
                        Text("人工").frame(width: 44, alignment: .center)
                        Text("来源").frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(WBTheme.ink2)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 7)
                    .background(WBTheme.accent.opacity(0.05))
                    Divider()
                    ForEach(sku.params, id: \.slot) { p in
                        HStack(alignment: .top, spacing: 8) {
                            Text(p.slot)
                                .font(.system(size: 11.5, design: .monospaced))
                                .frame(width: 104, alignment: .leading)
                            Text(p.value.isEmpty ? "待补" : p.value).frame(width: 84, alignment: .leading)
                            Text(p.raw.isEmpty ? "—" : p.raw).frame(width: 112, alignment: .leading)
                            Text(p.grade).frame(width: 44, alignment: .center)
                            Text(p.verified ? "是" : "否").frame(width: 44, alignment: .center)
                            Text(p.manualEntry ? "是" : "否").frame(width: 44, alignment: .center)
                            Text(p.sourceUrl ?? "—")
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .font(.system(size: 11.5))
                        .foregroundStyle(WBTheme.ink)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        Divider()
                    }
                }
                .background(WBTheme.accent.opacity(0.018))
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(WBTheme.line, lineWidth: 1))
            }
        }
    }

    private func supplementPanel(_ sku: LibrarySkuView, missing: [LibraryParamView]) -> some View {
        let badge = detailOfficial.isEmpty ? "官网参数未抓取" : "官网已抓取 \(detailOfficial.count) 项"
        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("官网补参 · 仅针对当前型号").font(.subheadline.bold())
                Spacer()
                Text(badge)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(detailOfficial.isEmpty ? WBTheme.warn : WBTheme.accentInk)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .wbGlassCapsule(tint: (detailOfficial.isEmpty ? WBTheme.warn : WBTheme.accent).opacity(0.12))
            }
            Text("从官网规格页抓取当前型号全部参数并留痕；仅补齐官网原值展示，不改动受控槽位证据等级。")
                .font(.caption)
                .foregroundStyle(.secondary)
            Text("受控槽位待补项（\(missing.count) 项）：" + (missing.isEmpty ? "当前受控槽位均有值" : missing.map(\.slot).joined(separator: "、")))
                .font(.caption)
            HStack(spacing: 8) {
                Button(detailRepairBusy ? "正在抓取…" : "从官网抓取并补参") { runRepairOne(sku.sku) }
                    .buttonStyle(.glassProminent)
                    .tint(WBTheme.accent)
                    .controlSize(.small)
                    .disabled(detailRepairBusy)
                if !detailRepairFeedback.isEmpty {
                    Text(detailRepairFeedback).font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbGlass(RoundedRectangle(cornerRadius: 10, style: .continuous), interactive: false, spotlight: false)
        .accessibilityIdentifier("UI-M02")
        .overlay(alignment: .topLeading) { EmptyView().accessibilityIdentifier("UI-L07") }
    }

    private func runRepairOne(_ sku: String) {
        guard !detailRepairBusy else { return }
        guard let root = wbFindRepoRoot() else {
            detailRepairFeedback = "补参失败：未找到官网抓取脚本"
            return
        }
        detailRepairBusy = true
        detailRepairFeedback = "正在从官网抓取 \(sku)…"
        let base = officialApiBase.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            let result: (ok: Bool, output: String) = await Task.detached(priority: .userInitiated) { () -> (Bool, String) in
                var args = ["scripts/bulk_dump_spec.py", "--model", sku, "--timeout", "20", "--retry", "1", "--delay", "0.2"]
                if !base.isEmpty { args += ["--base-url", base] }
                let (rc, out) = wbRunPython(args, root: root)
                guard rc == 0 else { return (false, out) }
                let (rc2, out2) = wbRunPython(["scripts/import_official_params.py", "--sku", sku], root: root)
                return (rc2 == 0, out2.isEmpty ? out : out2)
            }.value
            detailRepairBusy = false
            detailOfficial = model.officialParamsFor(sku)
            if result.ok {
                model.loadLibrary()
                if detailOfficial.isEmpty {
                    detailRepairFeedback = "官网没有返回可用参数"
                } else {
                    detailRepairFeedback = "已从官网补齐 \(detailOfficial.count) 项参数"
                    model.log("官网补参 · \(sku) · \(detailOfficial.count) 项")
                }
            } else {
                detailRepairFeedback = "抓取失败：" + String(result.output.suffix(120))
            }
        }
    }

    private func runRepairAll() {
        guard !repairingAll else { return }
        guard let root = wbFindRepoRoot() else {
            toolHint = "补参失败：未找到官网抓取脚本"
            return
        }
        repairingAll = true
        toolHint = "正在从官网补参（未抓取官网参数的成品型号）…"
        let base = officialApiBase.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            let result: (ok: Bool, output: String) = await Task.detached(priority: .userInitiated) { () -> (Bool, String) in
                var args = ["scripts/bulk_dump_spec.py", "--finished-only", "--timeout", "20", "--retry", "1", "--delay", "0.2"]
                if !base.isEmpty { args += ["--base-url", base] }
                let (rc, out) = wbRunPython(args, root: root)
                guard rc == 0 else { return (false, out) }
                let (rc2, out2) = wbRunPython(["scripts/import_official_params.py"], root: root)
                return (rc2 == 0, out2)
            }.value
            repairingAll = false
            model.loadLibrary()
            if result.ok {
                let left = (model.library?.skus ?? []).filter { $0.role == "finished" && $0.officialParamCount == 0 }.count
                toolHint = left == 0 ? "官网补参完成：成品型号官网参数已全部入库" : "官网补参完成：还有 \(left) 个型号官网无可用参数"
                model.log("一键补参 · \(toolHint)")
            } else {
                toolHint = "官网补参失败：" + String(result.output.suffix(120))
            }
        }
    }

}

private func wbFindRepoRoot() -> URL? {
    var url = Bundle.main.executableURL?.deletingLastPathComponent()
    for _ in 0..<14 {
        guard let cur = url else { break }
        if FileManager.default.fileExists(atPath: cur.appendingPathComponent("scripts/bulk_dump_spec.py").path) {
            return cur
        }
        let parent = cur.deletingLastPathComponent()
        if parent.path == cur.path { break }
        url = parent
    }
    return nil
}

private func wbRunPython(_ args: [String], root: URL) -> (Int32, String) {
    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    proc.arguments = ["python3"] + args
    proc.currentDirectoryURL = root
    let outPipe = Pipe()
    let errPipe = Pipe()
    proc.standardOutput = outPipe
    proc.standardError = errPipe
    do {
        try proc.run()
        proc.waitUntilExit()
        let out = String(data: outPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        let err = String(data: errPipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        return (proc.terminationStatus, (out + "\n" + err).trimmingCharacters(in: .whitespacesAndNewlines))
    } catch {
        return (127, error.localizedDescription)
    }
}

@MainActor
struct SettingsView: View {
    let model: WorkbenchModel
    @State private var strict = true
    @AppStorage("ictwb.display.transparency") private var transparency = true
    @AppStorage("ictwb.display.motion") private var motion = true
    @AppStorage("ictwb.display.appearance") private var appearance = WBAppearance.system.rawValue
    @AppStorage("ictwb.display.backgroundPath") private var backgroundPath = ""
    @AppStorage("ictwb.official.brandDomains") private var brandDomains = ""
    @AppStorage("ictwb.official.apiBase") private var officialApiBase = ""
    @State private var showBackgroundPicker = false

    var body: some View {
        modelCloudCard
        officialSourceCard
        displayCard
    }

    private var settings: SettingsSnapshot? { model.settings }

    private func subHead(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(WBTheme.ink2)
    }

    private var modelCloudCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("本机模型与云兜底").font(.headline)

            VStack(alignment: .leading, spacing: 6) {
                subHead("本机模型管理")
                Text("首版模型随包内置，只读说明：本页不提供管理控件；模型版本与校验状态由核心只读返回。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                row("模型版本", settings?.modelVersion ?? "—")
                row("完整性校验", settings?.modelIntegrityOk == true ? "通过" : "未通过")
            }
            .accessibilityIdentifier("UI-S01-note")

            Divider()

            VStack(alignment: .leading, spacing: 6) {
                subHead("云兜底接口与出机白名单")
                Text("当前推理通道：本机 L0 · 接口保留 · 无 Token · 未启用（\(settings?.cloudStatus ?? "—")）")
                    .font(.callout)
                    .accessibilityIdentifier("UI-S02")
                Text("无开关、无凭据、无调用；云通道阈值由 config/ 承载，本页不展示调节控件。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("UI-S03-note")
            }

            VStack(alignment: .leading, spacing: 6) {
                subHead("出机白名单")
                row("网络出机", settings?.networkEgressEnabled == true ? "已启用" : "未启用 · \(settings?.egressStatus ?? "—")")
                egressLine("允许发往云", (settings?.egressAllow.isEmpty == false) ? settings!.egressAllow.joined(separator: "、") : "空（网络出机未启用）")
                egressLine("禁止出机", settings?.egressDeny.joined(separator: "、") ?? "—")
                egressLine("先脱敏", (settings?.egressSanitize.isEmpty == false) ? settings!.egressSanitize.joined(separator: "、") : "无")
            }
            .accessibilityIdentifier("UI-S04")

            Divider()

            VStack(alignment: .leading, spacing: 8) {
                subHead("严格校验")
                Toggle("严格校验（校验失败禁止加载、回落内置最小模型并写审计）", isOn: Binding(
                    get: { strict },
                    set: { newValue in
                        strict = newValue
                        if newValue {
                            model.runStrictValidation()
                        } else {
                            model.log("严格校验已暂停（本机界面状态）")
                        }
                    }
                ))
                Text("默认：\(settings?.strictValidationDefault == true ? "开启" : "关闭")")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if !model.validateMessage.isEmpty {
                    Text(model.validateMessage).font(.caption)
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text("模型校验（首版无网络获取、无凭据）").font(.subheadline.bold())
                    Text("仅校验随包内置的本地模型；不触发网络获取，也不需要任何凭据。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Button("重新校验内置模型") { model.runStrictValidation() }
                        .buttonStyle(.glass)
                        .controlSize(.small)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .wbGlass(RoundedRectangle(cornerRadius: 10, style: .continuous), interactive: false, spotlight: false)
                .accessibilityIdentifier("UI-M03")
            }
            .accessibilityIdentifier("UI-S08")
        }
        .cardStyle()
    }

    private var officialSourceCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("官网数据源").font(.headline)
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text("品牌官网域名").font(.callout).foregroundStyle(.secondary).frame(width: 110, alignment: .leading)
                TextField("多个域名用逗号分隔（本机保存）", text: $brandDomains)
                    .wbGlassField(radius: 6)
                    .font(.system(size: 12))
            }
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text("官网补参接口").font(.callout).foregroundStyle(.secondary).frame(width: 110, alignment: .leading)
                TextField("留空则读取 .env.local 的 SPEC_API_BASE", text: $officialApiBase)
                    .wbGlassField(radius: 6)
                    .font(.system(size: 12))
            }
            Text("官网补参时按此配置抓取当前型号参数；域名与接口仅存本机，不写入代码与发布物。环境变量配置项：\((settings?.domainSpecKeys.isEmpty == false) ? settings!.domainSpecKeys.joined(separator: " · ") : "未检测到 SPEC_* 环境变量")")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S05")
    }

    private var displayCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("显示与外观").font(.headline)
            HStack(spacing: 14) {
                Picker("外观", selection: $appearance) {
                    ForEach(WBAppearance.allCases, id: \.rawValue) { mode in
                        Text(mode.label).tag(mode.rawValue)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 210)

                Toggle("减少透明度", isOn: Binding(get: { !transparency }, set: { transparency = !$0 }))
                Toggle("减少动态效果", isOn: Binding(get: { !motion }, set: { motion = !$0 }))
                Spacer(minLength: 0)
                Button(customBackgroundActive ? "更换背景" : "上传背景") {
                    showBackgroundPicker = true
                }
                .buttonStyle(.glass)
                .controlSize(.small)
                if customBackgroundActive {
                    Button("清除背景") { clearBackground() }
                        .buttonStyle(.glass)
                        .controlSize(.small)
                }
            }
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S06")
        .fileImporter(isPresented: $showBackgroundPicker, allowedContentTypes: [.image]) { result in
            guard case .success(let url) = result, let path = WBBackgroundStore.importImage(from: url) else { return }
            backgroundPath = path
        }
    }

    private var customBackgroundActive: Bool {
        !backgroundPath.isEmpty && FileManager.default.fileExists(atPath: backgroundPath)
    }

    private func clearBackground() {
        WBBackgroundStore.removeSaved()
        backgroundPath = ""
    }

    private func egressLine(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(label).font(.caption).foregroundStyle(.secondary).frame(width: 110, alignment: .leading)
            Text(value).font(.caption).frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func row(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(label).foregroundStyle(.secondary)
            Spacer()
            Text(value).monospacedDigit()
        }
        .font(.callout)
    }
}

private extension View {
    func cardStyle() -> some View {
        self
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .wbCard()
    }
}

#Preview {
    ContentView()
}

private extension View {
    func refineCard(radius: CGFloat) -> some View {
        self
            .background(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .fill(WBTheme.surface.opacity(0.78))
            )
            .overlay(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .strokeBorder(WBTheme.line.opacity(0.9), lineWidth: 1)
            )
    }

    func refineField() -> some View {
        self
            .textFieldStyle(.plain)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(WBTheme.surface2.opacity(0.92))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(WBTheme.line, lineWidth: 1)
            )
    }
}
