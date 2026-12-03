//! Tauri 命令层：只做参数透传，逻辑在 `spike-core`（与 UniFFI 端共享同一算法）。

use spike_core::{self as core, DemandItem};

#[tauri::command]
fn generate_demands(count: u32) -> Vec<DemandItem> {
    core::generate_demands(count)
}

#[tauri::command]
fn echo_demands(items: Vec<DemandItem>) -> Vec<DemandItem> {
    core::echo_demands(items)
}

#[tauri::command]
fn checksum(items: Vec<DemandItem>) -> String {
    core::checksum(items)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            generate_demands,
            echo_demands,
            checksum
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_share_the_same_known_vectors() {
        assert_eq!(checksum(generate_demands(3)), "9214d2dcb76e0f57");
        assert_eq!(checksum(generate_demands(200)), "cd976587c3260af8");
    }

    #[test]
    fn echo_command_is_identity() {
        let items = generate_demands(200);
        assert_eq!(echo_demands(items.clone()), items);
    }
}
