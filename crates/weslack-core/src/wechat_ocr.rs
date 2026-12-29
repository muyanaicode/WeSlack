//! 微信截图与业务单据 100% 端侧离线文字识别（Apple Vision / 本地 Tesseract / 自定义离线命令）。
//!
//! 严守安全红线：
//! - 仅对显式授权的白名单会话图片执行本机离线识别，未授权或黑名单会话 fail-closed 拒绝；
//! - 绝不上传任何图片至外部服务器，识别结果同步回写本机 SQLite 混合索引（FTS5 + 向量 RRF）。

use crate::error::{Result, WeSlackError};
use crate::models::{ImageOcrRecord, NormalizedMessage};
use crate::security::{ensure_secure_data_dir, read_file_capped, sniff_media_ext, MediaSniffKind};
use crate::storage::HybridStore;
use crate::wechat_media::resolve_session_decrypted_images;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MAX_IMAGE_BYTES: usize = 25 * 1024 * 1024;
const MAX_MEDIA_RETRY_ATTEMPTS: i64 = 4;

/// 幂等建表：记录语音转写 / 图片 OCR / 附件提取的尝试与指数退避，杜绝单个未下载/无文字媒体饿死后台队列。
pub fn ensure_perception_backoff_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS media_perception_attempts (
            message_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'retry',
            attempts INTEGER NOT NULL DEFAULT 0,
            last_attempt_ts INTEGER NOT NULL DEFAULT 0,
            next_retry_ts INTEGER NOT NULL DEFAULT 0,
            last_error TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (message_id, kind)
        );
        CREATE INDEX IF NOT EXISTS idx_media_perception_retry
            ON media_perception_attempts(kind, status, next_retry_ts);",
    )?;
    Ok(())
}

