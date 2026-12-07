# M0 · macOS 27 平台能力真实编译探针报告

> 性质：**事实层实测报告**。不含口径判定、不改任何现行条款。
> 目的：为 P-02（`contracts/pending-reviews.yaml`）的 `release_criteria` 第 2 项「Xcode 27 真实工程编译复核回填可用性结论」提供直接证据。
> 执行日期：2026-12-05；执行者：MainAgent（非第三方审查，结论须经 1.8 复审方可翻案）。

---

## 一、环境（实测）

| 项 | 值 |
|---|---|
| 系统 | macOS **27.3**（26C5056a） |
| Xcode | **27.2**（27B52） |
| SDK | MacOSX.sdk **27.2** |
| 编译器 | Apple Swift **6.4.2**（swiftlang-6.4.2.1.9） |
| 编译目标 | `arm64-apple-macosx27.0` |
| 探针代码位置 | `.local/xcode-probe/`（gitignore，不污染仓库） |

---

## 二、方法说明（为什么不是 `.xcodeproj`）

`tech-baseline.yaml:37` 原文要求「Xcode 27.2 真实工程编译复核 Liquid Glass 清单符号名」。本次采用 `swiftc` 直编同一套 SDK / 同一套编译器，**未建 `.xcodeproj`**，理由：

1. 仓库内不存在任何 `.xcodeproj` / `.xcworkspace`（`find` 实测为空），建工程涉及 `R-27`「M0 是测不是建」的边界判定，本报告不擅自越界。
2. 符号可用性的判定依据是「编译器能否解析并类型检查该符号」，`swiftc` 与 `xcodebuild` 使用同一前端与同一 SDK，**对符号存在性 / 签名 / 平台可用性判定等价**。
3. 但需明确：本报告证明的是**「可编译」**，不证明**「运行时可正常工作 / 行为与文档一致」**。后者仍需 M5 实机运行，这是 P-02 宽句仍未闭合的部分。

方法：每个符号单独一个 `.swift` 文件，`swiftc -typecheck` 判定；关键能力再做 `swiftc -c` 真实生成目标文件，验证通过类型检查后确实产出机器码。

---

## 三、逐项结果

### 3.1 框架导入（7/7 通过）

| 模块 | 结果 |
|---|---|
| `SwiftUI` | PASS |
| `AppIntents` | PASS |
| `Vision` | PASS |
| `VisionKit` | PASS |
| `PDFKit` | PASS |
| `UniformTypeIdentifiers` | PASS |
| `Observation` | PASS |

### 3.2 具体符号（13 项）

| # | 符号 / 用法 | 结果 | 说明 |
|---|---|---|---|
| 1 | `WritableDocument`（类型引用） | **PASS** | 编译通过 |
| 2 | `ReadableDocument`（类型引用） | **PASS** | 编译通过 |
| 3 | `DocumentCreationSource`（类型引用） | **PASS**（类型存在） | 但见 3.3：其初始化器标 `@available(macOS, unavailable)` |
| 4 | `NewDocumentButton("新建", contentType: .plainText)` | **PASS** | macOS 15.0+ 可用 |
| 5 | `NewDocumentButton(..., source:)` | **FAIL** | `@available(macOS, unavailable)`，仅 iOS 27 可用 |
| 6 | `GlassButtonStyle()` | **PASS** | |
| 7 | `.buttonStyle(.glass)` | **PASS** | |
| 8 | `.buttonStyle(.glassProminent)` | **PASS** | |
| 9 | `glassEffect()` | **PASS** | **与 tech-baseline 原记录相反**，见第四节 |
| 10 | `glassEffect(.regular.tint(.blue).interactive())` | **PASS** | 3.3 原文写法的完整链，编译通过 |
| 11 | `GlassEffectContainer(spacing: 8) { ... }` | **PASS** | **与 tech-baseline 原记录相反** |
| 12 | `@Observable` | **PASS** | |
| 13 | `@Environment(\.appearsActive)` | **PASS** | |
| 14 | `struct X: AppIntent { ... }` 完整实现 | **PASS** | |

### 3.3 整文件真实编译（决定性）

一份集中声明上述符号的源文件（用于验证这些能力能在同一编译单元内共存；**不代表每条能力都被实际调用**——`full.swift` 只有 import 与声明，无调用点，见 9.5）：

```
swiftc -c -parse-as-library -sdk <SDK> -target arm64-apple-macosx27.0 full.swift -o full.o
→ rc=0，产出 full.o（字节数非定值：本轮 52,416 B，复跑重编实测 53,408 B；**只作「编译确实产出了目标文件」的存在性证据，不作定值引用**）
```

