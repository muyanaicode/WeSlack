use crate::error::{Result, WeSlackError};
use crate::models::{ContactEntry, RawChatMessage, VaultDatabaseItem, VaultStatusReport};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn default_wechat_vault_bin() -> PathBuf {
    if let Ok(custom) = std::env::var("WESLACK_VAULT_BIN") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".local/bin/wechat-vault")
}

/// 复用本机已安装的 `~/.local/bin/wechat-vault` 本地只读命令行数据源。
/// 严守三条边界：
/// 1. 绝不复制明文 SQLite 库到项目工作区；
/// 2. 绝不触发抓 key 或触碰微信 UI；
/// 3. 会话同步默认设为未勾选白名单（opt-in），用户显式授权后才拉取对应会话历史入库。
pub struct WechatVaultAdapter {
    cli_path: PathBuf,
    decrypted_dir_override: Option<PathBuf>,
    windows_snapshot_dir: Option<PathBuf>,
}

impl WechatVaultAdapter {
    pub fn new(
        cli_override: Option<&str>,
        decrypted_dir_override: Option<&str>,
        windows_snapshot_dir: Option<&str>,
    ) -> Self {
        let cli_path = cli_override
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "~/.local/bin/wechat-vault")
            .map(expand_tilde)
            .unwrap_or_else(default_wechat_vault_bin);

        let decrypted_dir_override = decrypted_dir_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(expand_tilde);

        let windows_snapshot_dir = windows_snapshot_dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(expand_tilde);

