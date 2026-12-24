//! 软硬一体防封外设协处理器（ESP32-S3 USB HID Pod · macOS 演练沙盒与窗口标题 Vision OCR 视觉互锁）。
//!
//! 严守三条红线：
//! 1. 软件进程内绝对零模拟输入（零 CGEvent / SendInput / UI 注入）；
//! 2. 下发任何物理 HID 令牌前必须通过三重硬闸：白名单校验 + FamilyInner 隐私物理硬锁 + 窗口标题端侧 OCR 视觉互锁；
//! 3. 硬件尚未接入前默认运行于 Virtual Pod 演练沙盒（仅做真实剪贴板装填、真实视觉核验与签名报文审计）。

use crate::error::{Result, WeSlackError};
use crate::handoff::stage_agent_handoff;
use crate::models::{CircleTier, Rect};
use crate::security::{ensure_secure_data_dir, write_secure_file_atomic};
use crate::storage::HybridStore;
use crate::wechat_ocr::run_offline_image_ocr;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const POD_STATUS_CACHE_TTL: Duration = Duration::from_secs(30);

type PodStatusKey = (PathBuf, String);

fn pod_status_cache() -> &'static Mutex<HashMap<PodStatusKey, (Instant, Value)>> {
    static CACHE: OnceLock<Mutex<HashMap<PodStatusKey, (Instant, Value)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn invalidate_hardware_pod_cache(db_path: &Path) {
    if let Ok(mut guard) = pod_status_cache().lock() {
        guard.retain(|(p, _), _| p != db_path);
    }
}