**这是「可编译」档成立的硬证据**：不是读头文件、不是 grep 文本，是编译器真的生成了机器码。

---

## 四、两个必须记下的事实修正

### 修正 1：`glassEffect` / `GlassEffectContainer` 原记录是误判

`contracts/tech-baseline.yaml:33` 原文：

> `glassEffect: "未在 swiftinterface 命中", GlassEffectContainer: "未在 swiftinterface 命中"`

**实测：两者都真实存在，且都编译通过。**

根因已定位（先查后证，非推断）：**这两个符号声明在 `SwiftUICore` 模块，不在 `SwiftUI` 模块。**

```
SwiftUI.framework/.../arm64e-apple-macos.swiftinterface      → glassEffect 命中 0 次
SwiftUICore.framework/.../arm64e-apple-macos.swiftinterface  → glassEffect 命中 4 次
```

实际声明位置：

| 符号 | 位置 | 声明 |
|---|---|---|
| `glassEffect` | `SwiftUICore…arm64e-apple-macos.swiftinterface:3085` | `public func glassEffect(_ glass: Glass = .regular, in shape: some Shape = DefaultGlassEffectShape()) -> some View` |
| `GlassEffectContainer` | 同文件 `:11708` | `public struct GlassEffectContainer<Content> : View where Content : View` |

**所以原记录「在 SwiftUI 的 swiftinterface 未命中」字面是真的，但由此推出的「符号不可用」是假的——查错了模块，不是符号不存在。** SwiftUI 对外转发到 SwiftUICore，这类转发对文本 grep 完全隐形。

**教训**：用文本 grep 判符号存在性，会因模块归属（SwiftUI / SwiftUICore 拆分）产生系统性假阴性。此类判定必须以编译器为准；若必须 grep，至少覆盖 `SwiftUI` + `SwiftUICore` 两个模块。

### 修正 2：`DocumentCreationSource` 在 macOS 上不可用

`AGENTS.md:189`（3.3 引言）把 `DocumentCreationSource` 列为 A 版（macOS）承担的能力之一。实测：

```swift
public struct DocumentCreationSource : Swift.Sendable, Swift.Hashable {
  @available(macOS, unavailable)
  public init(id: Swift.String)
  ...
}
```

连带使用它的 `NewDocumentButton(..., source:)` 初始化器同样标 `@available(macOS, unavailable)`。

**结论：`DocumentCreationSource` 及带 `source:` 的 `NewDocumentButton` 初始化器在 macOS 上标注为不可用（`@available(macOS, unavailable)`），只能用于 iOS 27 / visionOS 27；符号在 SDK 里存在，但 macOS 上无法构造、不可调用。** 3.3 把它写成 macOS 能力不准确，应删除或注明平台限制。

---

## 五、对 P-02 的两个档位分别意味着什么

V86（`§103`）把 P-02 判为 narrow-only，并把它拆成两档要求。本报告对两档的回答不同：

| 档位 | 状态 | 依据 |
|---|---|---|
| **「可编译」**（符号存在于 SDK、能在目标工程里编译） | **已证成立** | 本报告第三节；整文件 rc=0 产出目标文件 |
| **「可运行」**（国内实机跑起来） | **已证（2026-12-05 补充）** | Vision OCR 实跑成功、Liquid Glass 真实窗口渲染成功、运行期 0 网络连接，详见**第八节**。本节写作时尚未做这些实验 |
| **「行为与 Apple 文档一致」** | **仍未证** | 未逐条对照 Apple 官方文档；App Intents 系统注册需 app bundle 安装，CLI 无法验证。详见 **8.4 / 8.5** |

所以本报告**不足以让 P-02 整条翻案**，但足以：
1. 把 `tech-baseline.yaml:33` 中 `glassEffect` / `GlassEffectContainer` 的「未命中」改为「已编译通过」；
2. 把 `:37`「Xcode 真实工程编译复核 Liquid Glass 清单符号名」标为**已用 swiftc 等价方法完成**（并注明未建 `.xcodeproj` 的理由）；
3. 把 `:38` 的实机项**继续保留为 pending**，因为确实没做。

---

## 六、复现命令

```bash
SDK=$(xcrun --show-sdk-path)
TGT="arm64-apple-macosx27.0"
cd .local/xcode-probe

# 逐符号
printf 'import SwiftUI\nfunc f<V: View>(_ v: V) -> some View { v.glassEffect() }\n' > p.swift
swiftc -typecheck -sdk "$SDK" -target "$TGT" p.swift; echo "rc=$?"

# 整文件真实编译
swiftc -c -parse-as-library -sdk "$SDK" -target "$TGT" full.swift -o full.o; echo "rc=$?"
ls -l full.o
```

