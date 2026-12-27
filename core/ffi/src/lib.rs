//! 桌面壳与 core 之间的只读桥接入口（M5）。
//!
//! 该 crate 只把 core 已经算好的结果交给 Tauri 命令层，不承载业务规则；
//! Tauri 命令层经 serde JSON 调用同一组 core 函数。
//! 状态字段统一用契约字符串，不传内部序号（见 contracts/type-mapping.yaml）。

use serde_json::Value;
use std::sync::{Arc, OnceLock};


/// D-908：把 core/fetch 的 ureq 传输注入 core/ingest（解析层本身不依赖 HTTP 客户端，R-15）。
struct UreqLlmHttpClient;

impl ictwb_ingest::local_llm::LlmHttpClient for UreqLlmHttpClient {
    fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        timeout: std::time::Duration,
    ) -> Result<ictwb_ingest::local_llm::LlmHttpResponse, String> {
        let r = ictwb_fetch::local_llm_http::get(url, headers, timeout)?;
        Ok(ictwb_ingest::local_llm::LlmHttpResponse { status: r.status, body: r.body })
    }

    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &str,
        timeout: std::time::Duration,
    ) -> Result<ictwb_ingest::local_llm::LlmHttpResponse, String> {
        let r = ictwb_fetch::local_llm_http::post_json(url, headers, body, timeout)?;
        Ok(ictwb_ingest::local_llm::LlmHttpResponse { status: r.status, body: r.body })
    }
}

fn ensure_local_llm_http() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        ictwb_ingest::local_llm::set_http_client(Arc::new(UreqLlmHttpClient));
    });
}

/// 产品名是壳展示的固定标识，不是业务数据。
pub const PRODUCT_NAME: &str = "ICT WorkBench";

/// 只读核心状态。字段全部由 core 常量/函数计算，不含任何演示值。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct EngineStatus {
    pub product_name: String,
    /// `core/match` 已登记的能力槽位数。
    pub registered_slots: u32,
    /// 其中真正有判定权的槽位数（排除 `rule_only` / 未登记）。
    pub judgeable_slots: u32,
    /// 证据等级契约字面量（来自 `core/schema::GRADE_LABELS`）。
    pub evidence_grades: Vec<String>,
}

/// B 版共享的只读查询：只读 core 常量与白名单，不读库、不联网、不写盘。
pub fn engine_status() -> EngineStatus {
    let registered = ictwb_match::REGISTERED_SLOTS;
    let judgeable = registered
        .iter()
        .filter(|slot| ictwb_match::slot_judgeable(slot))
        .count();
    EngineStatus {
        product_name: PRODUCT_NAME.to_string(),
        registered_slots: registered.len() as u32,
        judgeable_slots: judgeable as u32,
        evidence_grades: ictwb_schema::GRADE_LABELS
            .iter()
            .map(|grade| (*grade).to_string())
            .collect(),
    }
}

/// 一条结构化槽位约束（来自 core 解析出的需求 JSON；字段只做展示映射）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DemandConstraint {
    pub slot: String,
    /// 比较方式契约字符串：`at_least` / `at_most` / `present` / `demand`。
    pub comparator: String,
    /// 数值或布尔值的展示文本（由 core 产出的 JSON 字段直接格式化）。
    pub value: String,
}

/// 解析出来的一层需求。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DemandLinePreview {
    pub label: String,
    pub class: String,
    pub qty: u32,
    pub hard: Vec<DemandConstraint>,
    pub expect: Vec<DemandConstraint>,
    pub port_basis: Option<String>,
}

/// 「完善需求」自动预填项：由 core 从解析画像生成，UI 只负责写入控件（R-01）。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct RefinePrefill {
    /// 场景选项 label（如「酒店 / 公寓」）；空串表示没读到明确场景。
    pub scene: String,
    pub scopes: Vec<String>,
    pub panel_rooms: String,
    pub camera_count: String,
}

impl RefinePrefill {
    fn from_refinement(r: &ictwb_ingest::refine::Refinement) -> Self {
        Self {
            scene: r.scene.clone(),
            scopes: r.scopes.clone(),
            panel_rooms: r.panel_rooms.clone(),
            camera_count: r.camera_count.clone(),
        }
    }
}

/// 文本需求解析预览：与 `parse_demand_text` 同一实现（规则先跑，必要时内置最小模型归一化）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DemandPreview {
    /// `parsed`（规则直接解析）/ `normalized`（经内置归一化后解析）/ `semantic`（经随包本地语义兜底并原句核对后解析）
    /// / `clarify`（语义兜底识别到多门店需求但缺关键数量，输出追问）/ `refused`（按核心口径拒答）。
    pub status: String,
    /// core 生成给客户看的核对清单（UI 原样展示，不改写）。
    pub human: String,
    /// 发生归一化/回退时的可观测摘要行（来自 core，UI 原样展示）。
    pub normalization_line: Option<String>,
    pub lines: Vec<DemandLinePreview>,
    pub parse_notes: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub beyond_capacity: Vec<String>,
    pub error: Option<String>,
    /// 端口能力表读不到时的降级提示（V112 观察 1：不再丢弃 `load_capacity` warning）。
    pub capacity_warning: Option<String>,
    /// 解析画像映射到「完善需求」页的预填项（没有明确画像时全空）。
    pub prefill: RefinePrefill,
}

fn number_text(v: &Value) -> String {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 {
                    format!("{f:.0}")
                } else {
                    f.to_string()
                }
            } else {
                n.to_string()
            }
        }
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

fn hard_constraint(item: &Value) -> DemandConstraint {
    let slot = item
        .get("slot")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let (comparator, value) = if let Some(v) = item.get("at_least") {
        ("at_least", number_text(v))
    } else if let Some(v) = item.get("at_most") {
        ("at_most", number_text(v))
    } else if item.get("present").and_then(Value::as_bool).unwrap_or(false) {
        ("present", "true".to_string())
    } else {
        ("unknown", String::new())
    };
    DemandConstraint {
        slot,
        comparator: comparator.to_string(),
        value,
    }
}

fn expect_constraint(item: &Value) -> DemandConstraint {
    DemandConstraint {
        slot: item
            .get("slot")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        comparator: "demand".to_string(),
        value: item.get("demand").map(number_text).unwrap_or_default(),
    }
}

fn string_array(obj: &Value, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn line_preview(item: &Value) -> DemandLinePreview {
    let hard = item
        .get("hard")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(hard_constraint).collect())
        .unwrap_or_default();
    let expect = item
        .get("expect")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(expect_constraint).collect())
        .unwrap_or_default();
    DemandLinePreview {
        label: item
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        class: item
            .get("class")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        qty: item.get("qty").and_then(Value::as_u64).unwrap_or(1) as u32,
        hard,
        expect,
        port_basis: item
            .get("port_basis")
            .and_then(Value::as_str)
            .map(ToString::to_string),
    }
}

fn preview_from_value(
    status: &str,
    human: String,
    normalization_line: Option<String>,
    demand: &Value,
    error: Option<String>,
) -> DemandPreview {
    let lines = demand
        .get("lines")
        .and_then(Value::as_array)
        .map(|items| items.iter().map(line_preview).collect())
        .unwrap_or_default();
    DemandPreview {
        status: status.to_string(),
        human,
        normalization_line,
        lines,
        parse_notes: string_array(demand, "parse_notes"),
        out_of_scope: string_array(demand, "out_of_scope"),
        beyond_capacity: string_array(demand, "beyond_capacity"),
        error,
        capacity_warning: None,
        prefill: RefinePrefill::default(),
    }
}

/// B 版共享的文本需求解析预览：与 `parse_demand_text` 走同一套 core 规则 + 内置模型回退。
/// 不读库、不联网；端口能力表按 core 既有口径（`ICTWB_CAPACITY` / `.local/port-capacity.tsv`，
/// 读不到时按默认不剔人并保持与 CLI 相同行为），不写盘。
/// 由 normalization_line 判定预览状态：只有明确「结果=已采用」才算 external；
/// 回退行（结果=回退）必须落到 normalized/parsed，让 B 版显示 fallback_reason 而不是“已采用”。
fn preview_status_for_line(line: Option<&str>) -> &'static str {
    match line {
        Some(l)
            if l.lines()
                .next()
                .is_some_and(|first| first.starts_with("【外部CLI解析】结果=已采用")) =>
        {
            "external"
        }
        Some(l)
            if l.lines()
                .next()
                .is_some_and(|first| first.starts_with("【本机大模型解析】结果=已采用")) =>
        {
            "local_llm"
        }
        Some(l) if l.starts_with("【本地语义兜底】") => "semantic",
        Some(_) => "normalized",
        None => "parsed",
    }
}

fn preview_from_outcome(
    outcome: ictwb_ingest::text_request::TextParseOutcome,
    warning: Option<String>,
) -> DemandPreview {
    match outcome {
        ictwb_ingest::text_request::TextParseOutcome::Parsed {
            human,
            demand,
            normalization_line,
            profile,
        } => {
            let status = preview_status_for_line(normalization_line.as_deref());
            let mut preview = preview_from_value(status, human, normalization_line, &demand, None);
            preview.capacity_warning = warning;
            preview.prefill = RefinePrefill::from_refinement(
                &ictwb_ingest::refine::prefill_from_profile(&profile),
            );
            preview
        }
        ictwb_ingest::text_request::TextParseOutcome::Refused {
            human,
            normalization_line,
            error,
        } => DemandPreview {
            status: if normalization_line.as_deref().is_some_and(|l| {
                l.starts_with("【本地语义兜底】结果=追问")
                    || l.starts_with("【外部CLI解析】结果=追问")
                    || l.starts_with("【本机大模型解析】结果=追问")
            }) {
                "clarify".to_string()
            } else {
                "refused".to_string()
            },
            human,
            normalization_line,
            lines: Vec::new(),
            parse_notes: Vec::new(),
            out_of_scope: Vec::new(),
            beyond_capacity: Vec::new(),
            error: Some(error),
            capacity_warning: warning,
            prefill: RefinePrefill::default(),
        },
    }
}

pub fn parse_demand_preview(text: String) -> DemandPreview {
    ensure_local_llm_http();
    let (cap, warning) = ictwb_ingest::text_request::load_capacity(None);
    preview_from_outcome(ictwb_ingest::text_request::parse_text(&text, &cap), warning)
}

/// 用户主动点「用大模型重新解析」：即使规则能直接解析也先调用已启用的外部 CLI，
/// 失败再回退原规则/本地兜底；成功后本进程内缓存，后续生案/导出复用同一口径。
pub fn parse_demand_preview_external(text: String) -> DemandPreview {
    ensure_local_llm_http();
    let (cap, warning) = ictwb_ingest::text_request::load_capacity(None);
    preview_from_outcome(
        ictwb_ingest::text_request::parse_text_forced_external(&text, &cap),
        warning,
    )
}


/// 外部 Agent CLI（豆包 / WorkBuddy）状态视图。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ExternalCliProviderView {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub path: String,
    pub version: String,
    pub logged_in: bool,
    pub status_text: String,
    pub login_hint: String,
}

/// 外部 Agent CLI 设置与状态快照（默认关闭；登录凭据由 CLI 自己保存，WorkBench 不读取）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ExternalCliSettingsView {
    pub enabled: bool,
    pub consent: bool,
    pub provider: String,
    pub active: bool,
    pub providers: Vec<ExternalCliProviderView>,
    pub config_path: String,
    pub note: String,
}

fn external_cli_settings_view(probe_workbuddy: bool) -> ExternalCliSettingsView {
    use ictwb_ingest::external_cli as ext;
    let cfg = ext::ExternalCliConfig::load_default();
    let providers = ext::all_provider_statuses(probe_workbuddy)
        .into_iter()
        .map(|p| ExternalCliProviderView {
            id: p.id,
            name: p.name,
            installed: p.installed,
            path: p.path,
            version: p.version,
            logged_in: p.logged_in,
            status_text: p.status_text,
            login_hint: p.login_hint,
        })
        .collect();
    let active = cfg.active();
    ExternalCliSettingsView {
        enabled: cfg.enabled,
        consent: cfg.consent,
        provider: cfg.provider,
        active,
        providers,
        config_path: ext::config_path().to_string_lossy().to_string(),
        note: "默认关闭。开启开关并在首次启用弹窗点「同意并启用」后，仅你主动点「用大模型重新解析」时，才把当前需求句自动脱敏后发给所选 CLI；不发送文件、附件原文或报价。请勿在需求句里填写客户名称等敏感标识。WorkBench 不读取/保存登录凭据，登录态由 CLI 自己保存。".to_string(),
    }
}

/// 读取外部 CLI 设置与状态：`probe_workbuddy=true` 时用一次最小请求探测 WorkBuddy 是否已登录。
pub fn external_cli_settings(probe_workbuddy: bool) -> ExternalCliSettingsView {
    external_cli_settings_view(probe_workbuddy)
}

/// 保存外部 CLI 设置（默认关闭；启用必须经首次启用弹窗点「同意并启用」）。
pub fn save_external_cli_settings(
    enabled: bool,
    consent: bool,
    provider: String,
) -> SubstitutionMutationView {
    use ictwb_ingest::external_cli as ext;
    if !matches!(provider.as_str(), ext::PROVIDER_DOUBAO | ext::PROVIDER_WORKBUDDY) {
        return SubstitutionMutationView {
            ok: false,
            message: format!("未知的外部 CLI：{provider}"),
        };
    }
    if enabled && !consent {
        return SubstitutionMutationView {
            ok: false,
            message: "启用外部 CLI 前必须点「同意并启用」：仅发送脱敏后的当前需求句".into(),
        };
    }
    let cfg = ext::ExternalCliConfig { enabled, consent, provider: provider.clone() };
    match cfg.save_default() {
        Ok(_) => {
            // 设置变动（开关 / 同意 / 通道）后清掉旧的强制外部解析缓存，避免沿用上一通道结果。
            ictwb_ingest::text_request::clear_forced_external_cache();
            SubstitutionMutationView {
                ok: true,
                message: if cfg.active() {
                    format!("已启用外部 CLI：{}（默认关闭；仅你点「用大模型重新解析」时调用）", provider)
                } else {
                    "外部 CLI 已关闭（规则与本地模型照常工作）".into()
                },
            }
        }
        Err(e) => SubstitutionMutationView { ok: false, message: e },
    }
}

/// 本机大模型设置视图（OpenAI 兼容接口，配置只存本机 `.local/local-llm.json`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LocalLlmSettingsView {
    pub enabled: bool,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub active: bool,
    pub endpoint: String,
    pub providers: Vec<LocalLlmProviderView>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LocalLlmProviderView {
    pub id: String,
    pub label: String,
    pub base_url: String,
}

/// 本机大模型探测结果（读取 `/models`，兼容 Ollama 原生 `/api/tags`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LocalLlmProbeView {
    pub ok: bool,
    pub message: String,
    pub models: Vec<String>,
    pub endpoint: String,
}

pub fn local_llm_settings() -> LocalLlmSettingsView {
    use ictwb_ingest::local_llm as llm;
    let cfg = llm::LocalLlmConfig::load_default();
    let endpoint = llm::normalize_base_url(&cfg.base_url).unwrap_or_default();
    LocalLlmSettingsView {
        active: cfg.active(),
        enabled: cfg.enabled,
        provider: cfg.provider,
        base_url: llm::display_base_url(&endpoint),
        model: cfg.model,
        endpoint,
        providers: llm::PROVIDER_PRESETS
            .iter()
            .map(|p| LocalLlmProviderView {
                id: p.id.to_string(),
                label: p.label.to_string(),
                base_url: p.base_url.to_string(),
            })
            .collect(),
    }
}

pub fn local_llm_probe(base_url: String) -> LocalLlmProbeView {
    ensure_local_llm_http();
    let r = ictwb_ingest::local_llm::probe(&base_url);
    LocalLlmProbeView { ok: r.ok, message: r.message, models: r.models, endpoint: r.endpoint }
}

