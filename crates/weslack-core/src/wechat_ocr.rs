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
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MAX_IMAGE_BYTES: usize = 25 * 1024 * 1024;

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

/// 在本机离线执行图片文字识别（优先自定义命令 -> macOS 原生 Vision -> 本地 Tesseract）。
pub fn run_offline_image_ocr(image_path: &Path) -> Result<(String, String)> {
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
                if !text.is_empty() {
                    return Ok((text, "custom-local-ocr".to_string()));
                }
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
                if !text.is_empty() {
                    return Ok((text, "macos-vision-ocr".to_string()));
                }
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
                if !text.is_empty() {
                    return Ok((text, "tesseract-local".to_string()));
                }
            }
        }
    }

    Err(WeSlackError::VaultUnavailable(
        "未检测到可用的本机离线图片文字识别引擎（支持 macOS 原生 Vision OCR、tesseract 或 WESLACK_IMAGE_OCR_CMD）"
            .to_string(),
    ))
}

/// 对已授权白名单会话中的单条图片消息执行端侧离线文字识别，并同步更新本地混合检索索引。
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
        if !existing.extracted_text.trim().is_empty() {
            let refreshed = store.get_message_by_id(message_id)?.unwrap_or(msg);
            return Ok((existing, refreshed));
        }
    }

    let image_path = if let Some(p) = explicit_image_path {
        validate_image_file(p, true)?;
        p.to_path_buf()
    } else {
        let cache_root = store
            .db_path()
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let queries = vec![(msg.message_id.clone(), msg.timestamp)];
        let resolved = resolve_session_decrypted_images(cache_root, &msg.session_id, &queries);
        resolved.get(&msg.message_id).cloned().ok_or_else(|| {
            WeSlackError::InvalidInput(format!(
                "未在本机找到消息 {} 对应的已解密微信图片（请确认图片已在微信内查看加载）",
                message_id
            ))
        })?
    };

    let (extracted_text, engine) = run_offline_image_ocr(&image_path)?;
    let rec = ImageOcrRecord {
        message_id: msg.message_id.clone(),
        session_id: msg.session_id.clone(),
        image_path: image_path.to_string_lossy().to_string(),
        extracted_text,
        engine,
        created_ts: now_secs(),
    };
    store.upsert_image_ocr_record(&rec)?;
    let updated = store.get_message_by_id(message_id)?.unwrap_or(msg);
    Ok((rec, updated))
}
