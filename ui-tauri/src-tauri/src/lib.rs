//! B 版单壳命令层：业务状态由 `ictwb-ffi` / core 计算，本层不写选型/打分规则。

mod xlsx;

use base64::Engine as _;
use ictwb_ffi as core_ffi;
use std::path::{Path, PathBuf};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

const PROJECT_SITE_URL: &str = "https://ictworkbench.jiangguoyong.com";

#[tauri::command]
fn engine_status() -> core_ffi::EngineStatus {
    core_ffi::engine_status()
}

/// 打开项目官网（固定地址，不接受外部传入 URL）。
#[tauri::command]
fn open_project_site() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", PROJECT_SITE_URL]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(PROJECT_SITE_URL);
        c
    };
    #[cfg(target_os = "macos")]
    command.arg(PROJECT_SITE_URL);
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开项目官网失败：{e}"))
}

fn parse_demand_preview_sync(text: String) -> core_ffi::DemandPreview {
    core_ffi::parse_demand_preview(text)
}

#[tauri::command]
async fn parse_demand_preview(text: String) -> Result<core_ffi::DemandPreview, String> {
    tauri::async_runtime::spawn_blocking(move || parse_demand_preview_sync(text))
        .await
        .map_err(|e| format!("需求解析失败：{e}"))
}

#[tauri::command]
async fn parse_demand_preview_external(text: String) -> Result<core_ffi::DemandPreview, String> {
    tauri::async_runtime::spawn_blocking(move || core_ffi::parse_demand_preview_external(text))
        .await
        .map_err(|e| format!("外部 CLI 解析失败：{e}"))
}

#[tauri::command]
async fn external_cli_settings(probe_workbuddy: bool) -> Result<core_ffi::ExternalCliSettingsView, String> {
    tauri::async_runtime::spawn_blocking(move || core_ffi::external_cli_settings(probe_workbuddy))
        .await
        .map_err(|e| format!("外部 CLI 状态读取失败：{e}"))
}

#[tauri::command]
fn save_external_cli_settings(
    enabled: bool,
    consent: bool,
    provider: String,
) -> core_ffi::SubstitutionMutationView {
    core_ffi::save_external_cli_settings(enabled, consent, provider)
}

#[tauri::command]
async fn external_cli_install(provider: String) -> core_ffi::SubstitutionMutationView {
    tauri::async_runtime::spawn_blocking(move || core_ffi::external_cli_install(provider))
        .await
        .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
            ok: false,
            message: format!("安装任务失败：{e}"),
        })
}

#[tauri::command]
async fn external_cli_update(provider: String) -> core_ffi::SubstitutionMutationView {
    tauri::async_runtime::spawn_blocking(move || core_ffi::external_cli_update(provider))
        .await
        .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
            ok: false,
            message: format!("更新任务失败：{e}"),
        })
}

#[tauri::command]
fn external_cli_login(provider: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::external_cli_login(provider)
}

#[tauri::command]
fn external_cli_logout(provider: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::external_cli_logout(provider)
}

#[tauri::command]
fn settings_snapshot() -> core_ffi::SettingsSnapshot {
    core_ffi::settings_snapshot()
}

#[tauri::command]
fn local_llm_settings() -> core_ffi::LocalLlmSettingsView {
    core_ffi::local_llm_settings()
}

#[tauri::command]
async fn local_llm_probe(base_url: String) -> core_ffi::LocalLlmProbeView {
    tauri::async_runtime::spawn_blocking(move || core_ffi::local_llm_probe(base_url))
        .await
        .unwrap_or_else(|e| core_ffi::LocalLlmProbeView {
            ok: false,
            message: format!("本机大模型检测失败：{e}"),
            models: Vec::new(),
            endpoint: String::new(),
        })
}

#[tauri::command]
fn save_local_llm_settings(
    enabled: bool,
    provider: String,
    base_url: String,
    model: String,
) -> core_ffi::SubstitutionMutationView {
    core_ffi::save_local_llm_settings(enabled, provider, base_url, model)
}

#[tauri::command]
fn library_snapshot() -> core_ffi::LibrarySnapshot {
    core_ffi::library_snapshot()
}

#[tauri::command]
fn plan_preview(text: String) -> core_ffi::PlanPreviewView {
    core_ffi::plan_preview(text)
}

#[tauri::command]
fn export_plan_csv(text: String, tier_key: String, path: String) -> String {
    core_ffi::export_plan_csv(text, tier_key, path)
}

#[tauri::command]
fn parse_demand_file(path: String) -> core_ffi::DemandFileView {
    core_ffi::parse_demand_file(path)
}

/// 浏览器文件输入不暴露本地路径：与 A 版共用 core 的字节解析入口（唯一临时文件，用完即删）。
#[tauri::command]
fn parse_demand_file_bytes(name: String, bytes: Vec<u8>) -> core_ffi::DemandFileView {
    core_ffi::parse_demand_file_bytes(name, bytes)
}

/// 多份附件合并为一份需求 JSON。
#[tauri::command]
fn merge_demand_jsons(jsons: Vec<String>) -> core_ffi::DemandFileView {
    core_ffi::merge_demand_jsons(jsons)
}

#[tauri::command]
fn import_quote_file(path: String) -> core_ffi::QuoteImportView {
    core_ffi::import_quote_file(path)
}

#[tauri::command]
fn update_sku_role(sku: String, role: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::update_sku_role(sku, role)
}

#[tauri::command]
fn rule_mutate(action: String, rule_id: String, text: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::rule_mutate(action, rule_id, text)
}

#[tauri::command]
fn case_mutate(
    action: String,
    case_id: String,
    scene: String,
    demand_text: String,
    solution: String,
    note: String,
) -> core_ffi::SubstitutionMutationView {
    core_ffi::case_mutate(action, case_id, scene, demand_text, solution, note)
}

