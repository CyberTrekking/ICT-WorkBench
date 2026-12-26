//! B 版单壳命令层：业务状态由 `ictwb-ffi` / core 计算，本层不写选型/打分规则。

mod xlsx;

use base64::Engine as _;
use ictwb_ffi as core_ffi;
use std::path::{Path, PathBuf};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
fn engine_status() -> core_ffi::EngineStatus {
    core_ffi::engine_status()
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
fn import_quote_file(path: String) -> core_ffi::SubstitutionMutationView {
    core_ffi::import_quote_file(path)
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

fn export_excel_impl(
    text: String,
    tier_key: String,
    path: String,
    broadband_rates: Vec<String>,
    leased_rates: Vec<String>,
    refinement_json: String,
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
    let result = std::fs::read_to_string(&csv)
        .map_err(|e| format!("读取导出中间数据失败：{e}"))
        .and_then(|text| xlsx::write_workbook_from_csv(&text, &tier_key, &out_path));
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Ok(()) => serde_json::json!({"ok": true, "path": out_path.to_string_lossy()}).to_string(),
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
) -> String {
    tauri::async_runtime::spawn_blocking(move || {
        export_excel_impl(text, tier_key, path, broadband_rates, leased_rates, refinement_json)
    })
    .await
    .unwrap_or_else(|e| serde_json::json!({"ok": false, "error": format!("导出任务失败：{e}")}).to_string())
}

#[tauri::command]
async fn pick_save_excel_path(app: tauri::AppHandle, default_name: String) -> Option<String> {
    let name = if default_name.trim().is_empty() {
        "ICT WorkBench-方案.xlsx".to_string()
    } else {
        default_name.trim().to_string()
    };
    app.dialog()
        .file()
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
async fn run_official_backfill(sku: String, api_base: String) -> core_ffi::SubstitutionMutationView {
    tauri::async_runtime::spawn_blocking(move || {
        core_ffi::run_official_backfill_native(sku, api_base)
    })
    .await
    .unwrap_or_else(|e| core_ffi::SubstitutionMutationView {
        ok: false,
        message: format!("官网补参任务失败：{e}"),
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
    let Some(picked) = app
        .dialog()
        .file()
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            if let Ok(dir) = app.path().resource_dir() {
                ictwb_ffi::configure_ppocr_models_dir(dir.join("ppocr"));
                ictwb_ffi::configure_local_model_dir(dir.join("local-model"));
                if let Ok(app_data) = app.path().app_data_dir() {
                    match seed_runtime_data(&app_data, &dir) {
                        Ok(Some(seed)) => {
                            ictwb_ffi::configure_data_root(seed.root.clone());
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
            rule_mutate,
            case_mutate,
            save_official_source,
            get_official_source,
            official_params,
            add_substitution,
            archive_substitution,
            import_substitutions_csv,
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
        );
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["ok"], true, "raw={raw}");
        assert!(out.is_file());
        let f = std::fs::File::open(&out).unwrap();
        let mut archive = zip::ZipArchive::new(f).unwrap();
        assert!(archive.by_name("xl/worksheets/sheet1.xml").is_ok());
        assert!(archive.by_name("xl/worksheets/sheet2.xml").is_ok());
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
