import Testing
import ICTWorkBenchFFI
import ICTWorkBenchKit

@Suite("M5 核心只读垂直切片")
struct EngineStatusTests {
    @Test @MainActor
    func engineStatusReadsRealCore() {
        let status = engineStatus()
        #expect(status.productName == "ICT WorkBench")
        #expect(status.registeredSlots == 37)
        #expect(status.judgeableSlots == 36)
        #expect(status.evidenceGrades == ["E0", "E1", "E1-s", "E2", "E3"])
    }

    @Test @MainActor
    func modelLoadsTheSameCoreStatus() {
        let model = EngineStatusModel()
        #expect(model.status == nil)
        model.load()
        #expect(model.status == engineStatus())
    }
}