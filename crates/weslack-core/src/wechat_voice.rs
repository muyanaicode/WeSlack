//! 微信语音本机离线只读提取、SILK v3 解码与端侧离线转写。
//!
//! 严守安全红线：
//! - 仅读取已授权白名单会话在 `wechat-local-vault` 解密明文库 `media_*.db` 中的 `VoiceInfo` 字节；
//! - 绝不附加微信进程、不读内存、不写微信库、不上传语音音频至云端；
//! - 解码后的 WAV 缓存以 `0700` 目录 / `0600` 文件权限仅驻留本机私有目录。

use crate::error::{Result, WeSlackError};
use crate::models::{NormalizedMessage, VoiceTranscriptRecord};
use crate::security::{
    ensure_secure_data_dir, read_file_capped, sniff_media_ext, write_secure_file, MediaSniffKind,
};
use crate::storage::HybridStore;
use crate::vault_adapter::resolve_decrypted_vault_dir;
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const MAX_VOICE_BYTES: usize = 25 * 1024 * 1024;
const DEFAULT_ASR_TIMEOUT_SECS: u64 = 45;
const MACOS_ASR_TCC_COOLDOWN: Duration = Duration::from_secs(300);

fn macos_asr_tcc_denied_cache() -> &'static Mutex<Option<Instant>> {
    static CACHE: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn mark_macos_asr_tcc_denied() {
    if let Ok(mut guard) = macos_asr_tcc_denied_cache().lock() {
        *guard = Some(Instant::now());
    }
}

fn is_macos_asr_tcc_recently_denied() -> bool {
    macos_asr_tcc_denied_cache()
        .lock()
        .ok()
        .and_then(|g| *g)
        .map(|ts| ts.elapsed() < MACOS_ASR_TCC_COOLDOWN)
        .unwrap_or(false)
}

