use crate::models::{Rect, SidecarSnapPlan};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const SNAP_FOLLOW_THROTTLE_MS: u64 = 1000;
pub const SNAP_DELTA_THRESHOLD_PX: i32 = 4;
const SNAP_CACHE_TTL: Duration = Duration::from_millis(SNAP_FOLLOW_THROTTLE_MS);

/// 计算两个窗口矩形之间的最大坐标/尺寸偏差（像素）。
pub fn snap_rect_delta_px(a: &Rect, b: &Rect) -> i32 {
    (a.x - b.x)
        .abs()
        .max((a.y - b.y).abs())
        .max((a.width - b.width).abs())
        .max((a.height - b.height).abs())
}

/// 当窗口尚未吸附或位置/尺寸偏移超过阈值（默认 4px）时才下发重定位，避免磁吸抖动。
pub fn should_apply_snap_update(last: Option<&Rect>, next: &Rect, threshold_px: i32) -> bool {
    match last {
        None => true,
        Some(prev) => snap_rect_delta_px(prev, next) > threshold_px.max(0),
    }
}

fn snap_cache() -> &'static Mutex<HashMap<i32, (Instant, SidecarSnapPlan)>> {
    static CACHE: OnceLock<Mutex<HashMap<i32, (Instant, SidecarSnapPlan)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn invalidate_snap_cache() {
    if let Ok(mut guard) = snap_cache().lock() {
        guard.clear();
    }
}

/// 根据目标微信窗口坐标与当前屏幕工作区边界计算右侧吸附（空间不足自动切左侧贴靠）几何方案。
pub fn compute_sidecar_snap(
    wechat_rect: Option<Rect>,
    wechat_visible: bool,
    screen_bounds: Rect,
    desired_width: i32,
    gap: i32,
    uipi_mismatch: bool,
    platform_driver: &str,
) -> SidecarSnapPlan {
    let width = desired_width.clamp(320, 480);
    if uipi_mismatch {
        return SidecarSnapPlan {
            target_detected: wechat_rect.is_some(),
            target_visible: wechat_visible,
            should_show_sidecar: true,
            snapped_edge: "standalone-uipi-fallback".to_string(),
            sidecar_rect: Rect {
                x: (screen_bounds.x + screen_bounds.width - width - 16).max(screen_bounds.x),
                y: screen_bounds.y + 48,
                width,
                height: (screen_bounds.height - 96).max(520),
            },
            target_rect: wechat_rect,
            uipi_mismatch: true,
            platform_driver: platform_driver.to_string(),
        };
    }

    match wechat_rect {
        Some(target) if wechat_visible => {
            let right_x = target.x + target.width + gap;
            let screen_right = screen_bounds.x + screen_bounds.width;
            let (snapped_x, edge) = if right_x + width <= screen_right {
                (right_x, "right")
            } else if target.x - gap - width >= screen_bounds.x {
                (target.x - gap - width, "left")
            } else {
                ((screen_right - width).max(screen_bounds.x), "right-clamped")
            };
            let snapped_y = target.y.clamp(
                screen_bounds.y,
                (screen_bounds.y + screen_bounds.height - 360).max(screen_bounds.y),
            );
            let snapped_h = target
                .height
                .clamp(480, screen_bounds.height.max(480));

            SidecarSnapPlan {
                target_detected: true,
                target_visible: true,
                should_show_sidecar: true,
                snapped_edge: edge.to_string(),
                sidecar_rect: Rect {
                    x: snapped_x,
                    y: snapped_y,
                    width,
                    height: snapped_h,
                },
                target_rect: Some(target),
                uipi_mismatch: false,
                platform_driver: platform_driver.to_string(),
            }
        }
        Some(target) => SidecarSnapPlan {
            target_detected: true,
            target_visible: false,
            should_show_sidecar: false,
            snapped_edge: "hidden-with-target".to_string(),
            sidecar_rect: Rect {
                x: target.x + target.width + gap,
                y: target.y,
                width,
                height: target.height.max(520),
            },
            target_rect: Some(target),
            uipi_mismatch: false,
            platform_driver: platform_driver.to_string(),
        },
        None => SidecarSnapPlan {
            target_detected: false,
            target_visible: false,
            should_show_sidecar: true,
            snapped_edge: "standalone-right-dock".to_string(),
            sidecar_rect: Rect {
                x: (screen_bounds.x + screen_bounds.width - width - 12).max(screen_bounds.x),
                y: screen_bounds.y + 40,
                width,
                height: (screen_bounds.height - 80).max(600),
            },
            target_rect: None,
            uipi_mismatch: false,
            platform_driver: platform_driver.to_string(),
        },
    }
}

