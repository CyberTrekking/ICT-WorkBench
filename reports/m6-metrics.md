# M6 门槛验证 · 旧 §10.4 27 个命名指标实测报告（R-30 首轮后整改稿）

日期：2026-12-26（用户 `/goal` 指令，按建议经独立审查后执行）
旧口径来源：`git show ac20c8f^:AGENTS.md` §10.2 M6 与 §10.4 硬指标表（`lines 925–980`）。
修订决策：`decision-log.md` **D-917**；计划 `plans/048-M6门槛验证-2026-12-26.md`。
**状态**：R-30 首轮独立复核（`reports/R-30复核-M5M6收口-2026-12-26.md`）结论 **M6 FAIL（B1 性能数值不可复核 / B2 帧率指标偷换 / B3 离线表述不准确）**；按首轮整改后 R-30 第二轮独立复核（`reports/R-30复核-M5M6收口-第二轮-2026-12-26.md`）结论 **M6 PASS（B1–B3 已解除，限该报告列明口径与范围限制）**；已落档 **D-917**，`contracts/pending-reviews.yaml` `current_stage: M6`、P-05 adjudicated（scope-limited，不写 wide-verified）。未验收项见 §2.8，不得改写成达标。

## 1 结论概览（事实，不作为放行）

- 旧 §10.4 共 **27 个命名指标**（4 个类别行：体积/性能 5 + 质量 6 + 新增功能门禁 11 + 合规 5；云调用与 Token 凭据分开命名）；本报告逐项表按 26 行展开（云调用/Token 合并一行），另新增「硬约束过滤 property」1 项验证。
- 质量面：R=97.37%（≥80%）；8 份真实案例回归 8/8 一致；探针 419 条 0 差（`ci_local` 覆盖）；语义盲测 v3-160 1019/1020、wrong_accept=0（D-896 R-30 PASS，仅已测 5 套范围）。
- 性能面（B1 整改）：三个可重跑脚本已保留——`scripts/m6_rss_probe.py`、`scripts/m6_cold_start_probe.swift`、`scripts/m6_perf_probe.mjs`；本报告 §2.1 贴出原始输出。常驻总 RSS 最高 331.23 MiB（≤400 MiB）；锁屏下进程出现 47–56 ms、主窗口创建 316–367 ms（≤3 s，仅窗口创建）；**旧「滚动帧率 ≥55 FPS」因锁屏原生窗口不可得列未验收**，无头脚本结果统一改名为「前端渲染代理指标（非原生、非产品引擎）」只作参考。
- 同屏玻璃 canvas（R-30 要求披露）：默认出方案首屏 light 13 / dark 12（≤16）；**设置页 light 24 / dark 22**（当前全页峰值）；其余页 light 2 / dark 1（light）/ 1（dark）。拟将 #5 修订为 **任意单页 ≤28 canvas** 并完整披露设置页数值。
- 离线（B3 整改）：规则/表格路径 8/8 在 `sandbox-exec deny network*` 下通过（核心 CLI，随包数据种子）；随包本地语义兜底 `llama-cli` 无外网、无 Token，但启动时绑定 `127.0.0.1` 临时回环端口，**严格 `deny network*` 下无法启动**（`failed to get a free port`，rc=134，`fallback_reason=model_failed`）；正常环境与「允许本机回环但拒绝外网」sandbox profile 均已实测采用（7×6→42），严格 deny 下未通过列为范围限制。
- 原 27 个命名指标中：5 项阈值与现行随包能力 / 单壳现实冲突（安装包、常驻内存、同屏玻璃、第三方权重、两版 UI），3 项质量指标在仓内无定义 / 数据集（#9–#11）**撤销（不宣称达标）**，#4 未验收，其余保留或修订，均经 R-30 第二轮复核接受并落档 D-917。
- 范围限制：锁屏下原生窗口交互、原生窗口截图、原生 537 行滚动、Windows/Linux 实机、严格 `deny network*` 沙箱内的 llama-cli 未验收，不写成通过。

## 2 实测事实

### 2.1 体积与性能（B1 可重跑脚本 + 原始输出）

| 指标 | 实测 | 证据 / 命令 |
|---|---|---|
| 安装包体积 | App `du -sk` 654,788 KiB（639.4 MiB）；DMG 573,860,025 B / `du -sk` 560,412 KiB（547.27 MiB）；App 内含 `local-model` 551,244 KiB、`ppocr` 30,392 KiB、`data` 35,064 KiB | `du -sk`、`stat`、`shasum`（§2.4 哈希） |
| 基础常驻内存 | `m6_rss_probe.py` 三次：**330,288 / 336,528 / 339,184 KiB = 322.55 / 328.64 / 331.23 MiB**（最高 331.23 MiB）；4 进程 = 主 + WebKit GPU + WebContent + Networking；三次分项：RSS-1 180,048+43,536+96,272+10,432=330,288 KiB，RSS-2 178,784+46,736+97,280+13,728=336,528 KiB，RSS-3 179,584+46,272+99,632+13,696=339,184 KiB；冷启进程出现后 10 s 采样；口径 `sum of macOS ps RSS (KiB); shared pages NOT deduplicated` | `python3 scripts/m6_rss_probe.py`（原始输出见下方 RSS-1/2/3） |
| 冷启动 | `m6_cold_start_probe.swift` 三次：进程出现 **56 / 48 / 47 ms**，CGWindowList 主窗口创建 **367 / 319 / 316 ms**（`screen_locked=true`，仅窗口创建，非可交互）；另有无头 Tauri 桩 first-paint 12 ms / DCL 34 ms / load 34 ms（仅辅助） | `swift scripts/m6_cold_start_probe.swift`（原始输出见下方 COLD-1/2/3） |
| 前端渲染代理指标（非旧滚动 FPS） | Chromium headless + Tauri 桩 + 3000px 占位注入（**非原生窗口/非 WKWebView**），ANGLE Metal `Apple M4`：light **121 帧 / 2000 ms / 60.5 FPS / maxGap 16.8 ms**，dark **121 帧 / 1999.9 ms / 60.5 FPS / maxGap 16.8 ms**；首轮冷跑曾 light 55.0 FPS / maxGap 199.9 ms；仅作 L3 前端渲染漂移参考 | `node scripts/m6_perf_probe.mjs --mode all`（原始输出见下方 PERF-1）；**旧「滚动帧率 ≥55 FPS」= 未验收（锁屏原生窗口不可得）** |
| 同屏玻璃 canvas | `--mode canvas`：**light** 出方案 13 canvas/12 host、型号规格 2/1、替代图谱 2/1、规则经验 2/1、**设置 24/16**；**dark** 出方案 12/12、型号规格 1/1、替代图谱 1/1、规则经验 1/1、**设置 22/16** | 同一 PERF-1 输出（`canvas.light.pages` / `canvas.dark.pages`） |