fn asr_timeout() -> Duration {
    let secs = std::env::var("WESLACK_ASR_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_ASR_TIMEOUT_SECS)
        .clamp(3, 180);
    Duration::from_secs(secs)
}

/// 带硬超时与并发管道读取的子进程执行，杜绝 ASR 引擎挂死阻塞后台守护线程。
fn run_command_with_timeout(cmd: &mut Command, timeout: Duration) -> std::io::Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout_pipe {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stderr_pipe {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait()? {
            Some(st) => break st,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "离线语音转写进程超时",
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn sha256_short(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7]
    )
}

/// 将单声道 16-bit LE PCM 字节流封装为标准 44 字节 RIFF/WAVE 文件（纯 Rust，零外部依赖）。
pub fn wrap_s16le_pcm_as_wav(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate
        .saturating_mul(channels as u32)
        .saturating_mul((bits_per_sample / 8) as u32);
    let block_align = channels.saturating_mul(bits_per_sample / 8);
    let data_len = pcm.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);

    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // AudioFormat = 1 (PCM)
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// 从 WAV 文件头估算时长（毫秒）。
pub fn estimate_wav_duration_ms(wav_bytes: &[u8]) -> u64 {
    if wav_bytes.len() < 44 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return 0;
    }
    let byte_rate = u32::from_le_bytes([
        wav_bytes[28],
        wav_bytes[29],
        wav_bytes[30],
        wav_bytes[31],
    ]);
    if byte_rate == 0 {
        return 0;
    }
    let payload_len = wav_bytes.len().saturating_sub(44) as u64;
    payload_len.saturating_mul(1000) / (byte_rate as u64)
}

fn parse_local_id_from_message_id(message_id: &str) -> Option<i64> {
    message_id.rsplit('-').next()?.trim().parse::<i64>().ok()
}

/// 从 `decrypted_dir/message/media_*.db` 只读提取指定会话与消息的原始语音音频字节。
pub fn load_voice_blob(
    decrypted_dir: &Path,
    session_id: &str,
    message_id: &str,
    timestamp: i64,
) -> Result<Vec<u8>> {
    let msg_dir = decrypted_dir.join("message");
    if !msg_dir.is_dir() {
        return Err(WeSlackError::VaultUnavailable(format!(
            "未找到本机语音明文目录：{}",
            msg_dir.display()
        )));
    }
    let mut media_dbs: Vec<PathBuf> = fs::read_dir(&msg_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("media_") && n.ends_with(".db"))
                .unwrap_or(false)
        })
        .collect();
    media_dbs.sort();

    if media_dbs.is_empty() {
        return Err(WeSlackError::VaultUnavailable(
            "本机明文库中未找到 media_*.db 语音数据库".to_string(),
        ));
    }

    let parsed_local_id = parse_local_id_from_message_id(message_id);

    for db_path in media_dbs {
        let Ok(conn) = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
            continue;
        };
        let chat_name_id: Option<i64> = conn
            .query_row(
                "SELECT rowid FROM Name2Id WHERE user_name = ?1 LIMIT 1",
                [session_id],
                |r| r.get(0),
            )
            .ok();
        let Some(cid) = chat_name_id else {
            continue;
        };

        // 1. 优先按 (chat_name_id, local_id) 精确匹配并按 data_index 拼接分片
        if let Some(lid) = parsed_local_id {
            if let Ok(mut stmt) = conn.prepare(
                "SELECT voice_data FROM VoiceInfo
                 WHERE chat_name_id = ?1 AND local_id = ?2
                 ORDER BY CAST(data_index AS INTEGER) ASC",
            ) {
                if let Ok(rows) = stmt.query_map(rusqlite::params![cid, lid], |r| r.get::<_, Vec<u8>>(0)) {
                    let mut combined = Vec::new();
                    for chunk in rows.flatten() {
                        if combined.len().saturating_add(chunk.len()) > MAX_VOICE_BYTES {
                            return Err(WeSlackError::InvalidInput(
                                "语音数据超过 25 MiB 安全上限".to_string(),
                            ));
                        }
                        combined.extend_from_slice(&chunk);
                    }
                    if !combined.is_empty() {
                        return Ok(combined);
                    }
                }
            }
        }

        // 2. 回退按时间戳 ±3 秒匹配最近同一条语音
        if timestamp > 0 {
            let matched_lid: Option<i64> = conn
                .query_row(
                    "SELECT local_id FROM VoiceInfo
                     WHERE chat_name_id = ?1 AND ABS(create_time - ?2) <= 3
                     ORDER BY ABS(create_time - ?2) ASC
                     LIMIT 1",
                    rusqlite::params![cid, timestamp],
                    |r| r.get(0),
                )
                .ok();
            if let Some(lid) = matched_lid {
                if let Ok(mut stmt) = conn.prepare(
                    "SELECT voice_data FROM VoiceInfo
                     WHERE chat_name_id = ?1 AND local_id = ?2
                     ORDER BY CAST(data_index AS INTEGER) ASC",
                ) {
                    if let Ok(rows) =
                        stmt.query_map(rusqlite::params![cid, lid], |r| r.get::<_, Vec<u8>>(0))
                    {
                        let mut combined = Vec::new();
                        for chunk in rows.flatten() {
                            if combined.len().saturating_add(chunk.len()) > MAX_VOICE_BYTES {
                                return Err(WeSlackError::InvalidInput(
                                    "语音数据超过 25 MiB 安全上限".to_string(),
                                ));
                            }
                            combined.extend_from_slice(&chunk);
                        }
                        if !combined.is_empty() {
                            return Ok(combined);
                        }
                    }
                }
            }
        }
    }

    Err(WeSlackError::InvalidInput(format!(
        "在本地 media_*.db 中未找到语音消息 {} 对应的音频数据（可能尚未在微信客户端下载播放）",
        message_id
    )))
}

fn is_amr_audio(blob: &[u8]) -> bool {
    blob.starts_with(b"#!AMR\n") || blob.starts_with(b"#!AMR-WB\n")
}