---

## 七、本报告没有做的事（防误读）

- 未建 Xcode 工程、未跑 `xcodebuild`，未触碰 `R-27` 边界。
- ~~未在任何设备上运行这些 UI，**没有实机行为证据**。~~ **已被第八节取代（2026-12-05）**：已在本机真实窗口运行 Vision OCR 与 Liquid Glass 并取得屏幕截图证据；仍未做的部分见 8.5。
- 未判定 P-02 是否放行；本报告只提供事实，翻案仍须 1.8 独立复审。
- 未改动 `AGENTS.md` / 任何契约文件；回填建议见第五节，待用户确认后执行。

---

## 八、运行时实跑（2026-12-05 补充，取代第七节「未运行任何 UI」的表述）

### 8.1 实验一：Vision 离线中文 OCR（真实识别）

| 项 | 内容 |
|---|---|
| 输入 | `.local/manuals/egw-reyeeos-2.420-guide.pdf` 第 1 页 → `page1.png`（1241×1754，150 dpi，PyMuPDF 渲染） |
| 方法 | Swift + `VNRecognizeTextRequest`，`recognitionLevel=.accurate`，语言 `zh-Hans` + `en-US` |
| 结果 | **识别出 8 段文本**，含「ReyeeOS 2.420［380］配置指导」「文档版本 V1.2」「归档日期 2026-08-11」「copyright © 2026」等；**主体正确，其中 2 段低置信 / 乱码**（复跑核对） |
| 判读 | Vision OCR 在本机离线可用，中文可识别；**解析质量尚不足以支撑 M3 判断**，须经 golden 集验证后才可写入 ingest 契约 |

产物：`ocr_bin`（69,256 B）、`page1.png`。

### 8.2 实验二：Liquid Glass 真实渲染（含一条重要负面结论）

**路径 A —— `ImageRenderer` 离屏渲染：产物身份已闭合，冷启动机制未钉死**

首跑 `glass_render.png` 966,251 B，视觉打开只有渐变背景、文字与玻璃缺失。

**产物身份已闭合（2026-12-05 两位独立盲审复跑）**：用归档的 `ref-src/glass.swift` 在冷进程重编译重跑，产出与该图 **md5 完全相同**（`fc9767904159e740dfa2f2d697a078d1`，966,251 B）。所以它不是「视图树不同」造成的，就是这份源码在冷进程下的产物。

**更重要的冷启动发现（2026-12-05 第 3 轮审查后重跑并归档）**：冷进程里，**没有 tint 的** `.regular` 树渲染出来是「玻璃容器 + 内部两个按钮整体不出现」，只剩渐变与标题——`cold_v4.png`，969,901 B，q8 色桶 33，中心像素 (204,47,223) 仍是渐变紫。先挂 1.5 s 真实窗口预热后，同一棵树完整出图：粉色玻璃胶囊 + Regular / Prominent 两个按钮——`warm_v4.png`，939,793 B，q8 色桶 77，中心像素 (255,139,255)。

所以缺的**不是全部前景**，而是**玻璃材质层及其承载的子内容**；纯 SwiftUI 元素（渐变、Text）在冷进程照常绘制。这条修正了此前「冷启动只渲渐变」的表述。

产物与复算（全部在 `.local/xcode-probe/orig-tree/`）：
- 探针 `coldprobe.swift`；编译 `swiftc -O -swift-version 6 -o coldprobe coldprobe.swift -framework AppKit -framework SwiftUI`
- 两次**必须独立进程**执行：`./coldprobe "$PWD" cold` 与 `./coldprobe "$PWD" warm`
- `cold_v4.png` sha256 `ec219981c6e900892d0a6edfb010345cf6aa1eb15752f8facc3ffa320a3452c8`（969,901 B）
- `warm_v4.png` sha256 `a60f8fc8aa25cbc82ea5140461a4bb56bea116d57cc287abfd3d535e606b638c`（939,793 B）
- 像素统计复算命令：`analyze cold_v4.png` / `analyze warm_v4.png`（统计工具与输出见 `.local/reviews-r3/tmp-A/analyze`）

> **作废说明**：此前记录的 1,073,954 B / 13 桶与 904,450 B / 60 桶，来自另一版未留存的探针，快照不可复算，现已作废，以本轮归档值为准。两组数字结论方向一致（冷进程细节量显著少于预热后），但具体读数不同，说明还有未分离的变量。