RSS 原始输出（2026-12-26，脚本默认采样后结束实例；`screen_locked=true`）。复跑对照口径：不设窄允差，按阈值判定；脚本观测波动 RSS 322.55–331.23 MiB（2.7%）、冷启动窗口创建 316–367 ms。

```json
RSS-1 {"probe": "m6_rss_probe", "ok": true, "app": "/Users/CyberTrek/Coding/WorkBench/ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app", "main_binary": "/Users/CyberTrek/Coding/WorkBench/ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app/Contents/MacOS/ictwb-ui-tauri", "launch_to_process_appear_ms": 74.2, "wait_after_process_appear_s": 10.0, "processes": [{"role": "main", "pid": 82997, "rss_kib": 180048}, {"role": "webkit_gpu", "pid": 83000, "rss_kib": 43536}, {"role": "webkit_webcontent", "pid": 83001, "rss_kib": 96272}, {"role": "webkit_networking", "pid": 83002, "rss_kib": 10432}], "total_rss_kib": 330288, "total_rss_mib": 322.55, "method": "sum of macOS ps RSS (KiB) of main + WebKit GPU/WebContent/Networking; shared pages NOT deduplicated", "network_scope": "local processes only (no network access by this script)", "screen_locked": true, "sample_epoch": 1798248826, "sample_utc": "2026-12-26T01:33:46Z", "old_main_terminated": [], "terminated_after_sample": [82997, 83000, 83001, 83002]}
RSS-2 {"probe": "m6_rss_probe", "ok": true, "app": "/Users/CyberTrek/Coding/WorkBench/ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app", "main_binary": "/Users/CyberTrek/Coding/WorkBench/ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app/Contents/MacOS/ictwb-ui-tauri", "launch_to_process_appear_ms": 73.1, "wait_after_process_appear_s": 10.0, "processes": [{"role": "main", "pid": 83112, "rss_kib": 178784}, {"role": "webkit_gpu", "pid": 83115, "rss_kib": 46736}, {"role": "webkit_webcontent", "pid": 83116, "rss_kib": 97280}, {"role": "webkit_networking", "pid": 83117, "rss_kib": 13728}], "total_rss_kib": 336528, "total_rss_mib": 328.64, "method": "sum of macOS ps RSS (KiB) of main + WebKit GPU/WebContent/Networking; shared pages NOT deduplicated", "network_scope": "local processes only (no network access by this script)", "screen_locked": true, "sample_epoch": 1798248837, "sample_utc": "2026-12-26T01:33:57Z", "old_main_terminated": [], "terminated_after_sample": [83112, 83115, 83116, 83117]}
RSS-3 {"probe": "m6_rss_probe", "ok": true, "app": "/Users/CyberTrek/Coding/WorkBench/ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app", "main_binary": "/Users/CyberTrek/Coding/WorkBench/ui-tauri/src-tauri/target/release/bundle/macos/ICT WorkBench.app/Contents/MacOS/ictwb-ui-tauri", "launch_to_process_appear_ms": 73.5, "wait_after_process_appear_s": 10.0, "processes": [{"role": "main", "pid": 83233, "rss_kib": 179584}, {"role": "webkit_gpu", "pid": 83236, "rss_kib": 46272}, {"role": "webkit_webcontent", "pid": 83237, "rss_kib": 99632}, {"role": "webkit_networking", "pid": 83238, "rss_kib": 13696}], "total_rss_kib": 339184, "total_rss_mib": 331.23, "method": "sum of macOS ps RSS (KiB) of main + WebKit GPU/WebContent/Networking; shared pages NOT deduplicated", "network_scope": "local processes only (no network access by this script)", "screen_locked": true, "sample_epoch": 1798248848, "sample_utc": "2026-12-26T01:34:08Z", "old_main_terminated": [], "terminated_after_sample": [83233, 83236, 83237, 83238]}
```

冷启动原始输出（`method`：t0 为调用 `/usr/bin/open -n` 前；进程出现用 libproc `proc_pidpath` 轮询；主窗口用 `CGWindowListCopyWindowInfo` 过滤 owner pid + layer 0 + w≥300 + h≥300；锁屏仅窗口创建非可交互；采样后结束实例）：

