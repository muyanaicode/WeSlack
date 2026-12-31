mod macos_notify;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewWindow, WindowEvent};
use weslack_core::daemon::{
    run_daemon_tick, spawn_background_daemon_with_notifications, BackgroundDaemonHandle,
};
use weslack_core::models::{Rect, SidecarSnapPlan};
use weslack_core::proactive::NotificationPayload;
use weslack_core::rpc::dispatch_rpc;
use weslack_core::window_tracker::{
    probe_desktop_wechat_snap, should_apply_snap_update, SNAP_DELTA_THRESHOLD_PX,
};

pub struct SidecarAppState {
    pub db_path: Mutex<PathBuf>,
    pub daemon_handle: Mutex<Option<BackgroundDaemonHandle>>,
    pub last_snapped_rect: Mutex<Option<Rect>>,
}

#[tauri::command]
async fn weslack_rpc(
    state: State<'_, SidecarAppState>,
    method: String,
    params: Value,
) -> Result<Value, String> {
    let db_path = state
        .db_path
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| PathBuf::from(".weslack-data/weslack.db"));
    match tauri::async_runtime::spawn_blocking(move || dispatch_rpc(&db_path, &method, &params)).await {
        Ok(val) => Ok(val),
        Err(e) => Ok(json!({
            "ok": false,
            "error": {
                "error_code": "ERR_STORAGE_IO",
                "message": format!("后台任务执行中断: {e}"),
                "hint": "请重试当前操作。"
            }
        })),
    }
}

#[tauri::command]
async fn sync_sidecar_bounds(
    state: State<'_, SidecarAppState>,
    window: WebviewWindow,
    desired_width: Option<i32>,
    force: Option<bool>,
) -> Result<SidecarSnapPlan, String> {
    let width = desired_width.unwrap_or(440);
    let force_apply = force.unwrap_or(false);
    let plan = tauri::async_runtime::spawn_blocking(move || probe_desktop_wechat_snap(width))
        .await
        .unwrap_or_else(|_| weslack_core::window_tracker::compute_sidecar_snap(
            None,
            false,
            Rect { x: 0, y: 25, width: 1512, height: 945 },
            width,
            6,
            false,
            "macos-ax-window-observer",
        ));
    if plan.target_detected {
        let last_rect = {
            let lock_res = state.last_snapped_rect.lock();
            lock_res.ok().and_then(|g| *g)
        };
        let should_move = force_apply
            || should_apply_snap_update(
                last_rect.as_ref(),
                &plan.sidecar_rect,
                SNAP_DELTA_THRESHOLD_PX,
            );
        if should_move {
            {
                let lock_res = state.last_snapped_rect.lock();
                if let Ok(mut guard) = lock_res {
                    *guard = Some(plan.sidecar_rect);
                }
            }
            let win = window.clone();
            let rect = plan.sidecar_rect;
            let show = plan.should_show_sidecar;
            let _ = window.run_on_main_thread(move || {
                if show {
                    let _ = win.set_position(LogicalPosition::new(rect.x as f64, rect.y as f64));
                    let _ = win.set_size(LogicalSize::new(rect.width as f64, rect.height as f64));
                    let _ = win.show();
                } else {
                    let _ = win.hide();
                }
            });
        }
    }
    Ok(plan)
}

#[tauri::command]
fn focus_main_window(app: tauri::AppHandle) {
    show_main_window(&app);
}