#[tauri::command]
fn save_official_source(brand_domains: String, api_base: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::save_official_source(brand_domains, api_base)
}

#[tauri::command]
fn get_official_source() -> String {
    core_ffi::get_official_source()
}

#[tauri::command]
fn official_params(sku: String) -> Vec<core_ffi::OfficialParamView> {
    core_ffi::official_params(sku)
}

#[tauri::command]
fn add_substitution(
    from_model: String,
    to_model: String,
    relation: String,
    scope: String,
    note: String,
    confidence: f64,
    source: String,
) -> core_ffi::SubstitutionMutationView {
    core_ffi::add_substitution(from_model, to_model, relation, scope, note, confidence, source)
}

#[tauri::command]
fn archive_substitution(from_model: String, to_model: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::archive_substitution(from_model, to_model)
}

#[tauri::command]
fn import_substitutions_csv(csv: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::import_substitutions_csv(csv)
}

#[tauri::command]
async fn import_substitutions_xlsx(bytes: Vec<u8>) -> core_ffi::SubstitutionMutationView {
    tauri::async_runtime::spawn_blocking(move || core_ffi::import_substitutions_xlsx_bytes(bytes))
        .await
        .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
            ok: false,
            message: format!("替代关系表格导入失败：{e}"),
        })
}

#[tauri::command]
async fn pick_substitution_notice_files(app: tauri::AppHandle) -> Vec<String> {
    app.dialog()
        .file()
        .add_filter(
            "替代关系文件（公告 / 表格）",
            &["pdf", "png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "xlsx", "csv"],
        )
        .blocking_pick_files()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().to_string())
        .collect()
}

/// 合并上传入口：表格文件按扩展名读取后复用原有 CSV / XLSX 导入。
#[tauri::command]
async fn import_substitution_table_files(paths: Vec<String>) -> core_ffi::SubstitutionMutationView {
    tauri::async_runtime::spawn_blocking(move || {
        if paths.is_empty() {
            return core_ffi::SubstitutionMutationView { ok: true, message: String::new() };
        }
        let mut all_ok = true;
        let mut messages = Vec::new();
        let n_paths = paths.len();
        for path in paths {
            let p = std::path::Path::new(&path);
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or(&path).to_string();
            let r = if ext == "xlsx" {
                match std::fs::read(p) {
                    Ok(bytes) => core_ffi::import_substitutions_xlsx_bytes(bytes),
                    Err(e) => core_ffi::SubstitutionMutationView {
                        ok: false,
                        message: format!("读取表格失败：{e}"),
                    },
                }
            } else if ext == "csv" {
                match std::fs::read_to_string(p) {
                    Ok(csv) => core_ffi::import_substitutions_csv(csv),
                    Err(e) => core_ffi::SubstitutionMutationView {
                        ok: false,
                        message: format!("读取表格失败：{e}"),
                    },
                }
            } else {
                core_ffi::SubstitutionMutationView {
                    ok: false,
                    message: "只支持 .xlsx / .csv 替代关系表格".to_string(),
                }
            };
            if !r.ok {
                all_ok = false;
            }
            messages.push(if n_paths == 1 { r.message } else { format!("{name}：{}", r.message) });
        }
        core_ffi::SubstitutionMutationView { ok: all_ok, message: messages.join("；") }
    })
    .await
    .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
        ok: false,
        message: format!("替代关系表格导入失败：{e}"),
    })
}

#[tauri::command]
async fn parse_substitution_notices(paths: Vec<String>) -> core_ffi::NoticeParseView {
    tauri::async_runtime::spawn_blocking(move || core_ffi::parse_substitution_notices(paths))
        .await
        .unwrap_or_else(|e| core_ffi::NoticeParseView {
            ok: false,
            message: format!("公告识别失败：{e}"),
            candidates: Vec::new(),
            warnings: Vec::new(),
        })
}

#[tauri::command]
async fn import_notice_substitutions(
    items: Vec<core_ffi::NoticeImportItem>,
) -> core_ffi::SubstitutionMutationView {
    tauri::async_runtime::spawn_blocking(move || core_ffi::import_notice_substitutions(items))
        .await
        .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
            ok: false,
            message: format!("公告替代关系入库失败：{e}"),
        })
}

#[tauri::command]
fn chassis_parts(chassis: String) -> core_ffi::ChassisPartsView {
    core_ffi::chassis_parts(chassis)
}

#[tauri::command]
fn plan_preview_with_refinement(
    text: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
) -> core_ffi::PlanPreviewView {
    core_ffi::plan_preview_with_refinement(text, broadband_rates, leased_rates, refinement_json)
}

#[tauri::command]
fn export_plan_csv_with_refinement(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
) -> String {
    core_ffi::export_plan_csv_with_refinement(
        text,
        tier_key,
        path,
        broadband_rates,
        leased_rates,
        refinement_json,
    )
}

#[derive(Debug)]
struct RuntimeDataSeed {
    root: PathBuf,
    copied: bool,
}

const LEGACY_BUNDLE_IDENTIFIER: &str = "com.cybertrekking.ictworkbench";
const CURRENT_BUNDLE_IDENTIFIER: &str = "com.jiangguoyong.ictworkbench";