/// 将语音原始字节（WAV / 腾讯 SILK v3 / AMR / OGG / MP3 / M4A）解码为本机 `0600` PCM WAV 文件，返回估算时长（毫秒）。
pub fn decode_blob_to_wav(blob: &[u8], out_wav: &Path) -> Result<u64> {
    if blob.is_empty() || blob.len() > MAX_VOICE_BYTES {
        return Err(WeSlackError::InvalidInput(
            "语音数据为空或超过 25 MiB 安全上限".to_string(),
        ));
    }
    if let Some(parent) = out_wav.parent() {
        ensure_secure_data_dir(parent)?;
    }
    let sniff = sniff_media_ext(blob);
    if sniff == MediaSniffKind::Wav {
        write_secure_file(out_wav, blob)?;
        return Ok(estimate_wav_duration_ms(blob));
    }

    let tmp_stem = out_wav.with_extension("tmp_in");
    write_secure_file(&tmp_stem, blob)?;

    if sniff == MediaSniffKind::Silk {
        let result = decode_silk_file_to_wav(&tmp_stem, out_wav);
        let _ = fs::remove_file(&tmp_stem);
        return result;
    }

    if !matches!(
        sniff,
        MediaSniffKind::Ogg | MediaSniffKind::Mp3 | MediaSniffKind::M4a
    ) && !is_amr_audio(blob)
    {
        let _ = fs::remove_file(&tmp_stem);
        return Err(WeSlackError::InvalidInput(
            "拒绝解码非法或不受支持的语音容器（拦截伪造 SVG/HTML/HLS 等载荷）".to_string(),
        ));
    }

    // AMR / OGG / MP3 / M4A 回退到本机 ffmpeg（禁用 stdin 与网络协议）
    let ffmpeg_bins = ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "ffmpeg"];
    for bin in ffmpeg_bins {
        if let Ok(status) = Command::new(bin)
            .args([
                "-nostdin",
                "-protocol_whitelist",
                "file",
                "-y",
                "-i",
                &tmp_stem.to_string_lossy(),
                "-ar",
                "16000",
                "-ac",
                "1",
                &out_wav.to_string_lossy(),
            ])
            .status()
        {
            if status.success() && out_wav.is_file() {
                let _ = fs::remove_file(&tmp_stem);
                let wav_bytes = read_file_capped(out_wav, MAX_VOICE_BYTES, true)?;
                if sniff_media_ext(&wav_bytes) != MediaSniffKind::Wav {
                    return Err(WeSlackError::InvalidInput(
                        "解码输出的 WAV 文件魔数校验失败".to_string(),
                    ));
                }
                write_secure_file(out_wav, &wav_bytes)?;
                return Ok(estimate_wav_duration_ms(&wav_bytes));
            }
        }
    }
    let _ = fs::remove_file(&tmp_stem);
    Err(WeSlackError::StorageIo(
        "无法解码该微信语音格式（未找到可用的本机解码器）".to_string(),
    ))
}

fn decode_silk_file_to_wav(silk_path: &Path, out_wav: &Path) -> Result<u64> {
    // 1. 显式环境变量覆盖（测试与自定义解码器）
    if let Ok(custom) = std::env::var("WESLACK_SILK_DECODER") {
        let bin = custom.trim();
        if !bin.is_empty() {
            let status = Command::new(bin)
                .arg(silk_path)
                .arg(out_wav)
                .status()
                .map_err(|e| WeSlackError::StorageIo(format!("启动自定义 SILK 解码器失败: {}", e)))?;
            if status.success() && out_wav.is_file() {
                let bytes = read_file_capped(out_wav, MAX_VOICE_BYTES, true)?;
                if sniff_media_ext(&bytes) != MediaSniffKind::Wav {
                    return Err(WeSlackError::InvalidInput(
                        "自定义 SILK 解码器输出不是合法 WAV 文件".to_string(),
                    ));
                }
                write_secure_file(out_wav, &bytes)?;
                return Ok(estimate_wav_duration_ms(&bytes));
            }
        }
    }

    // 2. 本机 ~/.weslack/bin/silk-to-wav
    if let Ok(home) = std::env::var("HOME") {
        let local_bin = PathBuf::from(&home).join(".weslack/bin/silk-to-wav");
        if local_bin.is_file() {
            if let Ok(status) = Command::new(&local_bin).arg(silk_path).arg(out_wav).status() {
                if status.success() && out_wav.is_file() {
                    let bytes = read_file_capped(out_wav, MAX_VOICE_BYTES, true)?;
                    if sniff_media_ext(&bytes) != MediaSniffKind::Wav {
                        return Err(WeSlackError::InvalidInput(
                            "SILK 解码输出不是合法 WAV 文件".to_string(),
                        ));
                    }
                    write_secure_file(out_wav, &bytes)?;
                    return Ok(estimate_wav_duration_ms(&bytes));
                }
            }
        }
    }

    // 3. Python pilk 解码为 24000Hz s16le PCM，再由 Rust 封装标准 44 字节 RIFF/WAVE 头
    let pcm_path = out_wav.with_extension("tmp_pcm");
    let mut py_candidates = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        py_candidates.push(
            PathBuf::from(&home)
                .join(".local/share/wechat-local-vault/venv/bin/python")
                .to_string_lossy()
                .to_string(),
        );
    }
    py_candidates.push("/opt/homebrew/bin/python3".to_string());
    py_candidates.push("python3".to_string());

    for py in py_candidates {
        if py.starts_with('/') && !Path::new(&py).is_file() {
            continue;
        }
        let Ok(output) = Command::new(&py)
            .args([
                "-c",
                "import sys, pilk; pilk.decode(sys.argv[1], sys.argv[2], pcm_rate=24000)",
                &silk_path.to_string_lossy(),
                &pcm_path.to_string_lossy(),
            ])
            .output()
        else {
            continue;
        };
        if output.status.success() && pcm_path.is_file() {
            let pcm = read_file_capped(&pcm_path, MAX_VOICE_BYTES, true)?;
            let _ = fs::remove_file(&pcm_path);
            if !pcm.is_empty() {
                let wav = wrap_s16le_pcm_as_wav(&pcm, 24000, 1);
                write_secure_file(out_wav, &wav)?;
                return Ok(estimate_wav_duration_ms(&wav));
            }
        }
    }
    let _ = fs::remove_file(&pcm_path);

    Err(WeSlackError::VaultUnavailable(
        "未检测到本机 SILK v3 语音解码器（可在 wechat-local-vault 虚拟环境中安装 pilk 或配置 WESLACK_SILK_DECODER）"
            .to_string(),
    ))
}

