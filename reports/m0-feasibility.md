# M0 跨语言可行性报告（type-mapping / error-codes 契约冻结）

> 事实层记录，2026-12-03。本文只登记**实测到的事实**与**待验证的设计方案**；
> 不把「契约已冻结」写成「spike 已通过」。R-03：全文无厂商品牌、域名或真实型号字面。

## 1. 实测环境与已执行命令

| 项 | 实测值 / 命令 | 结论 |
|---|---|---|
| Rust 编译器 | `rustc -V` → `1.100.1` | 已实测 |
| Cargo | `cargo -V` → `1.100.1` | 已实测 |
| rustup | `rustup -V` → `1.29.3` | 已实测 |
| UniFFI CLI | `uniffi-bindgen --version` → `0.33.0` | 已实测（仅版本号） |
| Tauri CLI | `cargo tauri --version` → `tauri-cli 2.13.0` | 已实测（仅版本号） |
| Swift | `swift --version` → `6.4.2` | 已实测（仅版本号） |
| Node / npm | `v22.22.2` / `10.9.7` | 已实测 |
| 列映射单测 | `. ./scripts/env.sh && cargo test -p ictwb-ingest` | **6/6 通过** |
| 命名用例 | `cargo test -p ictwb-ingest column_map_7col` / `column_map_8col` / `alias_zero_miss_errors` | **各自 1/1 通过** |
| 全工作区测试 | `cargo test --workspace` | 通过（无失败用例） |
| golden 裁定脚本 | `python3 scripts/check_golden_adjudication.py --require adjudicator_id --require criterion_ref --cross-check 9` → 逐行裁定要素输出、失败码 `UNDER_SAMPLED / NO_CRITERION / MISSING_FIELDS / NO_CASE_MAPPING`、verdict=BLOCKED | 已实测；细节见 `reports/m0-golden-adjudication.md` |
| Top1 评测 | `python3 scripts/eval_top1.py` → 完成裁定样本 0、失败码 `UNDER_SAMPLED / NO_CRITERION`、verdict=BLOCKED | 已实测 |

**命令口径勘误**：任务书写的 `cargo test -p core ingest` 在本工作区不成立，
实测报 `package ID specification 'core' did not match any packages`；工作区包名是
`ictwb-ingest`（路径 `core/ingest`），等价命令为 `cargo test -p ictwb-ingest`。
两个命名用例均以 `-p ictwb-ingest <filter>` 实跑通过。

## 2. 两版共用 core 的对齐方案

- A 版（UniFFI → Swift）与 B 版（Tauri invoke → Svelte/TypeScript）**只调用同一份
  Rust core**，匹配 / 打分 / E0–E3 门禁 / 自洽校验不得在两端重写（D-101 / R-01 / R-02）。
- 类型契约：`contracts/type-mapping.yaml` 已冻结 `DemandItem`、`SkuRole`、
  `ErrorCode`、`EvidenceGrade` 四组 Rust↔Swift↔TS 映射。跨边界一律用**字符串字面量**
  表达枚举，禁止用枚举序号；SKU 角色取值与 `contracts/sku-roles.yaml::role_enum`
  七个值一一对应；未知角色落 `unknown` 人工队列。
- 错误码契约：`contracts/error-codes.yaml` 已冻结 E0 / E1 / E1s / E2 / E3 /
  E_NO_HEAD_TABLE 六码。E1s 固定为 E1-s 语义、永久无淘汰权；E3 表示元契约锚点
  缺失；E_NO_HEAD_TABLE 由 `core/ingest::map_columns` 的 `UnknownColumn` /
  `UnsupportedLayout` 明确上报，禁止按列序号猜测。
- 数据边界：型号 / 系列 / 价格原值只来自用户本地文件；配置走 `.env.local` 的
  `SPEC_*` 键（已 gitignore），源码与契约中无品牌字样。

## 3. ≥100 KB `DemandItem[]` 验证方法（设计，尚未执行）

1. 用确定性生成器构造 `DemandItem[]`：每条含非空 `id`、`text`、`slots`、
   `attachments`，以中性占位文本填充，序列化为规范 JSON 后字节数 ≥ 100 KB；
   生成种子与载荷 sha256 记入测试日志，保证可重放。
2. A 版：经 UniFFI 把 `Vec<DemandItem>` 按值传入 core，再从 core 回传；
   B 版：经 Tauri invoke 以 JSON array 传入并按原路回传。
3. 两端断言：载荷字节数一致、逐字段深度相等、sha256 相等、数组长度相等；
   不得出现截断、字段改名、枚举序号化或角色值漂移。
4. 负例：注入缺 `slots` / 缺归一化版本 / 缺表头的载荷，分别断言返回 E3 /
   E_NO_HEAD_TABLE，且两端错误码字符串相同。
5. 记录端到端耗时与峰值内存，仅作性能观测，不作为门禁阈值。
6. CI 判据：上述正例与负例全绿，且两端 core 二进制 / 版本锁点一致，才允许
   写「spike 通过」。当前**未满足**该判据。

## 4. 未实测 / 待 M5 验证（明确不作通过结论）

- **未实测**：`uniffi-bindgen generate` 生成 Swift 绑定后的真实编译与调用。
- **未实测**：Swift / Xcode 工程真机或模拟器构建与跨边界调用。
- **未实测**：Tauri + Svelte + Vite 前端安装依赖后的真实构建与 invoke 往返。
- **未实测**：≥100 KB `DemandItem[]` 的两版往返断言与负例错误码对齐。
- **未实测**：绑定生成目录落位（F-15 指出仓库结构尚无 `ffi/` / `bindings/`，
  当前也未新增，需在 M5 前由架构侧裁定落点）。
- 以上一律标注 **未实测 / 待 M5 验证**；本报告的契约 `status: active` 只表示
  **契约冻结**，不构成 M0 DoD⑤「spike 通过」的结论。

## 5. 结论

- 可冻结部分：类型映射与错误码表已写入契约并转 `active`；列映射 7/8 列单测全绿，
  为 B 版导入不串列提供了可机检证据。
- 不可宣称部分：跨语言端到端可行性**未实测**；M0 DoD⑤ 的 spike 通过结论
  待 M5 真跑后另行落档。
- 开放风险：绑定生成目录缺失（F-15）、离线构建依赖可用性、E0 双来源在真实数据上
  的成立条件（附录 D-E2 / D-F2）；均保持挂起，不随本报告解除。