#[tauri::command]
async fn pick_directory(
    title: String,
    default_dir: Option<String>,
) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let prompt = {
            let t = title.trim();
            if t.is_empty() {
                "请选择文件夹".to_string()
            } else {
                t.to_string()
            }
        };
        let resolved_default: Option<String> = default_dir.and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let fallback_base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
            let resolved =
                weslack_core::agent_acp::resolve_canonical_safe_path(std::path::Path::new(trimmed), &fallback_base);
            if resolved.is_dir() {
                Some(resolved.to_string_lossy().to_string())
            } else {
                None
            }
        });
        tauri::async_runtime::spawn_blocking(move || {
            let output = if let Some(def_path) = resolved_default {
                std::process::Command::new("osascript")
                    .args([
                        "-e",
                        "on run argv",
                        "-e",
                        "try",
                        "-e",
                        "POSIX path of (choose folder with prompt (item 1 of argv) default location (POSIX file (item 2 of argv)))",
                        "-e",
                        "on error number -128",
                        "-e",
                        "return \"\"",
                        "-e",
                        "end try",
                        "-e",
                        "end run",
                        "--",
                        &prompt,
                        &def_path,
                    ])
                    .output()
            } else {
                std::process::Command::new("osascript")
                    .args([
                        "-e",
                        "on run argv",
                        "-e",
                        "try",
                        "-e",
                        "POSIX path of (choose folder with prompt (item 1 of argv))",
                        "-e",
                        "on error number -128",
                        "-e",
                        "return \"\"",
                        "-e",
                        "end try",
                        "-e",
                        "end run",
                        "--",
                        &prompt,
                    ])
                    .output()
            }
            .map_err(|e| format!("无法打开系统文件夹选择窗口：{e}"))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                if stderr.contains("-128") {
                    return Ok(None);
                }
                return Err(format!("打开文件夹选择窗口失败：{}", stderr.trim()));
            }
            let picked = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if picked.is_empty() {
                return Ok(None);
            }
            let cleaned = if picked.len() > 1 {
                picked.trim_end_matches('/').to_string()
            } else {
                picked
            };
            Ok(Some(cleaned))
        })
        .await
        .map_err(|e| format!("文件夹选择任务中断：{e}"))?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (title, default_dir);
        Err("当前系统暂不支持原生文件夹选择器，请直接输入文件夹路径。".to_string())
    }
}

#[tauri::command]
async fn pick_deliverable_file(title: String) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let prompt = {
            let t = title.trim();
            if t.is_empty() {
                "请选择需要加水印的图片或 PDF 文件".to_string()
            } else {
                t.to_string()
            }
        };
        tauri::async_runtime::spawn_blocking(move || {
            let output = std::process::Command::new("osascript")
                .args([
                    "-e",
                    "on run argv",
                    "-e",
                    "try",
                    "-e",
                    "POSIX path of (choose file with prompt (item 1 of argv) of type {\"public.png\", \"public.jpeg\", \"org.webmproject.webp\", \"com.adobe.pdf\"})",
                    "-e",
                    "on error number -128",
                    "-e",
                    "return \"\"",
                    "-e",
                    "end try",
                    "-e",
                    "end run",
                    "--",
                    &prompt,
                ])
                .output()
                .map_err(|e| format!("无法打开系统文件选择窗口：{e}"))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                if stderr.contains("-128") {
                    return Ok(None);
                }
                return Err(format!("打开文件选择窗口失败：{}", stderr.trim()));
            }
            let picked = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if picked.is_empty() {
                Ok(None)
            } else {
                Ok(Some(picked))
            }
        })
        .await
        .map_err(|e| format!("文件选择任务中断：{e}"))?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = title;
        Err("当前系统暂不支持原生文件选择器，请直接粘贴文件路径。".to_string())
    }
}

#[tauri::command]
async fn pick_xlsx_template_file(title: Option<String>) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let prompt = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("请选择公司报价模板或客户 Excel 询价表（只读，绝不改动原件）")
            .to_string();
        tauri::async_runtime::spawn_blocking(move || {
            let output = std::process::Command::new("/usr/bin/osascript")
                .args([
                    "-e",
                    "on run argv",
                    "-e",
                    "try",
                    "-e",
                    "POSIX path of (choose file with prompt (item 1 of argv) of type {\"xlsx\", \"org.openxmlformats.spreadsheetml.sheet\"})",
                    "-e",
                    "on error number -128",
                    "-e",
                    "return \"\"",
                    "-e",
                    "end try",
                    "-e",
                    "end run",
                    "--",
                    &prompt,
                ])
                .output()
                .map_err(|e| format!("无法打开系统 Excel 模板选择窗口：{e}"))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                if stderr.contains("-128") {
                    return Ok(None);
                }
                return Err(format!("打开 Excel 模板选择窗口失败：{}", stderr.trim()));
            }
            let picked = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if picked.is_empty() {
                Ok(None)
            } else {
                Ok(Some(picked))
            }
        })
        .await
        .map_err(|e| format!("Excel 模板选择任务中断：{e}"))?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = title;
        Err("当前系统暂不支持原生文件选择器，请直接粘贴 .xlsx 模板文件路径。".to_string())
    }
}