pub fn save_local_llm_settings(
    enabled: bool,
    provider: String,
    base_url: String,
    model: String,
) -> SubstitutionMutationView {
    use ictwb_ingest::local_llm as llm;
    let provider = llm::known_provider(&provider).to_string();
    let raw_url = base_url.trim().to_string();
    let normalized = if raw_url.is_empty() {
        String::new()
    } else {
        match llm::normalize_base_url(&raw_url) {
            Ok(v) => llm::display_base_url(&v),
            Err(e) => {
                return SubstitutionMutationView {
                    ok: false,
                    message: format!("本机大模型地址无效：{e}"),
                };
            }
        }
    };
    let model = model.trim().to_string();
    if enabled && normalized.is_empty() {
        return SubstitutionMutationView {
            ok: false,
            message: "请先填写本机大模型地址并检测".into(),
        };
    }
    if enabled && model.is_empty() {
        return SubstitutionMutationView {
            ok: false,
            message: "请先检测并选择本机模型".into(),
        };
    }
    let cfg = llm::LocalLlmConfig { enabled, provider, base_url: normalized, model };
    match cfg.save_default() {
        Ok(_) => {
            ictwb_ingest::text_request::clear_forced_external_cache();
            SubstitutionMutationView {
                ok: true,
                message: if cfg.active() {
                    format!("已接入本机大模型：{}", cfg.model)
                } else {
                    "本机大模型未接入".into()
                },
            }
        }
        Err(e) => SubstitutionMutationView { ok: false, message: e },
    }
}

fn applescript_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn open_in_terminal(command: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "tell application \"Terminal\"\nactivate\ndo script \"{}\"\nend tell",
            applescript_escape(command)
        );
        let status = std::process::Command::new("osascript")
            .arg("-e")
            .arg(script)
            .status()
            .map_err(|e| format!("无法打开终端：{e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("无法打开终端（osascript 退出码 {:?}）", status.code()))
        }
    }
    #[cfg(target_os = "windows")]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "start", "", "cmd", "/K", command])
            .status()
            .map_err(|e| format!("无法打开终端：{e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("无法打开终端（cmd 退出码 {:?}）", status.code()))
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // 常见 Linux 桌面终端；-e 兼容 xterm/x-terminal-emulator/konsole，gnome-terminal 用 --。
        let candidates: [(&str, &[&str]); 5] = [
            ("x-terminal-emulator", &["-e", "sh", "-c"]),
            ("gnome-terminal", &["--", "sh", "-c"]),
            ("konsole", &["-e", "sh", "-c"]),
            ("xfce4-terminal", &["-x", "sh", "-c"]),
            ("xterm", &["-e", "sh", "-c"]),
        ];
        for (prog, prefix) in candidates {
            let mut c = std::process::Command::new(prog);
            c.args(prefix).arg(command);
            if c.spawn().is_ok() {
                return Ok(());
            }
        }
        Err("未找到可用终端（x-terminal-emulator/gnome-terminal/konsole/xterm）；请手动执行登录命令".into())
    }
}

/// 一键安装外部 CLI（不弹确认、不询问）：豆包与 WorkBuddy（独立 CodeBuddy CLI）都装到应用自己的目录。
pub fn external_cli_install(provider: String) -> SubstitutionMutationView {
    match ictwb_ingest::external_cli::install_provider(&provider) {
        Ok(message) => SubstitutionMutationView { ok: true, message },
        Err(message) => SubstitutionMutationView { ok: false, message },
    }
}

/// 更新外部 CLI 到 npm 最新版（应用目录副本优先于系统全局安装；成功后清空外部解析缓存）。
pub fn external_cli_update(provider: String) -> SubstitutionMutationView {
    match ictwb_ingest::external_cli::update_provider(&provider) {
        Ok(message) => {
            ictwb_ingest::text_request::clear_forced_external_cache();
            SubstitutionMutationView { ok: true, message }
        }
        Err(message) => SubstitutionMutationView { ok: false, message },
    }
}

/// 打开系统终端执行外部 CLI 登录（豆包显示二维码；WorkBuddy 需在终端里输入 /login）。
pub fn external_cli_login(provider: String) -> SubstitutionMutationView {
    use ictwb_ingest::external_cli as ext;
    match ext::login_command(&provider) {
        Ok(command) => match open_in_terminal(&command) {
            Ok(()) => {
                let tip = if provider == ext::PROVIDER_DOUBAO {
                    "已打开终端，请按顺序操作：\n1. 用手机扫描终端里的二维码，并在手机上确认登录\n2. 回到这里点【检测登录状态】"
                } else {
                    "已打开终端，请按顺序操作：\n1. 若出现「Do you trust the files in this folder?」，直接按【回车】选第 1 项【Trust folder only (tmp)】\n2. 出现输入框后，输入【/login】并按【回车】\n3. 出现「Select login method:」时，默认选中第 1 项【Log in via Chinese Site】，直接按【回车】\n4. 在弹出的浏览器页面完成登录授权\n5. 回到这里点【检测登录状态】"
                };
                SubstitutionMutationView { ok: true, message: tip.to_string() }
            }
            Err(e) => SubstitutionMutationView {
                ok: false,
                message: format!("{e}。可在终端手动执行：{command}"),
            },
        },
        Err(e) => SubstitutionMutationView { ok: false, message: e },
    }
}

/// 退出外部 CLI 登录：豆包直接 logout；WorkBuddy 打开终端提示输入 /logout。
pub fn external_cli_logout(provider: String) -> SubstitutionMutationView {
    use ictwb_ingest::external_cli as ext;
    if provider == ext::PROVIDER_WORKBUDDY {
        let Ok(command) = ext::login_command(&provider) else {
            return SubstitutionMutationView { ok: false, message: "未检测到 WorkBuddy CLI".into() };
        };
        ictwb_ingest::text_request::clear_forced_external_cache();
        return match open_in_terminal(&command) {
            Ok(()) => SubstitutionMutationView {
                ok: true,
                message: "已打开终端，请按顺序操作：\n1. 若出现「Do you trust the files in this folder?」，直接按【回车】选第 1 项【Trust folder only (tmp)】\n2. 出现输入框后，输入【/logout】并按【回车】\n3. 回到这里点【检测登录状态】".into(),
            },
            Err(e) => SubstitutionMutationView {
                ok: false,
                message: format!("{e}。可在终端手动执行：{command}"),
            },
        };
    }
    ictwb_ingest::text_request::clear_forced_external_cache();
    match ext::logout_provider(&provider) {
        Ok(msg) => SubstitutionMutationView { ok: true, message: msg },
        Err(msg) => SubstitutionMutationView { ok: false, message: msg },
    }
}

/// 键值展示行（设置页只读展示 core 配置，不在 UI 重算）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ValueRow {
    pub label: String,
    pub value: String,
}

/// 补参问题（UI-P04：只展示 core 给出的问题与选项，最多 3 题）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AskQuestionView {
    pub id: String,
    pub text: String,
    pub options: Vec<String>,
    pub fills: Vec<String>,
}

/// 设置页 / 引擎信息只读快照（D-776）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SettingsSnapshot {
    pub product_name: String,
    pub core_version: String,
    /// 内置最小模型版本 / 哈希（来自 core 常量，不来自 UI 配置）。
    pub model_version: String,
    pub model_sha256: String,
    pub model_integrity_ok: bool,
    pub model_switching_allowed: bool,
    pub weights_source: String,
    pub weights_version: String,
    pub weights_formula: String,
    pub weights_decided_by: String,
    pub weights_rows: Vec<ValueRow>,
    pub tolerance_rows: Vec<ValueRow>,
    pub evidence_rows: Vec<ValueRow>,
    /// R-03：域名由用户经 SPEC_* 环境变量自行配置；这里只回显键名，不写死任何域名。
    pub domain_spec_keys: Vec<String>,
    pub ask_max_questions: u32,
    pub ask_questions: Vec<AskQuestionView>,
    pub model_management_ui: String,
    pub strict_validation_default: bool,
    pub notice: String,
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn repo_root() -> Option<std::path::PathBuf> {
    ictwb_ingest::plan_preview::detect_repo_root().map(std::path::PathBuf::from)
}

fn find_file(rel: &str) -> Option<std::path::PathBuf> {
    if let Some(r) = repo_root() {
        let p = r.join(rel);
        if p.exists() {
            return Some(p);
        }
    }
    let p = std::path::PathBuf::from(rel);
    if p.exists() {
        return Some(p);
    }
    None
}

/// 跨绑定一致性探针：两侧绑定用同一输入调用，吐出 core 版本与确定性指纹。
/// 只返回版本 / 哈希 / 状态 / 档位数，不返回任何业务型号或价格明文。
pub fn cross_binding_probe(text: String) -> String {
    let out = ictwb_ingest::plan_preview::plan_preview(&text, None);
    let mut lines: Vec<ictwb_delivery::Line> = Vec::new();
    let mut tier_count = 0usize;
    if let Ok(preview) = &out {
        tier_count = preview.tiers.len();
        for tier in &preview.tiers {
            for row in &tier.rows {
                let grade = match row.grade.as_str() {
                    "E0" => ictwb_schema::Grade::E0,
                    "E1" => ictwb_schema::Grade::E1,
                    "E1-s" => ictwb_schema::Grade::E1s,
                    "E2" => ictwb_schema::Grade::E2,
                    _ => ictwb_schema::Grade::E3,
                };
                let probe_sku = format!("{}:{}", tier.tier, row.sku);
                let mut line = ictwb_delivery::Line::new(
                    &probe_sku,
                    row.qty,
                    0.0,
                    0.0,
                    grade,
                );
                line.layer = Some(tier.tier.clone());
                line.source = Some(row.layer.clone());
                lines.push(line);
            }
        }
    }
    let (status, plan_sha256) = match &out {
        Ok(preview) => (
            preview.status.clone(),
            ictwb_delivery::plan_fingerprint(&lines, &[]),
        ),
        Err(err) => (format!("error:{err}"), String::new()),
    };
    let payload = serde_json::json!({
        "core_version": env!("CARGO_PKG_VERSION"),
        "model_version": ictwb_model_minimal::MODEL_VERSION,
        "model_sha256": ictwb_model_minimal::MODEL_SHA256,
        "status": status,
        "tiers": tier_count,
        "plan_sha256": plan_sha256,
    });
    payload.to_string()
}

/// 设置页只读快照：模型 / 权重配置 / 补参问题全部由 core 真值给出。
pub fn settings_snapshot() -> SettingsSnapshot {
    let model = ictwb_model_minimal::BuiltinMinimalModel::new();
    let model_integrity_ok = ictwb_model_minimal::BuiltinMinimalModel::validate_embedded().is_ok();
    let cfg_path = find_file("config/weights.json").map(|p| p.to_string_lossy().to_string());
    let (cfg, cfg_src) = ictwb_scoring::Config::load(cfg_path.as_deref());
    let raw: Option<Value> = cfg_path
        .as_deref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok());
    let formula = raw
        .as_ref()
        .and_then(|v| v.get("formula"))
        .and_then(Value::as_str)
        .unwrap_or("（读不到 formula 字段）")
        .to_string();
    let decided_by = raw
        .as_ref()
        .and_then(|v| v.get("decided_by"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let weights_rows = vec![
        ValueRow { label: "base".into(), value: fmt_num(cfg.weights.base) },
        ValueRow { label: "coverage".into(), value: fmt_num(cfg.weights.coverage) },
        ValueRow { label: "over_penalty".into(), value: fmt_num(cfg.weights.over_penalty) },
        ValueRow { label: "alt_cost".into(), value: fmt_num(cfg.weights.alt_cost) },
        ValueRow { label: "evidence".into(), value: fmt_num(cfg.weights.evidence) },
        ValueRow { label: "weak_match".into(), value: fmt_num(cfg.weights.weak_match) },
    ];
    let tolerance_rows = vec![
        ValueRow { label: "port_floor".into(), value: fmt_num(cfg.tolerance.port_floor) },
        ValueRow { label: "port_ratio".into(), value: fmt_num(cfg.tolerance.port_ratio) },
        ValueRow { label: "power_ratio".into(), value: fmt_num(cfg.tolerance.power_ratio) },
        ValueRow { label: "speed_ratio".into(), value: fmt_num(cfg.tolerance.speed_ratio) },
        ValueRow {
            label: "economy_cost_tolerance".into(),
            value: fmt_num(cfg.tolerance.economy_cost_tolerance),
        },
    ];
    let evidence_rows = vec![
        ValueRow { label: "E0".into(), value: fmt_num(cfg.evidence.e0) },
        ValueRow { label: "E1".into(), value: fmt_num(cfg.evidence.e1) },
        ValueRow { label: "E1-s".into(), value: fmt_num(cfg.evidence.e1s) },
        ValueRow { label: "E2".into(), value: fmt_num(cfg.evidence.e2) },
        ValueRow { label: "E3".into(), value: fmt_num(cfg.evidence.e3) },
    ];
    let mut domain_spec_keys: Vec<String> = std::env::vars()
        .filter(|(k, _)| k.starts_with("SPEC_"))
        .map(|(k, _)| k)
        .collect();
    domain_spec_keys.sort();
    let flow = ictwb_ingest::ask::AskFlow::builtin();
    let ask_questions = flow
        .questions
        .iter()
        .map(|q| AskQuestionView {
            id: q.id.clone(),
            text: q.text.clone(),
            options: q.options.iter().map(|o| o.label.clone()).collect(),
            fills: q.fills.clone(),
        })
        .collect();
    SettingsSnapshot {
        product_name: PRODUCT_NAME.to_string(),
        core_version: env!("CARGO_PKG_VERSION").to_string(),
        model_version: ictwb_model_minimal::MODEL_VERSION.to_string(),
        model_sha256: ictwb_model_minimal::MODEL_SHA256.to_string(),
        model_integrity_ok,
        model_switching_allowed: false,
        weights_source: cfg_src,
        weights_version: cfg.version.to_string(),
        weights_formula: formula,
        weights_decided_by: decided_by,
        weights_rows,
        tolerance_rows,
        evidence_rows,
        domain_spec_keys,
        ask_max_questions: flow.max_questions as u32,
        ask_questions,
        model_management_ui: "removed（D-242：首版模型随包，不提供下载/导入/卸载/切换控件）".to_string(),
        strict_validation_default: true,
        notice: format!("内置模型随包 {} 字节，离线、无网络、无凭据；模型管理控件按 D-242 不渲染。", model.embedded_bytes()),
    }
}

/// 产品库参数行（来自 `sku_param_live`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LibraryParamView {
    pub slot: String,
    pub value: String,
    pub raw: String,
    pub grade: String,
    pub verified: bool,
    pub manual_entry: bool,
    pub source_url: Option<String>,
}

/// 官网规格页全部参数（只读展示，不参与选型）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OfficialParamView {
    pub seq: u32,
    pub category: String,
    pub name: String,
    pub value: String,
}

/// 产品库 SKU 行。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct LibrarySkuView {
    pub sku: String,
    pub series: String,
    pub role: String,
    pub price: f64,
    pub cost: Option<f64>,
    pub hot: bool,
    pub note: String,
    pub params: Vec<LibraryParamView>,
    pub official_param_count: u32,
}

/// 替代表行（L08）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SubstitutionView {
    pub from_model: String,
    pub to_model: String,
    pub relation: String,
    pub scope: String,
    pub note: String,
    pub confidence: f64,
    pub source: String,
    pub reviewed: bool,
}

/// 案例库行（L09，只读）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CaseView {
    pub case_id: String,
    pub scene: String,
    pub solution: String,
    pub channel: String,
    pub level: u32,
    pub source: String,
    pub adopted: bool,
    pub note: String,
}

/// 用户规则行（L10，只读）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RuleView {
    pub rule_id: String,
    pub text: String,
    pub when_json: String,
    pub prefer: String,
    pub enabled: bool,
    pub status: String,
    pub version: u32,
}

/// 产品库只读快照（本机 SQLite，`.local/ictwb.db` 或 `ICTWB_DB`）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct LibrarySnapshot {
    pub available: bool,
    pub note: String,
    pub db_path: String,
    pub total: u32,
    pub skus: Vec<LibrarySkuView>,
    pub substitutions: Vec<SubstitutionView>,
    pub cases: Vec<CaseView>,
    pub rules: Vec<RuleView>,
}

fn db_file() -> String {
    if let Ok(p) = std::env::var("ICTWB_DB") {
        if !p.trim().is_empty() {
            return p;
        }
    }
    find_file(".local/ictwb.db")
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ".local/ictwb.db".into())
}

/// 官网参数展示边库（只读展示表，不写主库 schema）。
fn official_db_file() -> Option<String> {
    if let Ok(p) = std::env::var("ICTWB_OFFICIAL_DB") {
        if !p.trim().is_empty() {
            return Some(p);
        }
    }
    find_file(".local/official-params.db").map(|p| p.to_string_lossy().to_string())
}