/// 检查某条媒体是否处于退避期或终态（done / no_text / permanent_failed）。
pub fn should_skip_media_attempt(
    conn: &Connection,
    message_id: &str,
    kind: &str,
    now_ts: i64,
) -> bool {
    let _ = ensure_perception_backoff_schema(conn);
    let row: Option<(String, i64)> = conn
        .query_row(
            "SELECT status, next_retry_ts FROM media_perception_attempts
             WHERE message_id = ?1 AND kind = ?2 LIMIT 1",
            params![message_id, kind],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    match row {
        Some((status, next_retry_ts)) => {
            matches!(status.as_str(), "done" | "no_text" | "permanent_failed")
                || (status == "retry" && next_retry_ts > now_ts)
        }
        None => false,
    }
}

/// 记录一次媒体感知结果（失败按 5m -> 30m -> 6h 指数退避，连续 4 次后标为 `permanent_failed` 移出热队列）。
pub fn record_media_attempt_outcome(
    conn: &Connection,
    message_id: &str,
    kind: &str,
    status: &str,
    error_msg: &str,
    now_ts: i64,
) -> Result<()> {
    ensure_perception_backoff_schema(conn)?;
    let prev_attempts: i64 = conn
        .query_row(
            "SELECT attempts FROM media_perception_attempts WHERE message_id = ?1 AND kind = ?2 LIMIT 1",
            params![message_id, kind],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let next_attempts = prev_attempts.saturating_add(1);
    let (effective_status, next_retry_ts) = match status {
        "done" | "no_text" => (status, 0i64),
        "permanent_failed" => ("permanent_failed", now_ts.saturating_add(30 * 86_400)),
        _ => {
            if next_attempts >= MAX_MEDIA_RETRY_ATTEMPTS {
                ("permanent_failed", now_ts.saturating_add(30 * 86_400))
            } else {
                let backoff_secs = match next_attempts {
                    1 => 300,
                    2 => 1800,
                    _ => 21_600,
                };
                ("retry", now_ts.saturating_add(backoff_secs))
            }
        }
    };
    let clean_err: String = error_msg.trim().chars().take(240).collect();
    conn.execute(
        "INSERT INTO media_perception_attempts
            (message_id, kind, status, attempts, last_attempt_ts, next_retry_ts, last_error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(message_id, kind) DO UPDATE SET
            status = excluded.status,
            attempts = excluded.attempts,
            last_attempt_ts = excluded.last_attempt_ts,
            next_retry_ts = excluded.next_retry_ts,
            last_error = excluded.last_error",
        params![
            message_id,
            kind,
            effective_status,
            next_attempts,
            now_ts,
            next_retry_ts,
            clean_err
        ],
    )?;
    Ok(())
}

fn validate_image_file(image_path: &Path, reject_symlink: bool) -> Result<()> {
    let bytes = read_file_capped(image_path, MAX_IMAGE_BYTES, reject_symlink)?;
    match sniff_media_ext(&bytes) {
        MediaSniffKind::Jpeg
        | MediaSniffKind::Png
        | MediaSniffKind::Gif
        | MediaSniffKind::Webp => Ok(()),
        _ => Err(WeSlackError::InvalidInput(format!(
            "不支持或非法的图片文件格式（拒绝伪造 SVG/HTML/HLS 等载荷）：{}",
            image_path.display()
        ))),
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn ensure_macos_ocr_helper() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let bin_dir = PathBuf::from(&home).join(".weslack/bin");
    let helper = bin_dir.join("weslack-ocr-macos");
    if helper.is_file() {
        return Some(helper);
    }
    let swiftc = Path::new("/usr/bin/swiftc");
    if !swiftc.is_file() {
        return None;
    }
    let mut script_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        script_candidates.push(cwd.join("scripts/macos-ocr.swift"));
    }
    script_candidates.push(PathBuf::from(&home).join("WeSlack/scripts/macos-ocr.swift"));
    let src = script_candidates.into_iter().find(|p| p.is_file())?;
    let _ = ensure_secure_data_dir(&bin_dir);
    let status = Command::new(swiftc)
        .args(["-O"])
        .arg(&src)
        .args(["-o"])
        .arg(&helper)
        .status()
        .ok()?;
    if status.success() && helper.is_file() {
        Some(helper)
    } else {
        None
    }
}

/// 在本机离线执行图片文字识别，显式区分「识别引擎成功但图片无文字 (`Ok((None, engine))`)」与「无可用引擎 (`Err`)」。
pub fn run_offline_image_ocr_status(image_path: &Path) -> Result<(Option<String>, String)> {
    validate_image_file(image_path, true)?;

    // 1. 显式环境变量覆盖（测试替身与自定义本机 OCR 命令）
    if let Ok(custom) = std::env::var("WESLACK_IMAGE_OCR_CMD") {
        let bin = custom.trim();
        if !bin.is_empty() {
            let output = Command::new(bin)
                .arg(image_path)
                .output()
                .map_err(|e| WeSlackError::StorageIo(format!("启动自定义离线 OCR 命令失败: {}", e)))?;
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if text.is_empty() {
                    return Ok((None, "custom-local-ocr".to_string()));
                }
                return Ok((Some(text), "custom-local-ocr".to_string()));
            } else {
                let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(WeSlackError::StorageIo(format!("本机图片文字识别失败: {}", err)));
            }
        }
    }

    // 2. macOS 原生端侧 Vision Framework（VNRecognizeTextRequest，中英高精离线识别）
    #[cfg(target_os = "macos")]
    if let Some(mac_ocr) = ensure_macos_ocr_helper() {
        if let Ok(output) = Command::new(&mac_ocr).arg(image_path).output() {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.is_empty() {
                    return Ok((None, "macos-vision-ocr".to_string()));
                }
                return Ok((Some(text), "macos-vision-ocr".to_string()));
            }
        }
    }

    // 3. 本地 Tesseract CLI 回退（全离线）
    for bin in ["/opt/homebrew/bin/tesseract", "/usr/local/bin/tesseract", "tesseract"] {
        if bin.starts_with('/') && !Path::new(bin).is_file() {
            continue;
        }
        if let Ok(output) = Command::new(bin)
            .args([
                &image_path.to_string_lossy(),
                "stdout",
                "-l",
                "chi_sim+eng",
            ])
            .output()
        {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.is_empty() {
                    return Ok((None, "tesseract-local".to_string()));
                }
                return Ok((Some(text), "tesseract-local".to_string()));
            }
        }
    }

    Err(WeSlackError::VaultUnavailable(
        "未检测到可用的本机离线图片文字识别引擎（支持 macOS 原生 Vision OCR、tesseract 或 WESLACK_IMAGE_OCR_CMD）"
            .to_string(),
    ))
}

/// 在本机离线执行图片文字识别（优先自定义命令 -> macOS 原生 Vision -> 本地 Tesseract）。
pub fn run_offline_image_ocr(image_path: &Path) -> Result<(String, String)> {
    let (text_opt, engine) = run_offline_image_ocr_status(image_path)?;
    Ok((text_opt.unwrap_or_default(), engine))
}