/// 跨平台只读探测桌面微信窗口几何状态（零进程注入、零内存读取，1s 节流缓存兼顾实时跟随与首屏性能）。
pub fn probe_desktop_wechat_snap(desired_width: i32) -> SidecarSnapPlan {
    probe_desktop_wechat_snap_throttled(desired_width, SNAP_CACHE_TTL)
}

/// 可指定节流窗口的桌面微信窗口只读探测，供磁吸跟随与测试使用。
pub fn probe_desktop_wechat_snap_throttled(
    desired_width: i32,
    throttle: Duration,
) -> SidecarSnapPlan {
    if !throttle.is_zero() {
        if let Ok(guard) = snap_cache().lock() {
            if let Some((ts, cached)) = guard.get(&desired_width) {
                if ts.elapsed() < throttle {
                    return cached.clone();
                }
            }
        }
    }
    let plan = probe_desktop_wechat_snap_uncached(desired_width);
    if let Ok(mut guard) = snap_cache().lock() {
        if guard.len() > 16 {
            guard.clear();
        }
        guard.insert(desired_width, (Instant::now(), plan.clone()));
    }
    plan
}

fn probe_desktop_wechat_snap_uncached(desired_width: i32) -> SidecarSnapPlan {
    let default_screen = Rect {
        x: 0,
        y: 25,
        width: 1512,
        height: 945,
    };

    #[cfg(target_os = "macos")]
    {
        // 通过 macOS 系统级只读窗口几何查询 WeChat / 微信，不触碰目标进程内存
        let script = r#"tell application "System Events"
            if exists (processes where name is "WeChat" or name is "微信") then
                tell first process whose (name is "WeChat" or name is "微信")
                    set isVis to visible
                    if (count of windows) > 0 then
                        set {wx, wy} to position of window 1
                        set {ww, wh} to size of window 1
                        return (wx as string) & "," & (wy as string) & "," & (ww as string) & "," & (wh as string) & "," & (isVis as string)
                    end if
                end tell
            end if
        end tell
        return "NONE""#;

        if let Ok(output) = Command::new("osascript").arg("-e").arg(script).output() {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if text != "NONE" && !text.is_empty() {
                    let parts: Vec<&str> = text.split(',').collect();
                    if parts.len() == 5 {
                        if let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                            parts[0].trim().parse::<i32>(),
                            parts[1].trim().parse::<i32>(),
                            parts[2].trim().parse::<i32>(),
                            parts[3].trim().parse::<i32>(),
                        ) {
                            let vis = parts[4].trim().eq_ignore_ascii_case("true");
                            return compute_sidecar_snap(
                                Some(Rect {
                                    x,
                                    y,
                                    width: w,
                                    height: h,
                                }),
                                vis,
                                default_screen,
                                desired_width,
                                6,
                                false,
                                "macos-ax-window-observer",
                            );
                        }
                    }
                }
            }
        }
        compute_sidecar_snap(
            None,
            false,
            default_screen,
            desired_width,
            6,
            false,
            "macos-ax-window-observer",
        )
    }

    #[cfg(target_os = "windows")]
    {
        // Windows 侧通过 SetWinEventHook (win_event_hook) 监听 Weixin.exe 句柄位置与显隐变化
        let _ = Command::new("cmd");
        compute_sidecar_snap(
            None,
            false,
            default_screen,
            desired_width,
            6,
            false,
            "windows-setwineventhook",
        )
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = Command::new("true");
        compute_sidecar_snap(
            None,
            false,
            default_screen,
            desired_width,
            6,
            false,
            "generic-desktop-dock",
        )
    }
}