/// 产品库 / 替代表 / 案例库 / 规则库只读快照；库不存在或无数据时明确返回 available=false 与说明。
fn role_catalog_path() -> Option<std::path::PathBuf> {
    let root = ictwb_ingest::paths::find_repo_root()?;
    let p = root.join(".local/roles-266.csv");
    p.is_file().then_some(p)
}

/// 修复库内 role 为空/unknown 的型号：人工角色表优先，其余按型号与描述规则初判。
fn repair_roles_if_needed(conn: &rusqlite::Connection) -> ictwb_ingest::role_classify::RoleRepair {
    let catalog = role_catalog_path();
    ictwb_ingest::role_classify::repair_unknown_roles(conn, catalog.as_deref())
        .unwrap_or_default()
}

/// 随包种子库路径：启动时记下，导入报价单后也能立即回填参数与组合关系（不用等下次重启）。
static SEED_DB_PATH: OnceLock<String> = OnceLock::new();

pub fn configure_seed_db(seed_db: String) {
    let seed = seed_db.trim().to_string();
    if !seed.is_empty() && std::path::Path::new(&seed).is_file() {
        let _ = SEED_DB_PATH.set(seed);
    }
}

/// 业务数据被清空或重新导入报价单后，从随包种子库把缺失的型号参数补回运行库。
/// 只补主库里仍存在且参数表里缺的型号；不覆盖用户已有或人工录入的参数。
pub fn restore_missing_sku_params(seed_db: String) -> usize {
    let seed = seed_db.trim();
    if seed.is_empty() || !std::path::Path::new(seed).is_file() {
        return 0;
    }
    configure_seed_db(seed.to_string());
    let db = db_file();
    if std::path::Path::new(&db) == std::path::Path::new(seed) {
        return 0;
    }
    let Ok(conn) = rusqlite::Connection::open(&db) else { return 0 };
    let attached = conn.execute(
        "ATTACH DATABASE ?1 AS seed_src",
        rusqlite::params![seed],
    );
    if attached.is_err() {
        return 0;
    }
    let seed_table: String = conn
        .query_row(
            "SELECT name FROM seed_src.sqlite_master WHERE type='table' AND name IN ('sku_param_seed','sku_param') ORDER BY CASE name WHEN 'sku_param_seed' THEN 0 ELSE 1 END LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap_or_default();
    if seed_table.is_empty() {
        let _ = conn.execute_batch("DETACH DATABASE seed_src;");
        return 0;
    }
    let sql = format!(
        "BEGIN;
         INSERT OR IGNORE INTO main.sku_param
           (sku_model, slot_id, normalization_target_version, param_value_raw, norm_value,
            source_url, source_type, fetched_at, verified, manual_entry, evidence_grade,
            source_count, source_domains)
         SELECT p.sku_model, p.slot_id, p.normalization_target_version, p.param_value_raw, p.norm_value,
                p.source_url, p.source_type, p.fetched_at, p.verified, p.manual_entry, p.evidence_grade,
                p.source_count, p.source_domains
           FROM seed_src.{seed_table} p
          WHERE p.sku_model IN (SELECT sku_id FROM main.sku);
         COMMIT;"
    );
    let _ = conn.execute_batch(&sql);
    let inserted = conn.changes() as usize;
    let _ = conn.execute_batch("DETACH DATABASE seed_src;");
    inserted
}

/// 业务库是干净空库时，从随包种子把组合关系补回运行库（只补父/子型号都已在主库里的边）。
/// 框式机箱选板卡/引擎/电源依赖这些边；不清空用户已有关系，重复执行无副作用。
pub fn restore_missing_composition_edges(seed_db: String) -> usize {
    let seed = seed_db.trim();
    if seed.is_empty() || !std::path::Path::new(seed).is_file() {
        return 0;
    }
    let db = db_file();
    if std::path::Path::new(&db) == std::path::Path::new(seed) {
        return 0;
    }
    let Ok(conn) = rusqlite::Connection::open(&db) else { return 0 };
    if conn
        .execute(
            "ATTACH DATABASE ?1 AS seed_src",
            rusqlite::params![seed],
        )
        .is_err()
    {
        return 0;
    }
    let seed_table: String = conn
        .query_row(
            "SELECT name FROM seed_src.sqlite_master WHERE type='table' AND name IN ('composition_edge_seed','composition_edge') ORDER BY CASE name WHEN 'composition_edge_seed' THEN 0 ELSE 1 END LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap_or_default();
    if seed_table.is_empty() {
        let _ = conn.execute_batch("DETACH DATABASE seed_src;");
        return 0;
    }
    let sql = format!(
        "BEGIN;
         INSERT OR IGNORE INTO main.composition_edge
           (edge_id, parent_sku, child_sku, relation, part_kind, req_group, qty_min, qty_max,
            required, evidence_ref, evidence_grade, note)
         SELECT e.edge_id, e.parent_sku, e.child_sku, e.relation, e.part_kind, e.req_group,
                e.qty_min, e.qty_max, e.required, e.evidence_ref, e.evidence_grade, e.note
           FROM seed_src.{seed_table} e
          WHERE EXISTS (SELECT 1 FROM main.sku p WHERE p.sku_id = e.parent_sku)
            AND EXISTS (SELECT 1 FROM main.sku c WHERE c.sku_id = e.child_sku);
         COMMIT;"
    );
    let _ = conn.execute_batch(&sql);
    let inserted = conn.changes() as usize;
    let _ = conn.execute_batch("DETACH DATABASE seed_src;");
    inserted
}

fn restore_runtime_seed_after_change() {
    if let Some(seed) = SEED_DB_PATH.get() {
        let seed = seed.clone();
        restore_missing_sku_params(seed.clone());
        restore_missing_composition_edges(seed);
    }
}

pub fn library_snapshot() -> LibrarySnapshot {
    let path = db_file();
    if let Ok(rw) = rusqlite::Connection::open(&path) {
        let _ = repair_roles_if_needed(&rw);
    }
    let empty = |note: String| LibrarySnapshot {
        available: false,
        note,
        db_path: path.clone(),
        total: 0,
        skus: Vec::new(),
        substitutions: Vec::new(),
        cases: Vec::new(),
        rules: Vec::new(),
    };
    let conn = match rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(c) => c,
        Err(e) => return empty(format!("读不到产品库 {path}：{e}（可用 ICTWB_DB 指定库路径）")),
    };
    let mut params_by_sku: std::collections::BTreeMap<String, Vec<LibraryParamView>> =
        std::collections::BTreeMap::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT sku_model, COALESCE(slot_id,''), COALESCE(norm_value, COALESCE(param_value_raw,'')), \
         COALESCE(param_value_raw,''), COALESCE(evidence_grade,'E3'), COALESCE(verified,0), \
         COALESCE(manual_entry,0), NULLIF(source_url,'') \
         FROM sku_param_live ORDER BY sku_model, slot_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                LibraryParamView {
                    slot: r.get(1)?,
                    value: r.get(2)?,
                    raw: r.get(3)?,
                    grade: r.get(4)?,
                    verified: r.get::<_, i64>(5)? != 0,
                    manual_entry: r.get::<_, i64>(6)? != 0,
                    source_url: r.get(7)?,
                },
            ))
        }) {
            for row in rows.flatten() {
                params_by_sku.entry(row.0).or_default().push(row.1);
            }
        }
    }
    let mut official_counts: std::collections::BTreeMap<String, u32> =
        std::collections::BTreeMap::new();
    if let Some(op) = official_db_file() {
        if let Ok(oconn) = rusqlite::Connection::open_with_flags(
            &op,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) {
            if let Ok(mut st) = oconn.prepare(
                "SELECT sku_model, COUNT(*) FROM sku_official_param GROUP BY sku_model",
            ) {
                if let Ok(rows) = st.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u32))
                }) {
                    for (sku, n) in rows.flatten() {
                        official_counts.insert(sku, n);
                    }
                }
            }
        }
    }
    let mut skus = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT sku_id, COALESCE(series,''), COALESCE(role,'unknown'), COALESCE(price,0), cost, \
         COALESCE(hot,0), COALESCE(note,'') FROM sku ORDER BY sku_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            let sku: String = r.get(0)?;
            let params = params_by_sku.remove(&sku).unwrap_or_default();
            let official_param_count = official_counts.get(&sku).copied().unwrap_or(0);
            Ok(LibrarySkuView {
                sku,
                series: r.get(1)?,
                role: r.get(2)?,
                price: r.get(3)?,
                cost: r.get(4)?,
                hot: r.get::<_, i64>(5)? != 0,
                note: r.get(6)?,
                params,
                official_param_count,
            })
        }) {
            for row in rows.flatten() {
                skus.push(row);
            }
        }
    }
    let mut substitutions = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT from_model, to_model, relation, COALESCE(scope,'ask'), COALESCE(note,''), \
         COALESCE(confidence,0), COALESCE(source,''), COALESCE(reviewed,0) \
         FROM substitution_graph ORDER BY from_model, to_model",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(SubstitutionView {
                from_model: r.get(0)?,
                to_model: r.get(1)?,
                relation: r.get(2)?,
                scope: r.get(3)?,
                note: r.get(4)?,
                confidence: r.get(5)?,
                source: r.get(6)?,
                reviewed: r.get::<_, i64>(7)? != 0,
            })
        }) {
            for row in rows.flatten() {
                substitutions.push(row);
            }
        }
    }
    let mut cases = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT case_id, COALESCE(scene,''), COALESCE(solution,''), COALESCE(channel,'audit'), \
         COALESCE(level,0), COALESCE(source,''), COALESCE(adopted,0), COALESCE(note,'') \
         FROM case_lib ORDER BY case_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(CaseView {
                case_id: r.get(0)?,
                scene: r.get(1)?,
                solution: r.get(2)?,
                channel: r.get(3)?,
                level: r.get::<_, i64>(4)? as u32,
                source: r.get(5)?,
                adopted: r.get::<_, i64>(6)? != 0,
                note: r.get(7)?,
            })
        }) {
            for row in rows.flatten() {
                cases.push(row);
            }
        }
    }
    let mut rules = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT rule_id, COALESCE(text,''), COALESCE(when_json,''), COALESCE(prefer,''), \
         COALESCE(enabled,0), COALESCE(status,''), COALESCE(version,0) FROM rule ORDER BY rule_id",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            let prefer_raw: String = r.get(3)?;
            Ok(RuleView {
                rule_id: r.get(0)?,
                text: r.get(1)?,
                when_json: r.get(2)?,
                prefer: ictwb_match::prefer::display_prefer(&prefer_raw),
                enabled: r.get::<_, i64>(4)? != 0,
                status: r.get(5)?,
                version: r.get::<_, i64>(6)? as u32,
            })
        }) {
            for row in rows.flatten() {
                rules.push(row);
            }
        }
    }
    let total = skus.len() as u32;
    LibrarySnapshot {
        // 空库也是有效数据库状态：页面照常展示表头、工具按钮和空态，不能因数据被清空而把整页功能隐藏。
        available: true,
        note: if total > 0 {
            format!("本机库 {total} 个型号；参数只读展示（sku_param_live），替代表 {} 条、案例 {} 条、规则 {} 条。", substitutions.len(), cases.len(), rules.len())
        } else {
            "本机库暂无型号数据，请先点击右上角「导入报价单」。".to_string()
        },
        db_path: path,
        total,
        skus,
        substitutions,
        cases,
        rules,
    }
}

/// 替代关系写入结果（新增 / 归档 / 导入）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SubstitutionMutationView {
    pub ok: bool,
    pub message: String,
}

/// 报价单导入结果：在原有 ok/message 上附带本次新增型号，供导入后自动补参。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct QuoteImportView {
    pub ok: bool,
    pub message: String,
    pub new_skus: Vec<String>,
}

fn relation_code(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "equivalent" | "等价" | "同档" | "可互换" => Some("equivalent"),
        "successor" | "升级" | "后继" | "替代" | "升级 / 后继" | "升级/后继" => {
            Some("successor")
        }
        "discontinued" | "停产" | "停产（可填待定）" | "停产(可填待定）" | "停产（可填待定)" => {
            Some("discontinued")
        }
        "foreign_brand" | "友商" | "外品牌" | "友商对应" => Some("foreign_brand"),
        _ => None,
    }
}

fn scope_code(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" | "自动" | "自动替换" => "auto",
        "ask" | "仅做提示" | "提示可替代" => "ask",
        _ => "ask",
    }
}

fn insert_substitution_row(
    conn: &rusqlite::Connection,
    from_model: &str,
    to_model: &str,
    relation: &str,
    scope: &str,
    note: &str,
    confidence: f64,
    source: &str,
) -> Result<(), String> {
    insert_substitution_row_with_opts(
        conn, from_model, to_model, relation, scope, note, confidence, source, true,
    )
}

#[allow(clippy::too_many_arguments)]
fn insert_substitution_row_with_opts(
    conn: &rusqlite::Connection,
    from_model: &str,
    to_model: &str,
    relation: &str,
    scope: &str,
    note: &str,
    confidence: f64,
    source: &str,
    require_target_in_library: bool,
) -> Result<(), String> {
    let from_model = from_model.trim();
    let to_model = to_model.trim();
    if from_model.is_empty() || to_model.is_empty() {
        return Err("原型号与替代型号都不能为空".into());
    }
    if from_model == to_model {
        return Err("原型号与替代型号不能相同".into());
    }
    if !(0.0..=1.0).contains(&confidence) {
        return Err("置信度必须在 0 到 1 之间".into());
    }
    if require_target_in_library && relation != "discontinued" {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sku WHERE sku_id = ?1",
                [to_model],
                |r| r.get(0),
            )
            .map_err(|e| format!("查产品库失败：{e}"))?;
        if exists == 0 {
            return Err(format!("替代型号 {to_model} 不在产品库"));
        }
    }
    let source = if source.trim().is_empty() {
        "用户新增"
    } else {
        source.trim()
    };
    conn.execute(
        "INSERT INTO substitution_graph \
         (from_model, to_model, relation, scope, note, confidence, source, reviewed, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, strftime('%Y-%m-%d %H:%M:%S','now')) \
         ON CONFLICT(from_model, to_model) DO UPDATE SET \
         relation = excluded.relation, scope = excluded.scope, note = excluded.note, \
         confidence = excluded.confidence, source = excluded.source, reviewed = 0",
        rusqlite::params![
            from_model,
            to_model,
            relation,
            scope,
            note.trim(),
            confidence,
            source
        ],
    )
    .map_err(|e| format!("写入替代关系失败：{e}"))?;
    Ok(())
}

fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                let _ = chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// 新增 / 覆盖一条替代关系（写入本机库 `.local/ictwb.db`，只写替代表）。
/// 读取某型号的官网全部参数（原样展示，不进入选型 / 证据门禁）。表不存在时返回空。
pub fn official_params(sku: String) -> Vec<OfficialParamView> {
    let Some(path) = official_db_file() else {
        return Vec::new();
    };
    let conn = match rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let Ok(mut st) = conn.prepare(
        "SELECT seq, COALESCE(category,''), COALESCE(param_name,''), COALESCE(param_value,'') \
         FROM sku_official_param WHERE sku_model = ?1 ORDER BY seq",
    ) else {
        return out;
    };
    if let Ok(rows) = st.query_map([&sku], |r| {
        Ok(OfficialParamView {
            seq: r.get::<_, i64>(0)? as u32,
            category: r.get(1)?,
            name: r.get(2)?,
            value: r.get(3)?,
        })
    }) {
        out.extend(rows.flatten());
    }
    out
}

pub fn add_substitution(
    from_model: String,
    to_model: String,
    relation: String,
    scope: String,
    note: String,
    confidence: f64,
    source: String,
) -> SubstitutionMutationView {
    let Some(relation) = relation_code(&relation) else {
        return SubstitutionMutationView {
            ok: false,
            message: "关系类型只能是等价 / 升级 / 停产 / 友商".into(),
        };
    };
    let scope = scope_code(&scope);
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    match insert_substitution_row(
        &conn,
        &from_model,
        &to_model,
        relation,
        scope,
        &note,
        confidence,
        &source,
    ) {
        Ok(()) => SubstitutionMutationView {
            ok: true,
            message: format!("已保存：{from_model} → {to_model}"),
        },
        Err(message) => SubstitutionMutationView { ok: false, message },
    }
}

