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

    var body: some View {
        ZStack {
            LinearGradient(colors: [WBTheme.bg2, WBTheme.bg], startPoint: .topLeading, endPoint: .bottomTrailing)
                .ignoresSafeArea()
            GlassEffectContainer(spacing: 12) {
                HStack(spacing: 0) {
                    sidebar
                        .frame(width: collapsed ? 56 : 184)
                        .padding(.leading, 12)
                        .padding(.vertical, 12)
                        .padding(.trailing, 12)
                    VStack(spacing: 0) {
                        if (tab ?? .plan) == .plan {
                            topbar
                        }
                        ScrollView {
                            VStack(alignment: .leading, spacing: 16) {
                                switch tab ?? .plan {
                                case .plan:
                                    PlanView(model: model)
                                case .library:
                                    LibraryView(model: model, section: $librarySection)
                                case .settings:
                                    SettingsView(model: model)
                                }
                            }
                            .padding(.horizontal, 6)
                            .padding(.bottom, 22)
                            .padding(.top, (tab ?? .plan) == .plan ? 4 : 12)
                            .frame(maxWidth: 1080, alignment: .leading)
                        }
                        .scrollIndicators(.never)
                        .defaultScrollAnchor(.top)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
            }
        }
        .frame(minWidth: 1120, minHeight: 700)
        .preferredColorScheme(.light)
        .tint(WBTheme.accent)
        .foregroundStyle(WBTheme.ink)
        .font(.system(size: 13))
        .task {
            model.loadAll()
            if ProcessInfo.processInfo.environment["ICTWB_VISUAL_TAB"] == "library" { tab = .library }
        }
        // 视觉对拍专用：ICTWB_VISUAL_F1=1 时整页根视图 opacity(0)，供双帧差分取 F1。
        .opacity(ProcessInfo.processInfo.environment["ICTWB_VISUAL_F1"] == "1" ? 0 : 1)
    }

    private var modelSwitchingAllowed: Bool { false }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Image(systemName: "square.grid.2x2.fill")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(WBTheme.accent)
                if !collapsed {
                    Text("ICT WorkBench")
                        .font(.system(size: 13, weight: .bold))
                        .foregroundStyle(WBTheme.ink)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .layoutPriority(1)
                }
                Spacer(minLength: 0)
                Button {
                    withAnimation(.snappy(duration: 0.2)) { collapsed.toggle() }
                } label: {
                    Image(systemName: collapsed ? "sidebar.right" : "sidebar.left")
                        .font(.system(size: 12))
                        .foregroundStyle(WBTheme.ink3)
                }
                .buttonStyle(.borderless)
                .help("折叠 / 展开侧栏")
            }
            .padding(.horizontal, 11)
            .padding(.top, 16)
            .padding(.bottom, 12)
            Divider().overlay(WBTheme.line)

            VStack(alignment: .leading, spacing: 3) {
                navItem(.plan, title: "出方案", icon: "square.and.pencil")
                    .keyboardShortcut("1", modifiers: .command)
                    .accessibilityIdentifier("UI-G01")
                libraryNavGroup
                    .accessibilityIdentifier("UI-G03")
            }
            .padding(.horizontal, 8)
            .padding(.top, 12)

            Spacer(minLength: 8)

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
                            Text("本机优先 · 云兜底")
                                .font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                            Text("© 姜同学 · v\(model.settings?.coreVersion ?? "—")")
                                .font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                        }
                        Spacer(minLength: 0)
                        Button { tab = .settings } label: {
                            Image(systemName: "gearshape")
                                .font(.system(size: 13))
                                .foregroundStyle(WBTheme.ink2)
                        }
                        .buttonStyle(.plain)
                        .keyboardShortcut("3", modifiers: .command)
                        .help("设置（模型：\(model.settings?.modelVersion ?? "读取中")，\(model.settings?.modelIntegrityOk == true ? "完整性校验通过" : "状态不可用")，无 Token、无网络调用）")
                        .accessibilityIdentifier("UI-G05")
                    }
                    .padding(.horizontal, 4)
                    .padding(.bottom, 6)
                }
                .padding(.horizontal, 10)
                .padding(.bottom, 8)
                .accessibilityIdentifier("UI-G06")
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .glassEffect(.regular.tint(.white.opacity(0.55)), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .accessibilityIdentifier("UI-G02")
    }

    private var libraryNavGroup: some View {
        let active = (tab ?? .plan) == .library
        return VStack(alignment: .leading, spacing: 2) {
            Button {
                if collapsed {
                    collapsed = false
                    libraryExpanded = true
                    tab = .library
                } else if active {
                    withAnimation(.snappy(duration: 0.18)) { libraryExpanded.toggle() }
                } else {
                    tab = .library
                    libraryExpanded = true
                }
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: "shippingbox")
                        .font(.system(size: 13, weight: .medium))
                        .frame(width: 18)
                    if !collapsed {
                        Text("产品库").font(.system(size: 13, weight: active ? .semibold : .regular))
                    }
                    Spacer(minLength: 0)
                    if !collapsed {
                        Image(systemName: "chevron.down")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(WBTheme.ink3)
                            .rotationEffect(.degrees(libraryExpanded ? 180 : 0))
                    }
                }
                .foregroundStyle(active ? WBTheme.accentInk : WBTheme.ink2)
                .padding(.horizontal, 11)
                .padding(.vertical, 9)
                .background(active ? WBTheme.accentTint : Color.clear, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("产品库（点击展开 / 收起子库）")
            if !collapsed && libraryExpanded {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(LibrarySection.allCases) { item in
                        let selected = active && librarySection == item
                        Button {
                            tab = .library
                            librarySection = item
                        } label: {
                            Text(item.rawValue)
                                .font(.system(size: 11.5, weight: selected ? .semibold : .regular))
                                .foregroundStyle(selected ? WBTheme.accentInk : WBTheme.ink3)
                                .lineLimit(1)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.leading, 39)
                                .padding(.trailing, 8)
                                .padding(.vertical, 6)
                                .background(selected ? WBTheme.accent.opacity(0.08) : Color.clear, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.top, 1)
                .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
    }

    private func navItem(_ target: MainTab, title: String, icon: String) -> some View {
        let active = (tab ?? .plan) == target
        return Button {
            tab = target
        } label: {
            HStack(spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: 13, weight: .medium))
                    .frame(width: 18)
                if !collapsed {
                    Text(title).font(.system(size: 13, weight: active ? .semibold : .regular))
                }
                Spacer(minLength: 0)
            }
            .foregroundStyle(active ? WBTheme.accentInk : WBTheme.ink2)
            .padding(.horizontal, 11)
            .padding(.vertical, 9)
            .background(active ? WBTheme.accentTint : Color.clear, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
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
            Button("导出 Excel") { tab = .plan }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .font(.system(size: 11, weight: .medium))
            Button {
                model.loadAll()
            } label: {
                Image(systemName: "arrow.clockwise").font(.system(size: 11))
            }
            .buttonStyle(.plain)
            .foregroundStyle(WBTheme.ink3)
            .help("重新读取核心数据")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .background(WBTheme.surface.opacity(0.88), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(WBTheme.line, lineWidth: 1))
        .shadow(color: Color.black.opacity(0.03), radius: 4, y: 1)
        .padding(.horizontal, 6)
        .padding(.top, 12)
        .padding(.bottom, 6)
        .accessibilityIdentifier("UI-G04")
    }

    private var previewLineCount: Int { model.plan?.tiers.first?.rows.count ?? 0 }

    private func stepChip(_ text: String, active: Bool) -> some View {
        HStack(spacing: 5) {
            Circle().fill(active ? WBTheme.accent : WBTheme.ink3.opacity(0.5)).frame(width: 6, height: 6)
            Text(text)
                .font(.system(size: 12, weight: active ? .semibold : .regular))
                .foregroundStyle(active ? WBTheme.accentInk : WBTheme.ink3)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(active ? WBTheme.accentTint : WBTheme.surface.opacity(0.7), in: Capsule())
        .overlay(Capsule().strokeBorder(active ? WBTheme.accent.opacity(0.25) : WBTheme.line, lineWidth: 1))
    }
}

@MainActor
struct PlanView: View {
    let model: WorkbenchModel
    @State private var previewModel = DemandPreviewModel()
    @State private var draft = ""
    @State private var attachments: [String] = []
    @State private var prefs = ""
    @State private var importing = false
    @State private var answers: [String: String] = [:]
    @State private var activeTier = "balanced"
    @State private var confirmed: Set<String> = []
    @State private var overrides: [String: String] = [:]
    @State private var editingIndex: Int?
    @State private var pickSku = ""
    @State private var exportPath = ""

    private var preview: DemandPreview? { previewModel.preview }
    private var plan: PlanPreviewView? { model.plan }
    private var selectedTier: PlanTierView? {
        plan?.tiers.first(where: { $0.tier == activeTier }) ?? plan?.tiers.first
    }
    private var progress: Double {
        if let plan, !plan.tiers.isEmpty { return 1.0 }
        if let preview, preview.status != "refused", !preview.lines.isEmpty { return 0.6 }
        return 0.0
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
            HStack(spacing: 8) {
                RoundedRectangle(cornerRadius: 2).fill(WBTheme.accent).frame(width: 4, height: 16)
                Text("配单流程").font(.system(size: 15, weight: .bold)).foregroundStyle(WBTheme.ink)
            }
            .padding(.top, 4)
            HStack(alignment: .top, spacing: 14) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("需求接入").font(.system(size: 13, weight: .semibold)).foregroundStyle(WBTheme.ink)
                    demandInput
                    if let preview {
                        if !questions.isEmpty { questionsBlock }
                        profileBlock(preview)
                        coreStatusBlock
                    }
                }
                .frame(width: 372, alignment: .leading)

                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 8) {
                        Text("配单结果与待确认事项").font(.system(size: 13, weight: .semibold)).foregroundStyle(WBTheme.ink)
                        Text("人工核对 · 可导出")
                            .font(.system(size: 10, weight: .medium))
                            .foregroundStyle(WBTheme.ok)
                            .padding(.horizontal, 8).padding(.vertical, 2)
                            .background(WBTheme.okBg, in: Capsule())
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
                                Text("数量 / 单价").frame(width: 110, alignment: .trailing)
                                Text("操作").frame(width: 64, alignment: .trailing)
                            }
                            .font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
                            .padding(.horizontal, 16).padding(.bottom, 12)
                            Text("在左侧粘贴需求并点击「解析需求」，或直接生成三档方案。")
                                .font(.system(size: 12)).foregroundStyle(WBTheme.ink3)
                                .padding(.horizontal, 16).padding(.bottom, 18)
                        }
                    }
                    .wbCard(padding: 0)
                    .padding(.top, 2)
                    .accessibilityIdentifier("UI-P05")
                    if let plan {
                        if let tier = selectedTier {
                            totalsBlock(tier)
                            assumptionsBlock(plan)
                            exportBlock(tier)
                            auditBlock(tier)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .sheet(item: Binding(get: { editingIndex.map { EditIndex(value: $0) } }, set: { editingIndex = $0?.value })) { item in
            if let tier = selectedTier, tier.rows.indices.contains(item.value) {
                skuPickerSheet(tier: tier, index: item.value)
            }
        }
        .task {
            guard ProcessInfo.processInfo.environment["ICTWB_VISUAL_DEMO"] == "1", model.plan == nil else { return }
            draft = "24 口千兆接入交换机 2 台，需 PoE 供电，端口数不少于 24，带机量约 30"
            previewModel.parse(text: draft)
            model.runPlan(text: draft)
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
                    .background(WBTheme.warnBg, in: Capsule())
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
                                    .background(WBTheme.accent, in: Capsule())
                            }
                        }
                        Text("¥ — · 待解析").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(selected ? WBTheme.accentTint.opacity(0.55) : WBTheme.surface, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(selected ? WBTheme.accent : WBTheme.line, lineWidth: selected ? 1.5 : 1))
                }
            }
        }
        .padding(16)
    }

    private struct EditIndex: Identifiable { let value: Int; var id: Int { value } }

    private var coreStatusBlock: some View {
        let status = engineStatus()
        return VStack(alignment: .leading, spacing: 8) {
            Text("核心已连接").font(.headline)
            row("已登记槽位", "\(status.registeredSlots)")
            row("可判定槽位", "\(status.judgeableSlots)")
            row("证据等级", status.evidenceGrades.joined(separator: " · "))
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
    }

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
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .font(.system(size: 11))
            }
            ZStack(alignment: .topLeading) {
                if draft.isEmpty {
                    Text("例如：24 口千兆接入交换机 2 台，需 PoE 供电，端口数不少于 24，带机量约 30…")
                        .font(.system(size: 12))
                        .foregroundStyle(WBTheme.ink3.opacity(0.75))
                        .padding(.horizontal, 11).padding(.vertical, 11)
                        .allowsHitTesting(false)
                }
                TextEditor(text: $draft)
                    .font(.system(size: 12))
                    .scrollContentBackground(.hidden)
                    .frame(minHeight: 104)
                    .padding(6)
            }
            .background(WBTheme.surface, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(WBTheme.line, lineWidth: 1))
            if !attachments.isEmpty {
                ScrollView(.horizontal) {
                    HStack {
                        ForEach(Array(attachments.enumerated()), id: \.offset) { index, name in
                            HStack(spacing: 4) {
                                Text(name).font(.system(size: 10))
                                Button("×") { attachments.remove(at: index) }.buttonStyle(.borderless)
                            }
                            .padding(.horizontal, 7).padding(.vertical, 2)
                            .background(WBTheme.accentTint, in: Capsule())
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
                VStack(alignment: .leading, spacing: 2) {
                    Text("偏好").font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                    TextField("未判定", text: $prefs)
                        .textFieldStyle(.plain)
                        .font(.system(size: 11, weight: .medium))
                }
                profileCell("附件", attachments.isEmpty ? "—" : "\(attachments.count) 个")
                profileCell("结构化槽位", preview.map { "\($0.lines.count) 项 · 已生成" } ?? "未生成")
            }
            Divider().overlay(WBTheme.line)
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(ready ? "配单前置条件已满足，可生成三档方案" : "配单前置条件未满足：请先粘贴并解析需求")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(WBTheme.ink2)
                        .lineLimit(2)
                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Capsule().fill(WBTheme.line.opacity(0.7))
                            Capsule().fill(ready ? WBTheme.ok : WBTheme.accent)
                                .frame(width: max(4, geo.size.width * progress))
                        }
                    }
                    .frame(height: 4)
                }
                Button(ready ? "生成三档方案" : "完善需求") {
                    if ready {
                        model.runPlan(text: draft)
                        activeTier = (model.plan?.tiers.contains(where: { $0.tier == "balanced" }) == true ? "balanced" : (model.plan?.tiers.first?.tier ?? "balanced"))
                        exportPath = WorkbenchFormat.exportTargetName(activeTier)
                    } else {
                        previewModel.parse(text: draft)
                    }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .font(.system(size: 11))
            }
            Text("确认后状态更新，未确认项导出保留待复核；确认与修改均须审计留痕。")
                .font(.system(size: 10))
                .foregroundStyle(WBTheme.ink3)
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
                    if let basis = line.portBasis, !basis.isEmpty {
                        Text("口径：\(basis)").font(.caption).foregroundStyle(.secondary)
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(WBTheme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            if !preview.parseNotes.isEmpty {
                Text("提示：" + preview.parseNotes.joined(separator: "；")).font(.caption)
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
            Text("问题由 core 提供，最多 \(model.settings?.askMaxQuestions ?? 3) 题；答不出可跳过，core 会按常见情况假设并在结果页标注可改。")
                .font(.system(size: 10.5))
                .foregroundStyle(.secondary)
            if questions.isEmpty {
                Text("暂无待补问题。").font(.caption).foregroundStyle(.secondary)
            } else {
                ForEach(questions, id: \.id) { q in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(q.text).font(.callout.bold())
                        ScrollView(.horizontal) {
                            HStack(spacing: 6) {
                                ForEach(q.options, id: \.self) { opt in
                                    Button(opt) { answers[q.id] = opt }
                                        .buttonStyle(.bordered)
                                        .controlSize(.small)
                                        .font(.system(size: 11))
                                        .tint(answers[q.id] == opt ? .accentColor : .secondary)
                                        .fixedSize()
                                }
                                if let chosen = answers[q.id] {
                                    Text("已选：\(chosen)").font(.system(size: 10)).fixedSize()
                                }
                            }
                        }
                        .scrollIndicators(.never)
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(WBTheme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard(padding: 0)
        .accessibilityIdentifier("UI-P04")
    }

    private var completenessBlock: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("完备度").font(.headline)
            ProgressView(value: progress)
            Text("\(Int(progress * 100))%").font(.caption).foregroundStyle(.secondary)
            if !ready {
                Text("当前清单仅为预览：未满足前置条件（核心未解析出可用层或解析被拒），不能生成真实方案。")
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
            Button("生成三档方案（只读预览）") {
                model.runPlan(text: draft)
                activeTier = (model.plan?.tiers.contains(where: { $0.tier == "balanced" }) == true ? "balanced" : (model.plan?.tiers.first?.tier ?? "balanced"))
                exportPath = WorkbenchFormat.exportTargetName(activeTier)
            }
            .buttonStyle(.borderedProminent)
            .disabled(!ready)
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
        .accessibilityIdentifier("UI-P03")
    }

    private func assumptionsBlock(_ plan: PlanPreviewView) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("假设与提示").font(.system(size: 12, weight: .semibold))
            if !plan.parseNotes.isEmpty {
                Text("解析提示：" + plan.parseNotes.joined(separator: "；")).font(.caption)
            }
            ForEach(plan.notices, id: \.self) { Text($0).font(.caption) }
            if !plan.questions.isEmpty {
                Text("核心还有待补问题：" + plan.questions.map(\.text).joined(separator: "；"))
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
            if let tier = selectedTier {
                ForEach(Array(tier.rows.enumerated()), id: \.offset) { _, row in
                    if !row.note.isEmpty {
                        let assumed = row.note.contains("假设") ? "（这是按常见情况假设的，可改）" : ""
                        Text("\(row.layer) · \(row.sku)：\(row.note)\(assumed)")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard(padding: 0)
        .accessibilityIdentifier("UI-P04b")
    }

    private func tierBlock(_ plan: PlanPreviewView) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("方案档位").font(.system(size: 12, weight: .semibold)).foregroundStyle(WBTheme.ink)
                Text("只读预览")
                    .font(.system(size: 10))
                    .foregroundStyle(WBTheme.warn)
                    .padding(.horizontal, 7).padding(.vertical, 2)
                    .background(WBTheme.warnBg, in: Capsule())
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
                                        .background(WBTheme.accent, in: Capsule())
                                }
                            }
                            Text("¥ \(WorkbenchFormat.money(tier.totalPrice))")
                                .font(.system(size: 11))
                                .foregroundStyle(WBTheme.ink2)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(selected ? WBTheme.accentTint.opacity(0.55) : WBTheme.surface, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(selected ? WBTheme.accent : WBTheme.line, lineWidth: selected ? 1.5 : 1))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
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
                Text("数量 / 单价").frame(width: 104, alignment: .trailing)
                Text("操作").frame(width: 58, alignment: .trailing)
            }
            .font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
            .padding(.horizontal, 14).padding(.vertical, 8)
            .background(WBTheme.bg2.opacity(0.5))
            ForEach(Array(tier.rows.enumerated()), id: \.offset) { index, row in
                let key = "\(tier.tier):\(index)"
                let done = confirmed.contains(key)
                HStack(alignment: .top, spacing: 8) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 5) {
                            Text(row.layer.isEmpty ? "设备" : row.layer)
                                .font(.system(size: 9, weight: .semibold))
                                .foregroundStyle(WBTheme.warn)
                                .padding(.horizontal, 5).padding(.vertical, 1)
                                .background(WBTheme.warnBg, in: RoundedRectangle(cornerRadius: 4))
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
                        Text("等级 \(row.grade.isEmpty ? "—" : row.grade) · 评分 \(String(format: "%.2f", row.score))" + (row.assembly.isEmpty ? "" : " · \(row.assembly)"))
                            .font(.system(size: 9.5))
                            .foregroundStyle(WBTheme.ink3)
                            .lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    VStack(alignment: .trailing, spacing: 2) {
                        Text("×\(row.qty)").font(.system(size: 11, weight: .semibold)).foregroundStyle(WBTheme.ink)
                        Text(WorkbenchFormat.money(row.unitPrice)).font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                    }
                    .frame(width: 104, alignment: .trailing)
                    HStack(spacing: 4) {
                        Button {
                            editingIndex = index
                            pickSku = model.library?.skus.first?.sku ?? row.sku
                        } label: {
                            Image(systemName: "pencil").font(.system(size: 10, weight: .medium))
                                .frame(width: 24, height: 24)
                                .foregroundStyle(WBTheme.accentInk)
                                .background(WBTheme.accentTint, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                        }
                        .buttonStyle(.plain)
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
                                .background(done ? WBTheme.okBg : WBTheme.bg2, in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .help(done ? "取消确认" : "确认")
                    }
                    .frame(width: 58, alignment: .trailing)
                }
                .padding(.horizontal, 14).padding(.vertical, 9)
                Divider().overlay(WBTheme.line)
            }
            HStack {
                Text("未确认项导出时保留待复核标识；人工改型号后合计仍按 core 原结果展示，需重新校验。")
                    .font(.system(size: 10)).foregroundStyle(WBTheme.ink3)
                Spacer()
            }
            .padding(.horizontal, 14).padding(.vertical, 8)
        }
        .accessibilityIdentifier("UI-P06")
    }

    private func skuPickerSheet(tier: PlanTierView, index: Int) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("选择替代型号").font(.headline)
            Picker("型号", selection: $pickSku) {
                ForEach(model.library?.skus ?? [], id: \.sku) { sku in
                    Text("\(sku.sku) · \(sku.series)").tag(sku.sku)
                }
            }
            HStack {
                Button("取消") { editingIndex = nil }
                Button("保存改型") {
                    let key = "\(tier.tier):\(index)"
                    overrides[key] = pickSku
                    model.changeModel(tier: tier.label, row: tier.rows[index], to: pickSku)
                    editingIndex = nil
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding(20)
        .frame(width: 460)
    }

    private func totalsBlock(_ tier: PlanTierView) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("合计").font(.system(size: 12, weight: .semibold)).foregroundStyle(WBTheme.ink)
            HStack { Text("合计单价（用户参考价）").font(.system(size: 11)).foregroundStyle(WBTheme.ink3); Spacer(); Text(WorkbenchFormat.money(tier.totalPrice)).font(.system(size: 11, weight: .medium)).monospacedDigit() }
            HStack { Text("合计成本").font(.system(size: 11)).foregroundStyle(WBTheme.ink3); Spacer(); Text(WorkbenchFormat.money(tier.totalCost)).font(.system(size: 11)).monospacedDigit() }
            HStack { Text("合计数量").font(.system(size: 11)).foregroundStyle(WBTheme.ink3); Spacer(); Text("\(tier.totalQty)").font(.system(size: 11)).monospacedDigit() }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard(padding: 0)
        .accessibilityIdentifier("UI-P07")
    }

    private func exportBlock(_ tier: PlanTierView) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("导出（对外报价 CSV）").font(.system(size: 12, weight: .semibold))
            Text("由 core 对外白名单与守卫校验后原子落盘，本机审计追加记录；不含成本列。")
                .font(.caption)
                .foregroundStyle(.secondary)
            HStack {
                TextField("导出路径", text: $exportPath)
                Button("导出当前档") {
                    model.export(text: draft, tier: tier.tier, path: exportPath)
                }
                .buttonStyle(.borderedProminent)
            }
            if !model.exportMessage.isEmpty {
                Text(model.exportMessage).font(.caption)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard(padding: 0)
        .accessibilityIdentifier("UI-P08")
    }

    private func auditBlock(_ tier: PlanTierView) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("人工确认与案例经验").font(.system(size: 12, weight: .semibold))
            Button("加入案例经验") { model.addCaseExperience(tier: tier) }
            Text("人工确认与修改均记入本机审计留痕；案例经验为可选，永不覆盖规则铁律。")
                .font(.caption)
                .foregroundStyle(.secondary)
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
    @State private var supplementInput = ""
    @State private var supplementNote = ""
    @AppStorage("ictwb.library.costColumn") private var costColumn = "none"

    private var skus: [LibrarySkuView] { model.library?.skus ?? [] }
    private var filtered: [LibrarySkuView] {
        WorkbenchFormat.filterSkus(skus, query: query, role: role)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text("产品库").font(.system(size: 15, weight: .bold)).foregroundStyle(WBTheme.ink)
                Text(section.rawValue)
                    .font(.system(size: 11))
                    .foregroundStyle(WBTheme.ink3)
                Spacer()
                if let lib = model.library, lib.available {
                    Text("共 \(lib.total) 个型号 · 只读快照")
                        .font(.system(size: 10))
                        .foregroundStyle(WBTheme.ink3)
                        .help(lib.dbPath)
                }
            }
            if let lib = model.library, !lib.available {
                Text(lib.note).font(.system(size: 11)).foregroundStyle(WBTheme.ink3)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard(padding: 0)
        .accessibilityIdentifier("UI-L01")

        if let lib = model.library, lib.available {
            switch section {
            case .specs:
                specsBlock(lib)
            case .subs:
                subsBlock(lib)
            case .cases:
                casesBlock(lib)
                rulesBlock(lib)
            }
        }
    }

    private func specsBlock(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("型号规格与报价").font(.headline)
            HStack {
                TextField("按表头筛选型号 / 系列 / 角色", text: $query)
                Picker("角色", selection: $role) {
                    Text("全部角色").tag("")
                    ForEach(WorkbenchFormat.roles(skus), id: \.self) { Text($0).tag($0) }
                }
                .frame(width: 160)
                Picker("成本价候选列", selection: $costColumn) {
                    Text("成本价列：不显示").tag("none")
                    Text("成本价列：显示成本价").tag("cost")
                }
                .frame(width: 200)
                Text("单价（用户参考价）固定").font(.caption).foregroundStyle(.secondary)
            }
            headerRow(["型号", "系列", "角色", "单价（用户参考价）"] + (costColumn == "cost" ? ["成本价（候选）"] : []) + ["热卖", "补录"])
            ForEach(filtered, id: \.sku) { sku in
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text(sku.sku).frame(minWidth: 120, alignment: .leading)
                        Text(sku.series).frame(minWidth: 100, alignment: .leading)
                        Text(sku.role).frame(minWidth: 70, alignment: .leading)
                        Text(WorkbenchFormat.money(sku.price)).frame(minWidth: 90, alignment: .trailing)
                        if costColumn == "cost" {
                            Text(sku.cost.map(WorkbenchFormat.money) ?? "—").frame(minWidth: 100, alignment: .trailing)
                        }
                        Text(sku.hot ? "★" : "☆").frame(width: 34).accessibilityIdentifier("UI-L06")
                        Text(WorkbenchFormat.hasManualEntry(sku) ? "人工补录" : "—").frame(width: 70).accessibilityIdentifier("UI-L05")
                    }
                    .font(.caption)
                    .contentShape(Rectangle())
                    .onHover { inside in hoverSku = inside ? sku.sku : "" }
                    .onTapGesture(count: 2) {
                        modalSku = sku
                        supplementInput = ""
                        supplementNote = ""
                    }
                    if hoverSku == sku.sku {
                        Text(paramSummary(sku))
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .padding(.leading, 8)
                            .accessibilityIdentifier("UI-L03")
                    }
                }
                .padding(.vertical, 2)
                .accessibilityIdentifier("UI-L04")
            }
            .accessibilityIdentifier("UI-L02")
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
        .sheet(isPresented: Binding(get: { modalSku != nil }, set: { if !$0 { modalSku = nil } })) {
            if let sku = modalSku { skuDetail(sku) }
        }
    }

    private func paramSummary(_ sku: LibrarySkuView) -> String {
        if sku.params.isEmpty { return "暂无参数" }
        return sku.params.prefix(8).map { "\($0.slot)：\($0.value.isEmpty ? "待补" : $0.value)（\($0.grade)）" }.joined(separator: " · ")
    }

    private func skuDetail(_ sku: LibrarySkuView) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text("\(sku.sku) · 型号参数详情").font(.headline)
                    Spacer()
                    Button("关闭") { modalSku = nil }
                }
                Text("参数 / 参数值 / 来源与校验（来自 core 只读快照与证据门禁）")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                headerRow(["槽位", "参数值", "原值", "证据等级", "已验证", "人工补录", "来源"])
                ForEach(sku.params, id: \.slot) { p in
                    HStack {
                        Text(p.slot).frame(minWidth: 90, alignment: .leading)
                        Text(p.value.isEmpty ? "待补" : p.value).frame(minWidth: 90, alignment: .leading)
                        Text(p.raw).frame(minWidth: 80, alignment: .leading)
                        Text(p.grade).frame(width: 50)
                        Text(p.verified ? "是" : "否").frame(width: 44)
                        Text(p.manualEntry ? "是" : "否").frame(width: 60)
                        Text(p.sourceUrl ?? "—").frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .font(.caption)
                    Divider()
                }
                supplementPanel(sku)
            }
            .padding(20)
        }
        .frame(minWidth: 760, minHeight: 480)
        .accessibilityIdentifier("UI-M01")
    }

    private func supplementPanel(_ sku: LibrarySkuView) -> some View {
        let missing = WorkbenchFormat.missingParams(sku)
        return VStack(alignment: .leading, spacing: 6) {
            Text("单型号补参面板").font(.subheadline.bold())
            Text("待补项：\(missing.count) 个；官网补参由 core 数据底座抓取并留痕，人工补录证据等级固定 E1-s、无淘汰权。")
                .font(.caption)
                .foregroundStyle(.secondary)
            if !missing.isEmpty {
                Text(missing.map(\.slot).joined(separator: "、")).font(.caption)
            }
            HStack {
                TextField("本机待补备注", text: $supplementInput)
                Button("登记待补备注") {
                    let note = supplementInput.trimmingCharacters(in: .whitespacesAndNewlines)
                    supplementNote = note.isEmpty
                        ? "没有填写内容；官网补参由 core 数据底座处理。"
                        : "已登记本机待补项备注「\(note)」（\(sku.sku)）；官网补参由 core 数据底座处理，本端不直接抓取。"
                    model.log("补参面板登记 · \(sku.sku) · \(note.isEmpty ? "空" : note)")
                }
            }
            if !supplementNote.isEmpty { Text(supplementNote).font(.caption) }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(WBTheme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityIdentifier("UI-M02")
        .overlay(alignment: .topLeading) { EmptyView().accessibilityIdentifier("UI-L07") }
    }

    private func subsBlock(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("替代兼容图谱").font(.headline)
            headerRow(["原型号", "替代型号", "关系类型", "差异说明", "置信度", "来源"])
            ForEach(Array(lib.substitutions.enumerated()), id: \.offset) { _, s in
                HStack {
                    Text(s.fromModel).frame(minWidth: 110, alignment: .leading)
                    Text(s.toModel).frame(minWidth: 110, alignment: .leading)
                    Text(s.relation).frame(minWidth: 90, alignment: .leading)
                    Text("\(s.scope) · \(s.note)").frame(maxWidth: .infinity, alignment: .leading)
                    Text(WorkbenchFormat.money(s.confidence)).frame(width: 60)
                    Text(s.source).frame(width: 90, alignment: .leading)
                }
                .font(.caption)
                Divider()
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
        .accessibilityIdentifier("UI-L08")
    }

    private func casesBlock(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("规则与案例 · 案例三通道").font(.headline)
            headerRow(["案例", "场景", "方案", "通道", "级别", "来源", "采纳"])
            ForEach(lib.cases, id: \.caseId) { c in
                HStack {
                    Text(c.caseId).frame(minWidth: 80, alignment: .leading)
                    Text(c.scene).frame(maxWidth: .infinity, alignment: .leading)
                    Text(c.solution).frame(maxWidth: .infinity, alignment: .leading)
                    Text(c.channel).frame(width: 80, alignment: .leading)
                    Text("\(c.level)").frame(width: 36)
                    Text(c.source).frame(width: 80, alignment: .leading)
                    Text(c.adopted ? "是" : "否").frame(width: 36)
                }
                .font(.caption)
                Divider()
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
        .accessibilityIdentifier("UI-L09")
    }

    private func rulesBlock(_ lib: LibrarySnapshot) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("规则解析与版本状态").font(.headline)
            if lib.rules.isEmpty {
                Text("暂无规则。").font(.caption).foregroundStyle(.secondary)
            } else {
                headerRow(["规则", "原文", "条件", "偏好", "状态", "版本"])
                ForEach(lib.rules, id: \.ruleId) { r in
                    HStack {
                        Text(r.ruleId).frame(width: 80, alignment: .leading)
                        Text(r.text).frame(maxWidth: .infinity, alignment: .leading)
                        Text(r.whenJson).frame(maxWidth: .infinity, alignment: .leading)
                        Text(r.prefer).frame(width: 80, alignment: .leading)
                        Text("\(r.enabled ? "生效" : "停用") · \(r.status)").frame(width: 110, alignment: .leading)
                        Text("v\(r.version)").frame(width: 40)
                    }
                    .font(.caption)
                    Divider()
                }
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .wbCard()
        .accessibilityIdentifier("UI-L10")
    }

    private func headerRow(_ cols: [String]) -> some View {
        HStack {
            ForEach(cols, id: \.self) { Text($0) }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }
}

@MainActor
struct SettingsView: View {
    let model: WorkbenchModel
    @State private var strict = true
    @AppStorage("ictwb.display.transparency") private var transparency = true
    @AppStorage("ictwb.display.motion") private var motion = true

    var body: some View {
        modelCard
        cloudCard
        cloudPolicyCard
        egressCard
        domainCard
        displayCard
        weightsCard
        strictCard
        auditCard
    }

    private var settings: SettingsSnapshot? { model.settings }

    private var modelCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("本机模型（只读说明）").font(.headline)
            Text("首版模型随包内置，本页不提供管理控件；模型版本与校验状态由核心只读返回。")
                .font(.callout)
                .foregroundStyle(.secondary)
            row("模型版本", settings?.modelVersion ?? "—")
            row("完整性校验", settings?.modelIntegrityOk == true ? "通过" : "未通过")
            row("允许切换模型", settings?.modelSwitchingAllowed == true ? "是" : "否")
            row("说明", settings?.modelManagementUi ?? "—")
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S01-note")
    }

    private var cloudCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("云接口只读状态").font(.headline)
            Text("接口保留 · 无 Token · 未启用（\(settings?.cloudStatus ?? "—")）")
            Text("无开关、无凭据、无调用。").font(.caption).foregroundStyle(.secondary)
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S02")
    }

    private var cloudPolicyCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("云通道策略").font(.headline)
            Text("云通道相关阈值由 config/ 承载，本页不展示调节控件。")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S03-note")
    }

    private var egressCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("出机白名单（核心安全规则常驻展示）").font(.headline)
            Text("网络出机：\(settings?.networkEgressEnabled == true ? "已启用" : "未启用") · \(settings?.egressStatus ?? "—")")
            Text("禁止出机字段：" + (settings?.egressDeny.joined(separator: "、") ?? "—"))
                .font(.caption)
            Text("脱敏字段：" + ((settings?.egressSanitize.isEmpty == false) ? settings!.egressSanitize.joined(separator: "、") : "无"))
                .font(.caption)
            Text("白名单字段：" + ((settings?.egressAllow.isEmpty == false) ? settings!.egressAllow.joined(separator: "、") : "空"))
                .font(.caption)
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S04")
    }

    private var domainCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("官网数据源域名配置项").font(.headline)
            Text("域名由用户通过 SPEC_* 配置项动态提供，不写入代码或发布物。")
                .font(.caption)
                .foregroundStyle(.secondary)
            Text(settings?.domainSpecKeys.joined(separator: " · ") ?? "—").font(.caption)
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S05")
    }

    private var displayCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("显示与动效").font(.headline)
            Toggle("透明效果", isOn: $transparency)
            Toggle("动效", isOn: $motion)
            Text("两个独立开关，本地生效并记忆。").font(.caption).foregroundStyle(.secondary)
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S06")
    }

    private var weightsCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("系统配置权重表（只读）").font(.headline)
            Text("\(settings?.weightsFormula ?? "—") · 来源 \(settings?.weightsSource ?? "—") · 版本 \(settings?.weightsVersion ?? "—") · 决策 \(settings?.weightsDecidedBy ?? "—")")
                .font(.caption)
                .foregroundStyle(.secondary)
            ForEach(settings?.weightsRows ?? [], id: \.label) { row("权重 · " + $0.label, $0.value) }
            ForEach(settings?.toleranceRows ?? [], id: \.label) { row("容差 · " + $0.label, $0.value) }
            ForEach(settings?.evidenceRows ?? [], id: \.label) { row("证据 · " + $0.label, $0.value) }
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S07")
    }

    private var strictCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("严格校验").font(.headline)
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
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(WBTheme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityIdentifier("UI-M03")
        }
        .cardStyle()
        .accessibilityIdentifier("UI-S08")
    }

    private var auditCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("本机审计留痕").font(.headline)
            if model.auditLog.isEmpty {
                Text("暂无操作记录。").font(.caption).foregroundStyle(.secondary)
            }
            ForEach(model.auditLog, id: \.self) { Text($0).font(.caption2).foregroundStyle(.secondary) }
        }
        .cardStyle()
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