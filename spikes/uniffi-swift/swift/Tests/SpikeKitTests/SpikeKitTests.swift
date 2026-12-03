import XCTest
@testable import SpikeFFI

/// 契约要求的 Swift 侧字符串枚举（type-mapping.yaml::SkuRole）。
enum ContractSkuRole: String, CaseIterable, Sendable {
    case finished, accessory, license, subassembly, bundle, cable, unknown
}

/// 契约要求的 Swift 侧错误码（error-codes.yaml::required_codes）。
enum ContractErrorCode: String, Sendable {
    case e0 = "E0"
    case e1 = "E1"
    case e1s = "E1s"
    case e2 = "E2"
    case e3 = "E3"
    case eNoHeadTable = "E_NO_HEAD_TABLE"
}

extension DemandItem: Identifiable {}

/// UI 层实际会用的 Codable 镜像（生成类型本身不是 Codable）。
struct DemandItemDTO: Codable {
    let id: String
    let text: String
    let slots: [SlotDTO]
    let attachments: [AttachmentDTO]

    init(_ item: DemandItem) {
        self.id = item.id
        self.text = item.text
        self.slots = item.slots.map { SlotDTO(slotId: $0.slotId, value: $0.value, source: $0.source) }
        self.attachments = item.attachments.map {
            AttachmentDTO(fileName: $0.fileName, mime: $0.mime, size: $0.size)
        }
    }

    struct SlotDTO: Codable {
        let slotId: String
        let value: String
        let source: String
    }

    struct AttachmentDTO: Codable {
        let fileName: String
        let mime: String
        let size: UInt64
    }
}

final class SpikeKitTests: XCTestCase {
    func testPayloadOf200ItemsIsAtLeast100KB() throws {
        let items = generateDemands(count: 200)
        let data = try JSONEncoder().encode(items.map(DemandItemDTO.init))
        XCTAssertGreaterThanOrEqual(data.count, 102_400, "200 条仅 \(data.count) 字节")
        print("SPIKE_BYTES_SWIFT=\(data.count)")
    }

    func testChecksumSurvivesRoundTrip() {
        let items = generateDemands(count: 200)
        XCTAssertEqual(checksum(items: items), checksum(items: echoDemands(items: items)))
    }

    func testKnownVectorMatchesRustAndTS() {
        XCTAssertEqual(checksum(items: generateDemands(count: 3)), "9214d2dcb76e0f57")
        XCTAssertEqual(checksum(items: generateDemands(count: 200)), "cd976587c3260af8")
    }

    func testUTF8NotRewritten() {
        let items = generateDemands(count: 3)
        XCTAssertTrue(items[0].text.contains("🚀"))
        XCTAssertTrue(items[0].text.contains("接入层"))
        XCTAssertEqual(items[0].id, "item-00000")
        XCTAssertEqual(items[0].slots.count, 1)
        XCTAssertEqual(items[0].attachments.count, 0)
    }

    func testSkuRoleStringCodesMatchContract() {
        XCTAssertEqual(
            skuRoleCodes(),
            ["finished", "accessory", "license", "subassembly", "bundle", "cable", "unknown"]
        )
        XCTAssertEqual(skuRoleCodes(), ContractSkuRole.allCases.map(\.rawValue))
        XCTAssertEqual(ContractSkuRole.allCases.count, 7)
    }

    func testErrorCodeStringCodesMatchContract() {
        XCTAssertEqual(
            errorCodeCodes(),
            ["E0", "E1", "E1s", "E2", "E3", "E_NO_HEAD_TABLE"]
        )
        XCTAssertEqual(ContractErrorCode.eNoHeadTable.rawValue, "E_NO_HEAD_TABLE")
        XCTAssertEqual(errorCodeCode(code: .eNoHeadTable), "E_NO_HEAD_TABLE")
        XCTAssertEqual(errorCodeCode(code: .e1s), "E1s")
    }
}