/// 归档（删除）一条替代关系。
pub fn archive_substitution(from_model: String, to_model: String) -> SubstitutionMutationView {
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    match conn.execute(
        "DELETE FROM substitution_graph WHERE from_model = ?1 AND to_model = ?2",
        rusqlite::params![from_model.trim(), to_model.trim()],
    ) {
        Ok(n) if n > 0 => SubstitutionMutationView {
            ok: true,
            message: format!("已归档：{from_model} → {to_model}"),
        },
        Ok(_) => SubstitutionMutationView {
            ok: false,
            message: "未找到这条替代关系".into(),
        },
        Err(e) => SubstitutionMutationView {
            ok: false,
            message: format!("归档失败：{e}"),
        },
    }
}

/// 批量导入替代关系 CSV（表头：原型号,替代型号,关系类型,适用范围,差异说明,来源；兼容旧版带「置信度」的 7 列表）。
pub fn import_substitutions_csv(csv: String) -> SubstitutionMutationView {
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    let mut ok_count = 0usize;
    let mut errors: Vec<String> = Vec::new();
    let mut header: Option<Vec<String>> = None;
    for (idx, line) in csv.lines().enumerate() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() {
            continue;
        }
        let fields = csv_fields(trimmed);
        if fields.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        if header.is_none()
            && fields.first().map(|s| s.contains("原型号")).unwrap_or(false)
        {
            header = Some(fields);
            continue;
        }
        if fields.len() < 2 {
            errors.push(format!("第 {} 行字段不足", idx + 1));
            continue;
        }
        let from_model = &fields[0];
        let to_model = &fields[1];
        let relation_raw = fields.get(2).map(String::as_str).unwrap_or("equivalent");
        let Some(relation) = relation_code(relation_raw) else {
            errors.push(format!("第 {} 行关系类型不认识：{relation_raw}", idx + 1));
            continue;
        };
        let scope = fields
            .get(3)
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
            .map(scope_code)
            .unwrap_or("auto");
        let note = fields.get(4).map(String::as_str).unwrap_or("");
        // 来源列：新模板为第 6 列；旧模板（带「置信度」）为第 7 列，按表头或列数兼容。
        let source_idx = header
            .as_ref()
            .and_then(|h| h.iter().position(|x| x.trim() == "来源"))
            .unwrap_or(if fields.len() >= 7 { 6 } else { 5 });
        let source = fields.get(source_idx).map(String::as_str).unwrap_or("");
        match insert_substitution_row(
            &conn,
            from_model,
            to_model,
            relation,
            scope,
            note,
            0.0,
            source,
        ) {
            Ok(()) => ok_count += 1,
            Err(e) => errors.push(format!("第 {} 行：{e}", idx + 1)),
        }
    }
    if ok_count == 0 && errors.is_empty() {
        return SubstitutionMutationView {
            ok: false,
            message: "CSV 里没有可导入的行".into(),
        };
    }
    let mut message = format!("已导入 {ok_count} 条");
    if !errors.is_empty() {
        message.push_str(&format!("，跳过 {} 条：{}", errors.len(), errors.join("；")));
    }
    SubstitutionMutationView {
        ok: ok_count > 0,
        message,
    }
}

/// 批量导入替代关系 XLSX（支持软件内模板下拉选项）；内部转 CSV 后走同一导入逻辑。
pub fn import_substitutions_xlsx_bytes(bytes: Vec<u8>) -> SubstitutionMutationView {
    let csv = match ictwb_ingest::quote_file::read_substitution_xlsx_bytes(&bytes) {
        Ok(v) => v,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: e,
            }
        }
    };
    import_substitutions_csv(csv)
}

/// 官网公告识别出的单条替代关系候选（尚未写入）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NoticeCandidateView {
    pub from_model: String,
    pub to_model: String,
    pub relation: String,
    pub scope: String,
    pub note: String,
    pub source: String,
    pub announcement_date: String,
    /// 替代型号是否已在当前产品库；打包空库时可能为 false，仍允许先保存待核对。
    pub in_library: bool,
}

/// 一批官网公告的识别结果。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NoticeParseView {
    pub ok: bool,
    pub message: String,
    pub candidates: Vec<NoticeCandidateView>,
    pub warnings: Vec<String>,
}

/// 确认入库时由前端提交的一条候选。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct NoticeImportItem {
    pub from_model: String,
    pub to_model: String,
    pub relation: String,
    pub scope: String,
    pub note: String,
    pub source: String,
}

/// 识别官网退市 / 停产公告（PDF 或图片，可多份）。只读文件与产品库，不写库。
pub fn parse_substitution_notices(paths: Vec<String>) -> NoticeParseView {
    if paths.is_empty() {
        return NoticeParseView {
            ok: false,
            message: "请先选择公告文件（PDF 或图片）。".into(),
            candidates: Vec::new(),
            warnings: Vec::new(),
        };
    }
    let path = db_file();
    let known_skus: std::collections::HashSet<String> = rusqlite::Connection::open(&path)
        .ok()
        .and_then(|conn| {
            conn.prepare("SELECT sku_id FROM sku")
                .ok()
                .and_then(|mut st| {
                    st.query_map([], |r| r.get::<_, String>(0))
                        .ok()
                        .map(|rows| rows.flatten().collect())
                })
        })
        .unwrap_or_default();

    let mut candidates: Vec<NoticeCandidateView> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut parsed_files = 0usize;
    for raw_path in &paths {
        let file_path = std::path::Path::new(raw_path);
        match ictwb_ingest::substitution_notice::parse_notice_file(file_path) {
            Ok(extracted) => {
                parsed_files += 1;
                warnings.extend(extracted.warnings);
                for c in extracted.candidates {
                    if candidates
                        .iter()
                        .any(|x| x.from_model == c.from_model && x.to_model == c.to_model)
                    {
                        continue;
                    }
                    let in_library = known_skus.contains(&c.to_model);
                    candidates.push(NoticeCandidateView {
                        from_model: c.from_model,
                        to_model: c.to_model,
                        relation: c.relation,
                        scope: c.scope,
                        note: c.note,
                        source: c.source,
                        announcement_date: c.announcement_date,
                        in_library,
                    });
                }
            }
            Err(e) => warnings.push(format!("「{raw_path}」：{e}")),
        }
    }
    let ok = !candidates.is_empty();
    let message = if ok {
        format!(
            "从 {parsed_files} 份公告中识别到 {} 条替代关系，请确认后入库。",
            candidates.len()
        )
    } else if parsed_files == 0 {
        "公告文件未能识别，请查看下方提示。".into()
    } else {
        "没有识别到「原型号 → 替代型号」关系，请查看下方提示。".into()
    };
    NoticeParseView {
        ok,
        message,
        candidates,
        warnings,
    }
}

/// 确认并写入官网公告识别出的替代关系（允许替代型号暂不在产品库，先存待核对）。
pub fn import_notice_substitutions(items: Vec<NoticeImportItem>) -> SubstitutionMutationView {
    if items.is_empty() {
        return SubstitutionMutationView {
            ok: false,
            message: "没有勾选要入库的替代关系。".into(),
        };
    }
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    let mut ok_count = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let Some(relation) = relation_code(&item.relation) else {
            errors.push(format!("第 {} 条关系类型不认识：{}", idx + 1, item.relation));
            continue;
        };
        let scope = scope_code(&item.scope);
        let note = item.note.trim();
        let source = if item.source.trim().is_empty() {
            "官网公告"
        } else {
            item.source.trim()
        };
        match insert_substitution_row_with_opts(
            &conn,
            &item.from_model,
            &item.to_model,
            relation,
            scope,
            note,
            0.0,
            source,
            false,
        ) {
            Ok(()) => ok_count += 1,
            Err(e) => errors.push(format!("第 {} 条：{e}", idx + 1)),
        }
    }
    let mut message = format!("已从公告导入 {ok_count} 条替代关系");
    if !errors.is_empty() {
        message.push_str(&format!("，跳过 {} 条：{}", errors.len(), errors.join("；")));
    }
    SubstitutionMutationView {
        ok: ok_count > 0,
        message,
    }
}

/// 机框可选子件（只读展示行，来自 `sku` + `composition_edge`）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PartOptionView {
    pub sku: String,
    pub series: String,
    pub role: String,
    pub price: f64,
    pub cost: Option<f64>,
    pub note: String,
}

/// 机框子件选择器数据（机箱 / 引擎 / 板卡 / 电源），只读库，不写盘、不联网。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChassisPartsView {
    pub available: bool,
    pub note: String,
    /// 库内可装配的机箱（`fits_chassis` 边指向的整机角色端）。
    pub chassis: Vec<PartOptionView>,
    /// 该机箱可配的独立主控引擎（`engine_for` 边对端）。
    pub engines: Vec<PartOptionView>,
    /// 该机箱可配的业务板卡（`fits_chassis` 边对端）。
    pub boards: Vec<PartOptionView>,
    /// 该机箱可配的电源（`requires` / `power_for` 且 `part_kind='psu'` 对端）。
    pub psus: Vec<PartOptionView>,
}

fn part_options(
    conn: &rusqlite::Connection,
    skus: &[String],
) -> Vec<PartOptionView> {
    let mut out = Vec::new();
    for sku in skus {
        let row = conn.query_row(
            "SELECT sku_id, COALESCE(series,''), COALESCE(role,'unknown'), COALESCE(price,0), cost, COALESCE(note,'') \
             FROM sku WHERE sku_id = ?1",
            rusqlite::params![sku],
            |r| {
                Ok(PartOptionView {
                    sku: r.get(0)?,
                    series: r.get(1)?,
                    role: r.get(2)?,
                    price: r.get(3)?,
                    cost: r.get(4)?,
                    note: r.get(5)?,
                })
            },
        );
        if let Ok(o) = row {
            out.push(o);
        } else {
            // 边指向库内不存在的 sku：按最小字段给出，避免选择器缺项。
            out.push(PartOptionView {
                sku: sku.clone(),
                series: String::new(),
                role: "unknown".into(),
                price: 0.0,
                cost: None,
                note: String::new(),
            });
        }
    }
    out
}

/// 机框子件选择器：给定机箱型号返回可选的引擎 / 板卡 / 电源，并始终带出全部可装配机箱。
pub fn chassis_parts(chassis: String) -> ChassisPartsView {
    let path = db_file();
    let empty = |note: String| ChassisPartsView {
        available: false,
        note,
        chassis: Vec::new(),
        engines: Vec::new(),
        boards: Vec::new(),
        psus: Vec::new(),
    };
    let conn = match rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(c) => c,
        Err(e) => return empty(format!("读不到产品库 {path}：{e}")),
    };
    let mut edges: Vec<(String, String, String, String)> = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT parent_sku, child_sku, relation, COALESCE(part_kind,'') FROM composition_edge",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        }) {
            edges.extend(rows.flatten());
        }
    }
    let mut chassis_set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for (parent, child, relation, _) in &edges {
        if relation == "fits_chassis" {
            chassis_set.insert(child.clone());
            let _ = parent;
        }
    }
    let chassis_list: Vec<String> = chassis_set.into_iter().collect();
    let mut engines: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut boards: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut psus: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let peers = |ch: &str, rel: &str, psu_only: bool| -> Vec<String> {
        let mut v = Vec::new();
        for (parent, child, relation, kind) in &edges {
            if relation != rel {
                continue;
            }
            if psu_only && kind != "psu" {
                continue;
            }
            if parent == ch {
                v.push(child.clone());
            } else if child == ch {
                v.push(parent.clone());
            }
        }
        v
    };
    if !chassis.is_empty() {
        for b in peers(&chassis, "fits_chassis", false) {
            // 机箱自己可能出现在反向边里；排除机箱自身。
            if b != chassis && !chassis_list.contains(&b) {
                boards.insert(b);
            }
        }
        for e in peers(&chassis, "engine_for", false) {
            engines.insert(e);
        }
        for p in peers(&chassis, "requires", true) {
            psus.insert(p);
        }
        for p in peers(&chassis, "power_for", true) {
            psus.insert(p);
        }
    }
    let chassis_opts = part_options(&conn, &chassis_list);
    let engines_opts = part_options(&conn, &engines.into_iter().collect::<Vec<_>>());
    let boards_opts = part_options(&conn, &boards.into_iter().collect::<Vec<_>>());
    let psus_opts = part_options(&conn, &psus.into_iter().collect::<Vec<_>>());
    let available = !chassis_opts.is_empty();
    ChassisPartsView {
        available,
        note: if available {
            format!(
                "机箱 {} 个 · 当前机箱可配引擎 {} / 板卡 {} / 电源 {}（只读，来自组合关系）",
                chassis_opts.len(),
                engines_opts.len(),
                boards_opts.len(),
                psus_opts.len()
            )
        } else {
            format!("库 {path} 没有可装配机框的组合关系")
        },
        chassis: chassis_opts,
        engines: engines_opts,
        boards: boards_opts,
        psus: psus_opts,
    }
}

/// 方案预览行（只读）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PlanRowView {
    pub layer: String,
    pub sku: String,
    pub qty: u32,
    pub unit_price: f64,
    pub unit_cost: f64,
    pub grade: String,
    pub score: f64,
    pub note: String,
    pub assembly: String,
    pub subtotal_price: f64,
    pub subtotal_cost: f64,
    /// 引擎自动补的层（网关 / 无线控制器 / 完善需求推导），结果页据此出删除入口。
    pub auto_added: bool,
    /// 去掉自动补层括号说明后的层名（标签显示用）。
    pub layer_title: String,
    /// 自动补层的说明文字（结果页第二行醒目展示）。
    pub auto_note: String,
    /// 删层回传 core 的原始层 key。
    pub layer_key: String,
}

/// 缺口层明细（带需求台数）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct MissingLineView {
    pub layer: String,
    pub qty: u32,
}

/// 方案预览档位（经济 / 均衡 / 性能）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PlanTierView {
    pub tier: String,
    pub label: String,
    pub deliverable: bool,
    pub rows: Vec<PlanRowView>,
    pub missing: Vec<String>,
    pub missing_lines: Vec<MissingLineView>,
    pub orphans: Vec<String>,
    pub blockers: Vec<String>,
    pub total_price: f64,
    pub total_cost: f64,
    pub total_qty: u32,
}

/// 方案预览（文本需求 → core 三档方案只读结果）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PlanPreviewView {
    pub status: String,
    pub human: String,
    pub normalization_line: Option<String>,
    pub error: Option<String>,
    pub parse_notes: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub beyond_capacity: Vec<String>,
    pub config_source: String,
    pub candidates_count: u32,
    pub notices: Vec<String>,
    pub questions: Vec<AskQuestionView>,
    pub tiers: Vec<PlanTierView>,
}

/// 把指定档位的核心结果按对外白名单导出为 CSV（D-770 守卫校验后原子落盘，本机审计 append-only）。
pub fn export_plan_csv(text: String, tier_key: String, path: String) -> String {
    export_plan_csv_impl(&text, &tier_key, &path, &[], &[], "", ictwb_delivery::ExportView::External)
}

/// D-823：带外网宽带补充的导出入口；与 `plan_preview_with_broadband` 用同一套 gateway 选型结果，
/// 避免方案页与导出件出两套网关配置。
pub fn export_plan_csv_with_broadband(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
) -> String {
    export_plan_csv_impl(&text, &tier_key, &path, &broadband_rates, &leased_rates, "", ictwb_delivery::ExportView::External)
}

/// D-825：带完善需求 JSON 的导出入口；与 `plan_preview_with_refinement` 同一套需求落点，
/// 保证页面上补齐的场景网络需求 / 终端规模等也进入导出方案。
pub fn export_plan_csv_with_refinement(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
) -> String {
    export_plan_csv_impl(&text, &tier_key, &path, &broadband_rates, &leased_rates, &refinement_json, ictwb_delivery::ExportView::External)
}

/// D-830：给「导出 Excel」用的带成本价 CSV（九列：层 / 型号 / 数量 / 单价 / 成本价 / 金额 /
/// 满足情况 / 偏离说明 / 缺口处置），与对外白名单 CSV 分开，对外 CSV 仍不含成本。
pub fn export_plan_excel_csv_with_refinement(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
) -> String {
    export_plan_csv_impl(&text, &tier_key, &path, &broadband_rates, &leased_rates, &refinement_json, ictwb_delivery::ExportView::Workbook)
}

