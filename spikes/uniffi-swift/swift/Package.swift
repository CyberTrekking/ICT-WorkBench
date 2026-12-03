// swift-tools-version: 6.0
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent().path
let rustLibDir = packageDir + "/../target/debug"

let package = Package(
    name: "SpikeKit",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "SpikeFFI", targets: ["SpikeFFI"]),
    ],
    targets: [
        // 生成的 C 头 + modulemap；模块名必须与 uniffi 生成的 import 一致。
        .target(name: "ictwb_spike_uniffiFFI", path: "Sources/ictwb_spike_uniffiFFI"),
        .target(
            name: "SpikeFFI",
            dependencies: ["ictwb_spike_uniffiFFI"],
            path: "Sources/SpikeFFI",
            linkerSettings: [
                .unsafeFlags(["-L", rustLibDir, "-lictwb_spike_uniffi"]),
            ]
        ),
        .testTarget(
            name: "SpikeKitTests",
            dependencies: ["SpikeFFI"],
            path: "Tests/SpikeKitTests"
        ),
    ]
)