fn find_local_ggml_model() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("WESLACK_WHISPER_MODEL") {
        let p = PathBuf::from(explicit.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let dir = PathBuf::from(home).join(".weslack/models");
        if let Ok(entries) = fs::read_dir(&dir) {
            let mut models: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("ggml-") && n.ends_with(".bin"))
                        .unwrap_or(false)
                })
                .collect();
            models.sort();
            if let Some(first) = models.into_iter().next() {
                return Some(first);
            }
        }
    }
    None
}

fn find_local_sherpa_sensevoice_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("WESLACK_SHERPA_MODEL_DIR") {
        let p = PathBuf::from(explicit.trim());
        if p.join("tokens.txt").is_file()
            && (p.join("model.int8.onnx").is_file() || p.join("model.onnx").is_file())
        {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home).join(".weslack/models/sense-voice");
        if p.join("tokens.txt").is_file()
            && (p.join("model.int8.onnx").is_file() || p.join("model.onnx").is_file())
        {
            return Some(p);
        }
    }
    None
}

fn find_local_mlx_whisper_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("WESLACK_MLX_WHISPER_MODEL") {
        let p = PathBuf::from(explicit.trim());
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home).join(".weslack/models/mlx-whisper");
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn ensure_macos_asr_helper() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let bin_dir = PathBuf::from(&home).join(".weslack/bin");
    let helper = bin_dir.join("weslack-asr-macos");
    if helper.is_file() {
        return Some(helper);
    }
    let swiftc = Path::new("/usr/bin/swiftc");
    if !swiftc.is_file() {
        return None;
    }
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("scripts/macos-asr.swift"));
    }
    candidates.push(PathBuf::from(&home).join("WeSlack/scripts/macos-asr.swift"));
    let src = candidates.into_iter().find(|p| p.is_file())?;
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

