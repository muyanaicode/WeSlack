//! 严守「不写微信、不模拟按键」红线下的 2 秒回传闭环：
//! 从智能体输出中抽取纯人话建议回复与产出文件，支持一键装入剪贴板（文本 / macOS POSIX file）与唤起微信窗口。

use crate::error::{Result, WeSlackError};
use crate::models::AgentDeliverables;
use crate::security::{ensure_secure_data_dir, write_secure_file};
use chrono::{Duration, TimeZone, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const IGNORED_RUN_FILES: &[&str] = &[
    "prompt.txt",
    "result.txt",
    "result.json",
    "stderr.log",
    "exit.code",
];

const DELIVERABLE_EXTS: &[&str] = &[
    ".docx", ".doc", ".pdf", ".xlsx", ".xls", ".pptx", ".csv", ".md", ".txt", ".zip", ".png",
    ".jpg", ".jpeg", ".webp", ".html",
];

/// 从智能体产出文本、任务运行目录与工作区中提取「建议回复 + 产出文件 + 人工确认提示」。
pub fn extract_deliverables(
    result_text: &str,
    run_dir: Option<&Path>,
    workspace_dir: Option<&Path>,
) -> AgentDeliverables {
    let suggested_reply = extract_suggested_reply(result_text);
    let confirmation_note = extract_confirmation_note(result_text);
    let mut artifact_paths: Vec<String> = Vec::new();

    // 1. 收集任务独立运行目录中的非内部日志产出文件
    if let Some(dir) = run_dir.filter(|p| p.is_dir()) {
        if let Ok(entries) = fs::read_dir(dir) {
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .filter(|p| {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    !name.is_empty()
                        && !name.starts_with('.')
                        && !name.ends_with(".tmp")
                        && !IGNORED_RUN_FILES.contains(&name)
                })
                .collect();
            found.sort();
            for p in found {
                let canon = fs::canonicalize(&p).unwrap_or(p);
                let s = canon.to_string_lossy().to_string();
                if !artifact_paths.iter().any(|x| x == &s) {
                    artifact_paths.push(s);
                }
            }
        }
    }

    // 2. 扫描正文中提到的真实存在的产出文件路径
    for raw_token in result_text.split(|c: char| {
        c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '(' | ')' | '（' | '）' | '<' | '>' | '[' | ']')
    }) {
        let cleaned = raw_token.trim_matches(|c: char| matches!(c, ',' | '，' | '。' | ';' | '；' | ':'));
        if cleaned.is_empty() {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        if !DELIVERABLE_EXTS.iter().any(|ext| lower.ends_with(ext)) {
            continue;
        }
        let candidate = if cleaned.starts_with("~/") {
            std::env::var("HOME")
                .map(|h| PathBuf::from(h).join(cleaned.trim_start_matches("~/")))
                .unwrap_or_else(|_| PathBuf::from(cleaned))
        } else if Path::new(cleaned).is_absolute() {
            PathBuf::from(cleaned)
        } else if let Some(ws) = workspace_dir {
            ws.join(cleaned)
        } else if let Some(rd) = run_dir {
            rd.join(cleaned)
        } else {
            continue;
        };
        if candidate.is_file() {
            let canon = fs::canonicalize(&candidate).unwrap_or(candidate);
            let s = canon.to_string_lossy().to_string();
            if !artifact_paths.iter().any(|x| x == &s) && artifact_paths.len() < 12 {
                artifact_paths.push(s);
            }
        }
    }

    AgentDeliverables {
        suggested_reply,
        artifact_paths,
        confirmation_note,
    }
}

pub fn extract_suggested_reply(text: &str) -> String {
    let markers = ["【建议群回复】", "【建议回复】", "【建议微信回复】"];
    for marker in markers {
        if let Some(pos) = text.find(marker) {
            let after = &text[pos + marker.len()..];
            let mut lines = Vec::new();
            for line in after.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("NEEDS_CONFIRMATION:")
                    || trimmed.starts_with("【")
                    || trimmed.starts_with("## ")
                {
                    break;
                }
                if trimmed.starts_with("```") {
                    continue;
                }
                lines.push(line);
            }
            let joined = lines.join("\n").trim().to_string();
            if !joined.is_empty() {
                return joined;
            }
        }
    }
    String::new()
}

pub fn extract_confirmation_note(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("NEEDS_CONFIRMATION:") {
            let note = rest.trim();
            if !note.is_empty() {
                return Some(note.to_string());
            }
        }
    }
    None
}