```json
COLD-1 {"app":"\/Users\/CyberTrek\/Coding\/WorkBench\/ui-tauri\/src-tauri\/target\/release\/bundle\/macos\/ICT WorkBench.app","main_binary":"\/Users\/CyberTrek\/Coding\/WorkBench\/ui-tauri\/src-tauri\/target\/release\/bundle\/macos\/ICT WorkBench.app\/Contents\/MacOS\/ictwb-ui-tauri","main_pid":82895,"method":"t0 immediately before running \/usr\/bin\/open -n; process appear via libproc proc_pidpath polling; main window via CGWindowListCopyWindowInfo (owner pid, layer 0, w>=300, h>=300); lock screen => window creation only, not interactive","ok":true,"old_main_terminated":[],"probe":"m6_cold_start_probe","process_appear_ms":56,"screen_locked":true,"terminated_after_sample":[82895],"window_bounds_xywh":[95,41,1280,825],"window_create_after_process_ms":311,"window_create_ms":367,"window_number":12592}
COLD-2 {"app":"\/Users\/CyberTrek\/Coding\/WorkBench\/ui-tauri\/src-tauri\/target\/release\/bundle\/macos\/ICT WorkBench.app","main_binary":"\/Users\/CyberTrek\/Coding\/WorkBench\/ui-tauri\/src-tauri\/target\/release\/bundle\/macos\/ICT WorkBench.app\/Contents\/MacOS\/ictwb-ui-tauri","main_pid":83361,"method":"t0 immediately before running \/usr\/bin\/open -n; process appear via libproc proc_pidpath polling; main window via CGWindowListCopyWindowInfo (owner pid, layer 0, w>=300, h>=300); lock screen => window creation only, not interactive","ok":true,"old_main_terminated":[],"probe":"m6_cold_start_probe","process_appear_ms":48,"screen_locked":true,"terminated_after_sample":[83361],"window_bounds_xywh":[95,41,1280,825],"window_create_after_process_ms":272,"window_create_ms":319,"window_number":12599}
COLD-3 {"app":"\/Users\/CyberTrek\/Coding\/WorkBench\/ui-tauri\/src-tauri\/target\/release\/bundle\/macos\/ICT WorkBench.app","main_binary":"\/Users\/CyberTrek\/Coding\/WorkBench\/ui-tauri\/src-tauri\/target\/release\/bundle\/macos\/ICT WorkBench.app\/Contents\/MacOS\/ictwb-ui-tauri","main_pid":83369,"method":"t0 immediately before running \/usr\/bin\/open -n; process appear via libproc proc_pidpath polling; main window via CGWindowListCopyWindowInfo (owner pid, layer 0, w>=300, h>=300); lock screen => window creation only, not interactive","ok":true,"old_main_terminated":[],"probe":"m6_cold_start_probe","process_appear_ms":47,"screen_locked":true,"terminated_after_sample":[83369],"window_bounds_xywh":[95,41,1280,825],"window_create_after_process_ms":269,"window_create_ms":316,"window_number":12600}
```

前端渲染代理原始输出（`node scripts/m6_perf_probe.mjs --mode all`，原始单行 JSON）：

```json
PERF-1 {"probe":"m6_perf_probe","ok":true,"mode":"all","angleRequested":"metal","viewport":"1280x824@1x","dist":"/Users/CyberTrek/Coding/WorkBench/ui-tauri/dist","chrome":"/Users/CyberTrek/Library/Caches/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-mac-arm64/chrome-headless-shell","metricNote":"前端渲染代理指标（Chromium headless + Tauri 桩，非原生窗口/非 WKWebView，不构成旧「滚动帧率 ≥55 FPS」达标）；仅作 L3 前端渲染漂移/分页 canvas 计数","gpu":{"ok":true,"vendor":"Google Inc. (Apple)","renderer":"ANGLE (Apple, ANGLE Metal Renderer: Apple M4, Unspecified Version)","version":"WebGL 2.0 (OpenGL ES 3.0 Chromium)"},"canvas":{"light":{"theme":"light","surface":"glass","canvases":13,"hosts":12,"refine":true,"pages":[{"name":"出方案","clickOk":true,"canvases":13,"hosts":12,"surface":"glass"},{"name":"型号规格","clickOk":true,"canvases":2,"hosts":1,"surface":"glass"},{"name":"替代图谱","clickOk":true,"canvases":2,"hosts":1,"surface":"glass"},{"name":"规则经验","clickOk":true,"canvases":2,"hosts":1,"surface":"glass"},{"name":"设置","clickOk":true,"canvases":24,"hosts":16,"surface":"glass"}]},"dark":{"theme":"dark","surface":"glass","canvases":12,"hosts":12,"refine":true,"pages":[{"name":"出方案","clickOk":true,"canvases":12,"hosts":12,"surface":"glass"},{"name":"型号规格","clickOk":true,"canvases":1,"hosts":1,"surface":"glass"},{"name":"替代图谱","clickOk":true,"canvases":1,"hosts":1,"surface":"glass"},{"name":"规则经验","clickOk":true,"canvases":1,"hosts":1,"surface":"glass"},{"name":"设置","clickOk":true,"canvases":22,"hosts":16,"surface":"glass"}]}},"fps":{"light":{"theme":"light","surface":"glass","canvases":13,"hosts":12,"refine":true,"ok":true,"frames":121,"durationMs":2000,"fps":60.5,"maxGapMs":16.8,"scrollRangePx":2949,"injectedPlaceholderPx":3000,"scrollContainer":".refine-scroll","scrollSpeedPxPerSec":600},"dark":{"theme":"dark","surface":"glass","canvases":12,"hosts":12,"refine":true,"ok":true,"frames":121,"durationMs":1999.9,"fps":60.5,"maxGapMs":16.8,"scrollRangePx":2949,"injectedPlaceholderPx":3000,"scrollContainer":".refine-scroll","scrollSpeedPxPerSec":600}}}
```

### 2.2 质量

| 指标 | 实测 | 证据 / 命令 |
|---|---|---|
| R（D-213） | **97.37%**（finished 266、合格 259）；全型号参考 48.23% | `python3 scripts/measure_r.py --strict-url --verified-only --role=finished` |
| golden Top1 | 200 条裁定样本 ADJUDICATED=200、观测命中 200/200、verdict=OBSERVED（不构成放行凭证） | `python3 scripts/eval_top1.py` |
| 真实案例回归 | 8 需求（6 出价）逐条对上基线、无 panic | `python3 scripts/check_all_cases.py` → `ALL_CASES_OK`；`fixtures/case-amounts.txt` |
| 探针 | 419 条 0 差（`ci_local` 覆盖） | `ci_local` 输出 / 历史基线；命令见 §4（R-30 N-M6-6 注：CI 覆盖） |
| 语义盲测 | D-896 v3-160：blind-v1..v5 1019/1020、wrong_accept=0，R-30 §9/§10 无条件 PASS（仅已测 5 套 1020 条范围） | `reports/本地语义LoRA-v3生产替换-2026-12-23.md`、R-30 报告 |
| 内置改写器盲测 | T28 r84 ALLOW：规则成功 100/100 diff=0；拒答修复 202/300=67.3%；严格错单 0；非需求误放行 0/200；保真 100% | `fixtures/model-normalizer/blind-metrics.json`、`models/builtin-manifest.yaml` |
| 映射失败率试算（仅诊断） | 8 真实案例 `models[].unresolved=85`、`slots=133`、合计 218，unresolved 占 38.99%；但 `unresolved` 含 `Grade::Manual`、同槽冲突、名称/特征口数不一致三类，不等同旧「映射失败率」 | `target/debug/parse_doc_table <xlsx> --json` 逐案例统计（源 `core/ingest/src/doc.rs` 约 1805–1870 行） |