/// 100% 本机离线语音转文字（绝不将音频上传至任何外部服务器，所有子进程受有界超时保护）。
pub fn run_offline_asr(wav_path: &Path) -> Result<(String, String)> {
    let wav_bytes = read_file_capped(wav_path, MAX_VOICE_BYTES, true)?;
    if sniff_media_ext(&wav_bytes) != MediaSniffKind::Wav {
        return Err(WeSlackError::InvalidInput(format!(
            "待转写音频不是合法 WAV 文件：{}",
            wav_path.display()
        )));
    }
    let timeout = asr_timeout();
    // 1. 显式环境变量覆盖（测试与自定义离线引擎）
    if let Ok(custom) = std::env::var("WESLACK_VOICE_ASR_CMD") {
        let bin = custom.trim();
        if !bin.is_empty() {
            let mut cmd = Command::new(bin);
            cmd.arg(wav_path);
            let output = run_command_with_timeout(&mut cmd, timeout)
                .map_err(|e| WeSlackError::StorageIo(format!("启动本机语音转写命令失败: {}", e)))?;
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !text.is_empty() {
                    return Ok((text, "custom-local-asr".to_string()));
                }
            } else {
                let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(WeSlackError::StorageIo(format!("本机语音转写失败: {}", err)));
            }
        }
    }

    // 2. 2026 中文端侧高精引擎：SenseVoice / Paraformer（sherpa-onnx-offline 本地 ONNX 离线推理）
    if let Some(model_dir) = find_local_sherpa_sensevoice_dir() {
        let model_file = if model_dir.join("model.int8.onnx").is_file() {
            model_dir.join("model.int8.onnx")
        } else {
            model_dir.join("model.onnx")
        };
        let tokens_file = model_dir.join("tokens.txt");
        for bin in [
            "/opt/homebrew/bin/sherpa-onnx-offline",
            "/usr/local/bin/sherpa-onnx-offline",
            "sherpa-onnx-offline",
        ] {
            if bin.starts_with('/') && !Path::new(bin).is_file() {
                continue;
            }
            let mut cmd = Command::new(bin);
            cmd.args([
                &format!("--tokens={}", tokens_file.to_string_lossy()),
                &format!("--sense-voice-model={}", model_file.to_string_lossy()),
                "--sense-voice-use-itn=1",
                &wav_path.to_string_lossy(),
            ]);
            if let Ok(output) = run_command_with_timeout(&mut cmd, timeout) {
                if output.status.success() {
                    let combined = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    );
                    if let Some(text) = combined
                        .lines()
                        .rev()
                        .map(str::trim)
                        .find(|l| {
                            !l.is_empty()
                                && !l.starts_with('{')
                                && !l.contains("Elapsed")
                                && !l.contains("RTF")
                                && !l.ends_with(".wav")
                        })
                    {
                        return Ok((text.to_string(), "sherpa-sensevoice-local".to_string()));
                    }
                }
            }
        }
    }

    // 3. Apple Silicon MLX Whisper（本地缓存目录离线推理）
    if let Some(mlx_dir) = find_local_mlx_whisper_dir() {
        for bin in ["/opt/homebrew/bin/mlx_whisper", "/usr/local/bin/mlx_whisper", "mlx_whisper"] {
            if bin.starts_with('/') && !Path::new(bin).is_file() {
                continue;
            }
            let Some(out_dir) = wav_path.parent() else {
                continue;
            };
            let mut cmd = Command::new(bin);
            cmd.args([
                &wav_path.to_string_lossy(),
                "--model",
                &mlx_dir.to_string_lossy(),
                "--language",
                "zh",
                "--output-format",
                "txt",
                "--output-dir",
                &out_dir.to_string_lossy(),
            ]);
            if let Ok(output) = run_command_with_timeout(&mut cmd, timeout) {
                if output.status.success() {
                    let txt_path = wav_path.with_extension("txt");
                    if let Ok(raw) = fs::read_to_string(&txt_path) {
                        let _ = fs::remove_file(&txt_path);
                        let text = raw
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if !text.is_empty() {
                            return Ok((text, "mlx-whisper-local".to_string()));
                        }
                    }
                }
            }
        }
    }

    // 4. whisper.cpp (whisper-cli) + 本地 ggml 模型（Apple Silicon Metal 极速推理）
    if let Some(model_path) = find_local_ggml_model() {
        for bin in ["/opt/homebrew/bin/whisper-cli", "/usr/local/bin/whisper-cli", "whisper-cli"] {
            if bin.starts_with('/') && !Path::new(bin).is_file() {
                continue;
            }
            let mut cmd = Command::new(bin);
            cmd.args([
                "-m",
                &model_path.to_string_lossy(),
                "-l",
                "zh",
                "-nt",
                "-np",
                "-f",
                &wav_path.to_string_lossy(),
            ]);
            if let Ok(output) = run_command_with_timeout(&mut cmd, timeout) {
                if output.status.success() {
                    let text = String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !text.is_empty() {
                        return Ok((text, "whisper-cpp-local".to_string()));
                    }
                }
            }
        }
    }

    // 5. macOS 原生端侧 SFSpeechRecognizer 辅助工具（缓存 TCC 拒绝态 5 分钟避免反复刷失败）
    #[cfg(target_os = "macos")]
    if !is_macos_asr_tcc_recently_denied() {
        if let Some(mac_asr) = ensure_macos_asr_helper() {
            let mut cmd = Command::new(&mac_asr);
            cmd.arg(wav_path).arg("zh-CN");
            if let Ok(output) = run_command_with_timeout(&mut cmd, timeout) {
                if output.status.success() {
                    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                    if !text.is_empty() {
                        return Ok((text, "macos-ondevice-speech".to_string()));
                    }
                } else if matches!(output.status.code(), Some(4) | Some(5)) {
                    mark_macos_asr_tcc_denied();
                }
            }
        }
    }

    // 6. 本机已安装的 openai-whisper CLI（纯本地执行，不上传音频）
    for bin in ["/opt/homebrew/bin/whisper", "/usr/local/bin/whisper", "whisper"] {
        if bin.starts_with('/') && !Path::new(bin).is_file() {
            continue;
        }
        let Some(out_dir) = wav_path.parent() else {
            continue;
        };
        let mut cmd = Command::new(bin);
        cmd.args([
            &wav_path.to_string_lossy(),
            "--model",
            "small",
            "--language",
            "zh",
            "--fp16",
            "False",
            "--output_format",
            "txt",
            "--output_dir",
            &out_dir.to_string_lossy(),
        ]);
        if let Ok(output) = run_command_with_timeout(&mut cmd, timeout) {
            if output.status.success() {
                let txt_path = wav_path.with_extension("txt");
                if let Ok(raw) = fs::read_to_string(&txt_path) {
                    let _ = fs::remove_file(&txt_path);
                    let text = raw
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !text.is_empty() {
                        return Ok((text, "openai-whisper-local".to_string()));
                    }
                }
            }
        }
    }

    Err(WeSlackError::VaultUnavailable(
        "未检测到可用的本机离线语音识别引擎（支持 sherpa-onnx SenseVoice、mlx_whisper、whisper-cli、macOS 端侧语音识别或 WESLACK_VOICE_ASR_CMD）"
            .to_string(),
    ))
}

