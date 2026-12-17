import Foundation
import Testing
@testable import ICTWorkBenchKit
import ICTWorkBenchFFI

@Suite("P-01 跨绑定一致性")
struct CrossBindingTests {
    @Test("跨绑定探针版本与指纹确定且只含中性字段")
    func crossBindingProbeIsStable() {
        let input = "办公楼需要2台24个千兆电口接入交换机"
        let a = crossBindingProbe(text: input)
        let b = crossBindingProbe(text: input)
        #expect(a == b)
        let data = a.data(using: .utf8)!
        let obj = try! JSONSerialization.jsonObject(with: data) as! [String: Any]
        #expect(obj["status"] as? String == "parsed")
        #expect(obj["tiers"] as? Int == 3)
        #expect((obj["plan_sha256"] as? String)?.isEmpty == false)
        #expect(obj["model_version"] as? String == "builtin-normalizer-v1")
        #expect(!a.contains("MODEL-"))
        print("CROSS_BINDING \(a)")
    }
}