/// 2 秒回传闭环操作（绝对零模拟按键、严守红线 #1）：
/// - `copy_reply`：将建议回复写入系统剪贴板（`pbcopy`），可选唤起微信窗口置前；
/// - `clipboard_file`：将产出文件以 macOS `POSIX file` 装入系统剪贴板（切回微信直接 `⌘V` 发送）；
/// - `reveal_finder`：在访达中定位产出文件；
/// - `activate_wechat`：仅将微信窗口切至前台。
pub fn stage_agent_handoff(
    mode: &str,
    text: Option<&str>,
    file_path: Option<&str>,
    activate_wechat: bool,
) -> Result<Value> {
    let skip_native = std::env::var("WESLACK_NO_OSASCRIPT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    match mode {
        "copy_reply" => {
            let body = text.unwrap_or("").trim();
            if body.is_empty() {
                return Err(WeSlackError::InvalidInput("没有可复制的建议回复内容".to_string()));
            }
            let mut native_applied = false;
            #[cfg(target_os = "macos")]
            if !skip_native {
                if let Ok(mut child) = Command::new("pbcopy")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(body.as_bytes());
                    }
                    if let Ok(st) = child.wait() {
                        native_applied = st.success();
                    }
                }
                if activate_wechat {
                    let _ = Command::new("open").args(["-a", "WeChat"]).status();
                }
            }
            Ok(json!({
                "mode": "copy_reply",
                "staged_text": body,
                "native_applied": native_applied,
                "wechat_activated": activate_wechat && !skip_native,
                "hint": if activate_wechat {
                    "回复已写入系统剪贴板并唤起微信，直接按 Cmd+V 回车即可发送"
                } else {
                    "回复已写入系统剪贴板，切回微信按 Cmd+V 即可发送"
                }
            }))
        }
        "clipboard_file" => {
            let raw_path = file_path.unwrap_or("").trim();
            if raw_path.is_empty() {
                return Err(WeSlackError::InvalidInput("请指定要装填的本地产出文件路径".to_string()));
            }
            let p = Path::new(raw_path);
            if !p.exists() || !p.is_file() {
                return Err(WeSlackError::InvalidInput(format!(
                    "产出文件不存在或已移动：{}",
                    raw_path
                )));
            }
            let canonical = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let canonical_str = canonical.to_string_lossy().to_string();
            let mut native_applied = false;
            #[cfg(target_os = "macos")]
            if !skip_native {
                let script = "on run argv\nset the clipboard to (POSIX file (item 1 of argv))\nend run";
                if let Ok(st) = Command::new("osascript")
                    .args(["-e", script, "--", &canonical_str])
                    .status()
                {
                    native_applied = st.success();
                }
                if activate_wechat {
                    let _ = Command::new("open").args(["-a", "WeChat"]).status();
                }
            }
            Ok(json!({
                "mode": "clipboard_file",
                "file_path": canonical_str,
                "native_applied": native_applied,
                "wechat_activated": activate_wechat && !skip_native,
                "hint": if native_applied {
                    "产出文件已装填至系统剪贴板，切回微信对话框按 Cmd+V 即可发送"
                } else {
                    "已定位产出文件（当前环境未启用系统剪贴板文件桥接，可改用访达拖放发送）"
                }
            }))
        }
        "reveal_finder" => {
            let raw_path = file_path.unwrap_or("").trim();
            if raw_path.is_empty() {
                return Err(WeSlackError::InvalidInput("缺少本地文件路径".to_string()));
            }
            let p = Path::new(raw_path);
            if !p.exists() {
                return Err(WeSlackError::InvalidInput(format!("本地文件不存在：{}", raw_path)));
            }
            let canonical = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let mut native_applied = false;
            #[cfg(target_os = "macos")]
            if !skip_native {
                if let Ok(st) = Command::new("open").arg("-R").arg(&canonical).status() {
                    native_applied = st.success();
                }
            }
            Ok(json!({
                "mode": "reveal_finder",
                "file_path": canonical.to_string_lossy().to_string(),
                "native_applied": native_applied,
                "hint": "已在访达中定位该产出文件，可直接拖入微信发送"
            }))
        }
        "bundle_handoff" => {
            let body = text.unwrap_or("").trim();
            let raw_path = file_path.unwrap_or("").trim();
            if body.is_empty() && raw_path.is_empty() {
                return Err(WeSlackError::InvalidInput(
                    "组合回传至少需要建议回复文本或产出文件路径".to_string(),
                ));
            }
            let mut reply_copied = false;
            let mut file_revealed = false;
            let mut resolved_file: Option<String> = None;

            if !raw_path.is_empty() {
                let p = Path::new(raw_path);
                if p.exists() {
                    let canonical = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                    resolved_file = Some(canonical.to_string_lossy().to_string());
                    #[cfg(target_os = "macos")]
                    if !skip_native {
                        if let Ok(st) = Command::new("open").arg("-R").arg(&canonical).status() {
                            file_revealed = st.success();
                        }
                    }
                }
            }
            #[cfg(target_os = "macos")]
            if !skip_native && !body.is_empty() {
                if let Ok(mut child) = Command::new("pbcopy")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(body.as_bytes());
                    }
                    if let Ok(st) = child.wait() {
                        reply_copied = st.success();
                    }
                }
                if activate_wechat {
                    let _ = Command::new("open").args(["-a", "WeChat"]).status();
                }
            }
            Ok(json!({
                "mode": "bundle_handoff",
                "staged_text": body,
                "file_path": resolved_file,
                "reply_copied": reply_copied,
                "file_revealed": file_revealed,
                "native_applied": reply_copied || file_revealed,
                "wechat_activated": activate_wechat && !skip_native,
                "hint": "已复制建议回复并在访达定位产出文件，切回微信按 Cmd+V 发送并拖入附件即可"
            }))
        }
        "activate_wechat" => {
            let mut native_applied = false;
            #[cfg(target_os = "macos")]
            if !skip_native {
                if let Ok(st) = Command::new("open").args(["-a", "WeChat"]).status() {
                    native_applied = st.success();
                }
            }
            Ok(json!({
                "mode": "activate_wechat",
                "native_applied": native_applied,
                "hint": "已将微信窗口置前"
            }))
        }
        other => Err(WeSlackError::InvalidInput(format!(
            "不支持的回传模式：{}",
            other
        ))),
    }
}

