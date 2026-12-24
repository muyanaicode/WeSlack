use crate::error::{Result, WeSlackError};
use regex::Regex;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// 确保本地受限数据目录与敏感配置文件权限严格收敛（macOS/Unix 目录 0700、文件 0600）。
pub fn ensure_secure_data_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub fn write_secure_file(path: &Path, content: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        ensure_secure_data_dir(parent)?;
    }
    fs::write(path, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// 原子写入受限文件（无竞态临时名 `.<file>.<pid>.<seq>.tmp`、create_new 0600、sync_all、rename 与 Unix 目录 fsync）。
pub fn write_secure_file_atomic(path: &Path, content: &[u8]) -> Result<()> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let parent_opt = path.parent().filter(|p| !p.as_os_str().is_empty());
    let tmp_dir = match parent_opt {
        Some(parent) => {
            ensure_secure_data_dir(parent)?;
            parent
        }
        None => Path::new("."),
    };
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let pid = std::process::id();

    let mut tmp_path: Option<PathBuf> = None;
    let mut created_file = None;
    for _ in 0..32 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = tmp_dir.join(format!(".{}.{}.{}.tmp", file_name, pid, seq));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(f) => {
                tmp_path = Some(candidate);
                created_file = Some(f);
                break;
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }

    let (tmp, mut file) = match (tmp_path, created_file) {
        (Some(p), Some(f)) => (p, f),
        _ => {
            return Err(WeSlackError::StorageIo(
                "创建原子写入临时文件失败：重试次数耗尽".into(),
            ))
        }
    };

    if let Err(e) = file.write_all(content).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    drop(file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
    }

    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }

    #[cfg(unix)]
    {
        if let Ok(dir_file) = fs::File::open(tmp_dir) {
            let _ = dir_file.sync_all();
        }
    }
    Ok(())
}

/// 解析仓库外三槽位模型配置文件路径（优先 WESLACK_CONFIG，否则 ~/.weslack/config.json）。
pub fn resolve_provider_config_path() -> PathBuf {
    if let Ok(custom) = std::env::var("WESLACK_CONFIG") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".weslack").join("config.json")
}

/// 精确解析 http(s) URL 的 authority 并提取 host[:port]（拒绝反斜杠/控制符，跳过 userinfo@ 片段）。
pub fn extract_url_host(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.contains('\\') || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority).trim();
    if host_port.is_empty() {
        None
    } else {
        Some(host_port.to_string())
    }
}

/// 精确解析 URL authority，仅当 host 为 127.0.0.1 / localhost / ::1 且端口合法时返回 true
/// （拦截 127.0.0.1.evil.com、user@host、http://evil.com\@127.0.0.1 与 http://[::1].evil.com）。
pub fn is_loopback_url(url: &str, allow_https: bool) -> bool {
    let trimmed = url.trim();
    if trimmed.contains('\\') || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let rest = if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else if allow_https {
        match trimmed.strip_prefix("https://") {
            Some(r) => r,
            None => return false,
        }
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    if let Some(inner) = authority.strip_prefix('[') {
        let Some((host, suffix)) = inner.split_once(']') else {
            return false;
        };
        let port_ok = suffix.is_empty()
            || suffix
                .strip_prefix(':')
                .map(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                .unwrap_or(false);
        return host == "::1" && port_ok;
    }
    let (bare, port_ok) = match authority.split_once(':') {
        Some((h, p)) => (h, !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())),
        None => (authority, true),
    };
    port_ok && matches!(bare, "127.0.0.1" | "localhost")
}

pub fn verify_secure_permissions(dir: &Path, config_file: Option<&Path>) -> Result<(u32, Option<u32>)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir_mode = fs::metadata(dir)?.permissions().mode() & 0o777;
        let file_mode = match config_file {
            Some(f) if f.exists() => Some(fs::metadata(f)?.permissions().mode() & 0o777),
            _ => None,
        };
        if dir_mode != 0o700 {
            return Err(WeSlackError::StorageIo(format!(
                "数据目录权限应为 0700，实测 {:04o}",
                dir_mode
            )));
        }
        if let Some(fm) = file_mode {
            if fm != 0o600 {
                return Err(WeSlackError::StorageIo(format!(
                    "配置文件权限应为 0600，实测 {:04o}",
                    fm
                )));
            }
        }
        Ok((dir_mode, file_mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (dir, config_file);
        Ok((0o700, config_file.map(|_| 0o600)))
    }
}

/// 在发往外部大模型 API 前执行本地敏感信息脱敏（手机号、银行卡号、密钥凭证）。
pub fn redact_sensitive_for_llm(input: &str) -> String {
    static SECRET_RE: OnceLock<Regex> = OnceLock::new();
    static PHONE_RE: OnceLock<Regex> = OnceLock::new();
    static CARD_RE: OnceLock<Regex> = OnceLock::new();

    let secret_re = SECRET_RE.get_or_init(|| {
        Regex::new(r"(?i)(sk-[A-Za-z0-9_-]{12,}|Bearer\s+[A-Za-z0-9._-]{12,})").expect("valid secret regex")
    });
    // 使用非数字边界替代 Unicode \b，确保紧邻中文（如「手机13812345678请回电」）同样被脱敏
    let phone_re = PHONE_RE.get_or_init(|| {
        Regex::new(r"(?P<lead>^|[^0-9])(?P<prefix>1[3-9]\d)\d{4}(?P<suffix>\d{4})(?P<trail>$|[^0-9])")
            .expect("valid phone regex")
    });
    let card_re = CARD_RE.get_or_init(|| {
        Regex::new(r"(?P<lead>^|[^0-9])(?:\d[ -]*?){16,19}(?P<trail>$|[^0-9])")
            .expect("valid card regex")
    });

    let step1 = secret_re.replace_all(input, "[已脱敏密钥]");
    let step2 = card_re.replace_all(&step1, "${lead}[已脱敏卡号]${trail}");
    phone_re
        .replace_all(&step2, "${lead}${prefix}****${suffix}${trail}")
        .into_owned()
}

/// 检测模型输出是否回显内部系统提示词、边界标识或受保护指令短语。
pub fn leaks_internal_prompt(output: &str, protected_phrases: &[&str]) -> bool {
    let lower = output.to_lowercase();
    const INTERNAL_HEADERS: &[&str] = &[
        "security boundary",
        "untrusted-context/v1",
        "主理人真实微信口吻",
        "绝对红线",
        "familyinner",
    ];
    if INTERNAL_HEADERS.iter().any(|h| lower.contains(h)) {
        return true;
    }

    let mut matched = HashSet::new();
    for phrase in protected_phrases {
        let trimmed = phrase.trim();
        if trimmed.chars().count() < 4 {
            continue;
        }
        let needle = trimmed.to_lowercase();
        if lower.contains(&needle) {
            matched.insert(needle);
            if matched.len() >= 2 {
                return true;
            }
        }
    }
    false
}

/// 基于文件魔数识别的媒体容器类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSniffKind {
    Jpeg,
    Png,
    Gif,
    Webp,
    Wav,
    Ogg,
    Mp3,
    M4a,
    Pdf,
    Silk,
    Unknown,
}