/// 换 Bundle ID 后首次启动：旧标识目录里的业务数据/自定义背景不会自动继承，
/// 在新目录还没有业务库时把旧 `runtime-data`（含数据库、官网数据源、导出审计）复制过来。
fn migrate_legacy_app_data(app_data: &Path) -> Result<bool, String> {
    let runtime = app_data.join("runtime-data");
    if runtime.join("core/registry/slot-registry.yaml").is_file() {
        return Ok(false);
    }
    let Some(parent) = app_data.parent() else {
        return Ok(false);
    };
    let legacy = parent.join(LEGACY_BUNDLE_IDENTIFIER);
    let legacy_runtime = legacy.join("runtime-data");
    if !legacy_runtime.join("core/registry/slot-registry.yaml").is_file() {
        return Ok(false);
    }
    std::fs::create_dir_all(app_data).map_err(|e| format!("创建应用数据目录失败：{e}"))?;
    let tmp = app_data.join("runtime-data.tmp");
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp).map_err(|e| format!("清理旧临时数据目录失败：{e}"))?;
    }
    copy_dir_recursive(&legacy_runtime, &tmp).map_err(|e| format!("迁移旧 Bundle ID 数据失败：{e}"))?;
    if !tmp.join("core/registry/slot-registry.yaml").is_file() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err("旧 Bundle ID 数据缺少登记表，迁移未完成".into());
    }
    if runtime.exists() {
        std::fs::remove_dir_all(&runtime).map_err(|e| format!("替换旧应用数据目录失败：{e}"))?;
    }
    std::fs::rename(&tmp, &runtime).map_err(|e| {
        let _ = std::fs::remove_dir_all(&tmp);
        format!("启用迁移后的应用数据目录失败：{e}")
    })?;
    let legacy_bg = legacy.join("background");
    let new_bg = app_data.join("background");
    if legacy_bg.is_dir() && !new_bg.exists() {
        if let Err(e) = copy_dir_recursive(&legacy_bg, &new_bg) {
            eprintln!("[ictwb] 旧自定义背景迁移失败：{e}");
        }
    }
    Ok(true)
}

/// macOS 的 WebKit 本地存储（外观、侧栏宽度、列宽等界面偏好）也按 Bundle ID 分目录；
/// 在创建窗口前把旧目录复制到新标识目录，避免升级后偏好全部回到默认。
#[cfg(target_os = "macos")]
fn migrate_legacy_webkit_preferences() {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let base = PathBuf::from(home).join("Library/WebKit");
    let legacy = base.join(LEGACY_BUNDLE_IDENTIFIER);
    let current = base.join(CURRENT_BUNDLE_IDENTIFIER);
    if current.exists() || !legacy.join("WebsiteData").is_dir() {
        return;
    }
    let tmp = base.join(format!("{CURRENT_BUNDLE_IDENTIFIER}.tmp"));
    if tmp.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    if copy_dir_recursive(&legacy, &tmp).is_ok() && std::fs::rename(&tmp, &current).is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

/// 把随包业务数据种子复制到可写应用数据目录；首次启动一次，后续复用用户库。
/// 开发期可直接用 `ICTWB_DATA_ROOT` 指向仓库/临时目录覆盖，便于单测与排障。
fn seed_runtime_data(app_data: &Path, resource_dir: &Path) -> Result<Option<RuntimeDataSeed>, String> {
    if let Some(v) = std::env::var_os("ICTWB_DATA_ROOT") {
        let root = PathBuf::from(v);
        if root.join("core/registry/slot-registry.yaml").is_file() {
            return Ok(Some(RuntimeDataSeed { root, copied: false }));
        }
    }
    let runtime = app_data.join("runtime-data");
    let marker = runtime.join("core/registry/slot-registry.yaml");
    if marker.is_file() {
        return Ok(Some(RuntimeDataSeed { root: runtime, copied: false }));
    }
    let seed = resource_dir.join("data");
    if !seed.join("core/registry/slot-registry.yaml").is_file()
        || seed.join("SKIPPED.txt").exists()
    {
        return Ok(None);
    }
    std::fs::create_dir_all(app_data).map_err(|e| format!("创建应用数据目录失败：{e}"))?;
    let tmp = app_data.join("runtime-data.tmp");
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp).map_err(|e| format!("清理旧临时数据目录失败：{e}"))?;
    }
    copy_dir_recursive(&seed, &tmp).map_err(|e| format!("复制随包数据种子失败：{e}"))?;
    if !tmp.join("core/registry/slot-registry.yaml").is_file() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err("随包数据种子缺少登记表，复制未完成".into());
    }
    if runtime.exists() {
        std::fs::remove_dir_all(&runtime).map_err(|e| format!("替换旧应用数据目录失败：{e}"))?;
    }
    std::fs::rename(&tmp, &runtime).map_err(|e| {
        let _ = std::fs::remove_dir_all(&tmp);
        format!("启用应用数据目录失败：{e}")
    })?;
    Ok(Some(RuntimeDataSeed { root: runtime, copied: true }))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// 用户保存面板里输入 `方案 v1.2` 这类含点文件名时，只追加扩展名，不截断 `.2`。
fn ensure_extension(path: &Path, ext: &str) -> PathBuf {
    let suffix = format!(".{ext}");
    let has_ext = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase().ends_with(&suffix))
        .unwrap_or(false);
    if has_ext {
        return path.to_path_buf();
    }
    let mut raw = path.as_os_str().to_os_string();
    raw.push(&suffix);
    PathBuf::from(raw)
}

fn background_mime(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/png",
    }
}

fn clear_background_in(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|e| format!("读取背景目录失败：{e}"))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("custom-background-") {
            std::fs::remove_file(entry.path()).map_err(|e| format!("清理旧背景失败：{e}"))?;
        }
    }
    Ok(())
}

