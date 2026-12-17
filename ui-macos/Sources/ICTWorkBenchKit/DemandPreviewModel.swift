import Foundation
import Observation
import ICTWorkBenchFFI

/// 只保存 core 返回的文本需求解析预览，不复制任何解析、选型或打分规则。
@MainActor
@Observable
public final class DemandPreviewModel {
    public private(set) var preview: DemandPreview?

    public init() {}

    public func parse(text: String) {
        preview = parseDemandPreview(text: text)
    }
}
