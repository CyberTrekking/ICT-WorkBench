import Foundation
import Observation
import ICTWorkBenchFFI

/// 设置 / 产品库 / 方案预览的只读模型。壳层只保存 core 返回值，不做业务判断。
@MainActor
@Observable
public final class WorkbenchModel {
    public private(set) var settings: SettingsSnapshot?
    public private(set) var library: LibrarySnapshot?
    public private(set) var plan: PlanPreviewView?
    public private(set) var lastPlanText: String = ""
    public private(set) var lastBroadbandRates: [String] = []
    public private(set) var lastLeasedRates: [String] = []
    public private(set) var lastRefinementJSON: String = ""
    public var selectedTier: String = "balanced"
    public private(set) var auditLog: [String] = []
    public private(set) var exportMessage: String = ""
    public private(set) var validateMessage: String = ""

    public init() {}

    public func loadSettings() {
        settings = settingsSnapshot()
    }

    public func loadLibrary() {
        library = librarySnapshot()
    }

    /// 官网全部参数：原样只读展示，不参与选型与证据门禁。
    public func officialParamsFor(_ sku: String) -> [OfficialParamView] {
        officialParams(sku: sku)
    }

    public func loadAll() {
        loadSettings()
        loadLibrary()
    }

    public func runPlan(
        text: String,
        broadbandRates: [String] = [],
        leasedRates: [String] = [],
        refinementJSON: String = ""
    ) {
        lastPlanText = text
        lastBroadbandRates = broadbandRates
        lastLeasedRates = leasedRates
        lastRefinementJSON = refinementJSON
        plan = planPreviewWithRefinement(
            text: text,
            broadbandRates: broadbandRates,
            leasedRates: leasedRates,
            refinementJson: refinementJSON
        )
        log("生成三档方案 · 档位数 \(plan?.tiers.count ?? 0)")
    }

    public func log(_ detail: String) {
        let formatter = ISO8601DateFormatter()
        auditLog.append("\(formatter.string(from: Date())) · \(detail)")
    }

    public func confirm(tier: String, row: PlanRowView, on: Bool) {
        log("\(on ? "人工确认" : "取消确认") · \(tier) · \(row.layer) · \(row.sku) × \(row.qty)")
    }

    public func changeModel(tier: String, row: PlanRowView, to sku: String) {
        log("人工改型号 · \(tier) · \(row.layer) · \(row.sku) → \(sku)（待 core 复核）")
    }

    public func addCaseExperience(tier: PlanTierView) {
        log("加入案例经验 · \(tier.label) · \(tier.rows.count) 行（本机留痕）")
    }

    public func export(text: String, tier: String, path: String, logPath: Bool = true) {
        let raw = exportPlanCsvWithRefinement(
            text: text,
            tierKey: tier,
            path: path,
            broadbandRates: lastBroadbandRates,
            leasedRates: lastLeasedRates,
            refinementJson: lastRefinementJSON
        )
        if let data = raw.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let ok = obj["ok"] as? Bool, ok {
                exportMessage = "已按对外白名单导出：\(obj["path"] as? String ?? path)"
                if logPath {
                    log("导出对外报价 · \(tier) → \(path)")
                }
                return
            }
            exportMessage = "导出未完成：\(obj["error"] as? String ?? "未知原因")"
        } else {
            exportMessage = "导出返回无法解析"
        }
    }

    public func runStrictValidation() {
        loadSettings()
        if settings?.modelIntegrityOk == true {
            validateMessage = "严格校验通过：内置本地模型完整可用，无需回落。"
        } else {
            validateMessage = "严格校验失败：已回落内置最小模型并记录本机审计。"
            log("严格校验失败 · 回落内置最小模型")
        }
    }
}

/// 展示层纯格式化辅助，不做解析、选型或打分。
public enum WorkbenchFormat {
    public static func money(_ value: Double) -> String {
        String(format: "%.2f", value)
    }

    public static func statusLabel(_ status: String) -> String {
        switch status {
        case "parsed": "已解析"
        case "normalized": "归一化后解析"
        case "refused": "未解析"
        case "error": "调用失败"
        default: status
        }
    }

    public static func exportTargetName(_ tier: String) -> String {
        "ictwb-\(tier)-external.csv"
    }

    public static func filterSkus(_ skus: [LibrarySkuView], query: String, role: String) -> [LibrarySkuView] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return skus.filter { s in
            if !role.isEmpty && s.role != role { return false }
            if q.isEmpty { return true }
            return [s.sku, s.series, s.role, s.note].contains { $0.lowercased().contains(q) }
        }
    }

    public static func roles(_ skus: [LibrarySkuView]) -> [String] {
        Array(Set(skus.map(\.role))).sorted()
    }

    public static func missingParams(_ sku: LibrarySkuView) -> [LibraryParamView] {
        sku.params.filter { $0.value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }

    public static func hasManualEntry(_ sku: LibrarySkuView) -> Bool {
        sku.params.contains { $0.manualEntry }
    }
}
