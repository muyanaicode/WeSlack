use crate::error::{Result, WeSlackError};
use regex::Regex;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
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

/// 原子写入受限文件（Unix 下目录 0700、临时文件创建即 0600、sync 后 rename 覆盖目标）。
pub fn write_secure_file_atomic(path: &Path, content: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            ensure_secure_data_dir(parent)?;
        }
    }
    let tmp = path.with_extension("json.tmp");
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)?;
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
