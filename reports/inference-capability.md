# 推理能力边界与离线实测（M6）

日期：2026-12-26
范围：B 版单壳（Tauri 2 + React 19 + Vite 8）+ Rust core；A 版已按 D-906 删除。
结论状态：事实报告；R-30 第二轮独立复核 PASS（`reports/R-30复核-M5M6收口-第二轮-2026-12-26.md` §2.3 解除 B3），限该报告列明口径与范围限制（未验收项不写成达标，不构成无条件通过）。

## 1 推理与解析链路（现行）

| 层 | 组件 | 位置 / 锁点 | 触发条件 | 输出边界 |
|---|---|---|---|---|
| 1 规则 | `core/ingest` 规则解析（`nlq.rs` / `text_request.rs` / `doc.rs`） | Rust core，无模型、无网络 | 始终先跑 | 需求 JSON（`lines[]`）或拒答；规则成功路径不调用任何模型 |
| 2 内置最小改写器 | `models/builtin-normalizer-v1.bin`（6,719 B，sha256 `6201e00f42d9e47799febc21f08a4062f060565eb414f25b921db2c3af2dfb82`）；`core/model/minimal` `include_bytes!` | 纯 Rust、随包、离线、无 Token、无置信阈值 | 仅规则拒答 / 歧义 / 解析失败 | 生成规范候选句再交同一套规则；不生成业务行 / 选型 / 计价；保真失败 / 变空 / 未变 / 二次解析失败 / 端口 PoE 未覆盖均回退原规则 |
| 3 本机大模型（可选） | `core/ingest/src/local_llm.rs` + `core/fetch::local_llm_http` | 用户本机或局域网 Ollama / LM Studio / llama.cpp / vLLM / 自定义地址；配置 `.local/local-llm.json`；不随包、不读凭据 | 用户设置启用后优先于随包模型 | 复用 `external_cli::build_outcome` 数字 / 证据 / 能力词核对后确定性建单；不直连云端 |
| 4 随包本地语义兜底 | `qwen3.5-0.8b-q4_k_m`（Qwen3.5-0.8B 窄域 LoRA adapter-flat-v3-160 合并 Q4_K_M，529,303,168 B，sha256 `4f1ef60bb186bb177b06a50191c4108d6cda6fb53d9f1d5eb57d31f7fe10bb93`，Apache-2.0；D-896） | `core/ingest/src/semantic.rs` + `llama.cpp b13547` `llama-cli` + 11 dylibs（MIT）；随包 `Resources/local-model` | 规则 + 内置改写仍拒答；且场景属已开放两类（多门店摄像头回传 `multi_site_cctv`、单分支跨城 `cross_site_cctv`） | 只抽 7 个扁平字段（intent/stores/cameras_per_store/cameras_total/cameras/wan_mbps/hq_display），不生成业务行 / 选型 / 硬约束 / 计价；`text_request.rs` 对原句确定性核对，合计由引擎重算；异常 / 超时 / 哈希不符 / 非零退出回退原拒答 |
| 5 外部 CLI（可选，默认关闭） | `core/ingest/src/external_cli.rs`（豆包 CLI / WorkBuddy 独立 CLI） | 用户本机已安装并登录；`enabled/consent/provider` 存 `.local/external-cli.json` | 仅用户在需求区点「外部模型重构 / 智能重构方案」；默认解析不调用 | 只发脱敏后的当前需求句；模型只回 `{intent, normalized_text, evidence, missing}`；全分支数字 / 证据 / 能力词核对；失败 / 未登录 / 超时 / 非法输出回退并留痕；不保存/搬运登录凭据 |
| 6 本地 OCR | PP-OCRv6 small（qppocr 0.5.0 纯 Rust 推理，模型 31,114,837 B，Apache-2.0，D-764/886/888） | `core/ingest` `parse_doc_table`；随包 `Resources/ppocr` | 图片 / 扫描 PDF；清晰表格截图按 OCR 坐标重建行列 | 扫描 PDF / 单列文字 / 设备照片 / 拓扑图不重建单元格结构，整份 C 档 `E_NO_HEAD_TABLE`（R-21）；不接托管 OCR / 云端 |

## 2 离线与能力边界

- **离线**：核心解析、选型、打分、自洽、计价、导出均在本地 Rust core；随包模型与 OCR **无外网连接、无 Token、无凭据**。其中 `llama-cli`（随包本地语义兜底运行时）启动时绑定 `127.0.0.1` 临时回环端口，因此 `sandbox-exec deny network*` 下无法启动（`failed to get a free port`，rc=134，`fallback_reason=model_failed`）；**正常断网（仅无外网）环境可运行**；允许本机回环但拒绝外网的 sandbox profile 已实测可运行（见 §3）。`models/local-semantic-manifest.yaml` 的 `network_calls: false` **不含本地回环监听**（同处已标 `loopback_port_bind: true` 与 `offline_scope`）。唯一的外部联网路径是用户显式启用的外部 CLI（由用户本机 CLI 出网）与用户配置的本机大模型（本机/局域网），默认关闭。
- **模型能力边界**：随包 Qwen3.5-0.8B 仅服务于两类固定摄像头回传模板；其他场景仍走规则 / 拒绝 / 追问，不宣称通用自然语言配单。本机大模型 / 外部 CLI 的结果也必须经原句证据与确定性建单，不允许模型直接改价或越过硬约束。
- **不确定时的行为**：规则拒答 → 内置改写 → 本地语义或追问；缺关键数量输出 `【需要补充数量】` / clarify，不编数、不猜型号。
- **隐私 / 出机**：OCR 全文、原图、客户标识、报价价格、未归一化原文不出机；外部 CLI 出机前脱敏电话 / 邮箱 / 证件 / 金额 / 客户标签（R-16；未带标签的客户名称由界面契约提示勿填）。外部 CLI 36 轮 R-30 复核记录：`reports/R-30复核-D-878外部CLI-第三十六轮-2026-12-25.md`。

