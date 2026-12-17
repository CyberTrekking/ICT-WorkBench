import SwiftUI
import ICTWorkBenchFFI
import ICTWorkBenchKit

@MainActor
struct ContentView: View {
    @State private var model = EngineStatusModel()
    @State private var previewModel = DemandPreviewModel()
    @State private var draft = ""

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    Text("ICT WorkBench")
                        .font(.largeTitle.bold())

                    if let status = model.status {
                        statusCard(status)
                    } else {
                        Text("未读取到核心状态")
                            .foregroundStyle(.secondary)
                    }

                    demandPreviewSection
                }
                .padding(24)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .navigationTitle("需求解析预览")
        }
        .task {
            model.load()
        }
    }

    private var demandPreviewSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("文本需求解析（只读）")
                .font(.headline)
            Text("输入需求文本后交给核心解析；本页只展示核心返回的清单与结构化槽位。")
                .font(.callout)
                .foregroundStyle(.secondary)
            TextEditor(text: $draft)
                .font(.body)
                .frame(minHeight: 96)
                .padding(8)
                .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
            Button("解析需求") {
                previewModel.parse(text: draft)
            }
            .buttonStyle(.borderedProminent)

            if let preview = previewModel.preview {
                previewCard(preview)
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
    }

    private func previewCard(_ preview: DemandPreview) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            row("状态", statusLabel(preview.status))
            if let line = preview.normalizationLine {
                Text(line)
                    .font(.caption)
                    .textSelection(.enabled)
            }
            Text(preview.human)
                .font(.callout)
                .textSelection(.enabled)

            if !preview.lines.isEmpty {
                Text("结构化层")
                    .font(.subheadline.bold())
                ForEach(Array(preview.lines.enumerated()), id: \.offset) { _, line in
                    VStack(alignment: .leading, spacing: 4) {
                        Text("\(line.label) · \(line.`class`.isEmpty ? "—" : line.`class`) · \(line.qty) 台")
                            .font(.callout.bold())
                        ForEach(Array(line.hard.enumerated()), id: \.offset) { _, item in
                            Text("硬约束：" + constraintLabel(item))
                                .font(.caption)
                        }
                        ForEach(Array(line.expect.enumerated()), id: \.offset) { _, item in
                            Text("期望：" + constraintLabel(item))
                                .font(.caption)
                        }
                        if let basis = line.portBasis, !basis.isEmpty {
                            Text("口径：\(basis)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.thinMaterial, in: RoundedRectangle(cornerRadius: 10))
                }
            }
            if !preview.parseNotes.isEmpty {
                Text("提示：" + preview.parseNotes.joined(separator: "；"))
                    .font(.caption)
            }
            if !preview.outOfScope.isEmpty {
                Text("不属本报价范围：" + preview.outOfScope.joined(separator: "；"))
                    .font(.caption)
            }
            if !preview.beyondCapacity.isEmpty {
                Text("超出产品库能力：" + preview.beyondCapacity.joined(separator: "；"))
                    .font(.caption)
            }
            if let error = preview.error {
                Text("核心说明：\(error)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func statusLabel(_ status: String) -> String {
        switch status {
        case "parsed": "已解析"
        case "normalized": "归一化后解析"
        case "refused": "未解析"
        default: status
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

    private func statusCard(_ status: EngineStatus) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("核心已连接")
                .font(.headline)
            row("已登记槽位", "\(status.registeredSlots)")
            row("可判定槽位", "\(status.judgeableSlots)")
            row("证据等级", status.evidenceGrades.joined(separator: " · "))
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
    }

    private func row(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(label)
                .foregroundStyle(.secondary)
            Spacer()
            Text(value)
                .monospacedDigit()
        }
    }
}

#Preview {
    ContentView()
}
