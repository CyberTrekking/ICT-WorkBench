import SwiftUI
import ICTWorkBenchFFI
import ICTWorkBenchKit

@MainActor
struct ContentView: View {
    @State private var model = EngineStatusModel()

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
                }
                .padding(24)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .navigationTitle("核心状态")
        }
        .task {
            model.load()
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