fn save_background_in(dir: &Path, data_url: &str, ext: &str) -> Result<String, String> {
    let (header, payload) = data_url
        .split_once(',')
        .ok_or_else(|| "背景图片数据格式无效".to_string())?;
    if !header.starts_with("data:image/") || !header.ends_with(";base64") {
        return Err("仅支持 base64 编码的图片数据".into());
    }
    let clean: String = ext
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(5)
        .collect();
    let ext = if clean.is_empty() { "png".to_string() } else { clean };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|e| format!("背景图片解码失败：{e}"))?;
    if bytes.is_empty() {
        return Err("背景图片为空".into());
    }
    if bytes.len() > 25 * 1024 * 1024 {
        return Err("背景图片过大（上限 25 MB）".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("创建背景目录失败：{e}"))?;
    clear_background_in(dir)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dest = dir.join(format!("custom-background-{nanos}.{ext}"));
    std::fs::write(&dest, &bytes).map_err(|e| format!("保存背景图片失败：{e}"))?;
    Ok(format!(
        "data:{};base64,{}",
        background_mime(&ext),
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    ))
}

fn load_background_in(dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("custom-background-"))
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    let path = files.pop()?;
    let bytes = std::fs::read(&path).ok()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_else(|| "png".to_string());
    Some(format!(
        "data:{};base64,{}",
        background_mime(&ext),
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    ))
}

fn resolve_original_bytes(source_path: &str, source_bytes_b64: &str) -> Option<Vec<u8>> {
    let path = source_path.trim();
    if !path.is_empty() {
        if let Ok(bytes) = std::fs::read(path) {
            return Some(bytes);
        }
    }
    if source_bytes_b64.trim().is_empty() {
        return None;
    }
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(source_bytes_b64.trim())
        .ok()
}

fn export_excel_impl(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
    source_table_json: String,
    source_name: String,
    source_path: String,
    source_bytes_b64: String,
) -> String {
    let mut out_path = PathBuf::from(path.trim());
    if out_path.as_os_str().is_empty() {
        return serde_json::json!({"ok": false, "error": "导出路径为空"}).to_string();
    }
    out_path = ensure_extension(&out_path, "xlsx");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("ictwb-export-{}-{nanos}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return serde_json::json!({"ok": false, "error": format!("临时目录创建失败：{e}")}).to_string();
    }
    let csv = dir.join(format!("ictwb-{tier_key}-excel.csv"));
    let csv_path = csv.to_string_lossy().to_string();
    let raw = core_ffi::export_plan_excel_csv_with_refinement(
        text,
        tier_key.clone(),
        csv_path.clone(),
        broadband_rates,
        leased_rates,
        refinement_json,
    );
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
    let ok = parsed.get("ok").and_then(|v| v.as_bool()) == Some(true);
    if !ok {
        let err = parsed.get("error").and_then(|v| v.as_str()).unwrap_or("对外 CSV 导出失败").to_string();
        let _ = std::fs::remove_dir_all(&dir);
        return serde_json::json!({"ok": false, "error": err}).to_string();
    }
    let use_source_table = !source_table_json.trim().is_empty()
        && source_table_json.trim() != "[]";
    let mut warning = String::new();
    let original_bytes: Option<Vec<u8>> = if !use_source_table {
        None
    } else {
        resolve_original_bytes(&source_path, &source_bytes_b64)
    };
    let result = std::fs::read_to_string(&csv)
        .map_err(|e| format!("读取导出中间数据失败：{e}"))
        .and_then(|text| {
            if use_source_table {
                match original_bytes.as_deref() {
                    Some(bytes) if bytes.starts_with(b"PK") => {
                        xlsx::write_filled_original_workbook_preserving(&text, &source_table_json, bytes, &out_path)
                    }
                    Some(bytes) if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) => {
                        warning = "原表是旧版 .xls，已转为 .xlsx 并按原表网格填写，旧格式复杂样式不保留".into();
                        xlsx::write_filled_original_workbook(&text, &source_table_json, &source_name, &out_path)
                    }
                    _ => {
                        warning = "未能读取上传原文件，已按原表网格重建；复杂样式可能不保留".into();
                        xlsx::write_filled_original_workbook(&text, &source_table_json, &source_name, &out_path)
                    }
                }
            } else {
                xlsx::write_workbook_from_csv(&text, &tier_key, &out_path)
            }
        });
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Ok(()) => {
            if warning.is_empty() {
                serde_json::json!({"ok": true, "path": out_path.to_string_lossy()}).to_string()
            } else {
                serde_json::json!({"ok": true, "path": out_path.to_string_lossy(), "warning": warning}).to_string()
            }
        }
        Err(e) => serde_json::json!({"ok": false, "error": format!("Excel 生成失败：{e}")}).to_string(),
    }
}

/// 对外 Excel：core 出九列 workbook CSV，B 版原生 Rust 生成 XLSX（不依赖仓库脚本/Python）。
#[tauri::command]
async fn export_plan_excel_with_refinement(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
    source_table_json: Option<String>,
    source_name: Option<String>,
    source_path: Option<String>,
    source_bytes_b64: Option<String>,
) -> String {
    tauri::async_runtime::spawn_blocking(move || {
        export_excel_impl(
            text,
            tier_key,
            path,
            broadband_rates,
            leased_rates,
            refinement_json,
            source_table_json.unwrap_or_default(),
            source_name.unwrap_or_default(),
            source_path.unwrap_or_default(),
            source_bytes_b64.unwrap_or_default(),
        )
    })
    .await
    .unwrap_or_else(|e| serde_json::json!({"ok": false, "error": format!("导出任务失败：{e}")}).to_string())
}

/// 保存对话框默认落在「下载」目录；目录不存在时退回系统默认位置。
fn save_dialog_builder(
    app: &tauri::AppHandle,
) -> tauri_plugin_dialog::FileDialogBuilder<tauri::Wry> {
    let mut builder = app.dialog().file();
    if let Ok(downloads) = app.path().download_dir() {
        if downloads.is_dir() {
            builder = builder.set_directory(downloads);
        }
    }
    builder
}