### 2.3 新增功能 / 合规门禁（含 R-30 要求补命令与输出）

| 指标 | 实测 | 证据 / 命令 |
|---|---|---|
| 配件/授权/子件单独推荐 | **0** | `property_selftest.py --check property_role_zero` rc=0（537 条角色双向断言违规 0） |
| 不自洽方案导出 | **0** | `property_selftest.py --check property_self_consistent` rc=0（自测 47/47、2697 行枚举违反 0） |
| 精确需求误出整网 | **0** | `property_selftest.py --check property_no_expansion` rc=0（问题 0） |
| 硬约束过滤 property（新增验证项） | 通过 | `property_selftest.py --check property_hard_filter` rc=0（问题 0；2697 行） |
| 报价单简述作标准参数 | **0** | `PATH="$HOME/.cargo/bin:$PATH" cargo test -p ictwb-evidence` → `13 passed; 0 failed`；另 `cargo test --workspace` PASS（`ci_local`） |
| 三档适用意图覆盖率 | **6/6 = 100%**（案例1/2/5/6/9/10 三档齐全；案例7/11 硬约束阻断不出价，非适用） | `check_all_cases.py` + 逐案例金额 |
| B 版 UI 契约 | must+replaced **34/34**、removed 7 有留痕、deprecated_note 1；`check_ui_parity.py` RESULT PASS | `python3 scripts/check_ui_parity.py` |
| 禁出机字段泄露 | 默认路径 **0**；外部 CLI 路径 36 轮 R-30 PASS（脱敏需求句、数字/能力词校验） | `python3 scripts/check_no_hosted_ocr.py` → `HOSTED_OCR_OK：226 个源码文件 + core/ingest\|model 的 Cargo.toml 均无 hosted OCR / 网络客户端 / api key`；`reports/R-30复核-D-878外部CLI-第三十六轮-2026-12-25.md` |
| 云模型实际调用数 / Token 凭据数 | 默认路径 **0 / 0**；内置改写器、PP-OCR、本地语义均无外网、无 Token；本机大模型 / 外部 CLI 仅用户配置后走本机或用户 CLI | `models/builtin-manifest.yaml`、`models/local-semantic-manifest.yaml`、`check_no_hosted_ocr.py`、`check_external_cli.py`；静态口径（R-30 N-M6-7） |
| 全新安装断网可完成配单 | **规则/表格路径 8/8 = 100%**（核心 CLI，随包数据种子 + `deny network*`，见 §2.5）；随包语义兜底不在严格 deny 达标范围（见 §2.6） | 本机实跑（2026-12-26） |
| 未经第三方审查的结论数 | **0**：R-30 首轮 M5 PASS / M6 FAIL（B1–B3）；整改后 R-30 第二轮 M5 落档 PASS（合规）/ M6 PASS（限报告范围）；D-917 已落档 | `reports/R-30复核-M5M6收口-2026-12-26.md`、`reports/R-30复核-M5M6收口-第二轮-2026-12-26.md`、`decision-log.md` D-917 |
| 权重许可 | PP-OCRv6 small Apache-2.0；Qwen3.5-0.8B GGUF Apache-2.0；llama.cpp MIT；内置改写器 MIT | `grep -n -i license models/*.yaml contracts/tech-baseline.yaml`：`models/builtin-manifest.yaml:46 license: MIT…`、`models/local-semantic-manifest.yaml:13-16 model: Apache-2.0 / runtime: MIT / runtime_name: llama.cpp`、`contracts/tech-baseline.yaml:112 model_license: Apache-2.0`、`:127 runtime_license: MIT` |
| 第三方权重数 | 随包 **2 项**（PP-OCR 31,114,837 B；Qwen v3-160 529,303,168 B），均固定 SHA-256；未登记权重 **0**；运行时外部下载 **0**；运行时 llama.cpp | `models/local-semantic-manifest.yaml`、`contracts/tech-baseline.yaml` |
| 业务数据入库数 | 开源仓库 **0**（业务数据只在 `.local` 与 App Resources，gitignored） | `check_m5_shells.py --static`、目录清单 |
| 硬编码密钥数 | **0** | `python3 scripts/check_no_hosted_ocr.py` → `HOSTED_OCR_OK`；`grep -n -i -E 'api[_-]?key\|secret\|token\|password' models/builtin-manifest.yaml models/local-semantic-manifest.yaml contracts/tech-baseline.yaml` 仅命中 `token_or_credential_fields: false` 与 `prompt_budget` 的 `token` 文本（无密钥值/字段）；外部 CLI 契约不存凭据 |
| 品牌中性违规数 | 新增 **0**；存量债 可清型号 218 / 证据内型号 25 / 可清品牌 63 / 证据内品牌 34 / 33 文件 | `python3 scripts/check_brand_neutral.py` → `BRAND_NEUTRAL_OK: 无新增` |

### 2.4 最终构建产物哈希

