//! Tauri 命令层：只做透传，业务状态由 `ictwb-ffi` / core 计算；
//! 与 SwiftUI 壳调用同一个 `engine_status()` / `parse_demand_preview()`，本层不写任何规则。

use ictwb_ffi as core_ffi;

#[tauri::command]
fn engine_status() -> core_ffi::EngineStatus {
    core_ffi::engine_status()
}

#[tauri::command]
fn parse_demand_preview(text: String) -> core_ffi::DemandPreview {
    core_ffi::parse_demand_preview(text)
}

#[tauri::command]
fn settings_snapshot() -> core_ffi::SettingsSnapshot {
    core_ffi::settings_snapshot()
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
fn cross_binding_probe(text: String) -> String {
    ictwb_ffi::cross_binding_probe(text)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            cross_binding_probe,
            engine_status,
            parse_demand_preview,
            settings_snapshot,
            library_snapshot,
            plan_preview,
            export_plan_csv
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_returns_real_core_status() {
        let status = engine_status();
        assert_eq!(status.product_name, "ICT WorkBench");
        assert_eq!(status.registered_slots, 37);
        assert_eq!(status.judgeable_slots, 36);
        assert_eq!(status.evidence_grades, ["E0", "E1", "E1-s", "E2", "E3"]);
    }

    #[test]
    fn command_serializes_snake_case_json_for_frontend() {
        let value = serde_json::to_value(engine_status()).unwrap();
        assert_eq!(value["product_name"], "ICT WorkBench");
        assert_eq!(value["registered_slots"], 37);
        assert_eq!(value["judgeable_slots"], 36);
        assert_eq!(value["evidence_grades"][2], "E1-s");
    }

    #[test]
    fn demand_preview_command_returns_real_core_parse() {
        let preview = parse_demand_preview("办公楼需要2台24个千兆电口接入交换机".to_string());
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
        let value = serde_json::to_value(parse_demand_preview(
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
        assert_eq!(value["network_egress_enabled"], false);
        assert_eq!(value["ask_max_questions"], 3);
        assert!(value["egress_allow"].as_array().is_some_and(|a| a.is_empty()));
        assert!(value["model_management_ui"]
            .as_str()
            .is_some_and(|x| x.contains("removed")));
    }

    #[test]
    fn library_command_reads_local_readonly_db() {
        let lib = library_snapshot();
        assert!(lib.available, "note={}", lib.note);
        assert_eq!(lib.total as usize, lib.skus.len());
        let value = serde_json::to_value(&lib).unwrap();
        assert!(value["skus"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(value["substitutions"].as_array().is_some_and(|a| !a.is_empty()));
    }

    #[test]
    fn plan_command_runs_core_tiers() {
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
        let preview = parse_demand_preview("交换机6台".to_string());
        assert_eq!(preview.status, "refused");
        assert!(preview.lines.is_empty());
        assert!(preview.error.as_deref().is_some_and(|e| !e.is_empty()));
    }
}

#[cfg(test)]
mod cross_binding_tests {
    #[test]
    fn cross_binding_probe_matches_core_version_and_digest_is_stable() {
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