#[tauri::command]
async fn reveal_in_finder(
    state: State<'_, SidecarAppState>,
    path: String,
    open_file: Option<bool>,
) -> Result<(), String> {
    let db_path = state
        .db_path
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| PathBuf::from(".weslack-data/weslack.db"));
    let open_direct = open_file.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let configured_export = weslack_core::storage::HybridStore::open_pooled(&db_path)
            .ok()
            .and_then(|s| s.load_settings().ok())
            .map(|cfg| cfg.export_output_dir);
        #[cfg(target_os = "macos")]
        {
            weslack_core::sales_deliverables::reveal_validated_export_path_native(
                &path,
                configured_export.as_deref(),
                open_direct,
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (path, configured_export, open_direct);
            Err("当前系统暂不支持直接唤起访达。".to_string())
        }
    })
    .await
    .map_err(|e| format!("打开访达任务中断：{e}"))?
}

fn deliver_native_notifications(app: &tauri::AppHandle, notifications: &[NotificationPayload]) {
    if notifications.is_empty() {
        return;
    }
    let _ = app.emit("weslack://proactive-notifications", json!(notifications));
    for (idx, note) in notifications.iter().enumerate() {
        let primary_item_id = note
            .item_ids
            .first()
            .map(String::as_str)
            .unwrap_or("");
        let req_id = if !primary_item_id.is_empty() {
            format!("weslack-{}", primary_item_id)
        } else {
            format!(
                "weslack-{}-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                idx
            )
        };
        macos_notify::post_notification(
            &req_id,
            &note.title,
            &note.subtitle,
            &note.body,
            primary_item_id,
        );
    }
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn enrich_gui_process_path() {
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return;
    }
    let current = std::env::var("PATH").unwrap_or_default();
    let extras = [
        format!("{}/.local/bin", home),
        format!("{}/.kimi-code/bin", home),
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
    ];
    let mut parts: Vec<String> = Vec::new();
    for p in extras {
        if !current.split(':').any(|seg| seg == p) {
            parts.push(p);
        }
    }
    if !parts.is_empty() {
        if !current.is_empty() {
            parts.push(current);
        }
        std::env::set_var("PATH", parts.join(":"));
    }
}

fn resolve_desktop_db_path(app: &tauri::App) -> PathBuf {
    if let Ok(explicit) = std::env::var("WESLACK_DB_PATH") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let db_path = PathBuf::from(trimmed);
            if let Some(parent) = db_path.parent() {
                let _ = weslack_core::security::ensure_secure_data_dir(parent);
            }
            return db_path;
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let workspace_db = PathBuf::from(&home).join("WeSlack/.weslack-data/weslack.db");
        if workspace_db.exists() {
            if let Some(parent) = workspace_db.parent() {
                let _ = weslack_core::security::ensure_secure_data_dir(parent);
            }
            return workspace_db;
        }
    }
    let app_data_dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from(".weslack-data"));
    let _ = weslack_core::security::ensure_secure_data_dir(&app_data_dir);
    app_data_dir.join("weslack.db")
}

fn update_tray_badge(app: &tauri::AppHandle, pending_pulse: usize) {
    let calm_count = pending_pulse.min(9);
    if let Some(tray) = app.tray_by_id("weslack-tray") {
        let tip = if calm_count > 0 {
            format!("WeSlack 分身在线 · 今日 {} 件待拍板", calm_count)
        } else {
            "WeSlack 分身在线 · 静默值守中".to_string()
        };
        let _ = tray.set_tooltip(Some(tip));
        #[cfg(target_os = "macos")]
        {
            let title = if calm_count > 0 {
                format!("{}", calm_count)
            } else {
                String::new()
            };
            let _ = tray.set_title(Some(title));
        }
    }
}