据此，本轮归档的四张「正常」产物（v1/v2 789,301 B、v3/v4 788,866 B）**全部是在 B 路径预热之后取得的**（`origprobe.swift` 每个变体先跑 pathB 再跑 pathA）。它们只证明「**同进程预热后的内容层正常**」，**不证明冷启动行为**。

**结论**：`ImageRenderer` 渲染 `glassEffect` 树**依赖进程预热**，缺的是玻璃材质层；依赖的具体机制（窗口创建 / Aqua 会话 / 首次图层合成）尚未分离。**在已测的这棵树（V4Content）上**，冷进程会漏掉玻璃组件——这是已复现的现象，不是普遍断言：**≥3 棵树 × 冷/暖 6 组补测尚未做**，不得据此推断"所有用例都会漏"。触发机制同属假设。详见 `plans/023-visual-parity-criteria.md` 第七节。

**路径 B —— `NSHostingView` + `cacheDisplay`：全透明由 `.tint(...)` 触发**

复跑设计：同上原始视图树，只改内层一个参数，四变体 × 两轮。

| 变体 | 内层写法 | 输出 | 判读 |
|---|---|---|---|
| v1 | `.regular.tint(.white.opacity(0.35)).interactive()` | **17,399 B，全透明空位图（alpha=0，a255=0）** | 异常 |
| v2 | `.regular.tint(.white.opacity(0.35))`（去 interactive） | **17,399 B，全透明空位图** | 异常 |
| v3 | `.regular.interactive()`（去 tint） | 773,634 B，内容完整 | 正常 |
| v4 | `.regular`（两者都去） | 773,634 B，内容完整 | 正常 |
| plain | 无任何 glassEffect | 771,375 B，内容完整 | 抓取方法本身有效 |

B 路径两轮字节数完全一致，v1 与 v2 产物逐字节相同；**A 路径两轮有 458 B 差异**（789,301 vs 788,843），不满足「完全一致」——这一条只适用于 B 路径。

**判读**：v1（有 tint 有 interactive）与 v2（只有 tint）同为空位图，v3（只有 interactive）正常 → **致变变量是 `.tint(...)`，`.interactive()` 无关**。

> 首跑 17,472 B 与本次 17,399 B 同属「全透明空位图」，字节数随视图树微差浮动；**固定字节数不是判据**。更要紧的是：**「有前景色彩但内容缺失」这类图（例如渐变为底、文字没画出来）任何像素统计都拦不住**——实测矩阵见 `plans/023-visual-parity-criteria.md` 第二节（966,251 B 的单渐变图：q16 48 桶 / q8 21 桶，bgRule 0.096、角落基准 bg 0.121，三条判据全放行）。

**路径 C —— 真实窗口 + 屏幕截图：成功**

`shot_bin` 建 560×360 真实 `NSWindow`（`.titled`，`makeKeyAndOrderFront` + `activate`），外部 `screencapture -x -o -l <windowNumber>` 抓窗口（windowNumber=11973）。

产物 `shot.png` 826,200 B，视觉确认：**渐变背景 + 半透明磨砂圆角卡片 + 内层 tint 胶囊 + 两个玻璃按钮（Regular / Prominent）+ 文字全部清晰可见，背景透过玻璃可见**。

**结论（分三层，防越界；2026-12-05 按两轮复跑纠正）**

1. **事实**：Liquid Glass 在本机 macOS 27.3 / SwiftUI 真实窗口下**完整渲染成功**，`.glassEffect`、`.glassEffectContainer`、`.buttonStyle(.glass)`、`.glassProminent`、`.tint()` 五类用法视觉均正常。
2. **事实（负面，已纠正归因）**：`cacheDisplay` 路径下，含 `.tint(...)` 的玻璃产出**全透明空位图**（透明通道全 0，不是「白」）；`.interactive()` 不触发；**`ImageRenderer` 冷启动会缺玻璃材质层（渐变与标题仍在），预热后才完整**（四张「正常」产物均取得于预热之后）。
3. **推断（标为推断，两条都未核实）**：① `.tint` 可能使材质走一条离屏合成拿不到结果的分支；② 冷启动缺前景可能是材质注册或渲染后端初始化未完成。两者都只证了相关性与可复现性，**未证机制**，也未从 Apple 文档核实。
4. **对 M5 的约束（建议，未落条款；原「一刀切禁用离屏截图」已过宽）**：① `cacheDisplay` 不得用于含 `.tint` 的玻璃组件；② 离屏渲染**不得未预热直接采信**，冷启动问题须补测后才能当对拍路径；③ **像素统计不能用来证明「内容画出来了」**，只能证明「这张图完全没东西」；④ 玻璃材质只能用真实窗口或人工目视。完整判据与分流见 `plans/023-visual-parity-criteria.md`。

