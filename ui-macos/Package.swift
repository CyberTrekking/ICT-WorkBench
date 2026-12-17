// swift-tools-version: 6.0
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent().path
let rustLibDir = packageDir + "/../target/debug"

let package = Package(
    name: "ICTWorkBench",
    platforms: [.macOS(.v15)],
    products: [
        .library(name: "ICTWorkBenchKit", targets: ["ICTWorkBenchKit"]),
        .executable(name: "ICTWorkBench", targets: ["ICTWorkBench"]),
    ],
    targets: [
        // UniFFI 生成的 C 头与 modulemap；模块名必须与生成的 Swift import 一致。
        .target(
            name: "ictwb_ffiFFI",
            path: "Sources/ictwb_ffiFFI",
            publicHeadersPath: "include"
        ),
        .target(
            name: "ICTWorkBenchFFI",
            dependencies: ["ictwb_ffiFFI"],
            path: "Sources/ICTWorkBenchFFI",
            linkerSettings: [
                .unsafeFlags(["-L", rustLibDir, "-lictwb_ffi"]),
            ]
        ),
        .target(
            name: "ICTWorkBenchKit",
            dependencies: ["ICTWorkBenchFFI"],
            path: "Sources/ICTWorkBenchKit"
        ),
        .executableTarget(
            name: "ICTWorkBench",
            dependencies: ["ICTWorkBenchKit"],
            path: "Sources/ICTWorkBench"
        ),
        .testTarget(
            name: "ICTWorkBenchTests",
            dependencies: ["ICTWorkBenchKit", "ICTWorkBenchFFI"],
            path: "Tests/ICTWorkBenchTests"
        ),
    ]
)