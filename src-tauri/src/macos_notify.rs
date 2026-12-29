use serde_json::json;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::path::PathBuf;
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter, Manager};

static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
static DB_PATH: OnceLock<PathBuf> = OnceLock::new();

#[cfg(target_os = "macos")]
extern "C" {
    fn weslack_macos_notify_init(cb: extern "C" fn(*const c_char, *const c_char));
    fn weslack_macos_notify_post(
        identifier: *const c_char,
        title: *const c_char,
        subtitle: *const c_char,
        body: *const c_char,
        item_id: *const c_char,
    );
    fn weslack_macos_set_dock_badge(count: c_int);
}

#[cfg(target_os = "macos")]
fn focus_and_emit(app: &AppHandle, item_id: &str) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    let _ = app.emit("weslack://focus-proactive", json!({ "item_id": item_id }));
}

#[cfg(target_os = "macos")]
extern "C" fn handle_notification_action(raw_action: *const c_char, raw_item_id: *const c_char) {
    let action = if raw_action.is_null() {
        "open".to_string()
    } else {
        unsafe { CStr::from_ptr(raw_action) }
            .to_string_lossy()
            .into_owned()
    };
    let item_id = if raw_item_id.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(raw_item_id) }
            .to_string_lossy()
            .into_owned()
    };

    let Some(app) = APP_HANDLE.get().cloned() else {
        return;
    };

    match action.as_str() {
        "copy_reply" => {
            let Some(db_path) = DB_PATH.get().cloned() else {
                focus_and_emit(&app, &item_id);
                return;
            };
            std::thread::spawn(move || {
                let resolved = weslack_core::storage::HybridStore::open_pooled(&db_path)
                    .ok()
                    .and_then(|store| {
                        let items = store.list_proactive_items(None, false, 120).ok()?;
                        let found = items.into_iter().find(|it| it.item_id == item_id)?;
                        let mut reply = found.suggested_reply.trim().to_string();
                        if reply.is_empty() && !found.session_id.trim().is_empty() {
                            if let Ok(Some(draft)) = weslack_core::ops_engine::get_session_draft(
                                store.raw_conn(),
                                &found.session_id,
                            ) {
                                reply = draft.draft_text.trim().to_string();
                            }
                        }
                        if reply.is_empty() {
                            None
                        } else {
                            Some((found.session_id, reply))
                        }
                    });
                if let Some((sid, reply)) = resolved {
                    // 严守红线 #1：仅复制建议回复并唤起微信窗口，绝对零模拟按键
                    let _ = weslack_core::handoff::stage_agent_handoff_multi(
                        Some(&db_path),
                        Some(&sid),
                        "copy_reply",
                        Some(&reply),
                        &[],
                        true,
                    );
                } else {
                    let app_focus = app.clone();
                    let id_focus = item_id.clone();
                    let _ = app.run_on_main_thread(move || {
                        focus_and_emit(&app_focus, &id_focus);
                    });
                }
            });
        }
        "snooze_30m" | "done" => {
            let Some(db_path) = DB_PATH.get().cloned() else {
                return;
            };
            let rpc_params = if action == "snooze_30m" {
                json!({ "item_id": item_id, "action": "snooze", "snooze_minutes": 30 })
            } else {
                json!({ "item_id": item_id, "action": "done" })
            };
            std::thread::spawn(move || {
                let _ = weslack_core::rpc::dispatch_rpc(&db_path, "act_proactive_item", &rpc_params);
                if let Ok(store) = weslack_core::storage::HybridStore::open_pooled(&db_path) {
                    let (_, pending_total) = store.open_proactive_counts().unwrap_or((0, 0));
                    let rev = store.current_proactive_rev().unwrap_or(0);
                    set_dock_badge(pending_total);
                    let _ = app.emit(
                        "weslack://proactive-delta",
                        json!({ "proactive_rev": rev, "pending_total": pending_total }),
                    );
                    if let Some(tray) = app.tray_by_id("weslack-tray") {
                        let title = if pending_total > 0 {
                            format!("{}", pending_total.min(99))
                        } else {
                            String::new()
                        };
                        let _ = tray.set_title(Some(title));
                    }
                }
            });
        }
        _ => {
            focus_and_emit(&app, &item_id);
        }
    }
}

pub fn init(app: AppHandle, db_path: PathBuf) {
    let _ = APP_HANDLE.set(app);
    let _ = DB_PATH.set(db_path);
    #[cfg(target_os = "macos")]
    unsafe {
        weslack_macos_notify_init(handle_notification_action);
    }
}

pub fn post_notification(identifier: &str, title: &str, subtitle: &str, body: &str, item_id: &str) {
    #[cfg(target_os = "macos")]
    {
        let Ok(c_id) = CString::new(identifier) else { return };
        let Ok(c_title) = CString::new(title) else { return };
        let Ok(c_sub) = CString::new(subtitle) else { return };
        let Ok(c_body) = CString::new(body) else { return };
        let Ok(c_item) = CString::new(item_id) else { return };
        unsafe {
            weslack_macos_notify_post(
                c_id.as_ptr(),
                c_title.as_ptr(),
                c_sub.as_ptr(),
                c_body.as_ptr(),
                c_item.as_ptr(),
            );
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (identifier, title, subtitle, body, item_id);
    }
}

pub fn set_dock_badge(count: usize) {
    #[cfg(target_os = "macos")]
    unsafe {
        weslack_macos_set_dock_badge(count.min(999) as c_int);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = count;
    }
}