/// 多文件 2 秒回传增强版（绝对零模拟按键、严守红线 #1）：
/// - 支持一次性装填/定位最多 12 个产出文件（`file_paths`）；
/// - 传入 `db_path` + `session_id` 时自动记录 `audit_events`（含 `FamilyInner` 脱敏保护），
///   并在 `copy_reply` / `bundle_handoff` 完成后清理对应会话已暂存的 `session_drafts`。
pub fn stage_agent_handoff_multi(
    db_path: Option<&Path>,
    session_id: Option<&str>,
    mode: &str,
    text: Option<&str>,
    file_paths: &[String],
    activate_wechat: bool,
) -> Result<Value> {
    let skip_native = std::env::var("WESLACK_NO_OSASCRIPT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let mut canonical_files: Vec<String> = Vec::new();
    for raw in file_paths.iter().take(12) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = Path::new(trimmed);
        if p.exists() && p.is_file() {
            let canon = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let s = canon.to_string_lossy().to_string();
            if !canonical_files.iter().any(|x| x == &s) {
                canonical_files.push(s);
            }
        }
    }

    let mut result = if mode == "bundle_handoff" && canonical_files.len() > 1 {
        let body = text.unwrap_or("").trim();
        let mut reply_copied = false;
        let mut revealed_count = 0usize;
        #[cfg(target_os = "macos")]
        if !skip_native {
            for f in &canonical_files {
                if let Ok(st) = Command::new("open").arg("-R").arg(f).status() {
                    if st.success() {
                        revealed_count += 1;
                    }
                }
            }
            if !body.is_empty() {
                if let Ok(mut child) = Command::new("pbcopy")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(body.as_bytes());
                    }
                    if let Ok(st) = child.wait() {
                        reply_copied = st.success();
                    }
                }
            }
            if activate_wechat {
                let _ = Command::new("open").args(["-a", "WeChat"]).status();
            }
        }
        json!({
            "mode": "bundle_handoff",
            "staged_text": body,
            "file_path": canonical_files.first().cloned(),
            "staged_files": canonical_files,
            "file_count": canonical_files.len(),
            "reply_copied": reply_copied,
            "file_revealed": revealed_count > 0,
            "revealed_count": revealed_count,
            "native_applied": reply_copied || revealed_count > 0,
            "wechat_activated": activate_wechat && !skip_native,
            "hint": format!(
                "已复制建议回复并定位 {} 个产出文件，切回微信按 Cmd+V 发送并拖入附件即可",
                canonical_files.len()
            )
        })
    } else {
        let first_file = canonical_files.first().map(String::as_str);
        let mut val = stage_agent_handoff(mode, text, first_file, activate_wechat)?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("staged_files".to_string(), json!(canonical_files));
            obj.insert("file_count".to_string(), json!(canonical_files.len()));
        }
        val
    };

    // 可选审计与暂存草稿清理（零阻塞、严守 FamilyInner 脱敏）
    let mut draft_cleared = false;
    let mut audit_recorded = false;
    if let (Some(db), Some(sid_raw)) = (db_path, session_id) {
        let sid = sid_raw.trim();
        if !sid.is_empty() {
            if let Ok(store) = crate::storage::HybridStore::open_pooled(db) {
                let is_family = store
                    .get_session(sid)
                    .ok()
                    .flatten()
                    .map(|s| s.circle == crate::models::CircleTier::FamilyInner)
                    .unwrap_or(false);
                if matches!(mode, "copy_reply" | "bundle_handoff") {
                    if crate::ops_engine::clear_session_draft(store.raw_conn(), sid).is_ok() {
                        draft_cleared = true;
                    }
                }
                let now_ts = Utc::now().timestamp();
                let after_summary = json!({
                    "mode": mode,
                    "has_text": text.map(|t| !t.trim().is_empty()).unwrap_or(false),
                    "file_count": canonical_files.len(),
                    "draft_cleared": draft_cleared
                })
                .to_string();
                if crate::ops_engine::append_audit_event(
                    store.raw_conn(),
                    now_ts,
                    "owner",
                    &format!("handoff:{mode}"),
                    "session",
                    sid,
                    "{}",
                    &after_summary,
                    "{}",
                    is_family,
                )
                .is_ok()
                {
                    audit_recorded = true;
                }
            }
        }
    }

    if let Some(obj) = result.as_object_mut() {
        obj.insert("draft_cleared".to_string(), json!(draft_cleared));
        obj.insert("audit_recorded".to_string(), json!(audit_recorded));
    }
    Ok(result)
}