/// 探测本机是否具备快速离线转写能力（避免在无模型环境下阻塞对话上下文拼装）。
pub fn has_fast_offline_asr() -> bool {
    if std::env::var("WESLACK_VOICE_ASR_CMD")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
    {
        return true;
    }
    if find_local_sherpa_sensevoice_dir().is_some()
        && (Path::new("/opt/homebrew/bin/sherpa-onnx-offline").is_file()
            || Path::new("/usr/local/bin/sherpa-onnx-offline").is_file())
    {
        return true;
    }
    if find_local_mlx_whisper_dir().is_some()
        && (Path::new("/opt/homebrew/bin/mlx_whisper").is_file()
            || Path::new("/usr/local/bin/mlx_whisper").is_file())
    {
        return true;
    }
    if find_local_ggml_model().is_some()
        && (Path::new("/opt/homebrew/bin/whisper-cli").is_file()
            || Path::new("/usr/local/bin/whisper-cli").is_file())
    {
        return true;
    }
    if !is_macos_asr_tcc_recently_denied() {
        if let Ok(home) = std::env::var("HOME") {
            if PathBuf::from(home).join(".weslack/bin/weslack-asr-macos").is_file() {
                return true;
            }
        }
    }
    false
}

/// 对单条已授权白名单会话的语音消息执行本机离线提取、解码、转写与检索索引回写（带退避记录）。
pub fn transcribe_voice_message(
    store: &HybridStore,
    message_id: &str,
) -> Result<(VoiceTranscriptRecord, NormalizedMessage)> {
    let msg = store
        .get_message_by_id(message_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到消息 {}", message_id)))?;

    let session = store
        .get_session(&msg.session_id)?
        .ok_or_else(|| WeSlackError::SessionNotWhitelisted(msg.session_id.clone()))?;
    if !session.whitelisted || session.blacklisted {
        return Err(WeSlackError::SessionNotWhitelisted(msg.session_id.clone()));
    }

    // 幂等复用既有转写结果
    if let Some(existing) = store.get_voice_transcript(message_id)? {
        if !existing.transcript.trim().is_empty() {
            let refreshed = store.get_message_by_id(message_id)?.unwrap_or(msg);
            return Ok((existing, refreshed));
        }
    }

    let now = now_secs();
    let dec_dir = match resolve_decrypted_vault_dir(None) {
        Some(d) => d,
        None => {
            let err = WeSlackError::VaultUnavailable(
                "未找到本机 wechat-local-vault 解密目录".to_string(),
            );
            let _ = crate::wechat_ocr::record_media_attempt_outcome(
                store.raw_conn(),
                message_id,
                "voice",
                "retry",
                &err.to_string(),
                now,
            );
            return Err(err);
        }
    };

    let blob = match load_voice_blob(&dec_dir, &msg.session_id, &msg.message_id, msg.timestamp) {
        Ok(b) => b,
        Err(err) => {
            let _ = crate::wechat_ocr::record_media_attempt_outcome(
                store.raw_conn(),
                message_id,
                "voice",
                "retry",
                &err.to_string(),
                now,
            );
            return Err(err);
        }
    };

    let voice_dir = store
        .db_path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("media/voice");
    ensure_secure_data_dir(&voice_dir)?;
    let wav_path = voice_dir.join(format!("{}.wav", sha256_short(&msg.message_id)));
    let duration_ms = match decode_blob_to_wav(&blob, &wav_path) {
        Ok(ms) => ms,
        Err(err) => {
            let _ = crate::wechat_ocr::record_media_attempt_outcome(
                store.raw_conn(),
                message_id,
                "voice",
                "retry",
                &err.to_string(),
                now,
            );
            return Err(err);
        }
    };

    let (transcript, engine) = match run_offline_asr(&wav_path) {
        Ok(res) => res,
        Err(err) => {
            let _ = crate::wechat_ocr::record_media_attempt_outcome(
                store.raw_conn(),
                message_id,
                "voice",
                "retry",
                &err.to_string(),
                now,
            );
            return Err(err);
        }
    };
    let rec = VoiceTranscriptRecord {
        message_id: msg.message_id.clone(),
        session_id: msg.session_id.clone(),
        duration_ms,
        wav_path: wav_path.to_string_lossy().to_string(),
        transcript,
        engine,
        created_ts: now,
    };
    store.upsert_voice_transcript(&rec)?;
    let _ = crate::wechat_ocr::record_media_attempt_outcome(
        store.raw_conn(),
        message_id,
        "voice",
        "done",
        "",
        now,
    );
    let updated_msg = store.get_message_by_id(message_id)?.unwrap_or(msg);
    Ok((rec, updated_msg))
}

/// 带指数退避的后台批量语音转写（供 daemon tick 调用，防止未下载音频饿死队列）。
pub fn process_recent_untranscribed_voices_with_backoff(
    store: &HybridStore,
    since_ts: i64,
    limit: usize,
    now_ts: i64,
) -> Result<Vec<(VoiceTranscriptRecord, NormalizedMessage)>> {
    let _ = crate::wechat_ocr::ensure_perception_backoff_schema(store.raw_conn());
    let cap = limit.clamp(1, 10);
    let candidates = store.list_recent_priority_untranscribed_voices(since_ts, (cap * 4).min(20))?;
    let mut processed = Vec::new();
    for vmsg in candidates {
        if processed.len() >= cap {
            break;
        }
        if crate::wechat_ocr::should_skip_media_attempt(
            store.raw_conn(),
            &vmsg.message_id,
            "voice",
            now_ts,
        ) {
            continue;
        }
        if let Ok(pair) = transcribe_voice_message(store, &vmsg.message_id) {
            processed.push(pair);
        }
    }
    Ok(processed)
}

/// 批量转写指定白名单会话（或全库白名单）中尚未转写的最近语音消息。
pub fn transcribe_session_voices(
    store: &HybridStore,
    session_id: Option<&str>,
    limit: usize,
) -> Result<Vec<VoiceTranscriptRecord>> {
    if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
        let session = store
            .get_session(sid)?
            .ok_or_else(|| WeSlackError::SessionNotWhitelisted(sid.to_string()))?;
        if !session.whitelisted || session.blacklisted {
            return Err(WeSlackError::SessionNotWhitelisted(sid.to_string()));
        }
    }
    let pending = store.list_untranscribed_voice_messages(session_id, limit.clamp(1, 20))?;
    let mut done = Vec::new();
    for msg in pending {
        if let Ok((rec, _)) = transcribe_voice_message(store, &msg.message_id) {
            done.push(rec);
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_pcm_as_valid_wav_and_estimates_duration() {
        // 0.5 秒 24000Hz 单声道 16-bit PCM = 24000 字节
        let pcm = vec![0u8; 24000];
        let wav = wrap_s16le_pcm_as_wav(&pcm, 24000, 1);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 24000);
        assert_eq!(estimate_wav_duration_ms(&wav), 500);
    }
}