        Self {
            cli_path,
            decrypted_dir_override,
            windows_snapshot_dir,
        }
    }

    pub fn cli_path(&self) -> &Path {
        &self.cli_path
    }

    pub fn is_installed(&self) -> bool {
        self.cli_path.is_file()
    }

    fn run_vault(&self, args: &[&str], tolerate_fts: bool) -> Result<String> {
        if !self.is_installed() {
            return Err(WeSlackError::VaultUnavailable(format!(
                "未找到本机 wechat-vault 可执行入口：{}",
                self.cli_path.display()
            )));
        }

        let mut cmd = Command::new(&self.cli_path);
        if let Some(snap_dir) = &self.windows_snapshot_dir {
            cmd.arg("snapshot")
                .arg("--snapshot")
                .arg(snap_dir.as_os_str());
        } else if let Some(dec_dir) = &self.decrypted_dir_override {
            cmd.arg("--decrypted-dir").arg(dec_dir.as_os_str());
        }
        cmd.args(args);

        let output = cmd
            .output()
            .map_err(|e| WeSlackError::VaultUnavailable(format!("启动 wechat-vault 失败: {}", e)))?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        // 仅允许非核心 FTS 索引库失败；若 message_0 / session 等主库 MISS 必须显式报错，绝不静默吞错
        if !output.status.success() && !(tolerate_fts && is_fts_only_decrypt_warning(&stdout)) {
            let tail: String = stderr
                .chars()
                .chain(stdout.chars())
                .rev()
                .take(240)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            return Err(WeSlackError::VaultUnavailable(format!(
                "wechat-vault 子命令执行异常: {}",
                tail.trim()
            )));
        }
        Ok(stdout)
    }

    /// 只读探测本机 wechat-local-vault 解密库就绪状态（脱敏返回，不暴露个人目录明文或 wxid）。
    pub fn status(&self) -> VaultStatusReport {
        if !self.is_installed() {
            return VaultStatusReport {
                cli_installed: false,
                vault_ready: false,
                available_db_count: 0,
                total_db_count: 0,
                databases: Vec::new(),
                mode_label: "not_installed".to_string(),
            };
        }

        if let Some(snap_dir) = &self.windows_snapshot_dir {
            return match self.run_vault(&["validate", "--format", "json"], false) {
                Ok(_) => VaultStatusReport {
                    cli_installed: true,
                    vault_ready: snap_dir.exists(),
                    available_db_count: 1,
                    total_db_count: 1,
                    databases: vec![VaultDatabaseItem {
                        path: "windows_snapshot".to_string(),
                        available: snap_dir.exists(),
                    }],
                    mode_label: "windows_snapshot".to_string(),
                },
                Err(_) => VaultStatusReport {
                    cli_installed: true,
                    vault_ready: false,
                    available_db_count: 0,
                    total_db_count: 1,
                    databases: Vec::new(),
                    mode_label: "windows_snapshot_invalid".to_string(),
                },
            };
        }

        match self.run_vault(&["status", "--format", "json"], false) {
            Ok(raw) => {
                let parsed: Value = serde_json::from_str(&raw).unwrap_or_default();
                let exists = parsed
                    .get("exists")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let dbs: Vec<VaultDatabaseItem> = parsed
                    .get("databases")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|item| VaultDatabaseItem {
                                path: item
                                    .get("path")
                                    .and_then(|p| p.as_str())
                                    .unwrap_or("unknown")
                                    .to_string(),
                                available: item
                                    .get("available")
                                    .and_then(|a| a.as_bool())
                                    .unwrap_or(false),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let avail = dbs.iter().filter(|d| d.available).count();
                let total = dbs.len();
                VaultStatusReport {
                    cli_installed: true,
                    vault_ready: exists && avail > 0,
                    available_db_count: avail,
                    total_db_count: total,
                    databases: dbs,
                    mode_label: "macos_local_vault".to_string(),
                }
            }
            Err(_) => VaultStatusReport {
                cli_installed: true,
                vault_ready: false,
                available_db_count: 0,
                total_db_count: 0,
                databases: Vec::new(),
                mode_label: "vault_uninitialized".to_string(),
            },
        }
    }

    /// 增量刷新本机已解密快照（完全复用 `wechat-vault decrypt --mode incremental`，不触碰微信界面）。
    pub fn refresh_incremental(&self) -> Result<String> {
        if self.windows_snapshot_dir.is_some() {
            return Err(WeSlackError::InvalidInput(
                "Windows 离线快照模式不支持触发本机增量解密刷新".to_string(),
            ));
        }
        self.run_vault(&["decrypt", "--mode", "incremental"], true)
    }

    /// 后台常驻静默增量刷新（附加 `--no-manifest` 防止产生海量清单小文件；若旧版脚本不支持则自动回退）。
    pub fn refresh_incremental_quiet(&self) -> Result<String> {
        if self.windows_snapshot_dir.is_some() {
            return Ok(String::new());
        }
        match self.run_vault(&["decrypt", "--mode", "incremental", "--no-manifest"], true) {
            Ok(out) => Ok(out),
            Err(_) => self.run_vault(&["decrypt", "--mode", "incremental"], true),
        }
    }

    /// 读取最近会话元数据（仅返回群聊/会话列表供用户在白名单中显式勾选，不自动入库聊天正文）。
    pub fn fetch_recent_sessions(&self, limit: usize) -> Result<Vec<VaultSessionItem>> {
        let lim_str = limit.clamp(1, 5000).to_string();
        let sub = if self.windows_snapshot_dir.is_some() {
            vec!["chats", "--limit", lim_str.as_str(), "--format", "json"]
        } else {
            vec!["sessions", "--limit", lim_str.as_str(), "--format", "json"]
        };
        let raw = self.run_vault(&sub, false)?;
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| WeSlackError::VaultUnavailable(format!("解析会话 JSON 失败: {}", e)))?;

        let arr = if let Some(a) = val.as_array() {
            a.clone()
        } else if let Some(a) = val.get("chats").and_then(|c| c.as_array()) {
            a.clone()
        } else {
            Vec::new()
        };

        let mut items = Vec::with_capacity(arr.len());
        for entry in arr {
            let username = entry
                .get("username")
                .or_else(|| entry.get("chat_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if username.is_empty() || username.starts_with("gh_") || username == "brandsessionholder" {
                continue;
            }
            let title = entry
                .get("chat")
                .or_else(|| entry.get("display_name"))
                .and_then(|v| v.as_str())
                .unwrap_or(&username)
                .trim()
                .to_string();
            let is_group = entry
                .get("is_group")
                .and_then(|v| v.as_bool())
                .unwrap_or_else(|| username.contains("@chatroom"));
            let timestamp = entry
                .get("timestamp")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let unread = entry.get("unread").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            items.push(VaultSessionItem {
                session_id: username,
                title,
                is_group,
                unread,
                last_active_ts: timestamp,
            });
        }
        Ok(items)
    }

    /// 按已授权会话拉取历史消息（直接复用 wechat-vault 的 zstd 解码、发送人映射与 --media 文件桥）。
    pub fn fetch_chat_history(
        &self,
        chat_id_or_name: &str,
        start_time: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RawChatMessage>> {
        let lim_str = limit.clamp(1, 5000).to_string();
        let mut args: Vec<&str> = vec!["history", chat_id_or_name, "--limit", &lim_str, "--format", "json"];
        if self.windows_snapshot_dir.is_none() {
            args.push("--media");
        }
        if let Some(st) = start_time.filter(|s| !s.trim().is_empty()) {
            args.push("--start-time");
            args.push(st);
        }

        let raw = self.run_vault(&args, false)?;
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| WeSlackError::VaultUnavailable(format!("解析 history JSON 失败: {}", e)))?;

        let session_id = val
            .get("username")
            .and_then(|v| v.as_str())
            .unwrap_or(chat_id_or_name)
            .to_string();
        let session_title = val
            .get("chat")
            .and_then(|v| v.as_str())
            .unwrap_or(chat_id_or_name)
            .to_string();

        let empty = Vec::new();
        let msgs = val
            .get("messages")
            .and_then(|v| v.as_array())
            .unwrap_or(&empty);

        let mut out = Vec::with_capacity(msgs.len());
        for m in msgs {
            let local_id = m
                .get("local_id")
                .map(|v| v.to_string().trim_matches('"').to_string())
                .unwrap_or_else(|| "0".to_string());
            let db_tag = m
                .get("db")
                .and_then(|v| v.as_str())
                .unwrap_or("vault");
            let local_type = m.get("local_type").and_then(|v| v.as_u64()).unwrap_or(1);
            let base_type = local_type & 0xFFFF_FFFF;
            let sub_type = local_type >> 32;

            let content = m
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let sender_name = m
                .get("sender")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("群成员")
                .to_string();
            let sender_id = m
                .get("sender_username")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&sender_name)
                .to_string();
            let ts = m.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);

            let msg_type = classify_vault_msg_type(base_type, sub_type, &content);
            out.push(RawChatMessage {
                message_id: format!("vault-{}-{}-{}", session_id, db_tag, local_id),
                session_id: session_id.clone(),
                session_title: session_title.clone(),
                sender_id,
                sender_name,
                timestamp: ts,
                msg_type,
                content,
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".to_string(),
            });
        }
        Ok(out)
    }

    pub fn fetch_contacts(&self, query: Option<&str>, limit: usize) -> Result<Vec<ContactEntry>> {
        let lim_str = limit.clamp(1, 5000).to_string();
        let mut args = vec!["contacts", "--limit", &lim_str, "--format", "json"];
        if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
            args.push("--query");
            args.push(q);
        }
        let raw = self.run_vault(&args, false)?;
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| WeSlackError::VaultUnavailable(format!("解析 contacts JSON 失败: {}", e)))?;
        let empty = Vec::new();
        let arr = val
            .get("contacts")
            .and_then(|v| v.as_array())
            .unwrap_or(&empty);

        Ok(arr
            .iter()
            .map(|c| {
                let is_group = c.get("is_group").and_then(|v| v.as_bool()).unwrap_or(false);
                ContactEntry {
                    contact_id: c
                        .get("username")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    display_name: c
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    organization_hint: c
                        .get("remark")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    role_hint: Some(if is_group { "微信群聊" } else { "微信联系人" }.to_string()),
                }
            })
            .filter(|c| !c.contact_id.is_empty())
            .collect())
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VaultSessionItem {
    pub session_id: String,
    pub title: String,
    pub is_group: bool,
    pub unread: usize,
    pub last_active_ts: i64,
}

