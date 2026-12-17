import Foundation
import Testing
@testable import ICTWorkBenchKit
import ICTWorkBenchFFI

@MainActor
@Suite("工作台只读模型")
struct WorkbenchTests {
    @Test("设置快照来自 core 且模型只读")
    func settingsSnapshotReadsCore() {
        let model = WorkbenchModel()
        model.loadSettings()
        let settings = model.settings
        #expect(settings != nil)
        #expect(settings?.productName.contains("WorkBench") == true)
        #expect(settings?.modelVersion.contains("builtin") == true)
        #expect(settings?.modelIntegrityOk == true)
        #expect(settings?.modelSwitchingAllowed == false)
        #expect(settings?.networkEgressEnabled == false)
        #expect(settings?.weightsFormula.contains("coverage") == true)
        #expect((settings?.weightsRows.count ?? 0) >= 6)
        #expect(settings?.askMaxQuestions ?? 0 >= 1)
        #expect(settings?.modelManagementUi.contains("removed") == true)
    }

    @Test("产品库只读快照可用且参数齐全")
    func librarySnapshotReadsLocalDb() {
        let model = WorkbenchModel()
        model.loadLibrary()
        let lib = model.library
        #expect(lib != nil)
        #expect(lib?.available == true)
        #expect((lib?.total ?? 0) > 0)
        #expect(lib?.skus.count == Int(lib?.total ?? 0))
        #expect(lib?.substitutions.isEmpty == false)
        #expect(lib?.cases.isEmpty == false)
    }

    @Test("三档方案由 core 解析生成")
    func planPreviewRunsCoreTiers() {
        let model = WorkbenchModel()
        model.runPlan(text: "办公楼需要2台24个千兆电口接入交换机")
        let plan = model.plan
        #expect(plan?.status == "parsed")
        #expect(plan?.tiers.count == 3)
        #expect(plan?.tiers.allSatisfy { !$0.rows.isEmpty && $0.totalPrice > 0 } == true)
        #expect((plan?.notices.count ?? 0) > 0)
        #expect(model.auditLog.count == 1)
    }

    @Test("对外报价导出走 core 双视图并留本地审计")
    func exportWritesExternalCsv() throws {
        let model = WorkbenchModel()
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("ictwb-swift-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let target = dir.appendingPathComponent("plan-economy-external.csv")
        model.export(text: "办公楼需要2台24个千兆电口接入交换机", tier: "economy", path: target.path)
        #expect(model.exportMessage.contains("已按对外白名单导出"))
        let content = try String(contentsOf: target, encoding: .utf8)
        #expect(content.contains("单价") && content.contains("偏离说明") && content.contains("找谁要"))
        #expect(!content.contains("成本价"))
    }

    @Test("严格校验与展示辅助")
    func strictValidationAndFormatting() {
        let model = WorkbenchModel()
        model.runStrictValidation()
        #expect(model.validateMessage.contains("严格校验通过"))
        #expect(WorkbenchFormat.statusLabel("parsed") == "已解析")
        #expect(WorkbenchFormat.exportTargetName("economy") == "ictwb-economy-external.csv")
        #expect(WorkbenchFormat.money(12.5) == "12.50")
        let skus = [
            LibrarySkuView(sku: "A-1", series: "S1", role: "finished", price: 1, cost: nil, hot: false, note: "", params: [
                LibraryParamView(slot: "a", value: "1", raw: "1", grade: "E1", verified: true, manualEntry: false, sourceUrl: nil),
                LibraryParamView(slot: "b", value: "", raw: "", grade: "E1-s", verified: false, manualEntry: true, sourceUrl: nil),
            ])
        ]
        #expect(WorkbenchFormat.filterSkus(skus, query: "a-1", role: "").count == 1)
        #expect(WorkbenchFormat.filterSkus(skus, query: "", role: "license").isEmpty)
        #expect(WorkbenchFormat.missingParams(skus[0]).map(\.slot) == ["b"])
        #expect(WorkbenchFormat.hasManualEntry(skus[0]) == true)
    }
}
