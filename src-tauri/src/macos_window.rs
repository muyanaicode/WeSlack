use std::ffi::{c_void, CStr};
use std::os::raw::{c_char, c_int};
use std::sync::OnceLock;
use tauri::{AppHandle, Manager};
use weslack_core::models::{Rect, SidecarSnapPlan};
use weslack_core::window_tracker::compute_sidecar_snap_adaptive;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct WeSlackMacWindowProbe {
    detected: c_int,
    onscreen: c_int,
    wx: c_int,
    wy: c_int,
    ww: c_int,
    wh: c_int,
    sx: c_int,
    sy: c_int,
    sw: c_int,
    sh: c_int,
    wechat_frontmost: c_int,
    weslack_frontmost: c_int,
    title: [c_char; 256],
}

impl Default for WeSlackMacWindowProbe {
    fn default() -> Self {
        Self {
            detected: 0,
            onscreen: 0,
            wx: 0,
            wy: 0,
            ww: 0,
            wh: 0,
            sx: 0,
            sy: 33,
            sw: 1470,
            sh: 923,
            wechat_frontmost: 0,
            weslack_frontmost: 0,
            title: [0; 256],
        }
    }
}

#[derive(Debug, Clone)]
pub struct NativeWeChatProbe {
    pub plan: SidecarSnapPlan,
    pub wechat_frontmost: bool,
    pub weslack_frontmost: bool,
}

static FRONTMOST_APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

#[cfg(target_os = "macos")]
extern "C" {
    fn weslack_macos_window_observer_init(cb: extern "C" fn(c_int, c_int));
    fn weslack_macos_probe_wechat_window(out: *mut WeSlackMacWindowProbe);
    fn weslack_macos_get_primary_visible_rect(
        x: *mut c_int,
        y: *mut c_int,
        w: *mut c_int,
        h: *mut c_int,
    );
    fn weslack_macos_activate_wechat() -> c_int;
    fn weslack_macos_order_front_no_activate(ns_window_ptr: *mut c_void);
}

#[cfg(target_os = "macos")]
extern "C" fn handle_frontmost_changed(wechat_frontmost: c_int, weslack_frontmost: c_int) {
    let Some(app) = FRONTMOST_APP_HANDLE.get() else {
        return;
    };
    let should_float = wechat_frontmost != 0 || weslack_frontmost != 0;
    let is_magnetic = app
        .try_state::<crate::SidecarAppState>()
        .map(|s| s.is_magnetic_snap_active())
        .unwrap_or(false);
    if !is_magnetic {
        return;
    }
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.set_always_on_top(should_float);
    if wechat_frontmost != 0 {
        // 切回微信时让 WeSlack 紧贴浮现在微信身旁，但不抢走微信输入框焦点
        order_window_front_no_activate(&window);
    }
}

pub fn init(app: AppHandle) {
    let _ = FRONTMOST_APP_HANDLE.set(app);
    #[cfg(target_os = "macos")]
    unsafe {
        weslack_macos_window_observer_init(handle_frontmost_changed);
    }
    weslack_core::window_tracker::register_native_wechat_probe(probe_for_core);
}

pub fn probe_for_core(desired_width: i32) -> SidecarSnapPlan {
    probe_wechat_window(desired_width).plan
}

pub fn probe_wechat_window(desired_width: i32) -> NativeWeChatProbe {
    #[cfg(target_os = "macos")]
    {
        let mut raw = WeSlackMacWindowProbe::default();
        unsafe {
            weslack_macos_probe_wechat_window(&mut raw);
        }
        let screen = Rect {
            x: raw.sx,
            y: raw.sy,
            width: raw.sw.max(800),
            height: raw.sh.max(600),
        };
        let target_rect = if raw.detected != 0 {
            Some(Rect {
                x: raw.wx,
                y: raw.wy,
                width: raw.ww,
                height: raw.wh,
            })
        } else {
            None
        };
        let target_title = if raw.title[0] != 0 {
            let s = unsafe { CStr::from_ptr(raw.title.as_ptr()) }
                .to_string_lossy()
                .trim()
                .to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        } else {
            None
        };
        let wechat_frontmost = raw.wechat_frontmost != 0;
        let weslack_frontmost = raw.weslack_frontmost != 0;
        let mut plan = compute_sidecar_snap_adaptive(
            target_rect,
            raw.onscreen != 0 || wechat_frontmost,
            screen,
            desired_width,
            380,
            4,
            true,
            "macos-cg-window-observer",
        );
        plan.target_title = target_title;
        plan.wechat_frontmost = wechat_frontmost;
        NativeWeChatProbe {
            plan,
            wechat_frontmost,
            weslack_frontmost,
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let plan = weslack_core::window_tracker::compute_sidecar_snap_adaptive(
            None,
            false,
            Rect {
                x: 0,
                y: 25,
                width: 1512,
                height: 945,
            },
            desired_width,
            380,
            4,
            true,
            "generic-desktop-dock",
        );
        NativeWeChatProbe {
            plan,
            wechat_frontmost: false,
            weslack_frontmost: false,
        }
    }
}

pub fn primary_visible_rect() -> Rect {
    #[cfg(target_os = "macos")]
    {
        let (mut x, mut y, mut w, mut h) = (0, 33, 1470, 923);
        unsafe {
            weslack_macos_get_primary_visible_rect(&mut x, &mut y, &mut w, &mut h);
        }
        Rect {
            x,
            y,
            width: w.max(800),
            height: h.max(600),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Rect {
            x: 0,
            y: 25,
            width: 1470,
            height: 923,
        }
    }
}

pub fn activate_wechat_app() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        weslack_macos_activate_wechat() != 0
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn order_window_front_no_activate(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        // 通过 owned WebviewWindow 切回主线程，确保同步调用期间 NSWindow 生命周期由 Rust 句柄持有
        let win = window.clone();
        let _ = window.run_on_main_thread(move || {
            if let Ok(ptr) = win.ns_window() {
                unsafe {
                    weslack_macos_order_front_no_activate(ptr);
                }
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
    }
}