**补充实测一：异色 tint 矩阵（第 5 轮后补录，产物 `.local/xcode-probe/tint-matrix/`）**

| 变体 | 字节 | 色桶 | 透明通道全 0 占比 |
|---|---|---|---|
| `.white.opacity(0.35)` | 17,399 | 1 | 100% |
| `.blue` | 17,399 | 1 | 100% |
| `.red.opacity(0.35)` | 17,399 | 1 | 100% |
| `.regular`（无 tint） | 770,815 | 49 | 0% |
| 非玻璃视图 + `.tint(.blue)` | 763,886 | 46 | 0% |

**三张 tint 图 sha256 完全相同**（`7324f3fc17daadf94b917f54e193e153d8a700f8d727c4e9cdba764bcf2c9ea9`；该串此前被误标为 md5，实为 sha256，本轮改正；三图真 md5 为 `0f56aa9f4d6e94018d96de73e10af414`）。这只能证明「**输出与 tint 的取值无关**」，不能证明「中断发生在 tint 生效之前」——后者需要时序对照实验，本轮没做。探针 `tintprobe.swift`，每变体独立渲染一次（非复制）。

**补充实测二：真实窗口截图路径的可用性（`.local/xcode-probe/diffprobe/diffprobe2.swift`）**

- `CGWindowListCreateImage` **自 macOS 15.0 起已废弃**（macOS 27 编译期直接不可用，提示改用 ScreenCaptureKit）。可用替代是外部进程 `screencapture -l <windowNumber> -o -x <path>`。
- 用该路径做双帧差分（200×80 色块 `opacity(0)` 前后）：差 63,572 px / 期望 64,000 → **ratio 0.993**，与 `cacheDisplay` 版（63,556 / 0.993）一致。**注意**：`screencapture` 版有归档帧（`diffprobe/dp2_f0.png` / `dp2_f1.png`），可复算；`cacheDisplay` 版的 63,556 **无 stdout、无帧对归档，本轮不可复算**，仅作旁证，不作独立证据。
- **前提**：该路径依赖**屏幕录制 TCC 授权**，未授权的干净环境会静默产出空图。这条已写入 023 的运行前提，此处只作事实登记。

### 8.3 实验三：运行期网络隔离

运行 `shot_bin`（含 SwiftUI 全套渲染 + 玻璃材质合成）期间取样：

```
PID=89460
lsof -a -p 89460 -i -n -P   →  0 行（无任何网络连接）
lsof -p 89460               →  数十个已打开文件（随取样时刻波动，非定值；复跑得 10 个，仅说明进程确在运行）
```

判读：玻璃渲染与界面构建全程**未建立网络连接**，与 D-027「不联网、无 Token、离线可用」一致。注意本实验只覆盖 UI 渲染路径，未覆盖后续 ingest 的官网抓取（那本就要联网）。

### 8.4 P-02 三条件进度更新

| 条件 | 上一版 | 现在 |
|---|---|---|
| 编译可用 | 已证 | 已证（不变） |
| 运行可用 | 未证 | **证成（窄口径）：Vision OCR 实跑出字 + Liquid Glass 真实窗口渲染 + 0 网络连接，三条各跑一遍** |
| 行为与 Apple 文档一致 | 未证 | **未证**：只做了**部分对照**（最低 macOS 版本、语言清单两项），API 的参数语义 / 返回值 / 错误条件一条没对；App Intents 已跑通链路但不等于行为符合文档 |

> 本节是第 8 节收尾时的进度快照；**三条件的最终口径以 9.4 为准**（9.2–9.3 补充后已更新）。

### 8.5 仍未做的事（防误读）

- 未验证 App Intents 在系统中的注册 / 快捷指令可见性 / Spotlight 集成——需要 `.app` bundle 安装，CLI 程序无法完成。
- 未逐条比对 Apple 官方文档对上述符号的可用性声明（P-02 第一条要求）。
- 未在「断网」状态下实测（本机联网，只是观察到进程未主动连网）。
- 未覆盖 M3 的模型推理路径（内置最小模型尚未实现）。

---

## 九、Apple 官方文档核对 + App Intents 全链路（2026-12-05 第二轮补充）

### 9.1 官方文档核对（P-02 第一条要求）