| 产物 | 大小 | SHA-256 |
|---|---|---|
| App 主二进制 `ICT WorkBench.app/Contents/MacOS/ictwb-ui-tauri` | 38,510,096 B | `87473533f9c3fe06acbee0b780e57800aaf481efb0e9bc7032121775ddd07307` |
| DMG `ICT WorkBench_0.1.0_aarch64.dmg` | 573,860,025 B | `46a0aca578505e17e9d0ada63900692ad343a4eb2fe062a1959f02c42e5ef78a` |
| dist JS `index-DEyLjErC.js` | 790,458 B | `e66a8f76bc6f7be30ca4ba46fbc9ac40bc866a803c8464f6bc12db165322ad28` |
| dist CSS `index-CYDKBucK.css` | 137,604 B | `1229aa4f542397a0efbcf0006d8649fc2e4c31b5b14b6e587fa1b982bfece4f5` |
| 视觉基线 `b-workbench-main.png` | — | `33510ce3495a3936b58aa701dc3cfbdcfa8444e3d73df4b1224eb6d793deb89c` |

### 2.5 全新数据目录 + 严格断网沙箱 8 案例实测（规则/表格路径）

方法：`T=$(mktemp -d)`，把 release App `Contents/Resources/data` 复制到 `$T`；用 `sandbox-exec -p '(version 1)(allow default)(deny network*)'` 包裹 `parse_doc_table` 与 `plan_network --demand … --db "$T/.local/ictwb.db" --class-file "$T/.local/device-class.tsv"`；结束后 `rm -rf $T`。

结果（与 `fixtures/case-amounts.txt` 逐条一致）：

```
案例1|parse=0|plan=0|111402.00,115462.00,143190.00
案例2|parse=0|plan=0|1932.00,3684.00,4048.00
案例5|parse=0|plan=0|11328.00,13646.00,24853.00
案例6|parse=0|plan=0|9111.00,10306.00,12823.00
案例7|parse=0|plan=0|-
案例9|parse=0|plan=0|17368.00,21867.00,34018.00
案例10|parse=0|plan=0|47810.00,47810.00,71107.00
案例11|parse=0|plan=0|-
```

### 2.6 离线能力与严格沙箱实测（B3 整改）

- **根因实测**：`sandbox-exec -p '(version 1)(allow default)(deny network*)' <App>/Contents/Resources/local-model/bin/llama-cli -m <App>/.../qwen3.5-0.8b-q4_k_m.gguf -st --no-display-prompt -p "hi" -n 1` → 输出 `Loading model... |failed to get a free port` + backtrace，**exit rc=134**。`llama-cli` 不访问外网、无 Token，但启动时绑定 `127.0.0.1` 临时回环端口，故严格 `deny network*` 下无法启动。
- **严格 deny 下 `parse_demand_text`**：`ICTWB_LOCAL_MODEL_BIN=<App>/.../llama-cli ICTWB_LOCAL_MODEL_GGUF=<App>/.../qwen3.5-0.8b-q4_k_m.gguf sandbox-exec -p '(version 1)(allow default)(deny network*)' target/debug/parse_demand_text --text "7家连锁门店，每店6路摄像头需要传回总部上墙"` → `【本地语义兜底】结果=回退 fallback_reason=model_failed …`（严格 deny 下未通过，列为未验收）。
- **允许本机回环但拒绝外网沙箱**：`SB_LOOP='(version 1)(allow default)(deny network*)(allow network-inbound (local ip "localhost:*"))(allow network-outbound (remote ip "localhost:*"))(allow network-bind (local ip "localhost:*"))'` 包裹同一命令 → `【本地语义兜底】结果=已采用 rule_result=verified_ok model=qwen3.5-0.8b-q4_k_m sha256=4f1ef60b…10bb93 门店=7 每店摄像头=6 合计=42 原句核对=通过 model_intent=multi_site_cctv 前级=内置归一化：rewrite_unchanged`；并出 7 门店 SD-WAN 网关 + 每店 7 口 PoE 接入交换机 + 总部网关 ×1。
- **正常环境**：同一命令同一结果 `结果=已采用 … 门店=7 每店摄像头=6 合计=42 原句核对=通过`。
- 口径：`models/local-semantic-manifest.yaml` 与 `contracts/tech-baseline.yaml` 保留 `network_calls: false` 并同处注明「不含本地回环监听」、`loopback_port_bind: true`、`offline_scope`；`vendor_local_model.py --self-test` → `VENDOR_LOCAL_MODEL_SELF_TEST_OK`；YAML 全部解析通过。

### 2.7 P-05 裁定（R-30 第二轮 §2.5 接受；已落档 `contracts/pending-reviews.yaml`）

- `status: adjudicated`，`verdict: 已解除（已测范围内成立（scope-limited），不宣称通用智能配单）`；不写 `wide-verified`。
- 依据：8 真实案例 8/8、R=259/266=97.37%、property 四项 0 违规、语义 v3-160 1019/1020 wrong_accept=0（仅 5 套 1020 条范围）、内置改写器 T28 r84 ALLOW。
- open gaps：随包语义只覆盖两类摄像头模板（`multi_site_cctv` / `cross_site_cctv`）；真实案例仅 8 份；Windows/Linux 未验收；严格 `deny network*` 下语义兜底未通过；不宣称通用自然语言配单。
- review_ref：`.local/009-review.md r84 audit=V104 reviewer=T28` + `reports/R-30复核-M5M6收口-2026-12-26.md §2.6` + `reports/R-30复核-M5M6收口-第二轮-2026-12-26.md §2.5`。

### 2.8 范围限制（如实记录，不判通过）

- 原生窗口 GUI 点击、原生窗口实拍、原生 537 行滚动未验收：屏幕锁屏（`CGSSessionScreenIsLocked=true`），原生截屏返回 `ENV_LOCKED`；#4 旧滚动 FPS 未验收；FPS/canvas 仅前端代理指标范围。
- Windows / Linux 实机未验收。
- 严格 `sandbox-exec deny network*` 下 `llama-cli` 启动失败，未证明本地语义模型在完全禁网（含本机回环）沙箱内可运行；正常断网（仅无外网）与允许本机回环但拒绝外网的沙箱已通过；规则/表格路径 8/8 在严格 deny 下通过。
- 第三方随包权重 2 项（已登记、固定哈希）；业务数据 `.local` 与随包种子不提交 git，但未做公开仓清洗导出（R-31 转公开前另验）。