fn export_plan_csv_impl(
    text: &str,
    tier_key: &str,
    path: &str,
    broadband_rates: &[String],
    leased_rates: &[String],
    refinement_json: &str,
    view: ictwb_delivery::ExportView,
) -> String {
    match export_plan_csv_inner(text, tier_key, path, broadband_rates, leased_rates, refinement_json, view) {
        Ok(p) => serde_json::json!({"ok": true, "path": p}).to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

fn export_plan_csv_inner(
    text: &str,
    tier_key: &str,
    path: &str,
    broadband_rates: &[String],
    leased_rates: &[String],
    refinement_json: &str,
    view: ictwb_delivery::ExportView,
) -> Result<String, String> {
    let out = ictwb_ingest::plan_preview::plan_preview_with_refinement(
        text,
        broadband_rates,
        leased_rates,
        refinement_json,
        None,
    )
    .map_err(|e| format!("核心解析失败：{e}"))?;
    let tier = out
        .tiers
        .iter()
        .find(|t| t.tier == tier_key)
        .ok_or_else(|| format!("没有这一档：{tier_key}"))?;
    if tier.rows.is_empty() && tier.missing_lines.is_empty() {
        return Err("这一档没有可导出的清单行，请先解析需求并生成方案".into());
    }
    let mut lines: Vec<ictwb_delivery::Line> = tier
        .rows
        .iter()
        .map(|r| {
            let grade = match r.grade.as_str() {
                "E0" => ictwb_schema::Grade::E0,
                "E1" => ictwb_schema::Grade::E1,
                "E1-s" | "E1s" => ictwb_schema::Grade::E1s,
                "E2" => ictwb_schema::Grade::E2,
                _ => ictwb_schema::Grade::E3,
            };
            let mut line = ictwb_delivery::Line::new(&r.sku, r.qty, r.unit_price, r.unit_cost, grade);
            line.layer = Some(r.layer.clone());
            line.components = ictwb_ingest::assemble::assembly_child_models(&r.assembly, &r.sku);
            if r.note.contains("偏离") || r.note.contains("未满足") || r.note.contains("待核对") {
                line.conformity = ictwb_delivery::Conformity::Deviated;
                line.deviation_note = r.note.clone();
            } else {
                line.conformity = ictwb_delivery::Conformity::Satisfied;
            }
            line
        })
        .collect();
    // 有缺口的层也要能导出：按缺口明细补一行「待人工补选」，标成待确认/阻断，
    // 不把整份方案锁死成不能导出。
    for m in &tier.missing_lines {
        let mut l = ictwb_delivery::Line::new(
            "待人工补选",
            m.qty.max(1),
            0.0,
            0.0,
            ictwb_schema::Grade::E3,
        );
        l.layer = Some(m.layer.clone());
        l.conformity = ictwb_delivery::Conformity::Pending;
        l.deviation_note = format!(
            "{}：当前报价单里没有满足要求的型号，需人工指定型号或补采",
            m.layer
        );
        l.gap_disposition = Some(ictwb_delivery::GapDisposition::Block);
        lines.push(l);
    }
    // D-827：人工核对开启后，未确认行在对外导出标「待确认」并附偏离说明。
    if let Ok(ref r) = ictwb_ingest::refine::Refinement::parse(refinement_json) {
        ictwb_ingest::manual_edit::apply_review_marks(r, tier_key, &mut lines);
    }
    let rows = ictwb_delivery::export_rows_for(&lines, &[], true, view)
        .map_err(|e| format!("导出守卫未通过：{e:?}"))?;
    match view {
        ictwb_delivery::ExportView::External => ictwb_delivery::validate_external_rows(&rows)?,
        ictwb_delivery::ExportView::Workbook => ictwb_delivery::validate_workbook_rows(&rows)?,
        ictwb_delivery::ExportView::Internal => {}
    }
    let csv = ictwb_delivery::rows_to_csv(&rows);
    let written = ictwb_delivery::write_export_file(path, &csv);
    let root = ictwb_ingest::plan_preview::detect_repo_root()
        .unwrap_or_else(|| ".".to_string());
    let audit = std::path::Path::new(&root).join(".local").join("export-audit.jsonl");
    let rec = ictwb_delivery::ExportAuditRecord {
        tier: tier_key.to_string(),
        view,
        fingerprint_kind: ictwb_delivery::FINGERPRINT_KIND_PLAN.to_string(),
        fingerprint: ictwb_delivery::plan_fingerprint(&lines, &[]),
        success: written.is_ok(),
        reason: match &written {
            Ok(()) => match view {
                ictwb_delivery::ExportView::Workbook => "ui-export-excel-preview".to_string(),
                _ => "ui-export-plan-preview".to_string(),
            },
            Err(e) => format!("写入失败：{e}"),
        },
    };
    let _ = ictwb_delivery::append_export_audit(audit.to_string_lossy().as_ref(), &rec);
    written.map_err(|e| format!("写入失败：{e}"))?;
    Ok(path.to_string())
}

fn plan_preview_view(
    res: Result<ictwb_ingest::plan_preview::PlanPreviewOutcome, String>,
) -> PlanPreviewView {
    match res {
        Ok(out) => PlanPreviewView {
            status: out.status,
            human: out.human,
            normalization_line: out.normalization_line,
            error: out.error,
            parse_notes: out.parse_notes,
            out_of_scope: out.out_of_scope,
            beyond_capacity: out.beyond_capacity,
            config_source: out.config_source,
            candidates_count: out.candidates_count,
            notices: out.notices,
            questions: out
                .questions
                .into_iter()
                .map(|q| AskQuestionView {
                    id: q.id,
                    text: q.text,
                    options: q.options,
                    fills: q.fills,
                })
                .collect(),
            tiers: out
                .tiers
                .into_iter()
                .map(|t| PlanTierView {
                    tier: t.tier,
                    label: t.label,
                    deliverable: t.deliverable,
                    rows: t
                        .rows
                        .into_iter()
                        .map(|r| PlanRowView {
                            layer: r.layer,
                            sku: r.sku,
                            qty: r.qty,
                            unit_price: r.unit_price,
                            unit_cost: r.unit_cost,
                            grade: r.grade,
                            score: r.score,
                            note: r.note,
                            assembly: r.assembly,
                            subtotal_price: r.subtotal_price,
                            subtotal_cost: r.subtotal_cost,
                            auto_added: r.auto_added,
                            layer_title: r.layer_title,
                            auto_note: r.auto_note,
                            layer_key: r.layer_key,
                        })
                        .collect(),
                    missing: t.missing,
                    missing_lines: t
                        .missing_lines
                        .into_iter()
                        .map(|m| MissingLineView { layer: m.layer, qty: m.qty })
                        .collect(),
                    orphans: t.orphans,
                    blockers: t.blockers,
                    total_price: t.total_price,
                    total_cost: t.total_cost,
                    total_qty: t.total_qty,
                })
                .collect(),
        },
        Err(e) => PlanPreviewView {
            status: "error".into(),
            human: String::new(),
            normalization_line: None,
            error: Some(e),
            parse_notes: Vec::new(),
            out_of_scope: Vec::new(),
            beyond_capacity: Vec::new(),
            config_source: String::new(),
            candidates_count: 0,
            notices: Vec::new(),
            questions: Vec::new(),
            tiers: Vec::new(),
        },
    }
}

pub fn plan_preview(text: String) -> PlanPreviewView {
    plan_preview_view(ictwb_ingest::plan_preview::plan_preview(&text, None))
}

/// D-823 / D-873：带外网宽带逐条速率（Mbps 字符串）的三档预览；按逐条速率分档并按条数累加出口网关端口硬门槛（不按合计带宽升级）。
pub fn plan_preview_with_broadband(
    text: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
) -> PlanPreviewView {
    plan_preview_view(ictwb_ingest::plan_preview::plan_preview_with_wan(
        &text,
        &broadband_rates,
        &leased_rates,
        None,
    ))
}

/// D-825：带完善需求 JSON（场景 / 规模 / 覆盖面积 / 场景网络需求等）的三档预览。
pub fn plan_preview_with_refinement(
    text: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
) -> PlanPreviewView {
    plan_preview_view(ictwb_ingest::plan_preview::plan_preview_with_refinement(
        &text,
        &broadband_rates,
        &leased_rates,
        &refinement_json,
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitution_helpers_parse_aliases_and_csv_fields() {
        assert_eq!(relation_code("等价"), Some("equivalent"));
        assert_eq!(relation_code("successor"), Some("successor"));
        assert_eq!(relation_code("升级 / 后继"), Some("successor"));
        assert_eq!(relation_code("停产（可填待定）"), Some("discontinued"));
        assert_eq!(relation_code("友商对应"), Some("foreign_brand"));
        assert_eq!(relation_code("乱写"), None);
        assert_eq!(scope_code("自动"), "auto");
        assert_eq!(scope_code("自动替换"), "auto");
        assert_eq!(scope_code("提示可替代"), "ask");
        assert_eq!(scope_code("仅做提示"), "ask");
        assert_eq!(scope_code("问一下"), "ask");
        assert_eq!(
            csv_fields("A,B,等价,ask,\"高 26 元, 可换\",0.9,用户"),
            vec!["A", "B", "等价", "ask", "高 26 元, 可换", "0.9", "用户"]
        );
    }

    #[test]
    fn notice_import_allows_target_missing_from_empty_library() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE sku (sku_id TEXT PRIMARY KEY); \
             CREATE TABLE substitution_graph ( \
               from_model TEXT NOT NULL, to_model TEXT NOT NULL, relation TEXT NOT NULL, \
               scope TEXT NOT NULL, note TEXT, confidence REAL, source TEXT, reviewed INTEGER, \
               created_at TEXT, PRIMARY KEY (from_model, to_model) \
             );",
        )
        .unwrap();
        let strict = insert_substitution_row(
            &conn, "MODEL-0273", "MODEL-0283", "successor", "ask", "官方公告", 0.0, "官网公告 1.pdf",
        );
        assert!(strict.unwrap_err().contains("不在产品库"));
        insert_substitution_row_with_opts(
            &conn, "MODEL-0273", "MODEL-0283", "successor", "ask", "官方公告", 0.0, "官网公告 1.pdf", false,
        )
        .unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM substitution_graph", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        let source: String = conn
            .query_row("SELECT source FROM substitution_graph", [], |r| r.get(0))
            .unwrap();
        assert_eq!(source, "官网公告 1.pdf");
    }

    #[test]
    fn engine_status_reads_real_core_constants() {
        let status = engine_status();
        assert_eq!(status.product_name, PRODUCT_NAME);
        assert_eq!(
            status.registered_slots as usize,
            ictwb_match::REGISTERED_SLOTS.len()
        );
        assert!(status.registered_slots > 0);
        assert!(status.judgeable_slots <= status.registered_slots);
        assert_eq!(
            status.evidence_grades,
            vec!["E0", "E1", "E1-s", "E2", "E3"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn engine_status_is_stable_across_calls() {
        assert_eq!(engine_status(), engine_status());
    }

    #[test]
    fn parse_demand_preview_uses_real_core_rule_parser() {
        let preview = parse_demand_preview("办公楼需要2台24个千兆电口接入交换机".to_string());
        assert_eq!(preview.status, "parsed");
        assert!(preview.normalization_line.is_none());
        assert!(preview.error.is_none());
        assert!(preview.human.contains("按层清单"));
        assert_eq!(preview.lines.len(), 1);
        let line = &preview.lines[0];
        assert_eq!(line.class, "switch");
        assert_eq!(line.qty, 2);
        assert_eq!(line.hard.len(), 1);
        assert_eq!(line.hard[0].slot, "copper_gige_ports");
        assert_eq!(line.hard[0].comparator, "at_least");
        assert_eq!(line.hard[0].value, "24");
    }

    #[test]
    fn parse_demand_preview_uses_builtin_normalizer_and_reports_trace() {
        let preview = parse_demand_preview(
            "麻烦帮忙办公楼需要两台廿四个网线插口接入交换器，谢谢".to_string(),
        );
        assert_eq!(preview.status, "normalized");
        let trace = preview.normalization_line.as_deref().unwrap_or_default();
        assert!(trace.contains("结果=已采用"));
        assert!(trace.contains("rule_result=reparsed_ok"));
        assert_eq!(preview.lines.len(), 1);
        assert_eq!(preview.lines[0].qty, 2);
        assert_eq!(preview.lines[0].hard[0].slot, "copper_ports");
        assert_eq!(preview.lines[0].hard[0].value, "24");
    }

    #[test]
    fn settings_snapshot_reads_real_core_config() {
        let s = settings_snapshot();
        assert_eq!(s.product_name, PRODUCT_NAME);
        assert_eq!(s.model_version, ictwb_model_minimal::MODEL_VERSION);
        assert_eq!(s.model_sha256, ictwb_model_minimal::MODEL_SHA256);
        assert!(s.model_integrity_ok);
        assert!(!s.model_switching_allowed);
        assert!(s.weights_formula.contains("coverage"));
        assert!(!s.weights_formula.contains("price"));
        assert_eq!(s.ask_max_questions, 3);
        assert!(!s.ask_questions.is_empty());
        assert!(s.model_management_ui.contains("removed"));
    }

    #[test]
    fn library_snapshot_reads_local_readonly_db() {
        let lib = library_snapshot();
        assert!(lib.available, "note={}", lib.note);
        assert_eq!(lib.total as usize, lib.skus.len());
        assert!(lib.total > 0);
        let with_params = lib.skus.iter().filter(|s| !s.params.is_empty()).count();
        assert!(with_params > 0);
        assert!(lib.skus.iter().all(|s| !s.role.is_empty()));
    }

    #[test]
    fn chassis_parts_reads_composition_edges() {
        let all = chassis_parts(String::new());
        assert!(all.available, "note={}", all.note);
        assert!(!all.chassis.is_empty());
        let first = all.chassis[0].sku.clone();
        let one = chassis_parts(first.clone());
        assert!(one.available);
        assert!(!one.chassis.is_empty());
        assert_eq!(one.chassis.len(), all.chassis.len());
        assert!(!one.boards.is_empty(), "机箱 {first} 应至少有一块可配板卡");
        assert!(!one.psus.is_empty(), "机箱 {first} 应至少有一个可配电源");
    }

    #[test]
    fn export_plan_csv_writes_valid_external_rows_and_audit() {
        let path = std::env::temp_dir().join(format!(
            "ictwb-export-{}.csv",
            std::process::id()
        ));
        let p = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        let out = export_plan_csv(
            "办公楼需要2台24个千兆电口接入交换机".into(),
            "economy".into(),
            p.clone(),
        );
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["ok"], true, "{out}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("层,型号,数量,单价"));
        assert!(!text.contains("成本"));
        let _ = std::fs::remove_file(&path);
        // D-830：导出 Excel 用的带成本价 CSV（九列）包含成本价列与成本值，与对外 CSV 分开
        let xp = std::env::temp_dir().join(format!("ictwb-export-excel-{}.csv", std::process::id()));
        let xps = xp.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&xp);
        let xout = export_plan_excel_csv_with_refinement(
            "办公楼需要2台24个千兆电口接入交换机".into(),
            "economy".into(),
            xps,
            vec![],
            vec![],
            String::new(),
        );
        let xv: serde_json::Value = serde_json::from_str(&xout).unwrap();
        assert_eq!(xv["ok"], true, "{xout}");
        let xtext = std::fs::read_to_string(&xp).unwrap();
        assert!(xtext.starts_with("层,型号,数量,单价,成本价,金额,满足情况,偏离说明,缺口处置"), "{xtext}");
        assert!(!xtext.contains("来源") && !xtext.contains("置信度"), "{xtext}");
        let _ = std::fs::remove_file(&xp);
        let bad = export_plan_csv(
            "办公楼需要2台24个千兆电口接入交换机".into(),
            "none".into(),
            p,
        );
        let v: serde_json::Value = serde_json::from_str(&bad).unwrap();
        assert_eq!(v["ok"], false);
    }

    #[test]
    fn plan_preview_runs_core_tiers() {
        let out = plan_preview("办公楼需要2台24个千兆电口接入交换机".to_string());
        println!("status={} tiers={} error={:?} notices={} human={}", out.status, out.tiers.len(), out.error, out.notices.len(), out.human);
        for t in &out.tiers {
            println!("tier {} deliverable={} rows={} total={} missing={:?} blockers={:?}", t.tier, t.deliverable, t.rows.len(), t.total_price, t.missing, t.blockers);
            for r in &t.rows { println!("  {} | {} x{} | {}", r.layer, r.sku, r.qty, r.unit_price); }
        }
        assert_eq!(out.status, "parsed");
        assert!(out.error.is_none());
        assert!(!out.human.is_empty());
        assert!(!out.tiers.is_empty());
        assert!(out.tiers.iter().any(|t| !t.rows.is_empty()));
    }

    #[test]
    fn standard_disk_becomes_expandable_slot_and_one_drive() {
        let text = "定位：中小机构/连锁分支多业务安全出口网关，带行为审计、防火墙、内置 AC、标配硬盘，适合合规日志留存场景，推荐一款路由器 26个面板ap，还有1台poe交换机 品牌不限";
        // 包含完善需求里「普通宽带 2 条 × 1000Mbps」的真实路径：按逐条速率只要求 2 个千兆电口，
        // 不按合计 2000Mbps 升级到 2.5G 电口（D-873）。
        for broadband in [Vec::new(), vec!["1000".to_string(), "1000".to_string()]] {
            let out = plan_preview_with_refinement(
                text.to_string(),
                broadband.clone(),
                Vec::new(),
                "{}".to_string(),
            );
            assert_eq!(out.status, "parsed", "{:?} {:?}", out.error, out.parse_notes);
            assert!(!out.tiers.is_empty(), "要出三档方案");
            for t in &out.tiers {
                assert!(t.deliverable, "{} 档应可交付，broadband={broadband:?} blockers={:?} missing={:?}", t.tier, t.blockers, t.missing);
                assert!(t.rows.iter().any(|r| r.layer.contains("出口网关")), "{} 档缺网关，broadband={broadband:?} 行={:?}", t.tier, t.rows.iter().map(|r| &r.layer).collect::<Vec<_>>());
                let drive = t.rows.iter().find(|r| r.layer.contains("扩展硬盘")).unwrap_or_else(|| panic!("{} 档缺硬盘配件行", t.tier));
                assert_eq!(drive.layer_title, "扩展硬盘", "层名标签只显示设备名");
                assert_eq!(drive.auto_note, "随网关配", "括号说明应移到下一行");
                assert!(drive.sku.to_uppercase().contains("HDD"), "补件应为机械硬盘：{}", drive.sku);
                assert_eq!(drive.qty, 1);
                assert!(drive.unit_price > 0.0);
                let poe = t.rows.iter().find(|r| r.layer.contains("PoE 接入交换机")).unwrap_or_else(|| panic!("{} 档缺 PoE 接入交换机", t.tier));
                assert_eq!(poe.layer_title, "PoE 接入交换机", "层名标签只显示设备名");
                assert!(poe.auto_note.contains("自动定端口"), "端口说明应移到下一行：{}", poe.auto_note);
                assert!(poe.layer.contains("（按 26 台 AP 自动定端口）"), "原始层名供删层/回传保持不变");
            }
        }
    }

    #[test]
    fn plan_preview_with_broadband_feeds_gateway_speed() {
        // 2 条 1000Mbps：只需 2 个千兆电口，不按合计 2000Mbps 要求 2.5G 口（D-873）。
        let out = plan_preview_with_broadband(
            "办公楼需要2台24个千兆电口接入交换机".to_string(),
            vec!["1000".to_string(), "1000".to_string()],
            Vec::new(),
        );
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        assert!(
            out.notices.iter().any(|n| n.contains("外网宽带共 2 条") && n.contains("1000 / 1000") && n.contains("至少 2 个千兆电口")),
            "两条 1000M 应落成 2 个千兆电口门槛：{:?}",
            out.notices
        );
        assert!(
            out.notices.iter().all(|n| !n.contains("2.5G 电口")),
            "两条 1000M 不应要求 2.5G 电口：{:?}",
            out.notices
        );
        let balanced = out.tiers.iter().find(|t| t.tier == "balanced").expect("均衡档");
        assert!(
            balanced.rows.iter().any(|r| r.layer.contains("出口网关")),
            "有外网宽带时应补出出口网关：{:?}",
            balanced.rows.iter().map(|r| r.layer.as_str()).collect::<Vec<_>>()
        );

        // 单条 2000Mbps：仍需 1 个 2.5G 电口。
        let one = plan_preview_with_broadband(
            "办公楼需要2台24个千兆电口接入交换机".to_string(),
            vec!["2000".to_string()],
            Vec::new(),
        );
        assert_eq!(one.status, "parsed", "{:?}", one.error);
        assert!(
            one.notices.iter().any(|n| n.contains("外网宽带共 1 条") && n.contains("至少 1 个 2.5G 电口")),
            "单条 2000M 应落成 1 个 2.5G 电口门槛：{:?}",
            one.notices
        );
        let balanced = one.tiers.iter().find(|t| t.tier == "balanced").expect("均衡档");
        assert!(
            balanced.deliverable && balanced.rows.iter().any(|r| r.layer.contains("出口网关")),
            "单条 2000M 应能选到带 2.5G 口的出口网关：{:?}",
            balanced
        );
    }

    #[test]
    fn auto_added_rows_expose_note_and_can_be_deleted_through_core() {
        let text = "办公楼需要2台24个千兆电口接入交换机".to_string();
        let refi = serde_json::json!({"scopes": ["有线网"], "wired_points": "100"}).to_string();
        let base = plan_preview_with_refinement(text.clone(), Vec::new(), Vec::new(), refi.clone());
        assert_eq!(base.status, "parsed", "{:?}", base.error);
        let gw = base
            .tiers
            .iter()
            .flat_map(|t| t.rows.iter())
            .find(|r| r.auto_added && r.layer_key.contains("出口网关"))
            .expect("整网应自动补出口网关");
        assert_eq!(gw.layer_title, "出口网关");
        assert!(gw.auto_note.contains("按整网常规补的") && gw.auto_note.contains("不需要可删"));
        assert!(!gw.layer_title.contains("按整网常规补的"), "说明文字应移出层名标签");

        let mut payload: serde_json::Value = serde_json::from_str(&refi).unwrap();
        payload["excluded_layers"] = serde_json::json!([gw.layer_key]);
        let out = plan_preview_with_refinement(text.clone(), Vec::new(), Vec::new(), payload.to_string());
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        assert!(
            out.tiers.iter().all(|t| !t.rows.iter().any(|r| r.layer_key.contains("出口网关"))),
            "被删的自动补层不应再出现在任何档：{:?}",
            out.tiers.iter().map(|t| t.rows.iter().map(|r| r.layer.as_str()).collect::<Vec<_>>()).collect::<Vec<_>>()
        );
        let base_bal = base.tiers.iter().find(|t| t.tier == "balanced").unwrap();
        let out_bal = out.tiers.iter().find(|t| t.tier == "balanced").unwrap();
        assert!(out_bal.total_cost < base_bal.total_cost, "删除自动补网关后合计应由 core 重算变小");
        assert!(!out.notices.iter().any(|n| n.contains("方案里补了出口网关")), "删掉后不应再有补网关提示");

        let refi2 = serde_json::json!({
            "scopes": ["有线网"],
            "wired_points": "100",
            "excluded_layers": ["有线接入交换机（按完善需求补的）"]
        })
        .to_string();
        let refined = plan_preview_with_refinement(text, Vec::new(), Vec::new(), refi2);
        assert!(
            refined.tiers.iter().all(|t| !t.rows.iter().any(|r| r.layer_key.contains("有线接入交换机（按完善需求补的）"))),
            "完善需求推导出来的自动补层也应能被删掉"
        );
    }

    #[test]
    fn plan_preview_with_refinement_supports_supplement_only_when_text_empty() {
        let refi = serde_json::json!({
            "scopes": ["有线网"],
            "wired_points": "24",
            "panel_rooms": "0",
            "indoor_zones": "0",
            "outdoor_zones": "0",
            "answers": {}
        })
        .to_string();
        let out = plan_preview_with_refinement(String::new(), Vec::new(), Vec::new(), refi);
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        assert!(!out.tiers.is_empty(), "补充内容应能单独生成方案");
        assert!(out.tiers.iter().any(|t| t.rows.iter().any(|r| r.layer.contains("有线接入交换机"))));
    }

    #[test]
    fn plan_preview_with_refinement_default_zero_fields_stay_empty_refusal() {
        let refi = serde_json::json!({
            "panel_rooms": "0",
            "indoor_zones": "0",
            "outdoor_zones": "0",
            "answers": {}
        })
        .to_string();
        let out = plan_preview_with_refinement(String::new(), Vec::new(), Vec::new(), refi);
        assert_eq!(out.status, "refused");
        assert!(out.tiers.is_empty());
    }

    #[test]
    fn plan_preview_with_refinement_lands_scene_network_inputs() {
        let refi = serde_json::json!({
            "scene": "办公室",
            "answers": {"q_place": "办公室", "q_mgmt": "要统一管"},
            "terminals": "200",
            "area": "1500",
            "wireless_tier": "多层（含汇聚）",
            "brand": "中性方案推荐",
            "scopes": ["有线网", "监控网", "无线覆盖"],
            "wired_points": "100",
            "camera_count": "12",
            "panel_rooms": "10",
            "indoor_people": "80",
            "indoor_area": "300",
            "outdoor_people": "20",
            "outdoor_area": "100"
        })
        .to_string();
        let out = plan_preview_with_refinement(
            "办公楼需要2台24个千兆电口接入交换机".to_string(),
            Vec::new(),
            Vec::new(),
            refi,
        );
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        for needle in [
            "有线网 100 个点位",
            "补 5 台接入交换机",
            "监控网 12 个摄像头",
            "补 2 台",
            "单间数 10 间",
            "室内开放区域",
            "补 3 台吸顶 AP",
            "室外开放区域",
            "补 1 台室外 AP",
            "无线覆盖共 14 台 AP",
            "补 1 台无线 PoE 接入交换机",
            "多层（含汇聚）",
            "补 1 台汇聚交换机",
            "终端规模 200 个",
            "覆盖面积 1500 ㎡",
            "统一管理",
            "品牌中性",
        ] {
            assert!(
                out.notices.iter().any(|n| n.contains(needle)),
                "缺提示「{needle}」：{:#?}",
                out.notices
            );
        }
        let balanced = out.tiers.iter().find(|t| t.tier == "balanced").expect("均衡档");
        for needle in [
            "有线接入交换机（按完善需求补的）",
            "监控 PoE 接入交换机（按完善需求补的）",
            "面板 AP（按完善需求单间数补的）",
            "室内开放区域 AP（按完善需求补的）",
            "室外开放区域 AP（按完善需求补的）",
            "无线 PoE 接入交换机（按完善需求补的）",
            "汇聚交换机（按完善需求无线层级补的）",
            "无线控制器（按整网常规补的）",
        ] {
            assert!(
                balanced.rows.iter().any(|r| r.layer.contains(needle)),
                "方案缺层「{needle}」：{:#?}",
                balanced.rows.iter().map(|r| r.layer.as_str()).collect::<Vec<_>>()
            );
        }
        // 面板 / 吸顶 / 室外三种 AP 必须选到形态匹配的机型，不能三行同一个型号。
        let ap_skus: Vec<&str> = balanced
            .rows
            .iter()
            .filter(|r| r.layer.contains("AP（按完善需求"))
            .map(|r| r.sku.as_str())
            .collect();
        assert_eq!(ap_skus.len(), 3, "三种 AP 行应各有一行：{ap_skus:?}");
        let mut uniq = ap_skus.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), 3, "面板/吸顶/室外 AP 选了重复型号：{ap_skus:?}");
    }

    #[test]
    fn parse_demand_preview_refuses_without_inventing_lines() {
        let preview = parse_demand_preview("交换机6台".to_string());
        assert_eq!(preview.status, "refused");
        assert!(preview.lines.is_empty());
        assert!(preview.error.as_deref().is_some_and(|e| !e.is_empty()));
        let trace = preview.normalization_line.as_deref().unwrap_or_default();
        assert!(trace.contains("结果=回退"));
    }

    #[test]
    fn edited_text_is_not_overridden_by_stale_attachment_demand() {
        let file_demand = serde_json::json!({
            "title": "附件",
            "lines": [{
                "class": "switch",
                "label": "附件交换机",
                "qty": 1,
                "hard": [{"slot": "copper_ports", "at_least": 24}]
            }]
        })
        .to_string();
        let refi = serde_json::json!({
            "demand_json": file_demand,
            "demand_human": "附件：交换机 1 台"
        })
        .to_string();
        let out = plan_preview_with_refinement(
            "防火墙 1 台".to_string(),
            Vec::new(),
            Vec::new(),
            refi,
        );
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        assert!(out.human.contains("防火墙"), "编辑后的文字不应被旧附件盖掉：{}", out.human);
        assert!(out.human.contains("【附件】"), "应同时保留附件内容：{}", out.human);
        let balanced = out.tiers.iter().find(|t| t.tier == "balanced").expect("均衡档");
        assert!(
            balanced.rows.iter().any(|r| r.layer.contains("防火墙")),
            "方案应包含编辑后文字中的防火墙：{:?}",
            balanced.rows.iter().map(|r| &r.layer).collect::<Vec<_>>()
        );
        assert!(
            balanced.rows.iter().any(|r| r.layer.contains("附件交换机")),
            "方案应并入附件层：{:?}",
            balanced.rows.iter().map(|r| &r.layer).collect::<Vec<_>>()
        );
    }

    #[test]
    fn apartment_126_rooms_prefill_and_plan_uses_126_panel_aps() {
        let text = "3栋公寓楼，每栋7层，每层6个房间做一个无线覆盖方案".to_string();
        let p = parse_demand_preview(text.clone());
        assert_eq!(p.status, "parsed", "{:?}", p.error);
        assert_eq!(p.lines.len(), 1);
        assert_eq!(p.lines[0].class, "ap");
        assert_eq!(p.lines[0].qty, 126, "应按 3×7×6=126 间推 126 台面板 AP");
        assert_eq!(p.prefill.scene, "酒店 / 公寓");
        assert_eq!(p.prefill.panel_rooms, "126");
        assert!(p.prefill.scopes.contains(&"无线覆盖".to_string()));

        let refi = serde_json::json!({
            "scene": p.prefill.scene,
            "scopes": p.prefill.scopes,
            "panel_rooms": p.prefill.panel_rooms,
            "answers": {"q_place": p.prefill.scene}
        })
        .to_string();
        let out = plan_preview_with_refinement(text, Vec::new(), Vec::new(), refi);
        assert_eq!(out.status, "parsed", "{:?}", out.error);
        let mut gateways = Vec::new();
        for t in &out.tiers {
            let aps: u32 = t
                .rows
                .iter()
                .filter(|r| r.layer.contains("无线覆盖"))
                .map(|r| r.qty)
                .sum();
            assert_eq!(aps, 126, "{} 档 AP 数量应保持 126 台而不是翻倍：{}", t.tier, aps);
            let gw = t.rows.iter().find(|r| r.layer.contains("网关")).expect("应有出口网关");
            gateways.push((t.tier.clone(), gw.sku.clone(), gw.qty));
        }
        assert!(gateways.iter().map(|x| &x.1).collect::<std::collections::HashSet<_>>().len() >= 2,
            "面板 AP 按档位估算后三档不应完全同款网关：{gateways:?}");
    }

    #[test]
    fn external_cli_settings_require_consent_and_known_provider() {
        let no_consent = save_external_cli_settings(true, false, "doubao".into());
        assert!(!no_consent.ok, "启用但未同意必须拒绝");
        assert!(no_consent.message.contains("同意"));
        let bad_provider = save_external_cli_settings(false, false, "unknown".into());
        assert!(!bad_provider.ok);
    }

}

#[cfg(test)]
mod cross_binding_tests {
    use super::*;

    #[test]
    fn cross_binding_probe_is_deterministic_and_neutral() {
        let a = cross_binding_probe("办公楼需要2台24个千兆电口接入交换机".to_string());
        let b = cross_binding_probe("办公楼需要2台24个千兆电口接入交换机".to_string());
        assert_eq!(a, b);
        let v: serde_json::Value = serde_json::from_str(&a).expect("probe json");
        assert_eq!(v["status"], "parsed");
        assert_eq!(v["tiers"], 3);
        assert_eq!(v["model_version"], ictwb_model_minimal::MODEL_VERSION);
        assert_eq!(v["model_sha256"], ictwb_model_minimal::MODEL_SHA256);
        assert!(!v["plan_sha256"].as_str().unwrap_or("").is_empty());
        // 探针不外泄业务型号 / 价格明文
        assert!(!a.contains("MODEL-"));
        assert!(!a.contains("元"));
    }
}

/// 附件（清单 / 表格 / 文档 / 图片 / 扫描 PDF）解析为需求 JSON 的返回值（D-827）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DemandFileView {
    pub status: String,
    pub human: String,
    pub demand_json: String,
    pub parse_notes: Vec<String>,
    pub error: Option<String>,
    pub table_json: String,
}

fn demand_file_view(
    r: Result<ictwb_ingest::file_request::ParsedDemandFile, String>,
) -> DemandFileView {
    match r {
        Ok(r) => DemandFileView {
            status: r.status,
            human: r.human,
            demand_json: r.demand_json,
            parse_notes: r.parse_notes,
            error: r.error,
            table_json: r.table_json,
        },
        Err(e) => DemandFileView {
            status: "error".into(),
            human: e.clone(),
            demand_json: String::new(),
            parse_notes: Vec::new(),
            error: Some(e),
            table_json: "[]".into(),
        },
    }
}

/// 附件解析：与 CLI `parse_doc_table` 共用 AnyDoc + 本地 OCR 解析栈，不联网；临时文件用完即删。
pub fn parse_demand_file(path: String) -> DemandFileView {
    demand_file_view(ictwb_ingest::file_request::parse_demand_file(std::path::Path::new(&path)))
}

/// 应用启动时后台预热随包 PP-OCR 引擎（把首次模型加载挪出拖拽等待路径）。
pub fn prewarm_ocr() {
    ictwb_ingest::ocr::prewarm_ocr();
}

/// 按字节解析附件（粘贴图片 / 拖拽内存数据）：写唯一临时文件后走同一解析栈，用完即删。
pub fn parse_demand_file_bytes(name: String, bytes: Vec<u8>) -> DemandFileView {
    demand_file_view(ictwb_ingest::file_request::parse_demand_file_bytes(&name, &bytes))
}

/// 合并多份附件解析出的需求 JSON（同一次需求接入拖入多份文件时合并设备行）。
pub fn merge_demand_jsons(jsons: Vec<String>) -> DemandFileView {
    demand_file_view(ictwb_ingest::file_request::merge_demand_jsons(&jsons))
}

/// 导入报价单文件（CSV / XLSX）并写入本机产品库（新增 SKU 角色 unknown，不参与推荐）。
pub fn import_quote_file(path: String) -> QuoteImportView {
    let fail = |message: String| QuoteImportView { ok: false, message, new_skus: Vec::new() };
    let (parsed, sha, col_json) =
        match ictwb_ingest::quote_file::read_quote_file(std::path::Path::new(&path)) {
            Ok(v) => v,
            Err(e) => return fail(e),
        };
    let db = db_file();
    let conn = match rusqlite::Connection::open(&db) {
        Ok(c) => c,
        Err(e) => return fail(format!("打不开产品库 {db}：{e}")),
    };
    let quote_file_id = format!("qf-{}", &sha[..sha.len().min(16)]);
    match ictwb_ingest::import_quote(
        &conn,
        &quote_file_id,
        "本机导入",
        &sha,
        None,
        &col_json,
        &parsed,
    ) {
        Ok(rep) => {
            if !rep.conflicts.is_empty() {
                return fail(format!(
                    "这份报价单里有 {} 个型号和库内价格不一致，本次没有写入任何内容：{}",
                    rep.conflicts.len(),
                    rep.conflicts.join("；")
                ));
            }
            let repaired = repair_roles_if_needed(&conn);
            // 导入后立刻从随包种子补齐参数和框式组合关系：用户不用重启就能配子件。
            drop(conn);
            restore_runtime_seed_after_change();
            let root = ictwb_ingest::paths::find_repo_root().unwrap_or_else(|| std::path::PathBuf::from("."));
            let sync_note = if rep.inserted_models.is_empty() {
                // 没有新增型号（重复导入/全部合并）时不触发全库同步，避免无意义重写 sku_param。
                String::new()
            } else {
                match sync_official_params_to_selection(&root, &rep.inserted_models) {
                    Ok(_) => String::new(),
                    Err(e) => format!("；但官网参数同步到选型失败（{}），新导入型号可能暂不能参与选型", e),
                }
            };
            let role_note = if repaired.repaired > 0 {
                format!("，已自动识别角色 {} 个（可双击型号修改）", repaired.repaired)
            } else {
                String::new()
            };
            let message = if rep.duplicate_file && rep.inserted == 0 {
                format!(
                    "这份报价单之前已经导入过，型号和价格没有变化（共 {} 条）",
                    rep.merged_identical
                )
            } else if rep.duplicate_file {
                format!(
                    "这份报价单之前导入过，本次补充新增 {} 条，合并同型号 {} 条{}",
                    rep.inserted, rep.merged_identical, role_note
                )
            } else {
                format!(
                    "报价单已导入：新增 {} 条，合并同型号 {} 条{}",
                    rep.inserted, rep.merged_identical, role_note
                )
            };
            QuoteImportView {
                ok: true,
                message: format!("{message}{sync_note}"),
                new_skus: rep.inserted_models,
            }
        }
        Err(e) => fail(format!("报价单未导入：{e}")),
    }
}

fn role_label_cn(role: &str) -> &'static str {
    match role {
        "finished" => "成品整机",
        "accessory" => "配件",
        "license" => "授权",
        "subassembly" => "子件",
        "bundle" => "组合包",
        "cable" => "线缆",
        "unknown" => "未分类",
        _ => "未知角色",
    }
}

