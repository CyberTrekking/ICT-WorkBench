import Foundation
import Observation
import ICTWorkBenchFFI

/// 只保存 core 返回的只读状态，不做任何业务判断。
@MainActor
@Observable
public final class EngineStatusModel {
    public private(set) var status: EngineStatus?

    public init() {}

    public func load() {
        status = engineStatus()
    }
}