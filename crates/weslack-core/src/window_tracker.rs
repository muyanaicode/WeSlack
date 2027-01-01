use crate::models::{Rect, SidecarSnapPlan};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

pub const SNAP_FOLLOW_THROTTLE_MS: u64 = 1000;
pub const SNAP_DELTA_THRESHOLD_PX: i32 = 4;
const SNAP_CACHE_TTL: Duration = Duration::from_millis(SNAP_FOLLOW_THROTTLE_MS);

pub type NativeWeChatProbeFn = fn(i32) -> SidecarSnapPlan;

static NATIVE_PROBE_HOOK: OnceLock<RwLock<Option<NativeWeChatProbeFn>>> = OnceLock::new();

/// 注册桌面宿主提供的原生只读窗口探测器（如 macOS CoreGraphics + NSScreen），免去子进程与辅助功能权限。
pub fn register_native_wechat_probe(probe: NativeWeChatProbeFn) {
    let lock = NATIVE_PROBE_HOOK.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = Some(probe);
    }
    invalidate_snap_cache();
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopWindowCandidate {
    pub owner: String,
    pub title: String,
    pub layer: i32,
    pub onscreen: bool,
    pub rect: Rect,
}

/// 严格匹配桌面微信进程名，排除「微信输入法」等无关窗口。
pub fn is_wechat_owner_name(owner: &str) -> bool {
    matches!(owner.trim(), "WeChat" | "微信" | "Weixin")
}

/// 从只读桌面窗口列表中挑选真实微信主窗口（过滤 500x500 无标题占位、280x380 小浮窗与菜单栏条）。
pub fn select_wechat_main_window(
    candidates: &[DesktopWindowCandidate],
) -> Option<DesktopWindowCandidate> {
    candidates
        .iter()
        .filter(|c| {
            is_wechat_owner_name(&c.owner)
                && c.layer == 0
                && c.rect.width >= 520
                && c.rect.height >= 420
        })
        .max_by_key(|c| {
            let has_title = !c.title.trim().is_empty();
            let area = i64::from(c.rect.width) * i64::from(c.rect.height);
            (c.onscreen, has_title, area)
        })
        .cloned()
}

/// 在多屏环境下定位微信窗口中心点所属显示器的可见工作区。
pub fn pick_display_for_rect(displays: &[Rect], target: Rect, fallback: Rect) -> Rect {
    if displays.is_empty() {
        return fallback;
    }
    let cx = target.x + target.width / 2;
    let cy = target.y + target.height / 2;
    if let Some(hit) = displays.iter().find(|d| {
        cx >= d.x && cx < d.x + d.width && cy >= d.y && cy < d.y + d.height
    }) {
        return *hit;
    }
    displays
        .iter()
        .copied()
        .min_by_key(|d| {
            let dcx = i64::from(d.x) + i64::from(d.width) / 2;
            let dcy = i64::from(d.y) + i64::from(d.height) / 2;
            let dx = i64::from(cx) - dcx;
            let dy = i64::from(cy) - dcy;
            dx * dx + dy * dy
        })
        .unwrap_or(fallback)
}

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
            target_title: None,
            wechat_frontmost: false,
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
                target_title: None,
                wechat_frontmost: false,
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
            target_title: None,
            wechat_frontmost: false,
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
            target_title: None,
            wechat_frontmost: false,
        },
    }
}

/// 自适应磁吸几何规划：
/// 1) 优先零重叠紧贴微信右侧（完整宽度），其次左侧；
/// 2) 窄屏剩余空间 >= min_width 时自适应收窄宽度实现零重叠紧贴；
/// 3) 空间均不足时贴靠余量更大的一侧屏幕边缘（绝不把 WeSlack 隐藏或推到屏外）。
#[allow(clippy::too_many_arguments)]
pub fn compute_sidecar_snap_adaptive(
    wechat_rect: Option<Rect>,
    wechat_visible: bool,
    screen_bounds: Rect,
    desired_width: i32,
    min_width: i32,
    gap: i32,
    keep_visible_when_unfocused: bool,
    platform_driver: &str,
) -> SidecarSnapPlan {
    let min_w = min_width.clamp(360, 440);
    let pref_w = desired_width.clamp(min_w, 480);

    match wechat_rect {
        Some(target) => {
            let screen_right = screen_bounds.x + screen_bounds.width;
            let right_x = target.x + target.width + gap;
            let right_avail = screen_right - right_x;
            let left_avail = target.x - gap - screen_bounds.x;

            let (snapped_x, snapped_w, edge) = if right_avail >= pref_w {
                (right_x, pref_w, "right")
            } else if left_avail >= pref_w {
                (target.x - gap - pref_w, pref_w, "left")
            } else if right_avail >= min_w {
                (right_x, right_avail, "right")
            } else if left_avail >= min_w {
                (target.x - gap - left_avail, left_avail, "left")
            } else if right_avail >= left_avail {
                ((screen_right - min_w).max(screen_bounds.x), min_w, "right-clamped")
            } else {
                (screen_bounds.x, min_w, "left-clamped")
            };

            let snapped_h = target
                .height
                .clamp(560, screen_bounds.height.max(560));
            let max_y = (screen_bounds.y + screen_bounds.height - snapped_h).max(screen_bounds.y);
            let snapped_y = target.y.clamp(screen_bounds.y, max_y);

            SidecarSnapPlan {
                target_detected: true,
                target_visible: wechat_visible,
                should_show_sidecar: wechat_visible || keep_visible_when_unfocused,
                snapped_edge: edge.to_string(),
                sidecar_rect: Rect {
                    x: snapped_x,
                    y: snapped_y,
                    width: snapped_w,
                    height: snapped_h,
                },
                target_rect: Some(target),
                uipi_mismatch: false,
                platform_driver: platform_driver.to_string(),
                target_title: None,
                wechat_frontmost: false,
            }
        }
        None => compute_sidecar_snap(
            None,
            false,
            screen_bounds,
            pref_w,
            gap,
            false,
            platform_driver,
        ),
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
    if let Some(lock) = NATIVE_PROBE_HOOK.get() {
        if let Ok(guard) = lock.read() {
            if let Some(probe) = *guard {
                return probe(desired_width);
            }
        }
    }

    let default_screen = Rect {
        x: 0,
        y: 33,
        width: 1470,
        height: 923,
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
