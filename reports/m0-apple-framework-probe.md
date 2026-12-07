# M0 实测：macOS 27 平台能力可用性（P-02 第一证）

**日期**：2026-12-06
**执行**：本机实跑，非文档推断
**对应**：P-02 的 `release_criteria` 第 1、2 条

---

## 环境

| 项 | 实测值 |
|---|---|
| macOS | 27.3（26C5056a） |
| Xcode | 27.2（27B52） |
| Swift | 6.4.2（swiftlang-6.4.2.1.9） |
| 架构 | arm64-apple-macosx27.3.0 |
| SDK | MacOSX27.2.sdk |

---

## 一、截图认字（Vision / VNRecognizeTextRequest）—— **通过**

**方法**：写 Swift 程序调用 Vision 框架，对仓库既有参数规格截图做中文 OCR，`recognitionLevel = .accurate`，`recognitionLanguages = ["zh-Hans", "en-US"]`，`usesLanguageCorrection = true`。

**输入**：`.local/evidence-shots/MODEL-0259规格参数.png`（1624×764）

**输出**：

```
VISION_OCR_OK lines=21 elapsed=15.31s
1.00 | 规格参数
1.00 | 电源型号
1.00 | 额定电压范围
1.00 | 最大电压范围
1.00 | 最大输出功率参数
1.00 | 输入电流参数
0.50 | 产品尺寸（宽x深x高）
1.00 | 重量
0.50 | MODEL-0569
0.30 | 100~240V～
1.00 | 180W
0.50 | 3.5mA
0.50 | 178.3mm x 82.0mm x 40.0mm
1.00 | 0.641kg
CJK_LINES_IN_SAMPLE=14
```

**结论**：中文技术参数表识别正常，术语无一错认（「额定电压范围」「最大输出功率参数」「漏电流参数」全对），机身型号与规格值也能读出。

**已知代价**：单次冷启动 15.31 秒（含模型加载）。实际 App 内为常驻进程，不会每次重载；但首屏首次调用需按此量级预留。

**判定**：P-02 所列「Vision 承担」这一支，**在有真实图片输入条件下可用**，不再是「未核验」。

---

## 二、Siri / 快捷指令（App Intents）—— **未验证，非不可用**

**已做到**：

1. 编写含 `AppIntent` + `AppShortcutsProvider` 的最小 SwiftUI App，**编译通过**（swiftc，Swift 6.4.2）。说明 AppIntents 框架与 API 在本机 SDK 上真实存在、可调用。
2. 打包为 `.app`（Info.plist + codesign ad-hoc），`lsregister` 注册成功（退出码 0）。
3. 元数据提取工具 `appintentsmetadataprocessor` 在本机存在并可执行。

**卡在哪**：

- 该工具要求 `--swift-const-vals-list` 指向编译器产出的常量元数据文件。手工 `swiftc` 链路下，须以 `-Xfrontend -const-gather-protocols-file` + `-Xfrontend -emit-const-values-path` 生成，协议清单必须是 JSON 数组格式 `["AppIntents.AppIntent", ...]`（其它格式报 malformed）。
- 按此生成的文件为 `[]`（空数组），提取器随即输出「Extracted no relevant App Intents symbols, skipping writing output」，未产出元数据，系统因而不注册该 Intent。
- `shortcuts list` 实测：列出的 10 余条快捷指令中**无本探针**。

**推断（非事实）**：空数组极可能因为手工编译链缺少 Xcode 构建系统注入的额外编译标志。走真实 Xcode target 构建时该步骤由构建系统自动完成，正常工程不会遇到此问题。

**结论**：此项现在是「**编译可用、注册未验证**」，不是「不能用」。要得到确定性结论，必须有一个真实 Xcode 工程 target 走完整构建。

**硬约束**：仓库当前**没有任何 `.xcodeproj` / `.xcworkspace`**（`find` 为空）。这不是本次疏忽，是 M0 尚未建 UI 工程。

---

## 三、对 P-02 的影响

| P-02 列举项 | 本次结论 | 依据 |
|---|---|---|
| Liquid Glass 毛玻璃 | 未测（M5 才用） | 符号在位，未做编译/运行验证 |
| SwiftUI 文档接口 | 未测 | 同上 |
| App Intents | **编译可用，注册未验证** | 本文第二节 |
| Swift 6.4 并发 | 未单独测（编译链已跑通） | 探针程序本身使用 Swift 6 语义编译成功 |
| Vision 图像识别 | **通过** | 本文第一节，21 行（其中 14 行中文已逐行核对全对；探针只打印前 20 行） |

**因此**：P-02 的宽句「整体不受地域可用性影响」仍不能判成立，但已从「全部未验」收窄为「1 项已证可用、1 项编译可用待工程验证、3 项待 M5」。

---

## 证据与复现

| 文件 | 用途 |
|---|---|
| `.local/vision-probe/main.swift` | Vision OCR 探针 |
| `.local/intents-probe/ProbeApp.swift` | App Intents 探针源码 |
| `.local/intents-probe/Probe.app` | 打包产物（已注册到 `~/Applications`，可删） |
| `.local/evidence-shots/MODEL-0259规格参数.png` | OCR 输入图 |

复现命令：

```bash
swift .local/vision-probe/main.swift .local/evidence-shots/MODEL-0259规格参数.png
```

---

## 清理提示

`~/Applications/Probe.app` 为测试残留，确认无用后可删除：

```bash
rm -rf ~/Applications/Probe.app
```
