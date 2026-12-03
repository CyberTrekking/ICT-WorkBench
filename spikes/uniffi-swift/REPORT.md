# UniFFI → Swift spike 报告

- 结论：**PASS**（≥100 KB 往返逐字一致）
- 载荷：200 条 `DemandItem`；Rust `serde_json` **135928** 字节；Swift `Codable` 镜像 **135428** 字节
- 校验和：Rust `cd976587c3260af8` = Swift `cd976587c3260af8`
- 命令：`cargo test`（6/6）、`xcodebuild test -scheme SpikeKit -destination 'platform=macOS'`（6/6，`TEST SUCCEEDED`）
- 明细与未覆盖项：`reports/m0-spike-result.md`