/// 对已授权白名单会话中的单条图片消息执行端侧离线文字识别，并同步更新本地混合检索索引与退避台账。
pub fn extract_message_image_ocr(
    store: &HybridStore,
    message_id: &str,
    explicit_image_path: Option<&Path>,
) -> Result<(ImageOcrRecord, NormalizedMessage)> {
    let msg = store
        .get_message_by_id(message_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到消息 {}", message_id)))?;

    let session = store
        .get_session(&msg.session_id)?
        .ok_or_else(|| WeSlackError::SessionNotWhitelisted(msg.session_id.clone()))?;
    if !session.whitelisted || session.blacklisted {
        return Err(WeSlackError::SessionNotWhitelisted(msg.session_id.clone()));
    }

    if let Some(existing) = store.get_image_ocr_record(message_id)? {
        if !existing.extracted_text.trim().is_empty() || existing.engine.ends_with(":no_text") {
            let refreshed = store.get_message_by_id(message_id)?.unwrap_or(msg);
            return Ok((existing, refreshed));
        }
    }

    let now = now_secs();
    let image_path = if let Some(p) = explicit_image_path {
        if let Err(err) = validate_image_file(p, true) {
            let _ = record_media_attempt_outcome(
                store.raw_conn(),
                message_id,
                "ocr",
                "retry",
                &err.to_string(),
                now,
            );
            return Err(err);
        }
        p.to_path_buf()
    } else {
        let cache_root = store
            .db_path()
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let queries = vec![(msg.message_id.clone(), msg.timestamp)];
        let resolved = resolve_session_decrypted_images(cache_root, &msg.session_id, &queries);
        match resolved.get(&msg.message_id).cloned() {
            Some(p) => p,
            None => {
                let err = WeSlackError::InvalidInput(format!(
                    "未在本机找到消息 {} 对应的已解密微信图片（请确认图片已在微信内查看加载）",
                    message_id
                ));
                let _ = record_media_attempt_outcome(
                    store.raw_conn(),
                    message_id,
                    "ocr",
                    "retry",
                    &err.to_string(),
                    now,
                );
                return Err(err);
            }
        }
    };

    let (text_opt, engine) = match run_offline_image_ocr_status(&image_path) {
        Ok(res) => res,
        Err(err) => {
            let _ = record_media_attempt_outcome(
                store.raw_conn(),
                message_id,
                "ocr",
                "retry",
                &err.to_string(),
                now,
            );
            return Err(err);
        }
    };

    match text_opt {
        Some(extracted_text) => {
            let rec = ImageOcrRecord {
                message_id: msg.message_id.clone(),
                session_id: msg.session_id.clone(),
                image_path: image_path.to_string_lossy().to_string(),
                extracted_text,
                engine,
                created_ts: now,
            };
            store.upsert_image_ocr_record(&rec)?;
            let _ = record_media_attempt_outcome(store.raw_conn(), message_id, "ocr", "done", "", now);
            let updated = store.get_message_by_id(message_id)?.unwrap_or(msg);
            Ok((rec, updated))
        }
        None => {
            // 纯照片无文字：写入 `:no_text` 哨兵防止反复重试饿死队列，但绝不覆写原消息 display_text
            let sentinel_engine = format!("{engine}:no_text");
            let rec = ImageOcrRecord {
                message_id: msg.message_id.clone(),
                session_id: msg.session_id.clone(),
                image_path: image_path.to_string_lossy().to_string(),
                extracted_text: String::new(),
                engine: sentinel_engine.clone(),
                created_ts: now,
            };
            let _ = store.raw_conn().execute(
                "INSERT INTO image_ocr_records(message_id, session_id, image_path, extracted_text, engine, created_ts)
                 VALUES (?1, ?2, ?3, '', ?4, ?5)
                 ON CONFLICT(message_id) DO UPDATE SET
                    image_path = excluded.image_path,
                    engine = excluded.engine,
                    created_ts = excluded.created_ts",
                params![
                    rec.message_id,
                    rec.session_id,
                    rec.image_path,
                    sentinel_engine,
                    now
                ],
            );
            let _ = record_media_attempt_outcome(
                store.raw_conn(),
                message_id,
                "ocr",
                "no_text",
                "",
                now,
            );
            Ok((rec, msg))
        }
    }
}

/// 带指数退避的后台批量图片 OCR（供 daemon tick 调用，防单个无图/纯照片毒丸阻塞热队列）。
pub fn process_recent_unocrd_images_with_backoff(
    store: &HybridStore,
    since_ts: i64,
    limit: usize,
    now_ts: i64,
) -> Result<Vec<(ImageOcrRecord, NormalizedMessage)>> {
    let _ = ensure_perception_backoff_schema(store.raw_conn());
    let cap = limit.clamp(1, 10);
    let candidates = store.list_recent_unocrd_image_messages(since_ts, (cap * 4).min(20))?;
    let mut processed = Vec::new();
    for imsg in candidates {
        if processed.len() >= cap {
            break;
        }
        if should_skip_media_attempt(store.raw_conn(), &imsg.message_id, "ocr", now_ts) {
            continue;
        }
        if let Ok((rec, updated)) = extract_message_image_ocr(store, &imsg.message_id, None) {
            if !rec.extracted_text.trim().is_empty() {
                processed.push((rec, updated));
            }
        }
    }
    Ok(processed)
}
