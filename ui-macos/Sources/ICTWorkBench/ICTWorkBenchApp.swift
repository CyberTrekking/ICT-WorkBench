import SwiftUI

@main
struct ICTWorkBenchApp: App {
    var body: some Scene {
        WindowGroup("ICT WorkBench") {
            ContentView()
        }
        .defaultSize(width: 1280, height: 760)
        .windowStyle(.hiddenTitleBar)
    }
}