## 3 实测证据（本轮 / 既有 R-30）

| 项 | 结果 | 证据 |
|---|---|---|
| 内置改写器盲测 | 规则成功 100/100 diff=0；拒答修复 202/300=67.3%；严格错单 0；非需求误放行 0/200；保真 100%；回退可观测 | T28 r84 ALLOW；`fixtures/model-normalizer/blind-metrics.json`；`models/builtin-manifest.yaml` |
| 随包语义 v3-160 盲测 | blind-v1..v5 1019/1020、wrong_accept=0；R-30 §9/§10 无条件 PASS（仅已测 5 套 1020 条范围） | `reports/本地语义LoRA-v3生产替换-2026-12-23.md` |
| 随包语义正常环境 | `parse_demand_text --text "7家连锁门店，每店6路摄像头需要传回总部上墙"` → `【本地语义兜底】结果=已采用 … sha256=4f1ef60b…10bb93 门店=7 每店摄像头=6 合计=42 原句核对=通过`；生成门店出口网关 ×7、门店 PoE 接入交换机 ×7 等 | 本机实跑（用 App `Resources/local-model` 与 `target/debug/parse_demand_text`；2026-12-26） |
| 随包语义 + 严格 `deny network*` 沙箱 | `llama-cli` 直接报 `failed to get a free port`（rc=134），根因是启动时绑定 127.0.0.1 临时回环端口被沙箱禁止；`parse_demand_text` 输出 `【本地语义兜底】结果=回退 fallback_reason=model_failed`；未宣称严格 deny 沙箱内模型通过 | 本机实跑（2026-12-26）：`sandbox-exec -p '(version 1)(allow default)(deny network*)' <App>/Contents/Resources/local-model/bin/llama-cli -m <App>/.../qwen3.5-0.8b-q4_k_m.gguf -st --no-display-prompt -p "hi" -n 1` |
| 随包语义 + 允许本机回环但拒绝外网沙箱 | 同一需求句 → `【本地语义兜底】结果=已采用 rule_result=verified_ok model=qwen3.5-0.8b-q4_k_m sha256=4f1ef60b…10bb93 门店=7 每店摄像头=6 合计=42 原句核对=通过 model_intent=multi_site_cctv` | 本机实跑（2026-12-26）：`SB_LOOP='(version 1)(allow default)(deny network*)(allow network-inbound (local ip "localhost:*"))(allow network-outbound (remote ip "localhost:*"))(allow network-bind (local ip "localhost:*"))'` 包裹 `target/debug/parse_demand_text --text "7家连锁门店，每店6路摄像头需要传回总部上墙"` |
| 外部 CLI | 36 轮 R-30 PASS（M1–M97；脱敏 / 数字 / 能力词 / 回退留痕 / UI 契约） | `reports/R-30复核-D-878外部CLI-第三十六轮-2026-12-25.md` |
| 随包 OCR | 干净环境 OCR 认出「交换机」；随包 PP-OCRv6 small 校验通过 | `python3 scripts/check_tauri_ocr_bundle.py` → `TAURI_OCR_OK` |
| 随包数据 / 离线完整配单 | release App `Resources/data` 复制到全新临时目录 + `deny network*`：`parse_doc_table → plan_network` 8 份真实案例全 rc=0，三档金额 8/8 与基线一致 | `reports/m6-metrics.md` §2.5 |
| 随包语义 bundle 门禁 | 干净环境 `7 门店 × 每店 6 路 → 42 路`，codesign 通过，权重锁点一致 | `python3 scripts/check_tauri_local_model_bundle.py --app <App>` → `TAURI_LOCAL_MODEL_OK` |
| 随包数据门禁 | App 内 data 与源一致 | `python3 scripts/check_tauri_data_bundle.py --app <App>` → `CHECK_TAURI_DATA OK` |
| 禁止托管 OCR / 云调用 | 静态断言通过 | `python3 scripts/check_no_hosted_ocr.py` PASS |

## 4 未覆盖与限制

- 真实 Ollama / LM Studio / llama.cpp / vLLM 进程未全部实机验收（D-908 曾用 Mock OpenAI 服务端验证配置、探测、保存、自动兜底与真实打包 App 设置页布局）。
- Windows / Linux 实机未验收。
- 严格 `sandbox-exec deny network*` 下 `llama-cli` 启动失败（绑定 127.0.0.1 临时回环端口被阻止，`failed to get a free port`，rc=134）；因此「全新安装断网可完成配单 8/8」只覆盖规则/表格路径，不含随包语义兜底路径。正常环境随包语义兜底已实测通过（7×6→42），允许本机回环但拒绝外网的 sandbox profile 也已实测通过（`结果=已采用`）；严格 deny network* 内 llama-cli 列为未验收，不写成通过。
- 随包语义只开放两类摄像头回传场景；其他场景不宣称支持。