pub fn run() {
    enrich_gui_process_path();
    tauri::Builder::default()
        .setup(|app| {
            let db_path = resolve_desktop_db_path(app);
            macos_notify::init(app.handle().clone(), db_path.clone());

            // 启动后台常驻守护线程：文件指纹静默防抖感知 + 15 秒墙钟提醒调度 + 原生 WeSlack 通知与实时前端推送
            let delta_handle = app.handle().clone();
            let badge_db_path = db_path.clone();
            let daemon = spawn_background_daemon_with_notifications(
                db_path.clone(),
                move |proactive_rev, _raw_pending_total, notifications| {
                    let calm_pulse_count =
                        weslack_core::personal_brain::personal_pulse_badge_count(&badge_db_path);
                    let _ = delta_handle.emit(
                        "weslack://proactive-delta",
                        json!({ "proactive_rev": proactive_rev, "pending_total": calm_pulse_count }),
                    );
                    macos_notify::set_dock_badge(calm_pulse_count);
                    deliver_native_notifications(&delta_handle, notifications);
                    update_tray_badge(&delta_handle, calm_pulse_count);
                },
            );

            app.manage(SidecarAppState {
                db_path: Mutex::new(db_path.clone()),
                daemon_handle: Mutex::new(Some(daemon)),
                last_snapped_rect: Mutex::new(None),
            });

            // 构建系统托盘 / macOS 菜单栏常驻图标、实时待拍板数字与快捷菜单
            let show_item = MenuItemBuilder::with_id("tray_show", "打开 WeSlack 工作台").build(app)?;
            let brief_item = MenuItemBuilder::with_id("tray_brief", "查看今日分身简报").build(app)?;
            let patrol_item = MenuItemBuilder::with_id("tray_patrol", "立即巡检新消息与提醒").build(app)?;
            let quit_item = MenuItemBuilder::with_id("tray_quit", "彻底退出 WeSlack").build(app)?;
            let tray_menu = MenuBuilder::new(app)
                .items(&[&show_item, &brief_item, &patrol_item, &quit_item])
                .build()?;

            let mut tray_builder = TrayIconBuilder::with_id("weslack-tray")
                .tooltip("WeSlack 常驻守护中")
                .menu(&tray_menu)
                .on_menu_event(move |app_handle, event| match event.id().as_ref() {
                    "tray_show" => show_main_window(app_handle),
                    "tray_brief" => {
                        show_main_window(app_handle);
                        let _ = app_handle.emit("weslack://open-brief", json!({ "source": "tray" }));
                    }
                    "tray_patrol" => {
                        let app_bg = app_handle.clone();
                        let target_db = app_handle
                            .try_state::<SidecarAppState>()
                            .and_then(|s| s.db_path.lock().ok().map(|g| g.clone()))
                            .unwrap_or_else(|| PathBuf::from(".weslack-data/weslack.db"));
                        std::thread::spawn(move || {
                            let now_ts = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs() as i64)
                                .unwrap_or(0);
                            if let Ok(report) = run_daemon_tick(&target_db, now_ts, true, true) {
                                let calm_pulse_count =
                                    weslack_core::personal_brain::personal_pulse_badge_count(&target_db);
                                let _ = app_bg.emit(
                                    "weslack://proactive-delta",
                                    json!({
                                        "proactive_rev": report.proactive_rev,
                                        "pending_total": calm_pulse_count
                                    }),
                                );
                                macos_notify::set_dock_badge(calm_pulse_count);
                                update_tray_badge(&app_bg, calm_pulse_count);
                                deliver_native_notifications(&app_bg, &report.notifications);
                            }
                            let app_show = app_bg.clone();
                            let _ = app_bg.run_on_main_thread(move || {
                                show_main_window(&app_show);
                            });
                        });
                    }
                    "tray_quit" => {
                        if let Some(state) = app_handle.try_state::<SidecarAppState>() {
                            if let Ok(mut guard) = state.daemon_handle.lock() {
                                if let Some(mut handle) = guard.take() {
                                    handle.stop();
                                }
                            }
                        }
                        app_handle.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            // 关窗隐藏至菜单栏/系统托盘，保持后台常驻守护与定时提醒不断线
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            weslack_rpc,
            sync_sidecar_bounds,
            focus_main_window,
            pick_directory,
            pick_deliverable_file,
            pick_xlsx_template_file,
            reveal_in_finder
        ])
        .run(tauri::generate_context!())
        .expect("error while running WeSlack Tauri sidecar application");
}
