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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![engine_status, parse_demand_preview])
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
    fn demand_preview_refusal_has_no_lines() {
        let preview = parse_demand_preview("交换机6台".to_string());
        assert_eq!(preview.status, "refused");
        assert!(preview.lines.is_empty());
        assert!(preview.error.as_deref().is_some_and(|e| !e.is_empty()));
    }
}
