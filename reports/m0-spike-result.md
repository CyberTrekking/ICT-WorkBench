# M0 DoD⑤ 跨语言 spike 实测结果（2026-12-03）

> 本报告只记录**实测**：命令、字节数、校验和、退出码。未跑过的项在「未覆盖」里明列，不写成通过。
> 锁定版本：`uniffi 0.33.0` / `tauri 2.13.0`（`tauri-build 2.8.0` 由 cargo 解析）/ `svelte 5.60.0` / `vite 8.4.1`；`rustc 1.100.1`、Xcode 27.2、node v22.23.2。

## 实测表

| 端 | 载荷条数 | 序列化字节数 | Swift/TS 校验和 | Rust 校验和 | 一致 | 命令 | 退出码 |
|---|---|---|---|---|---|---|---|
| UniFFI→Swift | 200 | 135,428（Swift Codable 镜像） | `cd976587c3260af8` | `cd976587c3260af8` | 是 | `xcodebuild test -scheme SpikeKit -destination 'platform=macOS'` | 0（`** TEST SUCCEEDED **`，6/6） |
| Tauri→Svelte | 200 | 135,928（`JSON.stringify` UTF-8 字节） | `cd976587c3260af8` | `cd976587c3260af8` | 是 | `pnpm test` | 0（4/4） |
| Rust 侧基准 | 200 | 135,928（`serde_json`） | — | `cd976587c3260af8` | — | `cargo run --example measure` | 0 |

已知向量（三端写死同一期望值，任一端算法写错即红）：`generate(3)` → `9214d2dcb76e0f57`；`generate(200)` → `cd976587c3260af8`。

## 每次运行的明细

```
# Rust（UniFFI 侧）
cd spikes/uniffi-swift && cargo test --offline
→ 6 passed; 0 failed

cd spikes/uniffi-swift && cargo run --offline --example measure
→ count=3 bytes=1448 checksum=9214d2dcb76e0f57
→ count=200 bytes=135928 checksum=cd976587c3260af8

# Swift（经 Xcode scheme）
cd spikes/uniffi-swift/swift && xcodebuild test -scheme SpikeKit -destination 'platform=macOS'
→ Executed 6 tests, with 0 failures；SPIKE_BYTES_SWIFT=135428；** TEST SUCCEEDED **

# Tauri Rust 侧
cd spikes/tauri-svelte/spike-core && cargo test --offline   → 4 passed
cd spikes/tauri-svelte/src-tauri && cargo test --offline    → 2 passed

# Svelte 侧
cd spikes/tauri-svelte && pnpm test
→ Tests 4 passed；SPIKE_BYTES_TS=135928
```

Swift 的 135,428 与 Rust/TS 的 135,928 相差 500 字节，原因是 Swift 侧用 UI 层 `Codable` 镜像（camelCase 字段名 `slotId`/`fileName`）编码，Rust/TS 用 serde 的 snake_case。**校验和用的是字段内容与计数，不依赖键名**，所以三端仍逐字相等；字节数差异已在表里如实并列，不取平均、不声称相等。

## 实测发现：枚举不能直接跨 UniFFI

`uniffi 0.33.0` 生成的 Swift 枚举按**序号** Lower/Lift（生成代码里是 `case 1: return .e0`），没有 `String` rawValue、也不是 `CaseIterable`。这与 `contracts/type-mapping.yaml` 的「字符串枚举 / 禁用数值序号」直接冲突：一旦在中间插入一个变体，旧二进制会把序号解释成另一个语义。

处置（不改契约定义）：**枚举不跨 FFI**，跨边界统一走字符串码。
- Rust 侧保留 `SkuRole` / `ErrorCode` 枚举，并导出 `sku_role_codes()` / `error_code_codes()` / `sku_role_code(_:)` / `error_code_code(_:)`，返回契约字面量。
- Swift / TS 各自声明契约要求的 `String` 枚举（Swift 侧 `ContractSkuRole: String, CaseIterable`，TS 侧联合类型），与 Rust 返回的码逐字比对。
- `DemandItem` 的 `Identifiable` / `Sendable` 由 UI 层 `extension` 补上；生成的 FFI 结构体是普通值类型。

这条必须在 M5 接线时沿用：**任何新枚举都不得以 uniffi 默认枚举形态过边界**。

## 未覆盖（不构成通过）

- **Tauri IPC 运行时未实测**：`invoke` 需要跑起 GUI 应用，本 spike 只验证到「命令注册 + 同一算法 + 同字节载荷」。IPC 序列化层（serde→JSON）与 Svelte 侧 `invoke` 调用未执行。
- 真实 `core/` 模块未接入：spike 的 `spike-core` 与 `ictwb-spike-uniffi` 都是类型复制，M5 才替换。
- 错误路径未实测：`ErrorCode` 作为 `Result::Err` 的 Swift `throws` 形状、Tauri 错误通道。
- 并发 / 取消 / 大对象分块未测。
- `xcodebuild` 走的是 SwiftPM 包的自动 scheme（`xcodebuild -list` 可见 `SpikeKit`），**没有手写 `.xcodeproj`**；Xcode 能打开该包并跑同一 scheme，但工程文件本身不存在。

## 附注

- `pnpm install` 因 pnpm 的依赖构建策略对 `esbuild` 打印 `ERR_PNPM_IGNORED_BUILDS`；`.npmrc` 已设 `strict-dep-builds=false`，测试不依赖该构建脚本，`pnpm test` 正常。
- 主 workspace 已 `exclude` 三个 spike 包；`cargo test --workspace --offline` 仍为 34 个 `test result: ok`、0 个 `FAILED`。