/// 在型号详情里手动修改型号角色（界面「型号角色」下拉）。
pub fn update_sku_role(sku: String, role: String) -> SubstitutionMutationView {
    let allowed = ["finished", "accessory", "license", "subassembly", "bundle", "cable", "unknown"];
    if !allowed.contains(&role.as_str()) {
        return SubstitutionMutationView { ok: false, message: "所选角色无效，请重新选择".into() };
    }
    let conn = match rusqlite::Connection::open(db_file()) {
        Ok(c) => c,
        Err(e) => return SubstitutionMutationView { ok: false, message: format!("打不开产品库：{e}") },
    };
    match conn.execute("UPDATE sku SET role = ?1 WHERE sku_id = ?2", rusqlite::params![role, sku]) {
        Ok(0) => SubstitutionMutationView { ok: false, message: "没有找到这个型号，可能已被删除".into() },
        Ok(_) => SubstitutionMutationView {
            ok: true,
            message: format!("已把 {} 的角色改为「{}」", sku, role_label_cn(&role)),
        },
        Err(e) => SubstitutionMutationView { ok: false, message: format!("修改角色失败：{e}") },
    }
}

fn load_active_rules(conn: &rusqlite::Connection) -> Vec<ictwb_match::prefer::Preference> {
    let mut out = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT rule_id, when_json, prefer FROM rule WHERE enabled = 1 AND status = 'active'",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        }) {
            for (id, when_json, prefer) in rows.flatten() {
                let when: Vec<(String, Vec<String>)> =
                    serde_json::from_str(&when_json).unwrap_or_default();
                out.push(ictwb_match::prefer::Preference {
                    rule_id: id,
                    when,
                    prefer,
                });
            }
        }
    }
    out
}