fn escape_ics_text(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace('\r', "")
        .replace('\n', "\\n")
}

/// 生成符合 RFC 5545 的标准本地日历 `.ics` 文件（0600 落盘，支持 macOS 日历 / 飞书日历 / 钉钉日历一键导入）。
pub fn export_calendar_ics(
    out_dir: &Path,
    uid_seed: &str,
    title: &str,
    description: &str,
    start_ts: i64,
    open_in_finder: bool,
) -> Result<Value> {
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return Err(WeSlackError::InvalidInput("日程标题不能为空".to_string()));
    }
    ensure_secure_data_dir(out_dir)?;

    let mut hasher = Sha256::new();
    hasher.update(uid_seed.as_bytes());
    let d = hasher.finalize();
    let short_id = format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        d[0], d[1], d[2], d[3], d[4], d[5]
    );

    let start_dt = Utc
        .timestamp_opt(start_ts, 0)
        .single()
        .unwrap_or_else(Utc::now);
    let end_dt = start_dt + Duration::minutes(30);
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let dt_start = start_dt.format("%Y%m%dT%H%M%SZ").to_string();
    let dt_end = end_dt.format("%Y%m%dT%H%M%SZ").to_string();

    let ics = format!(
        "BEGIN:VCALENDAR\r\n\
         VERSION:2.0\r\n\
         PRODID:-//WeSlack//Personal Agent Calendar//ZH\r\n\
         CALSCALE:GREGORIAN\r\n\
         BEGIN:VEVENT\r\n\
         UID:weslack-{}@local\r\n\
         DTSTAMP:{}\r\n\
         DTSTART:{}\r\n\
         DTEND:{}\r\n\
         SUMMARY:{}\r\n\
         DESCRIPTION:{}\r\n\
         BEGIN:VALARM\r\n\
         ACTION:DISPLAY\r\n\
         DESCRIPTION:WeSlack 日程提醒\r\n\
         TRIGGER:-PT15M\r\n\
         END:VALARM\r\n\
         END:VEVENT\r\n\
         END:VCALENDAR\r\n",
        short_id,
        stamp,
        dt_start,
        dt_end,
        escape_ics_text(clean_title),
        escape_ics_text(description.trim())
    );

    let file_path = out_dir.join(format!("weslack-{}.ics", short_id));
    write_secure_file(&file_path, ics.as_bytes())?;

    let skip_native = std::env::var("WESLACK_NO_OSASCRIPT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let mut native_opened = false;
    #[cfg(target_os = "macos")]
    if open_in_finder && !skip_native {
        if let Ok(st) = Command::new("open").arg("-R").arg(&file_path).status() {
            native_opened = st.success();
        }
    }

    Ok(json!({
        "ics_path": file_path.to_string_lossy().to_string(),
        "uid": format!("weslack-{}@local", short_id),
        "title": clean_title,
        "start_ts": start_dt.timestamp(),
        "native_opened": native_opened,
        "hint": "已生成标准 .ics 日历文件，双击即可导入 macOS 日历、飞书日历或钉钉日历"
    }))
}
