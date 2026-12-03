# 工具链实测与依赖安装记录（2026-12-03）

> 事实层记录，非总档现行条款。总档 3.12 要求「M0 官方源复核 + 本机实测」后写入 `contracts/tech-baseline.yaml`；本文件是实测原始记录，尚未按 1.3/1.8 并入总档。

## 一、关键勘误：Rust 并非「未安装」

总档附录 A（L815）、D.1（L940）、D.5 第1行（L952）、3.12（L334）多处记载「`rustc` / `cargo` / `rustup` 未安装」。**本机实测证伪**：

- `~/.cargo/bin/rustup`（11.4 MB）与 `~/.rustup/toolchains/stable-aarch64-apple-darwin/` 均存在，安装时间 2026-11-29。
- 根因：`~/.cargo/bin` **未进入 shell 的 PATH**。原 `.zshrc`（10 行）只配置了 pnpm，无 Rust PATH。
- 影响：所有 `rustc -V` / `cargo -V` 命令报 `command not found`，导致 D.5 完成判据误判、M0 跨语言 spike 被错误登记为阻塞。

**已修复**：在 `~/.zshrc` 末尾追加 `export PATH="$HOME/.cargo/bin:$PATH"`（保留原 pnpm 配置不动），并在项目内新增 `scripts/env.sh` 供非交互 shell 使用。

## 二、本机实测版本（2026-12-03，直接调用）

| 组件 | 命令 | 实测版本 | 判定 |
|---|---|---|---|
| 操作系统 | `sw_vers` | macOS 27.3（26C5056a） | 与总档一致 |
| Xcode | `xcodebuild -version` | 27.2（27B52） | 与总档一致 |
| Swift | `swift --version` | Apple Swift 6.4.2 | 与总档一致 |
| Node | `node -v` | v22.22.2 | 与总档一致 |
| npm | `npm -v` | 10.9.7 | — |
| pnpm | `pnpm -v` | 12.15.0 | 已装 |
| Python | `python3 --version` | 3.13.12 | — |
| Git | `git --version` | 2.56.1 | — |
| Rust 工具链 | `rustup -V` | 1.29.3 | **原记为未装，实为 PATH 缺失** |
| Rust 编译器 | `rustc -V` | 1.100.1（2026-11-25） | 同上 |
| Cargo | `cargo -V` | 1.100.1（2026-11-05） | 同上 |
| 默认 target | `rustup show` | aarch64-apple-darwin | Apple Silicon only，符合总档 |

**编译链接 smoke test**：在 `/tmp` 用 `rustc -O` 编译并运行 1000 条 DemandItem 字符串的程序，输出 `OK items=1000 bytes=13890` → 工具链真实可用，不只是版本号能打印。

## 三、官方源稳定版核对（禁止 alpha/beta，按 3.12）

| 组件 | 官方最新稳定版 | 来源 | 备注 |
|---|---|---|---|
| uniffi（含 CLI） | **0.33.0** | crates.io API `max_stable_version`，未 yanked | CLI 二进制需 `--features cli`，装出 `uniffi-bindgen` / `uniffi-bindgen-swift` |
| tauri-cli | **2.13.0** | crates.io API `max_stable_version`，未 yanked、非 prerelease | 对应 Tauri 2.13.0 稳定系列（总档 3.4 写 2.12.x，需 M0 复核是否升级） |

## 四、安装动作与状态

| 动作 | 状态 |
|---|---|
| 修 `~/.zshrc` PATH | 完成 |
| 创建 `scripts/env.sh` | 完成 |
| `cargo install uniffi --version 0.33.0 --features cli --locked` | **完成**：装出 `uniffi-bindgen` 0.33.0、`uniffi-bindgen-swift`；实跑 `--version` 通过 |
| `cargo install tauri-cli --version 2.13.0 --locked` | **完成**：装出 `cargo-tauri` 37 MB；`cargo tauri --version` 输出 `tauri-cli 2.13.0` |

安装过程踩坑：`cargo install uniffi_bindgen --version 0.33.0` 报「has no binaries」——0.33 起 `uniffi_bindgen` 是纯库，CLI 二进制在 `uniffi` crate 的 `[[bin]]`，须用 `--features cli` 才装出 `uniffi-bindgen`。

## 五、仍未就绪（属实现动作，非依赖安装）

- `contracts/` 全部契约文件不存在（UI 契约、技术基线、R 门禁等）。
- `scripts/measure_r.py` / `spec_probe.py` / `check_gate_override.py` 不存在。
- `.git` 仓库未初始化。
- UniFFI / Tauri 绑定生成物目录（`ffi/`、`bindings/`）缺失（总档 F-15）。
- golden 200 条的裁定四要素（确认人 / 时间戳 / 确认后值 / 是否重跑）与 9 案例交叉断言未登记。

> 本记录只登记事实，不改变总档任何现行条款；并入总档须走 1.3 + 1.8 流程。