/// 规则入库 / 归档 / 解析并验证（D-437 / D-441）。
/// action: add（写入或更新）｜archive（停用归档）｜validate（只解析+查冲突，不写库）。
pub fn rule_mutate(action: String, rule_id: String, text: String) -> SubstitutionMutationView {
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    let act = action.trim().to_ascii_lowercase();
    if act == "delete" {
        if rule_id.trim().is_empty() {
            return SubstitutionMutationView {
                ok: false,
                message: "删除规则需要指定规则编号".into(),
            };
        }
        return match conn.execute(
            "DELETE FROM rule WHERE rule_id = ?1",
            rusqlite::params![rule_id.trim()],
        ) {
            Ok(0) => SubstitutionMutationView {
                ok: false,
                message: format!("库里没有规则 {}", rule_id.trim()),
            },
            Ok(_) => SubstitutionMutationView {
                ok: true,
                message: format!("规则 {} 已删除", rule_id.trim()),
            },
            Err(e) => SubstitutionMutationView {
                ok: false,
                message: format!("规则删除失败：{e}"),
            },
        };
    }
    if act == "archive" {
        if rule_id.trim().is_empty() {
            return SubstitutionMutationView {
                ok: false,
                message: "归档规则需要指定规则编号".into(),
            };
        }
        return match conn.execute(
            "UPDATE rule SET enabled = 0, status = 'retired', version = version + 1 WHERE rule_id = ?1",
            rusqlite::params![rule_id.trim()],
        ) {
            Ok(0) => SubstitutionMutationView {
                ok: false,
                message: format!("库里没有规则 {}", rule_id.trim()),
            },
            Ok(_) => SubstitutionMutationView {
                ok: true,
                message: format!("规则 {} 已停用归档（不再参与配单，历史保留）", rule_id.trim()),
            },
            Err(e) => SubstitutionMutationView {
                ok: false,
                message: format!("规则归档失败：{e}"),
            },
        };
    }
    let body = text.trim();
    if body.is_empty() {
        return SubstitutionMutationView {
            ok: false,
            message: "规则内容为空，未入库".into(),
        };
    }
    let models: Vec<String> = conn
        .prepare("SELECT sku_id FROM sku")
        .ok()
        .and_then(|mut st| {
            st.query_map([], |r| r.get::<_, String>(0))
                .ok()
                .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let mut slots: Vec<String> = ictwb_match::REGISTERED_SLOTS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    // 规则解析允许使用上下文槽位（scene）与只入库/rule_only 槽位；判定白名单 REGISTERED_SLOTS
    // 刻意不含它们，不能拿判定白名单充当规则词表（与 plan_network / register.yaml 对齐）。
    for extra in ["scene", "scene_area_band", "copper_10g_ports", "combo_10g_ports", "web_managed", "industrial_grade"] {
        if !slots.iter().any(|s| s == extra) {
            slots.push(extra.to_string());
        }
    }
    let known = ictwb_match::rule_text::Known {
        slots: &slots,
        models: &models,
    };
    let parsed = match ictwb_match::rule_text::parse(body, &known) {
        Ok(p) => p,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("未入库：{} —— {body}", e.message()),
            }
        }
    };
    let existing = load_active_rules(&conn);
    if let Some((other, model)) =
        ictwb_match::rule_text::conflict(&parsed, &existing)
        .filter(|(o, _)| o != rule_id.trim())
    {
        return SubstitutionMutationView {
            ok: false,
            message: format!(
                "未入库：与库内 {other} 条件相同但偏好不同（它要 {}，这条要 {}）——请先裁决",
                ictwb_match::prefer::display_prefer(&model),
                ictwb_match::prefer::display_prefer(&parsed.prefer)
            ),
        };
    }
    let cond: Vec<String> = parsed
        .when
        .iter()
        .map(|(slot, vals)| format!("{slot}={}", vals.join("/")))
        .collect();
    let prefer_label = ictwb_match::prefer::display_prefer(&parsed.prefer);
    let summary = format!("命中条件 {} → 优先 {}", cond.join("，"), prefer_label);
    if act == "validate" {
        return SubstitutionMutationView {
            ok: true,
            message: format!("解析并验证通过：{summary}（未写库）"),
        };
    }
    let id = if rule_id.trim().is_empty() {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("R-{secs}")
    } else {
        rule_id.trim().to_string()
    };
    let when_json = match serde_json::to_string(&parsed.when) {
        Ok(s) => s,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("规则条件序列化失败：{e}"),
            }
        }
    };
    match conn.execute(
        "INSERT INTO rule (rule_id, text, when_json, prefer, enabled, status, version, created_at)
         VALUES (?1,?2,?3,?4,1,'active',1,datetime('now'))
         ON CONFLICT (rule_id) DO UPDATE SET
           text=excluded.text, when_json=excluded.when_json, prefer=excluded.prefer,
           enabled=1, status='active', version=rule.version+1",
        rusqlite::params![id, body, when_json, parsed.prefer],
    ) {
        Ok(_) => SubstitutionMutationView {
            ok: true,
            message: format!("规则 {id} 已入库：{summary}"),
        },
        Err(e) => SubstitutionMutationView {
            ok: false,
            message: format!("规则 {id} 写入失败：{e}"),
        },
    }
}

/// 案例经验入库 / 采纳入档（D-446）。action: add｜adopt。
pub fn case_mutate(
    action: String,
    case_id: String,
    scene: String,
    demand_text: String,
    solution: String,
    note: String,
) -> SubstitutionMutationView {
    let path = db_file();
    let conn = match rusqlite::Connection::open(&path) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {path}：{e}"),
            }
        }
    };
    let act = action.trim().to_ascii_lowercase();
    if act == "delete" {
        if case_id.trim().is_empty() {
            return SubstitutionMutationView {
                ok: false,
                message: "删除案例需要案例编号".into(),
            };
        }
        return match conn.execute(
            "DELETE FROM case_lib WHERE case_id = ?1",
            rusqlite::params![case_id.trim()],
        ) {
            Ok(0) => SubstitutionMutationView {
                ok: false,
                message: format!("库里没有案例 {}", case_id.trim()),
            },
            Ok(_) => SubstitutionMutationView {
                ok: true,
                message: format!("案例 {} 已删除", case_id.trim()),
            },
            Err(e) => SubstitutionMutationView {
                ok: false,
                message: format!("案例删除失败：{e}"),
            },
        };
    }
    if act == "adopt" {
        if case_id.trim().is_empty() {
            return SubstitutionMutationView {
                ok: false,
                message: "采纳案例需要案例编号".into(),
            };
        }
        return match conn.execute(
            "UPDATE case_lib SET adopted = 1 WHERE case_id = ?1",
            rusqlite::params![case_id.trim()],
        ) {
            Ok(0) => SubstitutionMutationView {
                ok: false,
                message: format!("库里没有案例 {}", case_id.trim()),
            },
            Ok(_) => SubstitutionMutationView {
                ok: true,
                message: format!("案例 {} 已标记采纳（只作参考旁证，不改硬规则 R-25）", case_id.trim()),
            },
            Err(e) => SubstitutionMutationView {
                ok: false,
                message: format!("案例采纳失败：{e}"),
            },
        };
    }
    let demand = demand_text.trim();
    if demand.is_empty() || solution.trim().is_empty() {
        return SubstitutionMutationView {
            ok: false,
            message: "加入案例经验需要需求文本与方案型号".into(),
        };
    }
    let id = if case_id.trim().is_empty() {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("UI-{secs}")
    } else {
        case_id.trim().to_string()
    };
    let scene = if scene.trim().is_empty() {
        "界面录入".to_string()
    } else {
        scene.trim().to_string()
    };
    match conn.execute(
        "INSERT INTO case_lib
           (case_id, scene, demand_text, solution, channel, level, source, adopted, created_at, note)
         VALUES (?1,?2,?3,?4,'audit',1,'界面录入',0,datetime('now'),?5)
         ON CONFLICT(case_id) DO UPDATE SET
           scene=excluded.scene, demand_text=excluded.demand_text, solution=excluded.solution,
           note=excluded.note",
        rusqlite::params![id, scene, demand, solution.trim(), note.trim()],
    ) {
        Ok(_) => SubstitutionMutationView {
            ok: true,
            message: format!("案例 {id} 已加入案例库（参考通道，不覆盖硬规则）"),
        },
        Err(e) => SubstitutionMutationView {
            ok: false,
            message: format!("案例 {id} 写入失败：{e}"),
        },
    }
}

/// 读取当前生效的官网数据源配置（JSON 字符串：brand_domains / api_base）。
/// 优先本机 `.local/official-source.json`，其次进程环境变量与 `.env.local`；返回前做 URL 归一。
pub fn get_official_source() -> String {
    let root = ictwb_ingest::plan_preview::detect_repo_root().unwrap_or_else(|| ".".into());
    let (domains, api) =
        ictwb_fetch::official_backfill::configured_source(std::path::Path::new(&root));
    serde_json::json!({ "brand_domains": domains, "api_base": api }).to_string()
}

