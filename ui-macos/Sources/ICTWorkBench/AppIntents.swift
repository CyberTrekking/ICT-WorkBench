import AppIntents

/// 系统级入口：从聚焦搜索 / 快捷指令打开 ICT WorkBench 工作台。
struct OpenWorkbenchIntent: AppIntent {
    static let title: LocalizedStringResource = "打开 ICT WorkBench"
    static let description = IntentDescription("打开 ICT WorkBench 配单工作台。")
    static let openAppWhenRun = true

    func perform() async throws -> some IntentResult {
        .result()
    }
}

struct WorkbenchShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: OpenWorkbenchIntent(),
            phrases: ["用 \(.applicationName) 打开配单"],
            shortTitle: "打开工作台",
            systemImageName: "square.grid.2x2"
        )
    }
}