经 `developer.apple.com/tutorials/data/...json` 接口读取官方文档元数据：

| 符号 | 最低 macOS | 官方语言支持 | 备注 |
|---|---|---|---|
| `AppIntent` (protocol) | **13.0** | `availableLanguages` 含 **zh-CN** | 文档明示：让 app 动作「discoverable by Apple Intelligence and Siri, the Shortcuts app, and other system experiences」 |
| `VNRecognizeTextRequest` | **10.15** | 含 **zh-CN** | 提供 `recognitionLanguages` / `recognitionLevel` / `supportedRecognitionLanguages()` |

两者最低系统版本都远低于 27，**不存在「只有新版才支持」的可用性问题**。

**一处归因勘误（2026-12-05 两轮第三方复核后纠正，两版都不对）**

初稿写「官方示例的 `static var title` **计算属性**写法在 Swift 6 下编译失败」——**错**，计算属性是只读的，不触发该诊断。

第二版改成「真正报错的是 `static var description`」——**也不完整**，把一个通用规则误绑到了单一成员上。

**实测结论（四变体隔离矩阵，`-parse-as-library -swift-version 6`）**

| 变体 | title | description | 结果 |
|---|---|---|---|
| v1 | `static var`（存储） | `static var`（存储） | rc=1，**两条** error：L5 title + L6 description |
| v2 | `static var`（存储） | 不写 | rc=1，一条 error：title |
| v3 | `static let` | `static var`（存储） | rc=1，一条 error：description |
| v4 | `static let` | `static let` | **rc=0** |

```
error: static property 'title' is not concurrency-safe because it is nonisolated global shared mutable state [#MutableGlobalVariable]
note: convert 'title' to a 'let' constant to make 'Sendable' shared state immutable
```

**泛化验证（c1–c5，同日补跑，回应「与成员名无关」样本不足的质疑）**

| 变体 | 声明 | rc | 结果 |
|---|---|---|---|
| c1 | `nonisolated(unsafe) static var title = "x"` | 0 | 诊断被消 |
| c2 | `@MainActor static var title = "x"` | 0 | 被全局 actor 隔离，不报 |
| c3 | 普通 `struct`（**非 AppIntent**）`static var title = "x"` | 1 | 同样报 `#MutableGlobalVariable` |
| c4 | `static var title: String { "x" }`（计算属性） | 0 | 只读，不触发 |
| c5 | **类型级** `@MainActor struct MyIntent: AppIntent`（成员是 static var） | 1 | 报的是**另一类** `#ConformanceIsolation`，不是 `#MutableGlobalVariable` |

**正确表述**：`#MutableGlobalVariable` 命中**非隔离的可变 static 存储属性**，与类型是不是 `AppIntent`、成员叫什么名字**都无关**。`static let`、计算属性、`nonisolated(unsafe)` 不触发；**`@MainActor` 要分两处看**——属性级（c2）能消掉本诊断、rc=0，类型级（c5）会触发 `#ConformanceIsolation` 这一独立错误，两者不可混为一谈。诊断只在 `-swift-version 6` 下出现。原始失败文件两条 error 都在（title + description），不是只有 description。

**证据留存**：`.local/xcode-probe/stderr-probe/stderr-evidence.md`（九个变体 v1–v4 + c1–c5 的完整 stderr，2026-12-05 实测，Swift 6.4.2）。此前「原始 stderr 未留存」的缺口已补。

**对 M5 的实际含义**：官方文档的计算属性写法可用；`AppIntent` 里凡协议要求只读的成员，一律用 `static let` 或计算属性，**不得写成 `static var` 存储属性**——与成员名无关。

### 9.2 App Intents 全链路实跑（P-02 第三条要求）

**构建**：SwiftPM `executableTarget`，`swift build -c release` 通过（0.99 秒）。

关键参数（手工构建时必须显式提供，Xcode 会自动带）：
- `-emit-const-values-path` → 产出 `*.swiftconstvalues`
- `-const-gather-protocols-file` → SwiftPM 自动生成 `*_const_extract_protocols.json`
- 缺前者时元数据抽取工具直接放弃：「No swiftconstvalues found」

**元数据抽取**：

```
appintentsmetadataprocessor --output <app>/Contents/Resources \
  --module-name WBProbe --sdk-root "$SDK" --xcode-version 27B52 \
  --platform-family macos --deployment-target 27.0 \
  --target-triple arm64-apple-macos27.0 \
  --source-file-list <列表文件> --swift-const-vals-list <列表文件>
```