#[tauri::command]
async fn pick_save_excel_path(app: tauri::AppHandle, default_name: String) -> Option<String> {
    let name = if default_name.trim().is_empty() {
        "易配单.xlsx".to_string()
    } else {
        default_name.trim().to_string()
    };
    save_dialog_builder(&app)
        .add_filter("Excel 工作簿", &["xlsx"])
        .set_file_name(name)
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().to_string())
}

#[tauri::command]
async fn pick_quote_file_path(app: tauri::AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .add_filter("报价单", &["xlsx", "xls", "csv"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().to_string())
}

/// 官网补参抓取 + 入库：纯 Rust 实现（core/fetch 官网抓取模块），不依赖仓库脚本与系统 Python。
#[tauri::command]
async fn run_official_backfill(
    app: tauri::AppHandle,
    sku: String,
    api_base: String,
) -> core_ffi::SubstitutionMutationView {
    let target_sku = sku.clone();
    let app_handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut progress = |p: core_ffi::BackfillProgress| {
            let _ = app_handle.emit(
                "official-backfill-progress",
                serde_json::json!({
                    "sku": target_sku,
                    "phase": p.phase,
                    "done": p.done,
                    "total": p.total,
                    "ok": p.ok,
                    "failed": p.failed,
                    "missing": p.missing,
                    "current": p.current,
                    "message": p.message,
                }),
            );
        };
        core_ffi::run_official_backfill_native_with_progress(sku, api_base, &mut progress)
    })
    .await
    .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
        ok: false,
        message: format!("官网补参任务失败：{e}"),
    })
}

/// 导入报价单成功后，自动跑补参队列并向界面发送同一套进度事件。
#[tauri::command]
async fn run_quote_auto_backfill(
    app: tauri::AppHandle,
    new_skus: Vec<String>,
    api_base: String,
) -> core_ffi::SubstitutionMutationView {
    let app_handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut progress = |p: core_ffi::BackfillProgress| {
            let _ = app_handle.emit(
                "official-backfill-progress",
                serde_json::json!({
                    "sku": "",
                    "phase": p.phase,
                    "done": p.done,
                    "total": p.total,
                    "ok": p.ok,
                    "failed": p.failed,
                    "missing": p.missing,
                    "current": p.current,
                    "message": p.message,
                }),
            );
        };
        core_ffi::run_quote_auto_backfill_with_progress(new_skus, api_base, &mut progress)
    })
    .await
    .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
        ok: false,
        message: format!("自动补参任务失败：{e}"),
    })
}

/// 保存文本（替代模板等）到用户选择的位置；返回实际路径，取消返回 null。
#[tauri::command]
async fn save_text_with_dialog(
    app: tauri::AppHandle,
    default_name: String,
    content: String,
) -> Result<Option<String>, String> {
    let name = if default_name.trim().is_empty() {
        "导出.csv".to_string()
    } else {
        default_name.trim().to_string()
    };
    let Some(picked) = save_dialog_builder(&app)
        .add_filter("CSV 表格", &["csv"])
        .set_file_name(&name)
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let dest = ensure_extension(&picked, "csv");
    std::fs::write(&dest, content.as_bytes()).map_err(|e| format!("保存失败：{e}"))?;
    Ok(Some(dest.to_string_lossy().to_string()))
}

/// 保存替代关系模板 XLSX（关系类型 / 适用范围带下拉校验）到用户选择的位置；取消返回 null。
#[tauri::command]
async fn save_substitution_template_with_dialog(
    app: tauri::AppHandle,
    default_name: String,
) -> Result<Option<String>, String> {
    let name = if default_name.trim().is_empty() {
        "替代关系模板.xlsx".to_string()
    } else {
        default_name.trim().to_string()
    };
    let Some(picked) = save_dialog_builder(&app)
        .add_filter("Excel 工作簿", &["xlsx"])
        .set_file_name(&name)
        .blocking_save_file()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let dest = ensure_extension(&picked, "xlsx");
    xlsx::write_substitution_template(&dest).map_err(|e| format!("模板保存失败：{e}"))?;
    Ok(Some(dest.to_string_lossy().to_string()))
}

#[tauri::command]
fn load_custom_background(app: tauri::AppHandle) -> Option<String> {
    let dir = app.path().app_data_dir().ok()?.join("background");
    load_background_in(&dir)
}

#[tauri::command]
fn save_custom_background(app: tauri::AppHandle, data_url: String, ext: String) -> Result<String, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("读取应用数据目录失败：{e}"))?
        .join("background");
    save_background_in(&dir, &data_url, &ext)
}

#[tauri::command]
fn clear_custom_background(app: tauri::AppHandle) -> Result<(), String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("读取应用数据目录失败：{e}"))?
        .join("background");
    clear_background_in(&dir)
}

#[tauri::command]
fn cross_binding_probe(text: String) -> String {
    ictwb_ffi::cross_binding_probe(text)
}