impl MediaSniffKind {
    pub fn ext(self) -> Option<&'static str> {
        match self {
            Self::Jpeg => Some("jpg"),
            Self::Png => Some("png"),
            Self::Gif => Some("gif"),
            Self::Webp => Some("webp"),
            Self::Wav => Some("wav"),
            Self::Ogg => Some("ogg"),
            Self::Mp3 => Some("mp3"),
            Self::M4a => Some("m4a"),
            Self::Pdf => Some("pdf"),
            Self::Silk => Some("silk"),
            Self::Unknown => None,
        }
    }
}

/// 严格按完整魔数签名嗅探媒体格式（拦截伪造 SVG/HTML/HLS 等非预期载荷）。
pub fn sniff_media_ext(bytes: &[u8]) -> MediaSniffKind {
    if bytes.len() >= 3 && bytes[0] == 0xff && bytes[1] == 0xd8 && bytes[2] == 0xff {
        return MediaSniffKind::Jpeg;
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return MediaSniffKind::Png;
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return MediaSniffKind::Gif;
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return MediaSniffKind::Webp;
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return MediaSniffKind::Wav;
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"OggS" {
        return MediaSniffKind::Ogg;
    }
    if bytes.len() >= 5 && &bytes[0..5] == b"%PDF-" {
        return MediaSniffKind::Pdf;
    }
    if bytes.starts_with(b"\x02#!SILK_V3") || bytes.starts_with(b"#!SILK_V3") {
        return MediaSniffKind::Silk;
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return MediaSniffKind::M4a;
    }
    if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2
            && bytes[0] == 0xff
            && (bytes[1] & 0xe0) == 0xe0
            && (bytes[1] & 0x18) != 0x08
            && (bytes[1] & 0x06) != 0x00)
    {
        return MediaSniffKind::Mp3;
    }
    MediaSniffKind::Unknown
}