fn classify_vault_msg_type(base_type: u64, sub_type: u64, content: &str) -> String {
    match base_type {
        3 => "image".to_string(),
        34 => "voice".to_string(),
        49 => {
            if sub_type == 19 || sub_type == 24 || content.contains("聊天记录") {
                "forward".to_string()
            } else if sub_type == 57 {
                "quote".to_string()
            } else {
                "link_or_file".to_string()
            }
        }
        _ => "text".to_string(),
    }
}

fn expand_tilde(path_str: &str) -> PathBuf {
    if let Some(rest) = path_str.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path_str)
}

/// 严格校验增量解密输出：含 `Done:` 时，若存在 `MISS` 行则必须全部属 `*_fts*` 索引库，
/// 无 `MISS` 行时须显式标明仅跳过 FTS；主库 `message_0`/`session` 失败一律返回 false。
pub fn is_fts_only_decrypt_warning(stdout: &str) -> bool {
    if !stdout.contains("Done:") {
        return false;
    }
    let mut miss_dbs: Vec<&str> = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("MISS ") {
            if let Some(db_token) = rest.split_whitespace().next() {
                miss_dbs.push(db_token.trim_end_matches(':'));
            }
        }
    }
    if !miss_dbs.is_empty() {
        miss_dbs.iter().all(|name| name.to_ascii_lowercase().contains("fts"))
    } else {
        stdout.to_ascii_lowercase().contains("fts")
    }
}

#[cfg(test)]
mod tests {
    use super::is_fts_only_decrypt_warning;

    #[test]
    fn fts_tolerance_rejects_message_or_session_miss_and_allows_fts_only() {
        let fts_only = "OK message_0 -> out\nMISS message_fts : fts err\nMISS contact/contact_fts.db : fts err\nDone: 1 decrypted, 2 failed, 5 skipped\n";
        assert!(is_fts_only_decrypt_warning(fts_only));

        let legacy_fts = "Incremental refresh... Done: 2 databases updated (FTS skipped)\n";
        assert!(is_fts_only_decrypt_warning(legacy_fts));

        let msg_miss = "MISS message_0 : WAL recovery requires local tool\nMISS session : Operation not permitted\nDone: 0 decrypted, 2 failed, 5 skipped\n";
        assert!(!is_fts_only_decrypt_warning(msg_miss));

        let empty_done = "Done: 0 decrypted, 0 failed, 0 skipped\n";
        assert!(!is_fts_only_decrypt_warning(empty_done));
    }
}
