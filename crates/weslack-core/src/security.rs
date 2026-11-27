use crate::error::{Result, WeSlackError};
use regex::Regex;
use std::fs;
use std::path::Path;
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
    let phone_re = PHONE_RE.get_or_init(|| {
        Regex::new(r"(?P<prefix>\b1[3-9]\d)\d{4}(?P<suffix>\d{4}\b)").expect("valid phone regex")
    });
    let card_re = CARD_RE.get_or_init(|| {
        Regex::new(r"\b(?:\d[ -]*?){16,19}\b").expect("valid card regex")
    });

    let step1 = secret_re.replace_all(input, "[已脱敏密钥]");
    let step2 = card_re.replace_all(&step1, "[已脱敏卡号]");
    phone_re
        .replace_all(&step2, "${prefix}****${suffix}")
        .into_owned()
}