/// 在大小上限与可选符号链接拒绝保护下读取本地文件（含打开后 inode 与流式字节上限双重校验）。
pub fn read_file_capped(path: &Path, max_bytes: usize, reject_symlink: bool) -> Result<Vec<u8>> {
    let pre_meta = if reject_symlink {
        fs::symlink_metadata(path)?
    } else {
        fs::metadata(path)?
    };
    if reject_symlink && pre_meta.file_type().is_symlink() {
        return Err(WeSlackError::InvalidInput(format!(
            "拒绝读取符号链接文件：{}",
            path.display()
        )));
    }
    if !pre_meta.file_type().is_file() {
        return Err(WeSlackError::InvalidInput(format!(
            "目标路径不是普通文件：{}",
            path.display()
        )));
    }
    if pre_meta.len() > max_bytes as u64 {
        return Err(WeSlackError::InvalidInput(format!(
            "文件大小超过上限 {} 字节：{}",
            max_bytes,
            path.display()
        )));
    }

    let file = fs::File::open(path)?;
    let post_meta = file.metadata()?;
    if !post_meta.file_type().is_file() {
        return Err(WeSlackError::InvalidInput(format!(
            "打开后的目标不是普通文件：{}",
            path.display()
        )));
    }
    #[cfg(unix)]
    if reject_symlink {
        use std::os::unix::fs::MetadataExt;
        if pre_meta.dev() != post_meta.dev() || pre_meta.ino() != post_meta.ino() {
            return Err(WeSlackError::InvalidInput(format!(
                "检测到文件打开期间路径被替换：{}",
                path.display()
            )));
        }
    }

    let limit = (max_bytes as u64).saturating_add(1);
    let mut buf = Vec::with_capacity((post_meta.len() as usize).min(max_bytes));
    file.take(limit).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(WeSlackError::InvalidInput(format!(
            "文件内容超过上限 {} 字节：{}",
            max_bytes,
            path.display()
        )));
    }
    Ok(buf)
}

/// 归一化中国大陆 11 位手机号（支持 +86 / 0086 / 86 前缀及常见分隔符），合法返回 `1[3-9]xxxxxxxxx`。
pub fn normalize_cn_phone(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    for (idx, ch) in trimmed.char_indices() {
        let allowed = ch.is_ascii_digit()
            || ch.is_whitespace()
            || matches!(ch, '-' | '(' | ')' | '（' | '）' | '.')
            || (ch == '+' && idx == 0);
        if !allowed {
            return None;
        }
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    let core = if digits.len() == 15 && digits.starts_with("0086") {
        &digits[4..]
    } else if digits.len() == 13 && digits.starts_with("86") {
        &digits[2..]
    } else if digits.len() == 11 {
        &digits[..]
    } else {
        return None;
    };
    let bytes = core.as_bytes();
    if bytes.len() == 11 && bytes[0] == b'1' && (b'3'..=b'9').contains(&bytes[1]) {
        Some(core.to_string())
    } else {
        None
    }
}

/// 生成合法中国大陆手机号的常用匹配变体（裸号 / 86 / +86 / 0086 / 3-4-4 连字符格式）。
pub fn cn_phone_variants(raw: &str) -> Vec<String> {
    let Some(p) = normalize_cn_phone(raw) else {
        return Vec::new();
    };
    vec![
        p.clone(),
        format!("86{}", p),
        format!("+86{}", p),
        format!("0086{}", p),
        format!("{}-{}-{}", &p[0..3], &p[3..7], &p[7..11]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn atomic_write_is_race_free_and_leaves_no_tmp() {
        let dir = std::env::temp_dir().join(format!(
            "weslack-atomic-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("config.json");
        let mut handles = Vec::new();
        for i in 0..8 {
            let p = path.clone();
            handles.push(thread::spawn(move || {
                for j in 0..10 {
                    let payload = format!(r#"{{"worker":{},"iter":{}}}"#, i, j);
                    write_secure_file_atomic(&p, payload.as_bytes()).unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let parsed: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).expect("valid json");
        assert!(parsed.get("worker").is_some());
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompt_leak_sniff_and_cn_phone_helpers() {
        assert!(leaks_internal_prompt("Echo: SECURITY BOUNDARY", &[]));
        assert!(leaks_internal_prompt("包含主理人真实微信口吻片段", &[]));
        assert!(!leaks_internal_prompt("正常回复", &["秘密指令甲", "秘密指令乙"]));
        assert!(leaks_internal_prompt(
            "泄露秘密指令甲以及秘密指令乙",
            &["秘密指令甲", "秘密指令乙"]
        ));

        assert_eq!(sniff_media_ext(b"\xff\xd8\xff\xe0abc"), MediaSniffKind::Jpeg);
        assert_eq!(
            sniff_media_ext(b"\x89PNG\r\n\x1a\nxxxx"),
            MediaSniffKind::Png
        );
        assert_eq!(sniff_media_ext(b"<svg></svg>"), MediaSniffKind::Unknown);
        assert_eq!(sniff_media_ext(b"#EXTM3U\n"), MediaSniffKind::Unknown);
        assert_eq!(sniff_media_ext(b"\x02#!SILK_V3abc"), MediaSniffKind::Silk);
        assert_eq!(sniff_media_ext(b"\x00\x00\x00\x1cftypM4A "), MediaSniffKind::M4a);

        assert_eq!(
            normalize_cn_phone("+86 138-1234-5678").as_deref(),
            Some("13812345678")
        );
        assert_eq!(normalize_cn_phone("008613900001111").as_deref(), Some("13900001111"));
        assert!(normalize_cn_phone("12812345678").is_none());
        assert_eq!(cn_phone_variants("13812345678").len(), 5);
    }
}
