import Testing
import ICTWorkBenchFFI
import ICTWorkBenchKit

@Suite("M5 文本需求解析垂直切片")
struct DemandPreviewTests {
    @Test @MainActor
    func ruleParserReadsRealCoreDemand() {
        let preview = parseDemandPreview(text: "办公楼需要2台24个千兆电口接入交换机")
        #expect(preview.status == "parsed")
        #expect(preview.normalizationLine == nil)
        #expect(preview.human.contains("按层清单"))
        #expect(preview.lines.count == 1)
        let line = preview.lines[0]
        #expect(line.`class` == "switch")
        #expect(line.qty == 2)
        #expect(line.hard.count == 1)
        #expect(line.hard[0].slot == "copper_gige_ports")
        #expect(line.hard[0].comparator == "at_least")
        #expect(line.hard[0].value == "24")
    }

    @Test @MainActor
    func builtinNormalizerTraceIsVisible() {
        let preview = parseDemandPreview(text: "麻烦帮忙办公楼需要两台廿四个网线插口接入交换器，谢谢")
        #expect(preview.status == "normalized")
        #expect(preview.normalizationLine?.contains("结果=已采用") == true)
        #expect(preview.lines.count == 1)
        #expect(preview.lines[0].hard[0].slot == "copper_ports")
    }

    @Test @MainActor
    func refusalDoesNotInventLines() {
        let preview = parseDemandPreview(text: "交换机6台")
        #expect(preview.status == "refused")
        #expect(preview.lines.isEmpty)
        #expect(preview.error?.isEmpty == false)
        #expect(preview.normalizationLine?.contains("结果=回退") == true)
    }

    @Test @MainActor
    func modelLoadsTheSameCorePreview() {
        let model = DemandPreviewModel()
        #expect(model.preview == nil)
        model.parse(text: "办公楼需要2台24个千兆电口接入交换机")
        #expect(model.preview == parseDemandPreview(text: "办公楼需要2台24个千兆电口接入交换机"))
    }
}
