use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter, Manager};

static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

#[cfg(target_os = "macos")]
extern "C" {
    fn weslack_macos_notify_init(cb: extern "C" fn(*const c_char));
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
extern "C" fn handle_notification_click(raw_item_id: *const c_char) {
    let item_id = if raw_item_id.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(raw_item_id) }
            .to_string_lossy()
            .into_owned()
    };
    if let Some(app) = APP_HANDLE.get() {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        let _ = app.emit(
            "weslack://focus-proactive",
            serde_json::json!({ "item_id": item_id }),
        );
    }
}

pub fn init(app: AppHandle) {
    let _ = APP_HANDLE.set(app);
    #[cfg(target_os = "macos")]
    unsafe {
        weslack_macos_notify_init(handle_notification_click);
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