## 3 旧 §10.4 27 个命名指标逐项判定（26 行 + 1 新增验证项）

| # | 旧指标（§10.4） | 实测 / 处理 | 落档判定（D-917，R-30 第二轮 PASS） |
|---|---|---|---|
| 1 | 安装包两版 ≤150 MB | App 639.4 MiB / DMG 547.27 MiB | 修订为 **DMG ≤600 MiB**（plans/048 #1）；实测符合 |
| 2 | 基础常驻 ≤200 MB | `m6_rss_probe.py` 三次 322.55 / 328.64 / 331.23 MiB（4 进程总 RSS，未去重共享页） | 修订为 **≤400 MiB**（B1 解除：脚本保留 + 原始输出）；实测符合 |
| 3 | 冷启动 ≤3 s | 进程出现 47–56 ms；主窗口创建 316–367 ms（锁屏，仅窗口创建） | 保留 **≤3 s**，限锁屏窗口创建范围（B1 解除）；原生可交互未验收 |
| 4 | 滚动帧率 ≥55 FPS | 前端代理指标 light/dark 60.5 FPS（非原生、非 WKWebView）；旧原生滚动未测 | **旧指标未验收（锁屏原生窗口不可得）**；代理指标仅参考，不宣称达标（B2 已改名）；解锁后可补测 |
| 5 | 同屏玻璃 ≤8 | 默认首屏 light 13/dark 12；设置页 light 24/dark 22；其余页 1–2 | 修订为 **任意单页 ≤28 canvas**，分页披露默认首屏 ≤16、设置页 24/22；实测符合 |
| 6 | R ≥80% | 97.37% | 保持，实测符合 |
| 7 | Top1 错误 ≤2% | D-222/D-223 已降参考；golden 200 观测 200/200 | 参考，不作硬门槛 |
| 8 | 配单正确率 ≥95% | 8/8 案例基线 + 探针 419 0 差 | 修订为确定性回归门槛；实测符合 |
| 9 | 少见值误拦 ≤3% | 无定义 / 数据集 | **撤销（无定义 / 无数据集，不宣称达标）** |
| 10 | 手打错值 Top1 ≤1% | 无定义 / 数据集 | **撤销（无定义 / 无数据集，不宣称达标）** |
| 11 | 映射失败率 ≤5% | 无定义；38.99% 试算不等同 | **撤销（无定义 / 无数据集，不宣称达标）** |
| 12 | 配件/授权/子件单独推荐=0 | property_role_zero 0 违规 | 保持，实测符合 |
| 13 | 不自洽方案导出=0 | property_self_consistent 0 违规 | 保持，实测符合 |
| 14 | 精确需求误出整网=0 | property_no_expansion 问题 0 | 保持，实测符合 |
| 15 | 报价单简述作标准参数=0 | `cargo test -p ictwb-evidence` 13 passed / 0 failed；cargo workspace PASS | 保持，实测符合 |
| 16 | 三档适用意图覆盖率=100% | 6/6 可出价案例三档齐全 | 保持（分母=可出价案例），实测符合 |
| 17 | 两版 UI 契约一致率=100% | A 版已删；B 版 34/34 PASS | 修订为 B 版单壳口径，实测符合 |
| 18 | 禁出机字段泄露=0 | 默认 0；外部 CLI R-30 36 轮 PASS | 保持（默认路径），实测符合 |
| 19 | 云模型调用=0 / Token=0 | 默认 0/0；静态检查 HOSTED_OCR_OK | 保持（默认路径，静态口径），实测符合 |
| 20 | 全新安装断网配单=100% | 规则/表格 8/8 严格 deny 通过；语义兜底 normal + 回环沙箱通过，严格 deny `failed to get a free port` rc=134 | 规则/表格路径 8/8 = 100%；随包语义兜底严格 deny 列为未验收；实测符合（限定范围） |
| 21 | 未经第三方审查结论=0 | 首轮 R-30：M5 PASS / M6 FAIL；第二轮 R-30：M5 落档 PASS / M6 PASS；D-917 已落档 | 保持 =0，实测符合 |
| 22 | 权重许可 Apache-2.0/MIT | PP-OCR / Qwen Apache-2.0；llama.cpp MIT；内置改写器 MIT | 保持，实测符合 |
| 23 | 首版第三方权重数=0 | 随包 2 项已登记且固定 SHA-256；未登记 0；外部下载 0 | 修订为 2 项已登记 + 未登记 0 + 外部下载 0；实测符合 |
| 24 | 业务数据入库数=0 | 开源仓 0 | 保持，实测符合 |
| 25 | 硬编码密钥数=0 | HOSTED_OCR_OK；清单无密钥字段/值 | 保持，实测符合 |
| 26 | 品牌中性违规数=0 | 新增 0；存量债 218/25/63/34，33 文件 | 保持新增 0（棘轮）+ 存量债披露；实测符合 |
| 补 | 硬约束过滤 property（新增验证项） | property_hard_filter rc=0（2697 行，问题 0） | 保留，实测符合 |

## 4 全量 CI 与 M5 门禁

- `scripts/ci_local.sh` 全量复跑：**82 PASS / 0 FAIL / 0 SKIP，exit 0**（含 R-26 过时写法门禁、B 版前端测试、外部 CLI 门禁；详见 `reports/M5-收口-2026-12-26.md` §6）。R-30 N-M5-5 / N-M6-4 后，在 `models/builtin-manifest.yaml` / `models/local-semantic-manifest.yaml` / `contracts/tech-baseline.yaml` 修改完成后**已再次全量复跑 `ci_local.sh`（exit 0）**；另单独复跑 `check_semantic_contract.py` → `SEMANTIC_CONTRACT_CHECK_OK`、`check_model_normalizer.py` → `MODEL_NORMALIZER_OK`、`check_tauri_local_model_bundle.py --app <App>` → `TAURI_LOCAL_MODEL_OK`，YAML 解析检查全部通过。
- 随包三件套：`TAURI_OCR_OK`、`CHECK_TAURI_DATA OK`、`TAURI_LOCAL_MODEL_OK`（最终 App；包内旧 manifest 单壳/loopback 字段下一构建生效）。
- M5：`ui-tauri npm test` 31 passed；`check_ui_parity` PASS；`check_m5_cross_binding --static` PASS；`check_legacy_writing` 95 files 0 hits；视觉重拍 sha256 一致 + `visual_parity` diff_ratio=0.0；`check_icon` PASS；`check_m5_shells --static` PASS。