/// 中文应用菜单：替换 Tauri 默认的英文 File / Edit / View / Window / Help。
fn build_chinese_menu<R: tauri::Runtime>(
    handle: &tauri::AppHandle<R>,
) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem as P, Submenu};
    // 自定义「关于易配单」菜单项：由前端弹窗展示版权与项目官网超链接（原生关于面板无法放可点击链接）。
    let about_item = MenuItem::with_id(handle, "about", "关于易配单", true, None::<&str>)?;
    #[cfg(target_os = "macos")]
    let app_menu = Submenu::with_items(
        handle,
        "易配单",
        true,
        &[
            &about_item,
            &P::separator(handle)?,
            &P::services(handle, Some("服务"))?,
            &P::separator(handle)?,
            &P::hide(handle, Some("隐藏易配单"))?,
            &P::hide_others(handle, Some("隐藏其他"))?,
            &P::separator(handle)?,
            &P::quit(handle, Some("退出易配单"))?,
        ],
    )?;
    #[cfg(target_os = "macos")]
    let file_menu = Submenu::with_items(
        handle,
        "文件",
        true,
        &[&P::close_window(handle, Some("关闭窗口"))?],
    )?;
    #[cfg(not(target_os = "macos"))]
    let file_menu = Submenu::with_items(
        handle,
        "文件",
        true,
        &[
            &P::close_window(handle, Some("关闭窗口"))?,
            &P::separator(handle)?,
            &P::quit(handle, Some("退出"))?,
        ],
    )?;
    let edit_menu = Submenu::with_items(
        handle,
        "编辑",
        true,
        &[
            &P::undo(handle, Some("撤销"))?,
            &P::redo(handle, Some("重做"))?,
            &P::separator(handle)?,
            &P::cut(handle, Some("剪切"))?,
            &P::copy(handle, Some("复制"))?,
            &P::paste(handle, Some("粘贴"))?,
            &P::select_all(handle, Some("全选"))?,
        ],
    )?;
    #[cfg(target_os = "macos")]
    let view_menu = Submenu::with_items(
        handle,
        "显示",
        true,
        &[&P::fullscreen(handle, Some("进入全屏幕"))?],
    )?;
    let window_menu = Submenu::with_items(
        handle,
        "窗口",
        true,
        &[
            &P::minimize(handle, Some("最小化"))?,
            &P::maximize(handle, Some("缩放"))?,
            &P::separator(handle)?,
            &P::close_window(handle, Some("关闭窗口"))?,
        ],
    )?;
    #[cfg(target_os = "macos")]
    let help_menu = Submenu::with_id(handle, "help", "帮助", true)?;
    #[cfg(not(target_os = "macos"))]
    let help_menu = Submenu::with_items(
        handle,
        "帮助",
        true,
        &[&about_item],
    )?;
    #[cfg(target_os = "macos")]
    {
        Menu::with_items(
            handle,
            &[&app_menu, &file_menu, &edit_menu, &view_menu, &window_menu, &help_menu],
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        Menu::with_items(handle, &[&file_menu, &edit_menu, &window_menu, &help_menu])
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "macos")]
    migrate_legacy_webkit_preferences();
    tauri::Builder::default()
        .menu(build_chinese_menu)
        .on_menu_event(|app, event| {
            if event.id().as_ref() == "about" {
                let _ = app.emit("open-about", ());
            }
        })
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            if let Ok(dir) = app.path().resource_dir() {
                ictwb_ffi::configure_ppocr_models_dir(dir.join("ppocr"));
                ictwb_ffi::configure_local_model_dir(dir.join("local-model"));
                if let Ok(app_data) = app.path().app_data_dir() {
                    match migrate_legacy_app_data(&app_data) {
                        Ok(true) => eprintln!("[ictwb] 已从旧 Bundle ID 目录迁移本地数据"),
                        Ok(false) => {}
                        Err(e) => eprintln!("[ictwb] 旧 Bundle ID 数据迁移失败：{e}"),
                    }
                    match seed_runtime_data(&app_data, &dir) {
                        Ok(Some(seed)) => {
                            ictwb_ffi::configure_data_root(seed.root.clone());
                            let seed_db = dir.join("data/.local/ictwb.db");
                            ictwb_ffi::configure_seed_db(seed_db.to_string_lossy().to_string());
                            let _ = ictwb_ffi::restore_missing_sku_params(
                                seed_db.to_string_lossy().to_string(),
                            );
                            let _ = ictwb_ffi::restore_missing_composition_edges(
                                seed_db.to_string_lossy().to_string(),
                            );
                            let _ = seed.copied;
                        }
                        Ok(None) => {
                            // 开发/跳过构建无种子时保持原仓库回退路径，不阻塞启动。
                        }
                        Err(e) => {
                            eprintln!("[ictwb] 业务数据种子初始化失败：{e}");
                        }
                    }
                }
                std::thread::spawn(|| ictwb_ffi::prewarm_ocr());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            cross_binding_probe,
            engine_status,
            open_project_site,
            parse_demand_preview,
            parse_demand_preview_external,
            external_cli_settings,
            save_external_cli_settings,
            external_cli_install,
            external_cli_update,
            external_cli_login,
            external_cli_logout,
            local_llm_settings,
            local_llm_probe,
            save_local_llm_settings,
            parse_demand_file,
            parse_demand_file_bytes,
            merge_demand_jsons,
            import_quote_file,
            update_sku_role,
            rule_mutate,
            case_mutate,
            save_official_source,
            get_official_source,
            official_params,
            add_substitution,
            archive_substitution,
            import_substitutions_csv,
            import_substitutions_xlsx,
            import_substitution_table_files,
            pick_substitution_notice_files,
            parse_substitution_notices,
            import_notice_substitutions,
            save_substitution_template_with_dialog,
            chassis_parts,
            settings_snapshot,
            library_snapshot,
            plan_preview,
            plan_preview_with_refinement,
            export_plan_csv,
            export_plan_csv_with_refinement,
            export_plan_excel_with_refinement,
            pick_save_excel_path,
            pick_quote_file_path,
            run_official_backfill,
            run_quote_auto_backfill,
            save_text_with_dialog,
            load_custom_background,
            save_custom_background,
            clear_custom_background
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 业务库（.local/ictwb.db）不入仓库；本地存在时强制验证，干净 CI 显式跳过并留痕。
    pub(super) fn require_local_db(test_name: &str) -> bool {
        let repo_db = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(".local/ictwb.db");
        if repo_db.is_file() {
            return true;
        }
        if std::env::var("ICTWB_STRICT_LOCAL_TESTS").ok().as_deref() == Some("1") {
            panic!("{test_name}: 缺少业务库夹具 {}", repo_db.display());
        }
        eprintln!("SKIP {test_name}: 未找到业务库夹具 {}", repo_db.display());
        false
    }

    #[test]
    fn migrate_legacy_app_data_copies_runtime_and_background_once() {
        let base = std::env::temp_dir().join(format!("ictwb-migrate-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let legacy = base.join(LEGACY_BUNDLE_IDENTIFIER);
        let legacy_runtime = legacy.join("runtime-data");
        std::fs::create_dir_all(legacy_runtime.join("core/registry")).unwrap();
        std::fs::write(legacy_runtime.join("core/registry/slot-registry.yaml"), "slots: []\n").unwrap();
        std::fs::create_dir_all(legacy_runtime.join(".local")).unwrap();
        std::fs::write(legacy_runtime.join(".local/ictwb.db"), b"legacy-db").unwrap();
        std::fs::write(legacy_runtime.join(".local/official-source.json"), b"{\"brand\":\"legacy\"}").unwrap();
        std::fs::create_dir_all(legacy.join("background")).unwrap();
        std::fs::write(legacy.join("background/bg.png"), b"bg").unwrap();
        let current = base.join(CURRENT_BUNDLE_IDENTIFIER);
        assert!(migrate_legacy_app_data(&current).unwrap());
        assert_eq!(std::fs::read(current.join("runtime-data/.local/ictwb.db")).unwrap(), b"legacy-db");
        assert_eq!(
            std::fs::read(current.join("runtime-data/.local/official-source.json")).unwrap(),
            b"{\"brand\":\"legacy\"}"
        );
        assert_eq!(std::fs::read(current.join("background/bg.png")).unwrap(), b"bg");
        // 已有业务库后不再重复迁移，避免覆盖用户在新 Bundle ID 下继续写的库。
        std::fs::write(current.join("runtime-data/.local/ictwb.db"), b"new-db").unwrap();
        assert!(!migrate_legacy_app_data(&current).unwrap());
        assert_eq!(std::fs::read(current.join("runtime-data/.local/ictwb.db")).unwrap(), b"new-db");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn export_source_falls_back_to_uploaded_bytes_when_path_unreadable() {
        let base = std::env::temp_dir().join(format!("ictwb-source-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let existing = base.join("source.xlsx");
        std::fs::write(&existing, b"PK-from-path").unwrap();
        assert_eq!(
            resolve_original_bytes(&existing.to_string_lossy(), "UEstZnJvbS1iNjQ=").unwrap(),
            b"PK-from-path"
        );
        // 路径存在但不可读/已删除时改读上传字节（如旧 .xls 的 D0CF11E0 头）。
        let missing = base.join("missing.xls");
        let xls = [0xD0, 0xCF, 0x11, 0xE0, 0x01];
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(xls);
        assert_eq!(resolve_original_bytes(&missing.to_string_lossy(), &b64).unwrap(), xls);
        assert!(resolve_original_bytes("", "").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn seed_runtime_data_copies_once_then_reuses() {
        let base = std::env::temp_dir().join(format!("ictwb-seed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let seed = base.join("resources/data");
        std::fs::create_dir_all(seed.join("core/registry")).unwrap();
        std::fs::write(seed.join("core/registry/slot-registry.yaml"), "slots: []\n").unwrap();
        std::fs::create_dir_all(seed.join(".local")).unwrap();
        std::fs::write(seed.join(".local/ictwb.db"), b"seed").unwrap();
        let app_data = base.join("app-data");
        let first = seed_runtime_data(&app_data, &base.join("resources")).unwrap().unwrap();
        assert!(first.copied);
        assert!(first.root.join(".local/ictwb.db").is_file());
        let second = seed_runtime_data(&app_data, &base.join("resources")).unwrap().unwrap();
        assert!(!second.copied);
        assert_eq!(first.root, second.root);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn background_store_persists_replaces_and_clears() {
        let dir = std::env::temp_dir().join(format!("ictwb-bg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = save_background_in(&dir, "data:image/png;base64,aGVsbG8=", "png").unwrap();
        assert!(first.starts_with("data:image/png;base64,"));
        assert!(load_background_in(&dir).is_some_and(|v| v == first));
        let second = save_background_in(&dir, "data:image/jpeg;base64,d29ybGQ=", "jpg").unwrap();
        assert!(second.starts_with("data:image/jpeg;base64,"));
        let files = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(files, 1, "重新上传背景应替换旧文件");
        clear_background_in(&dir).unwrap();
        assert!(load_background_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn xlsx_extension_appends_without_truncating_dotted_name() {
        assert_eq!(ensure_extension(Path::new("/tmp/方案 v1.2"), "xlsx"), PathBuf::from("/tmp/方案 v1.2.xlsx"));
        assert_eq!(ensure_extension(Path::new("/tmp/方案.XLSX"), "xlsx"), PathBuf::from("/tmp/方案.XLSX"));
        assert_eq!(ensure_extension(Path::new("/tmp/template"), "csv"), PathBuf::from("/tmp/template.csv"));
    }

    #[test]
    fn command_returns_real_core_status() {
        let status = engine_status();
        assert_eq!(status.product_name, "ICT WorkBench");
        assert!(status.registered_slots >= 38, "registered_slots={}", status.registered_slots);
        assert!(status.judgeable_slots > 0 && status.judgeable_slots <= status.registered_slots);
        assert_eq!(status.evidence_grades, ["E0", "E1", "E1-s", "E2", "E3"]);
    }

    #[test]
    fn command_serializes_snake_case_json_for_frontend() {
        let value = serde_json::to_value(engine_status()).unwrap();
        assert_eq!(value["product_name"], "ICT WorkBench");
        assert!(value["registered_slots"].as_u64().unwrap_or(0) >= 38);
        assert!(value["judgeable_slots"].as_u64().unwrap_or(0) > 0);
        assert_eq!(value["evidence_grades"][2], "E1-s");
    }

    #[test]
    fn native_excel_export_generates_readable_workbook_without_python() {
        if !require_local_db("native_excel_export_generates_readable_workbook_without_python") { return; }
        let dir = std::env::temp_dir().join(format!("ictwb-export-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out = dir.join("方案.xlsx");
        let raw = export_excel_impl(
            "办公楼需要2台24个千兆电口接入交换机".to_string(),
            "balanced".to_string(),
            out.to_string_lossy().to_string(),
            vec![],
            vec![],
            "{}".to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["ok"], true, "raw={raw}");
        assert!(out.is_file());
        let f = std::fs::File::open(&out).unwrap();
        let mut archive = zip::ZipArchive::new(f).unwrap();
        assert!(archive.by_name("xl/worksheets/sheet1.xml").is_ok());
        assert!(archive.by_name("xl/worksheets/sheet2.xml").is_err());
        if let Some(keep) = std::env::var_os("ICTWB_KEEP_XLSX") {
            let _ = std::fs::copy(&out, PathBuf::from(keep));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn demand_preview_command_returns_real_core_parse() {
        let preview = parse_demand_preview_sync("办公楼需要2台24个千兆电口接入交换机".to_string());
        assert_eq!(preview.status, "parsed");
        assert!(preview.normalization_line.is_none());
        assert_eq!(preview.lines.len(), 1);
        assert_eq!(preview.lines[0].class, "switch");
        assert_eq!(preview.lines[0].qty, 2);
        assert_eq!(preview.lines[0].hard[0].slot, "copper_gige_ports");
        assert_eq!(preview.lines[0].hard[0].value, "24");
    }

    #[test]
    fn demand_preview_serializes_snake_case_json_for_frontend() {
        let value = serde_json::to_value(parse_demand_preview_sync(
            "麻烦帮忙办公楼需要两台廿四个网线插口接入交换器，谢谢".to_string(),
        ))
        .unwrap();
        assert_eq!(value["status"], "normalized");
        assert!(value["normalization_line"].as_str().is_some_and(|s| s.contains("结果=已采用")));
        assert_eq!(value["lines"][0]["class"], "switch");
        assert_eq!(value["lines"][0]["qty"], 2);
        assert_eq!(value["lines"][0]["hard"][0]["slot"], "copper_ports");
        assert!(value["parse_notes"].is_array());
    }

    #[test]
    fn settings_command_reads_core_truth() {
        let s = settings_snapshot();
        let value = serde_json::to_value(&s).unwrap();
        assert_eq!(value["model_version"], "builtin-normalizer-v1");
        assert_eq!(value["model_integrity_ok"], true);
        assert_eq!(value["ask_max_questions"], 3);
        assert!(value["model_management_ui"]
            .as_str()
            .is_some_and(|x| x.contains("removed")));
    }

    #[test]
    fn library_command_reads_local_readonly_db() {
        if !require_local_db("library_command_reads_local_readonly_db") { return; }
        let lib = library_snapshot();
        assert!(lib.available, "note={}", lib.note);
        assert_eq!(lib.total as usize, lib.skus.len());
        let value = serde_json::to_value(&lib).unwrap();
        assert!(value["skus"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(value["substitutions"].as_array().is_some_and(|a| !a.is_empty()));
    }

    #[test]
    fn plan_command_runs_core_tiers() {
        if !require_local_db("plan_command_runs_core_tiers") { return; }
        let out = plan_preview("办公楼需要2台24个千兆电口接入交换机".to_string());
        assert_eq!(out.status, "parsed");
        assert!(out.error.is_none());
        assert_eq!(out.tiers.len(), 3);
        assert!(out.tiers.iter().all(|t| t.deliverable));
        let value = serde_json::to_value(&out).unwrap();
        // 成本只进 JSON 给内部核对用；对外展示由 UI 视图选择，不在 UI 重算业务。
        assert!(value["tiers"][0]["rows"][0]["unit_price"].is_number());
    }

    #[test]
    fn demand_preview_refusal_has_no_lines() {
        let preview = parse_demand_preview_sync("交换机6台".to_string());
        assert_eq!(preview.status, "refused");
        assert!(preview.lines.is_empty());
        assert!(preview.error.as_deref().is_some_and(|e| !e.is_empty()));
    }
}

#[cfg(test)]
mod cross_binding_tests {
    use super::tests::require_local_db;
    #[test]
    fn cross_binding_probe_matches_core_version_and_digest_is_stable() {
        if !require_local_db("cross_binding_probe_matches_core_version_and_digest_is_stable") { return; }
        let input = "办公楼需要2台24个千兆电口接入交换机".to_string();
        let a = super::cross_binding_probe(input.clone());
        let b = super::cross_binding_probe(input);
        assert_eq!(a, b);
        let v: serde_json::Value = serde_json::from_str(&a).expect("probe json");
        assert_eq!(v["status"], "parsed");
        assert_eq!(v["tiers"], 3);
        assert!(!v["plan_sha256"].as_str().unwrap_or("").is_empty());
        println!("CROSS_BINDING {}", a);
    }
}
