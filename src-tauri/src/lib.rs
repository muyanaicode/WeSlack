use serde_json::Value;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{LogicalPosition, LogicalSize, Manager, State, WebviewWindow};
use weslack_core::models::SidecarSnapPlan;
use weslack_core::rpc::dispatch_rpc;
use weslack_core::window_tracker::probe_desktop_wechat_snap;

pub struct SidecarAppState {
    pub db_path: Mutex<PathBuf>,
}

#[tauri::command]
fn weslack_rpc(state: State<'_, SidecarAppState>, method: String, params: Value) -> Value {
    let db_path = state
        .db_path
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| PathBuf::from(".weslack-data/weslack.db"));
    dispatch_rpc(&db_path, &method, &params)
}

#[tauri::command]
fn sync_sidecar_bounds(window: WebviewWindow, desired_width: Option<i32>) -> SidecarSnapPlan {
    let plan = probe_desktop_wechat_snap(desired_width.unwrap_or(390));
    if plan.target_detected {
        if plan.should_show_sidecar {
            let _ = window.set_position(LogicalPosition::new(
                plan.sidecar_rect.x as f64,
                plan.sidecar_rect.y as f64,
            ));
            let _ = window.set_size(LogicalSize::new(
                plan.sidecar_rect.width as f64,
                plan.sidecar_rect.height as f64,
            ));
            let _ = window.show();
        } else {
            let _ = window.hide();
        }
    }
    plan
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| PathBuf::from(".weslack-data"));
            let _ = weslack_core::security::ensure_secure_data_dir(&app_data_dir);
            let db_path = app_data_dir.join("weslack.db");
            app.manage(SidecarAppState {
                db_path: Mutex::new(db_path),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![weslack_rpc, sync_sidecar_bounds])
        .run(tauri::generate_context!())
        .expect("error while running WeSlack Tauri sidecar application");
}