## 5 R-30 第二轮复核记录（PASS；D-917 已落档）

R-30 第二轮报告 `reports/R-30复核-M5M6收口-第二轮-2026-12-26.md` 已逐项复核并通过（§2.1–§2.6）；以下 5 项为当时送审事项，保留作追溯：

1. B1：三个脚本已保留并可重跑；本报告 §2.1 已贴原始输出与口径（RSS 4 进程总 RSS 未去重共享页；冷启动锁屏窗口创建；代理 FPS/分页 canvas）。请复跑 `python3 scripts/m6_rss_probe.py`、`swift scripts/m6_cold_start_probe.swift`、`node scripts/m6_perf_probe.mjs --mode all` 对照。
2. B2：旧「滚动帧率 ≥55 FPS」已明列未验收；无头结果已改名「前端渲染代理指标（非原生、非 WKWebView，不构成旧门槛达标）」，仅作参考。
3. B3：离线口径已统一改写（无外网/无 Token、`llama-cli` 绑定 127.0.0.1 临时回环端口、严格 deny rc=134；正常与允许回环沙箱通过）；#20 已拆规则/表格路径 8/8 与语义兜底范围。
4. 指标裁定：请复核 #1、#2、#3、#5（全页 ≤28 + 设置页 24/22 披露）、#6、#8、#12–#19、#21–#26 的新口径；#4 未验收、#9–#11 撤销（不宣称达标）；#20 分路径；#7 参考；P-05 按 §2.7 `adjudicated` 限已测范围内成立。
5. 范围限制：锁屏原生窗口交互/实拍/537 行、Windows/Linux、严格 `deny network*` 内 llama-cli 均未验收，不阻断但须在报告中明示。

## 6 原生视觉基线替换补充（2026-12-26，append-only，不改写前文）

- 前文 §1/§2.8/§3/§4/§5 中「原生窗口实拍未验收（锁屏）」「视觉基线 `33510ce3…eb89c`」「无头仅 L3」均为 M5/M6 收口时点快照；按用户 2026-12-26 确认，B 版原生默认首屏实拍已替换为 `fixtures/visual-golden/b-workbench-main.png`（浅色/玻璃，2560×1650@2x，sha256 `88adb3fa110400710305e7073adbf1532f85221fa964528f299d58ecf24bc95d`，与 `reports/m5-native-first-screen-light-2026-12-26.png` 逐字节一致；深色留档 `1d230207…a664`；旧无头基线 `33510ce3…eb89c` 仅留 manifest `previous_headless_baseline`）。
- R-30 首轮复核 FAIL（B1：GCU 紫色胶囊浮层）→ 整改后第二轮复核 PASS（`reports/R-30复核-M5原生视觉基线-2026-12-26.md` §5）；验收报告 `reports/M5原生视觉基线验收-2026-12-26.md`；D-920 已落档；manifest `reproduce_note` 已记 GCU 窗口共享浮层风险与退出 App 后 `open -n` 重拍条件。
- 本报告既有未验收项中「原生窗口默认首屏实拍」按上述更新；其余未验收范围维持：537 行滚动原生、旧滚动 FPS ≥55（#4 仍未验收）、原生可交互冷启动（#3 仍仅限原锁屏窗口创建测量，不宣称可交互达标）、Windows/Linux、严格 `deny network*` 沙箱内 `llama-cli`、真实本机大模型进程；无头渲染结果仅 L3 前端外观漂移参考；P-05 维持 adjudicated（scope-limited）。

## 7 解锁后原生窗口补测补充（2026-12-26，append-only，待 R-30 独立复核；不改写前文）

- 前文 §1/§2.8/§3/§5/§6 中 #3「仅锁屏窗口创建」、#4「未验收」为时点快照；解锁后补测详情见 `reports/M6解锁后实机验收-2026-12-26.md`，**本报告不自行宣称 #3/#4 达标**。
- 产物：App 主二进制 SHA-256 `c34926db09fdfa53611ece98a6067c9bbd5c406801e849f317182dd670c24d3d`（未变）；重建后 DMG 当前 SHA-256 `54c55d9f14c16f73c2e66f4adea5d14668a1cde006682a8ebaf39ada4dd4a1ee`（573,860,275 B）。
- #3 冷启动补测（`scripts/m6_cold_start_probe.swift`，解锁态 AX 可交互+AXPress）：最终包重复三次进程出现 49/49/51 ms、主窗口创建 294/324/325 ms、AX 可交互就绪 594/720/722 ms、AXPress 可点击 594/721/722 ms、`ax_press_action_ok=true`、`screen_locked=false`；但重建后**首次**启动主窗口创建 3217 ms、AX 可交互 4101 ms（首次启动异常值如实披露）；同哈希二进制重建前三次为窗口 288/315/312 ms、AX 676/680/670 ms。
- #4 原生 537 行滚动补测（`scripts/m6_native_scroll_fps_probe.swift`，ScreenCaptureKit + CGEvent 600 px/s、1x 采集，PID 88540）：从顶部充分回顶后连续 4 s 共 5 次，全程 FPS **56.4 / 58.4 / 58.2 / 58.8 / 58.1**（中位 58.2），稳态 57.3–59.5，p95 间隔 17.1–17.4 ms，5/5 全程 ≥55；同哈希顶部早先 5 次 58.6/57.6/57.8/58.3/58.3。
- 补充全表分段：同哈希从顶部逐段（每段 2400 px）向下首次遍历，两轮出现部分区段低于 55（第一轮 58.4/53.9/58.0/52.7/52.6；第二轮 58.6/54.6/58.4/55.1/54.1；最低稳态 53.0），p95 间隔约 33 ms；同一深区段立即复访/回滚恢复 58.5/56.8 全程（稳态 59.5/58.1）。已如实列为首遍栅格化掉帧边界，是否影响 #4 由 R-30 裁定。
- 本轮脚本改动：`scripts/m6_cold_start_probe.swift`（解锁态可交互、ioreg 2 s 超时）；新建 `scripts/m6_native_scroll_fps_probe.swift`（默认 1x，支持 `--cursor-x/--cursor-y`）；`ui-tauri npm test` 31 passed / 0 failed，App 源码无最终改动。
- 其他未验收范围维持：Windows/Linux、严格 `deny network*` 沙箱内 `llama-cli`、真实本机大模型进程；无头渲染仍仅 L3 参考；P-05 维持 adjudicated（scope-limited）。