pub const POD_PROTOCOL_VERSION: &str = "weslack-hid/v1";
pub const MAX_POD_SENDS_PER_HOUR: usize = 25;
const TOKEN_TTL_SECS: i64 = 15;
const FIRMWARE_SKETCH_REL: &str = "scripts/esp32s3-pod/esp32s3_weslack_pod.ino";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualInterlockReport {
    pub passed: bool,
    pub expected_title: String,
    pub observed_title: String,
    pub ocr_engine: String,
    pub window_rect: Option<Rect>,
    pub reason: String,
    pub checked_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HumanizedHidStep {
    pub step: String,
    pub chord: Option<String>,
    pub dwell_ms: u64,
    pub after_wait_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PodRehearsalReceipt {
    pub receipt_id: String,
    pub protocol: String,
    pub session_id: String,
    pub session_title: String,
    pub transport: String,
    pub usb_dispatched: bool,
    pub serial_port: Option<String>,
    pub clipboard_staged: bool,
    pub interlock: VisualInterlockReport,
    pub reading_delay_ms: u64,
    pub hid_steps: Vec<HumanizedHidStep>,
    pub hmac_sha256: String,
    pub expires_at: i64,
    pub hourly_used: usize,
    pub hourly_limit: usize,
    pub created_at: i64,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

fn home_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
}

fn hmac_sha256_hex(secret: &[u8], data: &[u8]) -> String {
    let mut key = [0u8; 64];
    if secret.len() > 64 {
        let digest = Sha256::digest(secret);
        key[..32].copy_from_slice(&digest);
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let mut inner = Vec::with_capacity(64 + data.len());
    for b in key {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(data);
    let inner_hash = Sha256::digest(&inner);

    let mut outer = Vec::with_capacity(64 + 32);
    for b in key {
        outer.push(b ^ 0x5c);
    }
    outer.extend_from_slice(&inner_hash);
    let out = Sha256::digest(&outer);
    out.iter().map(|b| format!("{:02x}", b)).collect()
}

fn pod_secret_path() -> PathBuf {
    if let Ok(custom) = std::env::var("WESLACK_POD_SECRET_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_dir().join(".weslack/pod-secret.key")
}

fn ensure_pod_secret() -> Result<String> {
    let path = pod_secret_path();
    if let Ok(existing) = fs::read_to_string(&path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 32 {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(parent) = path.parent() {
        ensure_secure_data_dir(parent)?;
    }
    let seed = format!(
        "weslack-pod-{}-{}-{}",
        now_millis(),
        std::process::id(),
        path.display()
    );
    let secret: String = Sha256::digest(seed.as_bytes())
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect();
    write_secure_file_atomic(&path, secret.as_bytes())?;
    Ok(secret)
}

fn pod_audit_path(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("pod-audit.jsonl")
}

fn read_recent_receipts(db_path: &Path) -> Vec<PodRehearsalReceipt> {
    let path = pod_audit_path(db_path);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    raw.lines()
        .filter_map(|line| serde_json::from_str::<PodRehearsalReceipt>(line).ok())
        .collect()
}

fn append_receipt(db_path: &Path, receipt: &PodRehearsalReceipt) -> Result<()> {
    let path = pod_audit_path(db_path);
    if let Some(parent) = path.parent() {
        ensure_secure_data_dir(parent)?;
    }
    let line = serde_json::to_string(receipt)
        .map_err(|e| WeSlackError::StorageIo(format!("序列化硬件演练回执失败: {}", e)))?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| WeSlackError::StorageIo(format!("写入硬件演练日志失败: {}", e)))?;
    writeln!(file, "{}", line)
        .map_err(|e| WeSlackError::StorageIo(format!("追加硬件演练日志失败: {}", e)))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 归一化群名/联系人标题：剔除尾部成员人数括号与空白差异，用于窗口标题视觉互锁比对。
pub fn normalize_title_for_interlock(raw: &str) -> String {
    let mut out = String::new();
    let trimmed = raw.trim();
    // 剔除末尾 (14) / （14） 群人数后缀
    let mut cut = trimmed;
    for (open, close) in [('(', ')'), ('（', '）')] {
        if let Some(idx) = cut.rfind(open) {
            let tail = &cut[idx..];
            if tail.ends_with(close) {
                let inside = &tail[open.len_utf8()..tail.len() - close.len_utf8()];
                if !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit()) {
                    cut = cut[..idx].trim_end();
                }
            }
        }
    }
    for ch in cut.chars() {
        if ch.is_whitespace() || matches!(ch, '·' | '|' | '-' | '_' | '：' | ':') {
            continue;
        }
        for lower in ch.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

pub fn titles_match_interlock(expected: &str, observed: &str) -> bool {
    let exp = normalize_title_for_interlock(expected);
    let obs = normalize_title_for_interlock(observed);
    if exp.chars().count() < 2 || obs.chars().count() < 2 {
        return false;
    }
    if obs.contains(&exp) || exp.contains(&obs) {
        return true;
    }
    // 容忍 OCR 在长群名里漏 1–2 个标点或尾字：前缀 60% 连续匹配即可确认同一会话
    let exp_chars: Vec<char> = exp.chars().collect();
    if exp_chars.len() >= 6 {
        let prefix_len = (exp_chars.len() * 3 / 5).max(4);
        let prefix: String = exp_chars[..prefix_len].iter().collect();
        if obs.contains(&prefix) {
            return true;
        }
    }
    false
}

/// 探测本机已接入的 ESP32-S3 USB CDC 串口（macOS `/dev/cu.usbmodem*`）或测试替身路径。
pub fn discover_usb_pod_ports() -> Vec<String> {
    if let Ok(mock) = std::env::var("WESLACK_POD_SERIAL_MOCK") {
        let trimmed = mock.trim();
        if !trimmed.is_empty() {
            return vec![trimmed.to_string()];
        }
    }
    let mut ports = Vec::new();
    if let Ok(entries) = fs::read_dir("/dev") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("cu.usbmodem") || name.starts_with("cu.wchusbserial") {
                ports.push(format!("/dev/{name}"));
            }
        }
    }
    ports.sort();
    ports
}

#[cfg(target_os = "macos")]
fn probe_macos_wechat_window() -> Option<(Rect, String)> {
    let skip_native = std::env::var("WESLACK_NO_OSASCRIPT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    if skip_native {
        return None;
    }
    let script = r#"tell application "System Events"
        if exists (processes where name is "WeChat" or name is "微信") then
            tell first process whose (name is "WeChat" or name is "微信")
                if (count of windows) > 0 then
                    set {wx, wy} to position of window 1
                    set {ww, wh} to size of window 1
                    set wname to ""
                    try
                        set wname to name of window 1
                    end try
                    return (wx as string) & "," & (wy as string) & "," & (ww as string) & "," & (wh as string) & "|" & wname
                end if
            end tell
        end if
    end tell
    return "NONE""#;

    let output = Command::new("osascript").arg("-e").arg(script).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() || raw == "NONE" {
        return None;
    }
    let (coords, wname) = raw.split_once('|').unwrap_or((raw.as_str(), ""));
    let parts: Vec<&str> = coords.split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let x = parts[0].trim().parse::<i32>().ok()?;
    let y = parts[1].trim().parse::<i32>().ok()?;
    let width = parts[2].trim().parse::<i32>().ok()?;
    let height = parts[3].trim().parse::<i32>().ok()?;
    Some((Rect { x, y, width, height }, wname.trim().to_string()))
}

/// 发送前视觉互锁：通过端侧 Apple Vision OCR 核验当前微信窗口顶部聊天标题与目标白名单会话一致。
pub fn verify_wechat_window_interlock(expected_title: &str) -> VisualInterlockReport {
    let checked_at = now_secs();

    // 1. 优先支持真实图片样本输入（用于自动化实测 Apple Vision OCR 识图链路）
    if let Ok(img_path) = std::env::var("WESLACK_MOCK_WECHAT_HEADER_IMAGE") {
        let trimmed = img_path.trim();
        if !trimmed.is_empty() {
            match run_offline_image_ocr(Path::new(trimmed)) {
                Ok((observed, engine)) => {
                    let passed = titles_match_interlock(expected_title, &observed);
                    let reason = if passed {
                        format!("端侧视觉核验通过（{} 识别窗口标题与目标会话一致）", engine)
                    } else {
                        format!(
                            "防错群熔断：端侧识图标题「{}」与目标会话「{}」不一致",
                            observed.lines().next().unwrap_or(""),
                            expected_title
                        )
                    };
                    return VisualInterlockReport {
                        passed,
                        expected_title: expected_title.to_string(),
                        observed_title: observed,
                        ocr_engine: engine,
                        window_rect: None,
                        reason,
                        checked_at,
                    };
                }
                Err(e) => {
                    return VisualInterlockReport {
                        passed: false,
                        expected_title: expected_title.to_string(),
                        observed_title: String::new(),
                        ocr_engine: "macos-vision-ocr".to_string(),
                        window_rect: None,
                        reason: format!("端侧标题识图失败，已熔断自动击键: {}", e),
                        checked_at,
                    };
                }
            }
        }
    }

    // 2. 显式标题替身（供无图形界面 CI 测试）
    if let Ok(mock_title) = std::env::var("WESLACK_MOCK_WECHAT_WINDOW_TITLE") {
        let observed = mock_title.trim().to_string();
        let passed = titles_match_interlock(expected_title, &observed);
        let reason = if passed {
            "窗口标题核验通过（目标白名单会话已锁定）".to_string()
        } else {
            format!(
                "防错群熔断：当前窗口标题「{}」与目标「{}」不匹配，已阻止发送",
                observed, expected_title
            )
        };
        return VisualInterlockReport {
            passed,
            expected_title: expected_title.to_string(),
            observed_title: observed,
            ocr_engine: "mock-window-title".to_string(),
            window_rect: None,
            reason,
            checked_at,
        };
    }

    // 3. macOS 真机实测：只读探测微信窗口几何 -> 截取顶部标题条局部图 -> Apple Vision OCR -> 立即删图
    #[cfg(target_os = "macos")]
    {
        if let Some((rect, ax_name)) = probe_macos_wechat_window() {
            if rect.width > 320 && rect.height > 200 {
                let crop_x = rect.x + 220;
                let crop_y = rect.y;
                let crop_w = (rect.width - 260).max(160);
                let crop_h = 60;
                let tmp_png = std::env::temp_dir()
                    .join(format!("weslack-interlock-{}-{}.png", std::process::id(), now_millis()));
                let region = format!("{},{},{},{}", crop_x, crop_y, crop_w, crop_h);
                let cap_ok = Command::new("/usr/sbin/screencapture")
                    .args(["-x", "-R", &region])
                    .arg(&tmp_png)
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if cap_ok && tmp_png.is_file() {
                    let ocr_res = run_offline_image_ocr(&tmp_png);
                    let _ = fs::remove_file(&tmp_png);
                    if let Ok((text, engine)) = ocr_res {
                        let combined = if ax_name.is_empty() {
                            text.clone()
                        } else {
                            format!("{text}\n{ax_name}")
                        };
                        let passed = titles_match_interlock(expected_title, &combined);
                        let reason = if passed {
                            format!("macOS 窗口标题视觉互锁通过（{}）", engine)
                        } else {
                            format!(
                                "防错群熔断：当前微信顶栏识别为「{}」，与目标「{}」不符",
                                text.lines().next().unwrap_or(&ax_name),
                                expected_title
                            )
                        };
                        return VisualInterlockReport {
                            passed,
                            expected_title: expected_title.to_string(),
                            observed_title: text,
                            ocr_engine: engine,
                            window_rect: Some(rect),
                            reason,
                            checked_at,
                        };
                    }
                }
                let _ = fs::remove_file(&tmp_png);
                if !ax_name.is_empty() {
                    let passed = titles_match_interlock(expected_title, &ax_name);
                    return VisualInterlockReport {
                        passed,
                        expected_title: expected_title.to_string(),
                        observed_title: ax_name.clone(),
                        ocr_engine: "macos-ax-title".to_string(),
                        window_rect: Some(rect),
                        reason: if passed {
                            "窗口标题匹配通过（建议授予屏幕录制权限以启用 Apple Vision 二次识图）".to_string()
                        } else {
                            format!("防错群熔断：微信窗口标题「{}」与目标「{}」不一致", ax_name, expected_title)
                        },
                        checked_at,
                    };
                }
            }
        }
    }

    VisualInterlockReport {
        passed: false,
        expected_title: expected_title.to_string(),
        observed_title: String::new(),
        ocr_engine: "macos-vision-ocr".to_string(),
        window_rect: None,
        reason: "未检测到前台微信聊天窗口标题，已拦截自动物理击键并保留为演练回执（请切到目标微信群后重试）".to_string(),
        checked_at,
    }
}

fn build_humanized_hid_plan(reply_chars: usize, seed: u64) -> (u64, Vec<HumanizedHidStep>) {
    let reading_delay_ms = (1400u64 + (reply_chars as u64).saturating_mul(42)).clamp(1500, 4800);
    let jitter_a = (seed % 29) as u64; // 0..28ms
    let jitter_b = ((seed / 31) % 27) as u64; // 0..26ms
    let steps = vec![
        HumanizedHidStep {
            step: "clipboard_stage".to_string(),
            chord: None,
            dwell_ms: 0,
            after_wait_ms: 140 + jitter_a,
        },
        HumanizedHidStep {
            step: "visual_title_interlock".to_string(),
            chord: None,
            dwell_ms: 95,
            after_wait_ms: reading_delay_ms,
        },
        HumanizedHidStep {
            step: "usb_hid_paste_chord".to_string(),
            chord: Some("Meta+V".to_string()),
            dwell_ms: 54 + jitter_a,
            after_wait_ms: 380 + jitter_b * 4,
        },
        HumanizedHidStep {
            step: "usb_hid_commit_enter".to_string(),
            chord: Some("Return".to_string()),
            dwell_ms: 48 + jitter_b,
            after_wait_ms: 180,
        },
    ];
    (reading_delay_ms, steps)
}

/// 查询当前软硬一体外设与演练沙盒状态（30s TTL 缓存，演练/下发时失效）。
pub fn hardware_pod_status(db_path: &Path) -> Value {
    let mock_env = std::env::var("WESLACK_POD_SERIAL_MOCK").unwrap_or_default();
    let key = (db_path.to_path_buf(), mock_env);
    if let Ok(guard) = pod_status_cache().lock() {
        if let Some((ts, cached)) = guard.get(&key) {
            if ts.elapsed() < POD_STATUS_CACHE_TTL {
                return cached.clone();
            }
        }
    }
    let val = hardware_pod_status_uncached(db_path);
    if let Ok(mut guard) = pod_status_cache().lock() {
        if guard.len() > 32 {
            guard.clear();
        }
        guard.insert(key, (Instant::now(), val.clone()));
    }
    val
}

fn hardware_pod_status_uncached(db_path: &Path) -> Value {
    let ports = discover_usb_pod_ports();
    let now = now_secs();
    let receipts = read_recent_receipts(db_path);
    let hourly_used = receipts
        .iter()
        .filter(|r| now.saturating_sub(r.created_at) <= 3600 && r.usb_dispatched)
        .count();
    let recent: Vec<&PodRehearsalReceipt> = receipts.iter().rev().take(8).collect();
    json!({
        "protocol": POD_PROTOCOL_VERSION,
        "mode": if ports.is_empty() { "virtual_sandbox" } else { "usb_ready" },
        "usb_ports": ports,
        "hourly_used": hourly_used,
        "hourly_limit": MAX_POD_SENDS_PER_HOUR,
        "firmware_sketch": FIRMWARE_SKETCH_REL,
        "recent_receipts": recent
    })
}

/// 执行「防错群视觉互锁 + 拟人 HID 签名报文生成 + Virtual Pod 演练 / ESP32-S3 USB 串口下发」。
pub fn rehearse_or_dispatch_pod(
    db_path: &Path,
    store: &HybridStore,
    session_id: &str,
    reply_text: Option<&str>,
    file_path: Option<&str>,
    stage_clipboard: bool,
    activate_wechat: bool,
    dispatch_usb: bool,
) -> Result<PodRehearsalReceipt> {
    let session = store
        .get_session(session_id)?
        .ok_or_else(|| WeSlackError::SessionNotWhitelisted(session_id.to_string()))?;
    if !session.whitelisted || session.blacklisted {
        return Err(WeSlackError::SessionNotWhitelisted(session_id.to_string()));
    }
    if session.circle == CircleTier::FamilyInner {
        return Err(WeSlackError::InvalidInput(
            "「家人与至亲」圈层已启用物理隐私硬锁，硬件外设永不签发自动发送令牌".into(),
        ));
    }

    let now = now_secs();
    let existing = read_recent_receipts(db_path);
    let hourly_used = existing
        .iter()
        .filter(|r| now.saturating_sub(r.created_at) <= 3600 && r.usb_dispatched)
        .count();
    if dispatch_usb && hourly_used >= MAX_POD_SENDS_PER_HOUR {
        return Err(WeSlackError::InvalidInput(format!(
            "已触达防封速率熔断阈值（每小时上限 {} 次物理发送），请稍后再试或手动发送",
            MAX_POD_SENDS_PER_HOUR
        )));
    }

    let clean_reply = reply_text.map(str::trim).filter(|s| !s.is_empty());
    let clean_file = file_path.map(str::trim).filter(|s| !s.is_empty());
    let mut clipboard_staged = false;
    if stage_clipboard {
        if let Some(txt) = clean_reply {
            let _ = stage_agent_handoff("copy_reply", Some(txt), None, activate_wechat)?;
            clipboard_staged = true;
        } else if let Some(fp) = clean_file {
            let _ = stage_agent_handoff("clipboard_file", None, Some(fp), activate_wechat)?;
            clipboard_staged = true;
        }
    }

    let interlock = verify_wechat_window_interlock(&session.title);
    let reply_chars = clean_reply.map(|s| s.chars().count()).unwrap_or(24);
    let (reading_delay_ms, hid_steps) = build_humanized_hid_plan(reply_chars, now_millis() as u64);

    let secret = ensure_pod_secret()?;
    let expires_at = now + TOKEN_TTL_SECS;
    let receipt_id = format!("pod-{}-{}", now, now_millis() % 10_000);
    let canonical = format!(
        "{}|{}|{}|{}|{}|{}",
        POD_PROTOCOL_VERSION,
        receipt_id,
        session.session_id,
        interlock.passed,
        reading_delay_ms,
        expires_at
    );
    let hmac_sha256 = hmac_sha256_hex(secret.as_bytes(), canonical.as_bytes());

    let ports = discover_usb_pod_ports();
    let chosen_port = ports.first().cloned();
    let mut usb_dispatched = false;
    let mut transport = "virtual_pod_sandbox".to_string();

    if dispatch_usb && interlock.passed {
        if let Some(ref port_path) = chosen_port {
            let frame = json!({
                "protocol": POD_PROTOCOL_VERSION,
                "receipt_id": receipt_id,
                "session_id": session.session_id,
                "interlock_passed": true,
                "reading_delay_ms": reading_delay_ms,
                "hid_steps": hid_steps,
                "expires_at": expires_at,
                "hmac_sha256": hmac_sha256
            });
            let frame_line = serde_json::to_string(&frame)
                .map_err(|e| WeSlackError::StorageIo(format!("编码串口帧失败: {}", e)))?;
            let mut port_file = OpenOptions::new()
                .create(std::env::var("WESLACK_POD_SERIAL_MOCK").is_ok())
                .append(true)
                .open(port_path)
                .map_err(|e| WeSlackError::StorageIo(format!("打开 ESP32-S3 USB 串口失败: {}", e)))?;
            writeln!(port_file, "{}", frame_line)
                .map_err(|e| WeSlackError::StorageIo(format!("写入 ESP32-S3 USB 串口失败: {}", e)))?;
            usb_dispatched = true;
            transport = "usb_cdc_serial".to_string();
        }
    }

    let receipt = PodRehearsalReceipt {
        receipt_id,
        protocol: POD_PROTOCOL_VERSION.to_string(),
        session_id: session.session_id,
        session_title: session.title,
        transport,
        usb_dispatched,
        serial_port: chosen_port,
        clipboard_staged,
        interlock,
        reading_delay_ms,
        hid_steps,
        hmac_sha256,
        expires_at,
        hourly_used: if usb_dispatched { hourly_used + 1 } else { hourly_used },
        hourly_limit: MAX_POD_SENDS_PER_HOUR,
        created_at: now,
    };
    append_receipt(db_path, &receipt)?;
    invalidate_hardware_pod_cache(db_path);
    Ok(receipt)
}