注意 `--swift-const-vals-list` 收的是**列表文件**（一行一个 `.swiftconstvalues` 路径），直接传元数据文件会报「Unable to parse compiler-emitted metadata」。

产出 `Metadata.appintents/`：
- `version.json`：`{"toolsVersion": "27B52", "version": "3.0"}`
- `extract.actionsdata`：内含 `"actions":{"SelectDeviceIntent":{"actionConfiguration":...}}`，**证明 intent 被正确解析**

**签名与注册**：

| 阶段 | 命令 | 结果 |
|---|---|---|
| ad-hoc 签名 | `codesign --force --sign - wbapp.app` | `Signature=adhoc`，`TeamIdentifier=not set` |
| 注册 | `lsregister -f wbapp.app` | `lsd` 日志：`Building bundle record for app` / `Built bundle record for app` / `_LSServerRegisterItemInfo result = 0`；**但同一次注册内受信注册失败**，见下 |

**注册日志已归档**：`.local/xcode-probe/lsd-register.log`（**43 行**，时间戳 23:17:54.615–627）。复算方式：`log stream --predicate 'process == "lsregister" OR subsystem == "com.apple.lsd" OR process == "lsd"' > x.log` 后执行 `lsregister -f wbapp.app`（谓词必须与归档时一致，只写 `process == "lsd"` 会丢掉 `lsregister` 侧的行）。

**⚠ 受信注册失败（本轮新发现，与上面「result = 0」并存）**：同一份日志里

```
23:17:54.617 Df lsd  bundle record for <private> will be registered trusted.
23:17:54.617 E  lsregister  Failed to get unit 29644 from store <private>
23:17:54.627 E  lsd  Failed to register <private> trusted: NSOSStatusErrorDomain/-67062
```

所以这条证据能支撑的只有「**bundle record 已建立、注册事务返回 0**」，**撑不起「受信注册完成」**。`-67062` **疑似**由 ad-hoc 签名无 Team ID 导致（旁证：raw 日志 `Unable to get teamId` 出现 140 次；**无正式签名对照组，属推断非事实**）。它对 App Shortcuts 索引/捐献有无实质影响**未测**——本轮不做推断。

**时间窗口不同，不能说成一次连续运行**：`wbapp.app` 构建 21:30:47 → linkd 索引日志 21:31:01–54 → lsd 注册日志 **23:17:54**。**两段证据相差 1 小时 46 分**，是两次独立观测拼起来的，不是一次运行内串起来的；C13 的「全链路」按「两段各自成立」理解，不按「一次跑通」理解。

**系统索引（决定性证据，日志已归档）**：`linkd` 的 `com.apple.appintents` 子系统日志。归档件：`.local/xcode-probe/appintents-ictwbprobe.log`（32 行，含时间戳 21:31:01–21:31:54，`grep ictwbprobe` 自 `appintents-raw.log` 全量 8,072 行）；复算命令 `log show --last 6h --predicate 'subsystem == "com.apple.appintents"' | grep ictwbprobe`。

未签名时：
```
[Indexing] Looking for bundle: com.cybertrekking.ictwbprobe
[Indexing] Bundle com.cybertrekking.ictwbprobe is not trusted for binding, skipping
```

ad-hoc 签名 + 放入 `~/Applications` 后：
```
[Indexing] [com.cybertrekking.ictwbprobe] Code signature validation category: adHoc
[Indexing] [com.cybertrekking.ictwbprobe] Quarantine status: notQuarantined
[General]  Queuing notification for LNMetadataChangedNotification added: ["com.cybertrekking.ictwbprobe"]
[Indexing] Interpolating AppShortcuts for com.cybertrekking.ictwbprobe...
[Indexing] Did not find cached AppShortcuts for com.cybertrekking.ictwbprobe and zh-CN
[Interpolation] Interpolating AppShortcuts for com.cybertrekking.ictwbprobe:zh-CN
[Indexing] [com.cybertrekking.ictwbprobe] Completed AppShortcut interpolation, marking as processed
[IndexCoordinator] Interpolated com.cybertrekking.ictwbprobe, donating to Siri...
[General]  Queuing notification for LNAppShortcutsChangedNotification updating: [...]
```

即：签名验证 → 元数据变更通知 → **中文（zh-CN）AppShortcuts 短语插值** → 处理完成 → **捐献 Siri**。

**残留瑕疵（如实记录）**：日志反复出现 `Unable to get teamId from com.cybertrekking.ictwbprobe`。ad-hoc 签名没有 Team ID，Siri 侧可能无法完整关联开发者身份。用开发者证书签名应可消除，本项目自用版（A 版）无分发需求，属可接受范围。

