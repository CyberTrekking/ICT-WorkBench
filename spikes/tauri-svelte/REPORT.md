# Tauri → Svelte spike 报告

- 结论：**PASS**（≥100 KB 载荷与校验和一致）；IPC 运行时未实测
- 载荷：200 条 `DemandItem`；Rust `serde_json` **135928** 字节；TS `JSON.stringify` **135928** 字节
- 校验和：Rust `cd976587c3260af8` = TS `cd976587c3260af8`
- 命令：`cargo test`（spike-core 4/4、src-tauri 2/2）、`pnpm test`（4/4）
- 明细与未覆盖项：`reports/m0-spike-result.md`