## 8 M6 #4 滚动帧率整改补充（2026-12-26，append-only，待 R-30 独立复核；不改写前文）

- 前文 §7 的 #4「首遍分段 52.6–55.1」为整改前快照；整改详情见 `reports/M6解锁后滚动帧率整改-2026-12-26.md`，**本报告不自行宣称 #4 达标**。
- 根因与改动：型号规格页表头筛选按钮、单价/成本价触发器为 `.lib-table-wrap` 内的官方玻璃控件，滚动时命中官方 `glass-layer.tsx` 的 `box.contains(host)` → 每次滚动标记 stale 并触发 rAF/WebGL（`texSubImage2D`）重绘；平铺对照五段 59.1/58.7/59.1/59.3/58.8，确认玻璃层为掉帧来源。修复：`UIButton`/`UIMenu` 增加 `flat=false` 可选参数，仅表头筛选与单价/成本价这两个非高亮控件传 `flat` 走既有扁平原生分支；官方 `liquid-glass/` 42 文件未改，侧栏 GlassTabs 与页头主操作按钮仍为玻璃。
- 最终产物：主二进制 SHA-256 `9a849dd2d45da2607d6bf03ded8d6631dc990ab616debbb649ab797eb8072ecc`（38,510,096 B）；App 654,788 KiB；DMG 573,860,243 B，SHA-256 `6890b796ca12ee2c610fe0bdf5152e7813f27a5901baf7b8280995a2d3d1c3d0`；`ui-tauri npm test` 31 passed / 0 failed。
- #4 复测（最终包解锁、1x、8.333 ms、600 px/s）：首次启动后 5 段全程 **59.1 / 58.8 / 58.9 / 59.0 / 58.9**，稳态 60.1 / 60.1 / 59.8 / 60.0 / 59.6，p95 17.6–18.1 ms，gapOver20ms 0/0/0/0/1；重新冷启动 3 次后再测 5 段全程 **58.9 / 58.9 / 58.8 / 58.8 / 59.1**，稳态 60.1 / 59.8 / 60.0 / 59.8 / 60.2，gapOver20ms 全 0。两轮 10/10 全程与稳态均 ≥55。
- 扩展遍历：继续同命令滚第 6–9 段全程 59.1 / 59.1 / 58.7 / 58.8，执行完第 10 段后 AX 可见最后一行 `老品防火墙S3700授权替换包2.0-SBG`；第 10 段已越界触底回弹，出现 36.3（p95 34.9 ms、gapOver20ms 93），单列披露，不计入表格遍历段。
- #3 冷启动：最终包重复三次进程出现 55/46/52 ms、窗口创建 329/313/319 ms、AX 可交互 719/678/716 ms、`ax_press_action_ok=true`、`screen_locked=false`；重建后首次启动窗口创建 2958 ms、AX 3902 ms（AX 仍 >3 s），维持 R-30「仅重复冷启动 3 次口径接受、不得宣称首次启动 ≤3 s」的边界。
- 未改：`AGENTS.md`、`decision-log.md`、`plans/048`、既有 R-30 报告、官方 42 文件；M5 视觉基线未重拍（`flat` 默认关闭，仅型号规格表头两处传入，出方案首屏不经过）。其他未验收范围维持：Windows/Linux、严格 `deny network*` 沙箱内 `llama-cli`、真实本机大模型进程；无头渲染仍仅 L3 参考；P-05 维持 adjudicated（scope-limited）。

## 9 R-30 复核 PASS 与 D-921 落档（2026-12-26，append-only）

- 前文 §7/§8 的「待 R-30 复核 / 不自行宣称 #4 达标」为时点记录；R-30 独立复核报告 `reports/R-30复核-M6滚动帧率整改-2026-12-26.md` 结论 **PASS（限本轮复核范围，#4 阻断解除）**，已按允许口径写入 D-921 并同步 AGENTS / plans/048 / plans/INDEX / pending-reviews。
- R-30 独立复跑最终二进制 `9a849dd2…72ecc` 全新冷启动后连续 9 段 4 s：全程 58.7–59.1 FPS、稳态 59.8–60.1、p95 17.6–18.0 ms，9/9 段均 ≥55；第 10 段触底后越界回弹 35.7 FPS / p95 34.3 ms 单列披露、不计入表格遍历（若要求回弹动画 ≥55 属另一验收项，当前未达标）。
- 合规：官方 `liquid-glass/` 42 个文件 mtime 均为 2026-12-25 14:30:02 未改；`flat` 默认关闭、仅型号规格表头筛选/单价/成本价三处调用；M5 golden 未重拍且不受影响；`ui-tauri npm test` R-30 独立复跑 31 passed / 0 failed。
- #3 维持仅「重复冷启动 3 次」口径接受（R-30 独立窗口 331 ms / AX 1252 ms / press true；不宣称新构建包首次启动 ≤3 s，首次窗口 2958 ms / AX 3902 ms 边界保留）。范围限制：Windows/Linux、严格 `deny network*` 沙箱内 `llama-cli`、真实本机大模型进程仍未验收；无头渲染仅 L3 参考；P-05 维持 adjudicated（scope-limited）。历史报告快照不改写。