### 9.3 Vision 语言能力实测（补强 8.1）

```swift
let req = VNRecognizeTextRequest()
try req.supportedRecognitionLanguages()
```

| 项 | 实测值 |
|---|---|
| 支持语言总数 | **33** |
| 中文相关 | `["zh-Hans", "zh-Hant"]` |
| 含 zh-Hans | **true** |
| **默认识别语言** | **`["en_US"]`** |
| currentRevision | **3** |

**对照组实测（补做，2026-12-05）**

同一份 PDF 页（1241×1754）两种设置各跑一次：

| 设置 | 结果 |
|---|---|
| **不设 `recognitionLanguages`**（用默认 `["en_US"]`） | 检出 **7** 个文本框（**段数随图片与系统版本波动，复跑曾得 5，非定值**），**正确中文 0 字**。输出是乱码与西里尔字符混杂：`Ruifie \| #ReyeE`、`È[xJ*€`、`** V1.2`、`BRAND Reyee MODEL-0306 PFIT`、`06--11` |
| **显式设 `["zh-Hans", "en-US"]`** | **8 段**，主体正确；其中 2 段低置信 / 乱码（见 8.1） |

归档件：`ocr-default-lang.out`（默认语言对照组 stdout 原文）、`ocrdefault.swift` / `ocrdefault_bin`（对照组探针，仅去掉 `recognitionLanguages` 一行）。复算：`./ocrdefault_bin page1.png`。

**结论修正**：不是「整片漏识别」（一个字都认不出），而是「**检出了框、但中文全错**」。前者容易发现，后者更危险——文本框数量看着正常，内容全是废字，不做人工核对根本发现不了。

**另外两条未写进上一版的风险（同轮实测）**

1. **`automaticallyDetectsLanguage` 存在但默认 `false`**，且要到 `currentRevision=3` 才生效。即便打开它，本轮实测中英混排场景**仍然失败**——不能靠"自动检测"替代显式指定语言。
2. **`.fast` 识别档只支持 6 种语言，不含中文**。`accurate` 档支持 33 种含中文。M3 若为了提速把参数表识别切到 `.fast`，会**静默丢掉中文能力**，且不一定报错——这条比"默认 en_US"更隐蔽。

**对 M3 的实现约束（三条，缺一不可）**

1. `recognitionLanguages` 必须显式设 `["zh-Hans", "en-US"]`，不得依赖默认值或自动检测。
2. `recognitionLevel` 必须用 `.accurate`，不得用 `.fast`。
3. 识别结果须做一次「中文占比」自检——若中文段落的中文字符占比低于阈值，判为「语言设置错误」而不是「图片没有中文」，否则乱码会被当成正常输出流下去。

### 9.4 P-02 三条件最终状态

| 条件 | 状态 | 依据 |
|---|---|---|
| 编译可用 | **证成** | 整文件 rc=0、产出 .o 目标文件（字节数非定值，见第三节） |
| 运行可用 | **证成（窄口径）** | Vision OCR 实跑出字 + Liquid Glass 真实窗口渲染 + 0 网络连接。三条样本各跑一次 |
| 行为与文档一致 | **未证** | 只核到三类**元数据**：文档的最低 macOS 版本、`availableLanguages` 语言清单、符号在 SDK 中存在。**没有任何一条核对 API 的参数语义、返回值或错误条件**。App Intents 链路只说明 bundle record 建立、注册事务返回 0（受信注册失败 -67062），不说明行为符合文档 |

**为什么「行为一致」不能算证成**：文档写「macOS 13.0 起可用」而本机编译运行通过，证的是「不违反最低版本」，不是「行为如文档所述」。要证后者，必须逐条比对参数含义、返回值形态与错误条件——本轮一条都没做。

**结论边界**：本报告证的是「框架在本机可用且未违反文档声明的版本/语言约束」，**不证**「调用行为与文档逐条一致」，也**不证**「Shortcuts 界面里用户能看到并点到某个动作」——后者需人工打开 GUI 确认，属 M5 对拍范畴。

### 9.5 本节仍未做的事

- 未人工打开 Shortcuts.app 确认「配单」动作在界面可见。日志只证到「bundle record 建立 + 注册事务返回 0」，**受信注册实际失败（-67062）**，界面可见性不能由注册日志推出。
- 未用开发者证书签名，Team ID 缺失。
- 未把 App Intents 的 `perform()` 端到端跑一次（需要真实 Shortcuts 触发）。
- 未核对 Vision 的 `recognitionLevel` 精度差异与文档描述。
