//! Tauri 命令层：只做透传，业务状态由 `ictwb-ffi` / core 计算；
//! 与 SwiftUI 壳调用同一个 `engine_status()`，本层不写任何规则。

use ictwb_ffi as core_ffi;

#[tauri::command]
fn engine_status() -> core_ffi::EngineStatus {
    core_ffi::engine_status()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![engine_status])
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
}