/// 保存官网数据源配置（用户本机输入；R-03 不写进代码与发布物）。
/// 官网网址支持完整 URL 或裸域名；补参地址支持基地址或完整接口 URL（自动归一去后缀/查询串）。
/// 归一后同步写入进程环境变量，写 `.local/official-source.json` 供设置页回显。空值表示清除。
pub fn save_official_source(brand_domains: String, api_base: String) -> SubstitutionMutationView {
    let domains = match ictwb_fetch::official_backfill::normalize_brand_domains(&brand_domains) {
        Ok(v) => v,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("官网网址未保存：{e}"),
            }
        }
    };
    let api = match ictwb_fetch::official_backfill::normalize_api_base(&api_base) {
        Ok(v) => v,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("补参地址未保存：{e}"),
            }
        }
    };
    let root = ictwb_ingest::plan_preview::detect_repo_root().unwrap_or_else(|| ".".into());
    let local = std::path::Path::new(&root).join(".local");
    if let Err(e) = std::fs::create_dir_all(&local) {
        return SubstitutionMutationView {
            ok: false,
            message: format!("本机配置目录创建失败：{e}"),
        };
    }
    let body = serde_json::json!({
        "brand_domains": domains,
        "api_base": api,
    })
    .to_string();
    let file = local.join("official-source.json");
    let tmp = local.join("official-source.json.tmp");
    if let Err(e) = std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, &file)) {
        let _ = std::fs::remove_file(&tmp);
        return SubstitutionMutationView {
            ok: false,
            message: format!("官网数据源配置写入失败：{e}"),
        };
    }
    // 进程内环境变量同步（空值移除）。壳层在 UI 线程调用，这里单线程写入本机配置。
    unsafe {
        if domains.is_empty() {
            std::env::remove_var("SPEC_BRAND_DOMAINS");
        } else {
            std::env::set_var("SPEC_BRAND_DOMAINS", &domains);
        }
        if api.is_empty() {
            std::env::remove_var("SPEC_API_BASE");
        } else {
            std::env::set_var("SPEC_API_BASE", &api);
        }
    }
    SubstitutionMutationView {
        ok: true,
        message: if domains.is_empty() && api.is_empty() {
            "官网数据源已清空".into()
        } else {
            format!(
                "官网数据源已保存到本机：官网网址 {} 个，补参地址{}",
                domains.split(',').filter(|s| !s.trim().is_empty()).count(),
                if api.is_empty() { "未填".to_string() } else { format!("已识别为 {api}") }
            )
        },
    }
}

/// 壳层在 setup 中把 `resource_dir()/ppocr` 注入 core；旧的 `.app/Contents/Resources/ppocr` 相对查找仅作兼容。
/// 仅供壳层初始化随包 OCR 模型路径。
pub fn configure_ppocr_models_dir(dir: std::path::PathBuf) {
    ictwb_ingest::ocr::configure_ppocr_models_dir(dir);
}

/// 壳层在 setup 中把 `resource_dir()/local-model` 注入 core；旧的 `.app/Contents/Resources/local-model` 相对查找仅作兼容。
/// 仅供壳层初始化随包本地语义模型路径。
pub fn configure_local_model_dir(dir: std::path::PathBuf) {
    ictwb_ingest::semantic::configure_local_model_dir(dir);
}

pub use ictwb_fetch::official_backfill::BackfillProgress;

fn sync_official_params_to_selection(root: &std::path::Path, models: &[String]) -> Result<ictwb_ingest::official_param_sync::SyncStats, String> {
    let main_db = match std::env::var("ICTWB_DB") {
        Ok(p) if !p.trim().is_empty() => std::path::PathBuf::from(p),
        _ => root.join(".local/ictwb.db"),
    };
    let official_db = match std::env::var("ICTWB_OFFICIAL_DB") {
        Ok(p) if !p.trim().is_empty() => std::path::PathBuf::from(p),
        _ => root.join(".local/official-params.db"),
    };
    ictwb_ingest::official_param_sync::sync_official_params(root, &main_db, &official_db, models)
}

/// B 版官网补参（官网抓取独立模块 + 写入展示边库，不再依赖仓库脚本/Python；数据根由 FFI 注入）。
pub fn run_official_backfill_native(sku: String, api_base: String) -> SubstitutionMutationView {
    let mut no_progress = |_: BackfillProgress| {};
    run_official_backfill_native_with_progress(sku, api_base, &mut no_progress)
}

/// 带实时进度的 B 版官网补参；Tauri 壳层把进度事件转发给前端。
pub fn run_official_backfill_native_with_progress(
    sku: String,
    api_base: String,
    on_progress: &mut dyn FnMut(BackfillProgress),
) -> SubstitutionMutationView {
    let root = ictwb_ingest::paths::find_repo_root().unwrap_or_else(|| std::path::PathBuf::from("."));
    let mut adapted = |p: &BackfillProgress| on_progress(p.clone());
    match ictwb_fetch::official_backfill::run_backfill_with_events(&root, &sku, &api_base, &mut adapted) {
        Ok(message) => {
            let inputs: Vec<String> = if sku.trim().is_empty() { Vec::new() } else { vec![sku.trim().to_string()] };
            match sync_official_params_to_selection(&root, &inputs) {
                Ok(_) => SubstitutionMutationView { ok: true, message },
                Err(e) => SubstitutionMutationView {
                    ok: false,
                    message: format!("官网参数已抓取，但同步到选型参数失败：{e}"),
                },
            }
        }
        Err(message) => SubstitutionMutationView { ok: false, message },
    }
}

/// 上传报价单后自动补参：只处理补参队列里今天到期（含历史 pending/failed）的型号。
/// 逐型号抓取并用同一套实时进度事件回传；网络/接口明显不可用时提前中止，剩余行保持待补参。
pub fn run_quote_auto_backfill_with_progress(
    new_skus: Vec<String>,
    api_base: String,
    on_progress: &mut dyn FnMut(BackfillProgress),
) -> SubstitutionMutationView {
    let root = ictwb_ingest::paths::find_repo_root().unwrap_or_else(|| std::path::PathBuf::from("."));
    let db = db_file();
    let conn = match rusqlite::Connection::open(&db) {
        Ok(c) => c,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("打不开产品库 {db}：{e}"),
            }
        }
    };
    let today = match ictwb_spec_job::schedule::today(&conn) {
        Ok(t) => t,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("读取补参日期失败：{e}"),
            }
        }
    };
    let due = match ictwb_spec_job::schedule::at_startup(&conn, &today) {
        Ok(v) => v,
        Err(e) => {
            return SubstitutionMutationView {
                ok: false,
                message: format!("读取补参队列失败：{e}"),
            }
        }
    };
    // 自动处理范围：到期队列里「还没有官网参数」的型号（含本次新增与历史 pending），
    // 以及到期该重试的 failed 行；本地展示边库已有参数的型号不重复抓取，直接记完成。
    let new_set: std::collections::BTreeSet<&str> = new_skus.iter().map(String::as_str).collect();
    let failed_due: std::collections::BTreeSet<String> = conn
        .prepare("SELECT sku_id FROM spec_job_item WHERE state = 'failed'")
        .and_then(|mut st| {
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<std::collections::BTreeSet<String>>>()
        })
        .unwrap_or_default();
    let official_with_params: std::collections::BTreeSet<String> = official_db_file()
        .and_then(|p| {
            rusqlite::Connection::open_with_flags(
                p,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .ok()
        })
        .and_then(|oc| {
            let mut st = oc.prepare("SELECT DISTINCT sku_model FROM sku_official_param").ok()?;
            let rows = st.query_map([], |r| r.get::<_, String>(0)).ok()?;
            rows.collect::<rusqlite::Result<std::collections::BTreeSet<String>>>().ok()
        })
        .unwrap_or_default();
    let mut targets: Vec<String> = Vec::new();
    for sku in due {
        let has_params = official_with_params.contains(&sku);
        if has_params && (!failed_due.contains(&sku) || new_set.contains(sku.as_str())) {
            // 本地已有官网参数：先把展示边库同步进主库 sku_param，再记完成，避免只显示参数却进不了选型。
            if sync_official_params_to_selection(&root, std::slice::from_ref(&sku)).is_ok() {
                let _ = ictwb_spec_job::schedule::record_with_note(
                    &conn, &sku, &today, ictwb_spec_job::schedule::AttemptResult::ParamsWritten,
                    Some("本地已有官网参数，跳过重复抓取"),
                );
                continue;
            }
            // 同步失败时退回重新抓取/修复路径
        }
        targets.push(sku);
    }
    let total = targets.len();
    if total == 0 {
        let message = if new_skus.is_empty() {
            "没有新增型号，无需自动补参".to_string()
        } else {
            "新增型号已在补参队列中，当前没有到期任务".to_string()
        };
        on_progress(BackfillProgress {
            phase: "done", done: 0, total: 0, ok: 0, failed: 0, missing: 0,
            current: String::new(), message: message.clone(),
        });
        return SubstitutionMutationView { ok: true, message };
    }

    let mut ok = 0usize;
    let mut failed = 0usize;
    let mut missing = 0usize;
    let mut processed = 0usize;
    let mut consecutive_network = 0usize;
    let mut abort_reason: Option<String> = None;
    let mut last_error = String::new();

    for (idx, model) in targets.iter().enumerate() {
        if !ictwb_spec_job::schedule::begin_attempt(&conn, model, &today).unwrap_or(false) {
            continue;
        }
        on_progress(BackfillProgress {
            phase: "fetch",
            done: idx,
            total,
            ok,
            failed,
            missing,
            current: model.clone(),
            message: format!("自动补参 {}/{}：正在抓取 {}", idx + 1, total, model),
        });
        let mut relay = |p: &BackfillProgress| {
            let msg = if p.phase == "import" {
                format!("自动补参 {}/{}：{} 抓取完成，正在写入参数…", idx + 1, total, model)
            } else {
                format!(
                    "自动补参 {}/{}：正在抓取 {}（已成功 {} · 抓取失败 {} · 官网暂无 {}）",
                    idx + 1, total, model, ok, failed, missing
                )
            };
            on_progress(BackfillProgress {
                phase: "fetch",
                done: idx,
                total,
                ok,
                failed,
                missing,
                current: model.clone(),
                message: msg,
            });
        };
        match ictwb_fetch::official_backfill::run_backfill_with_events(&root, model, &api_base, &mut relay) {
            Ok(_) => {
                let sync = sync_official_params_to_selection(&root, std::slice::from_ref(model));
                if let Err(e) = sync {
                    processed = idx + 1;
                    last_error = format!("官网参数同步到选型失败：{e}");
                    failed += 1;
                    let _ = ictwb_spec_job::schedule::record_with_note(
                        &conn, model, &today,
                        ictwb_spec_job::schedule::AttemptResult::Failed(ictwb_spec_job::FailReason::Unknown),
                        Some(&last_error),
                    );
                    continue;
                }
                let _ = ictwb_spec_job::schedule::record(
                    &conn, model, &today, ictwb_spec_job::schedule::AttemptResult::ParamsWritten,
                );
                ok += 1;
                processed = idx + 1;
                consecutive_network = 0;
                on_progress(BackfillProgress {
                    phase: "fetch", done: processed, total, ok, failed, missing,
                    current: model.clone(),
                    message: format!("已自动补参 {}/{}：{} 成功（成功 {} · 抓取失败 {} · 官网暂无 {}）", idx + 1, total, model, ok, failed, missing),
                });
            }
            Err(msg) => {
                processed = idx + 1;
                last_error = msg.clone();
                let network_failure = is_network_backfill_failure(&msg);
                let reason = classify_backfill_failure(&msg);
                if matches!(reason, ictwb_spec_job::FailReason::NotFound | ictwb_spec_job::FailReason::ParamsEmpty) {
                    missing += 1;
                } else {
                    failed += 1;
                }
                let _ = ictwb_spec_job::schedule::record_with_note(
                    &conn, model, &today, ictwb_spec_job::schedule::AttemptResult::Failed(reason), Some(&msg),
                );
                if network_failure { consecutive_network += 1; } else { consecutive_network = 0; }
                on_progress(BackfillProgress {
                    phase: "fetch", done: processed, total, ok, failed, missing,
                    current: model.clone(),
                    message: if matches!(reason, ictwb_spec_job::FailReason::NotFound | ictwb_spec_job::FailReason::ParamsEmpty) {
                        format!("已自动补参 {}/{}：{} 官网暂无参数（成功 {} · 抓取失败 {} · 官网暂无 {}）", idx + 1, total, model, ok, failed, missing)
                    } else {
                        format!("已自动补参 {}/{}：{} 抓取失败（成功 {} · 抓取失败 {} · 官网暂无 {}）", idx + 1, total, model, ok, failed, missing)
                    },
                });
                if (idx == 0 && network_failure) || consecutive_network >= 3 {
                    abort_reason = Some(format!(
                        "自动补参中止：{}；已成功 {}，抓取失败 {}，官网暂无 {}，其余 {} 个保持待补参。请到设置页检查「官网补参地址」",
                        last_error, ok, failed, missing, total.saturating_sub(processed)
                    ));
                    break;
                }
            }
        }
    }

    let message = match abort_reason {
        Some(reason) => reason,
        None if missing > 0 && failed == 0 => format!(
            "自动补参完成：成功 {ok}，官网暂无参数 {missing}（多为授权、配件或组合包，不再重试），共 {total} 个型号"
        ),
        None if missing > 0 => format!(
            "自动补参完成：成功 {ok}，抓取失败 {failed}，官网暂无参数 {missing}（多为授权、配件或组合包，不再重试），共 {total} 个型号"
        ),
        None => format!("自动补参完成：成功 {ok}，抓取失败 {failed}（共 {total} 个型号）"),
    };
    let failed_result = message.starts_with("自动补参中止");
    on_progress(BackfillProgress {
        phase: "done", done: processed, total, ok, failed, missing,
        current: String::new(), message: message.clone(),
    });
    SubstitutionMutationView { ok: !failed_result, message }
}

fn is_network_backfill_failure(msg: &str) -> bool {
    msg.contains("请求失败 @")
        || msg.contains("HTTP ")
        || msg.contains("响应读取失败")
        || msg.contains("响应非 JSON")
        || msg.contains("响应顶层非对象")
        || msg.contains("超时")
        || msg.to_ascii_lowercase().contains("timeout")
}

fn classify_backfill_failure(msg: &str) -> ictwb_spec_job::FailReason {
    use ictwb_spec_job::FailReason as R;
    if msg.contains("版本接口返回空 data") || msg.contains("版本列表存在但无可用") {
        return R::NotFound;
    }
    if msg.contains("空 specItems") || msg.contains("无参数") {
        return R::ParamsEmpty;
    }
    if msg.contains("429") || msg.to_ascii_lowercase().contains("rate limit") {
        return R::RateLimited;
    }
    if msg.contains("403") {
        return R::Forbidden;
    }
    if is_network_backfill_failure(msg) {
        return R::Timeout;
    }
    R::Unknown
}

/// B 版（Tauri）在 setup 中把可写应用数据目录（首次启动从随包种子复制）注入 core。
/// 优先级高于 cwd/源码仓库指针；仅保留旧安装布局兼容逻辑。
pub fn configure_data_root(dir: std::path::PathBuf) {
    ictwb_ingest::paths::configure_data_root(dir);
}


#[cfg(test)]
mod d878_status_tests {
    use super::preview_status_for_line;

    #[test]
    fn external_applied_only_when_line_says_applied() {
        assert_eq!(
            preview_status_for_line(Some("【外部CLI解析】结果=已采用 provider=doubao cli_version=2.39.2 rule_result=external_rule_reparse_ok 原句核对=通过 脱敏=false")),
            "external"
        );
        assert_eq!(
            preview_status_for_line(Some("【外部CLI解析】结果=回退 provider=doubao cli_version=2.39.2 fallback_reason=cli_failed")),
            "normalized"
        );
        assert_eq!(preview_status_for_line(Some("【模型归一化】结果=已采用")), "normalized");
        assert_eq!(
            preview_status_for_line(Some("【本机大模型解析】结果=已采用 provider=local model=qwen2.5:7b rule_result=external_rule_reparse_ok 原句核对=通过 脱敏=false")),
            "local_llm"
        );
        assert_eq!(
            preview_status_for_line(Some("【本机大模型解析】结果=回退 provider=local model=qwen2.5:7b fallback_reason=local_llm_unreachable")),
            "normalized"
        );
        // 两行合并：外部回退 + 内置归一化已采用，仍不得判 external
        assert_eq!(
            preview_status_for_line(Some("【外部CLI解析】结果=回退 provider=doubao cli_version=doubao 2.39.2 fallback_reason=cli_failed\n【模型归一化】结果=已采用 rule_result=reparsed_ok")),
            "normalized"
        );
        assert_eq!(preview_status_for_line(None), "parsed");
    }
}
