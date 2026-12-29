use crate::error::{Result, WeSlackError};
use crate::models::{
    CircleTier, ContactEntry, ContactMomentItem, RawChatMessage, VaultDatabaseItem,
    VaultStatusReport,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const VAULT_STATUS_CACHE_TTL: Duration = Duration::from_secs(30);

type VaultStatusKey = (PathBuf, Option<PathBuf>);

fn vault_status_cache() -> &'static Mutex<HashMap<VaultStatusKey, (Instant, VaultStatusReport)>> {
    static CACHE: OnceLock<Mutex<HashMap<VaultStatusKey, (Instant, VaultStatusReport)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn invalidate_vault_status_cache() {
    if let Ok(mut guard) = vault_status_cache().lock() {
        guard.clear();
    }
}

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

    /// 只读探测本机 wechat-local-vault 解密库就绪状态（脱敏返回，不暴露个人目录明文或 wxid，30s TTL 缓存）。
    pub fn status(&self) -> VaultStatusReport {
        let key = (self.cli_path.clone(), self.windows_snapshot_dir.clone());
        if let Ok(guard) = vault_status_cache().lock() {
            if let Some((ts, cached)) = guard.get(&key) {
                if ts.elapsed() < VAULT_STATUS_CACHE_TTL {
                    return cached.clone();
                }
            }
        }
        let report = self.status_uncached();
        if let Ok(mut guard) = vault_status_cache().lock() {
            if guard.len() > 16 {
                guard.clear();
            }
            guard.insert(key, (Instant::now(), report.clone()));
        }
        report
    }

    fn status_uncached(&self) -> VaultStatusReport {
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
        let out = self.run_vault(&["decrypt", "--mode", "incremental"], true);
        invalidate_vault_status_cache();
        out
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
        let mut rich_targets: Vec<(usize, String, i64, u64)> = Vec::new();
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
            let idx = out.len();
            let needs_rich_xml = matches!(base_type, 42 | 48)
                || (base_type == 49
                    && (matches!(sub_type, 5 | 6 | 19 | 24 | 33 | 36 | 51 | 57 | 2000 | 2001)
                        || content.contains("聊天记录")
                        || content.starts_with("[文件]")));
            if needs_rich_xml {
                if let Ok(lid) = local_id.parse::<i64>() {
                    rich_targets.push((idx, db_tag.to_string(), lid, sub_type));
                }
            }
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
        if !rich_targets.is_empty() && self.windows_snapshot_dir.is_none() {
            self.enrich_rich_messages_from_decrypted_db(&session_id, &rich_targets, &mut out);
        }
        Ok(out)
    }

    /// 只读补全 `base_type == 49` 的合并转发 `<recorditem>` 与引用 `<refermsg>` 原始 XML。
    /// 直接从已解密明文库 `decrypted_dir/message/<db_tag>` 只读查询，不触碰微信进程或 WCDB。
    fn enrich_rich_messages_from_decrypted_db(
        &self,
        session_id: &str,
        targets: &[(usize, String, i64, u64)],
        out: &mut [RawChatMessage],
    ) {
        let Some(dec_dir) = resolve_decrypted_vault_dir(self.decrypted_dir_override.as_deref()) else {
            return;
        };
        let table = format!("Msg_{}", crate::wechat_media::md5_hex(session_id.as_bytes()));
        let mut by_db: HashMap<&str, Vec<(usize, i64, u64)>> = HashMap::new();
        for (idx, db_tag, local_id, sub_type) in targets {
            by_db.entry(db_tag.as_str()).or_default().push((*idx, *local_id, *sub_type));
        }
        for (db_tag, items) in by_db {
            let db_path = dec_dir.join("message").join(db_tag);
            if !db_path.is_file() {
                continue;
            }
            let Ok(conn) = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
                continue;
            };
            let sql = format!(
                "SELECT message_content, compress_content FROM [{}] WHERE local_id = ?1 LIMIT 1",
                table
            );
            let Ok(mut stmt) = conn.prepare(&sql) else {
                continue;
            };
            for (idx, local_id, sub_type) in items {
                let row: std::result::Result<(Option<rusqlite::types::Value>, Option<rusqlite::types::Value>), _> =
                    stmt.query_row([local_id], |r| Ok((r.get(0)?, r.get(1)?)));
                let Ok((mc, cc)) = row else {
                    continue;
                };
                let mc_str = decode_sqlite_maybe_zstd(mc.as_ref());
                let cc_str = decode_sqlite_maybe_zstd(cc.as_ref());
                let raw_xml = select_richest_xml_payload(mc_str, cc_str);
                let Some(mut xml) = raw_xml else {
                    continue;
                };
                if let Some(msg_pos) = xml.find("<msg") {
                    xml = xml[msg_pos..].trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
                }
                if xml.contains("<recorditem") || matches!(sub_type, 19 | 24) {
                    if crate::wechat_xml::parse_merged_forward_xml(&xml).is_some() {
                        out[idx].msg_type = "forward".to_string();
                        out[idx].content = xml;
                    }
                } else if xml.contains("<refermsg") || sub_type == 57 {
                    if let Some((outer, sender, preview)) = crate::wechat_xml::parse_quote_xml(&xml) {
                        out[idx].msg_type = "quote".to_string();
                        out[idx].content = outer;
                        out[idx].quoted_sender = Some(sender);
                        out[idx].quoted_preview = Some(preview);
                    }
                } else if sub_type == 6 || xml.contains("<appattach") {
                    if let Some(title) = crate::wechat_xml::extract_tag_text(&xml, "title") {
                        let clean_title = title.trim();
                        if !clean_title.is_empty() && !out[idx].content.contains(clean_title) {
                            out[idx].msg_type = "link_or_file".to_string();
                            out[idx].content = format!("[文件] {}", clean_title);
                        }
                    }
                } else if let Some(card) = crate::wechat_xml::parse_wechat_rich_card_xml(&xml) {
                    out[idx].msg_type = card.card_kind;
                    out[idx].content = xml;
                }
            }
        }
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

    /// 只读读取本机微信收藏夹条目（优先 `wechat-vault favorites --format json`，离线/无 CLI 回退只读 `favorite/favorite.db`）。
    pub fn fetch_favorites(&self, limit: usize, query: Option<&str>) -> Result<Vec<VaultFavoriteItem>> {
        let lim = limit.clamp(1, 200);
        if self.is_installed() && self.windows_snapshot_dir.is_none() {
            let lim_str = lim.to_string();
            let mut args = vec!["favorites", "--limit", &lim_str, "--format", "json"];
            if let Some(q) = query.filter(|s| !s.trim().is_empty()) {
                args.push("--query");
                args.push(q);
            }
            if let Ok(raw) = self.run_vault(&args, false) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if let Some(arr) = val.get("favorites").and_then(|v| v.as_array()) {
                        let items: Vec<VaultFavoriteItem> = arr
                            .iter()
                            .filter_map(|item| {
                                let summary = item
                                    .get("summary")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                if summary.is_empty() {
                                    return None;
                                }
                                Some(VaultFavoriteItem {
                                    fav_id: item
                                        .get("id")
                                        .map(|v| v.to_string().trim_matches('"').to_string())
                                        .unwrap_or_default(),
                                    fav_type: item
                                        .get("type")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("收藏")
                                        .to_string(),
                                    time_str: item
                                        .get("time")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    summary,
                                    from_name: item
                                        .get("from")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    source_chat: item
                                        .get("source_chat")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                })
                            })
                            .collect();
                        if !items.is_empty() {
                            return Ok(items);
                        }
                    }
                }
            }
        }

        // 只读直接解析 decrypted_dir/favorite/favorite.db（零写、支持离线与测试库）
        let Some(dec_dir) = resolve_decrypted_vault_dir(self.decrypted_dir_override.as_deref()) else {
            return Ok(Vec::new());
        };
        let fav_db = dec_dir.join("favorite/favorite.db");
        if !fav_db.is_file() {
            return Ok(Vec::new());
        }
        let Ok(conn) = Connection::open_with_flags(&fav_db, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
            return Ok(Vec::new());
        };
        let q_filter = query.map(|s| s.trim().to_lowercase()).unwrap_or_default();
        let Ok(mut stmt) = conn.prepare(
            "SELECT local_id, type, update_time, content, fromusr, realchatname
             FROM fav_db_item ORDER BY update_time DESC LIMIT ?1",
        ) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        if let Ok(rows) = stmt.query_map([lim as i64 * 2], |r| {
            Ok((
                r.get::<_, i64>(0).unwrap_or(0),
                r.get::<_, i64>(1).unwrap_or(0),
                r.get::<_, i64>(2).unwrap_or(0),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            ))
        }) {
            for row in rows.flatten() {
                let (lid, ftype, ts, xml, from_usr, src_chat) = row;
                let summary = parse_favorite_xml_summary(&xml, ftype);
                if summary.is_empty() {
                    continue;
                }
                if !q_filter.is_empty() && !summary.to_lowercase().contains(&q_filter) {
                    continue;
                }
                let fav_type = match ftype {
                    1 => "文字",
                    2 => "图片",
                    5 => "文章链接",
                    19 => "聊天记录",
                    20 => "视频号",
                    _ => "微信收藏",
                }
                .to_string();
                let time_str = chrono::DateTime::from_timestamp(ts, 0)
                    .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default();
                out.push(VaultFavoriteItem {
                    fav_id: lid.to_string(),
                    fav_type,
                    time_str,
                    summary,
                    from_name: from_usr,
                    source_chat: src_chat,
                });
                if out.len() >= lim {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// 只读读取指定白名单联系人的近期朋友圈动态（仅在调用方通过白名单与非家人圈层门控后调用）。
    pub fn fetch_contact_moments(
        &self,
        username: &str,
        contact_name: &str,
        circle: CircleTier,
        limit: usize,
    ) -> Result<Vec<ContactMomentItem>> {
        let lim = limit.clamp(1, 30);
        if self.is_installed() && self.windows_snapshot_dir.is_none() {
            let lim_str = lim.to_string();
            let args = vec![
                "moments",
                "--username",
                username,
                "--limit",
                &lim_str,
                "--format",
                "json",
            ];
            if let Ok(raw) = self.run_vault(&args, false) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    let arr = val
                        .get("moments")
                        .or_else(|| val.get("posts"))
                        .and_then(|v| v.as_array());
                    if let Some(posts) = arr {
                        let mut out = Vec::new();
                        for p in posts {
                            let content = p
                                .get("content")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if content.is_empty() {
                                continue;
                            }
                            let tid = p
                                .get("tid")
                                .map(|v| v.to_string().trim_matches('"').to_string())
                                .unwrap_or_default();
                            let ts = p.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                            let time_str = p
                                .get("time")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let links: Vec<String> = p
                                .get("links")
                                .and_then(|v| v.as_array())
                                .map(|a| {
                                    a.iter()
                                        .filter_map(|x| x.as_str().map(str::to_string))
                                        .collect()
                                })
                                .unwrap_or_default();
                            out.push(ContactMomentItem {
                                tid: if tid.is_empty() {
                                    format!("sns-{}-{}", username, ts)
                                } else {
                                    tid
                                },
                                contact_id: username.to_string(),
                                contact_name: contact_name.to_string(),
                                circle,
                                timestamp: ts,
                                time_str,
                                content,
                                links,
                            });
                        }
                        if !out.is_empty() {
                            return Ok(out);
                        }
                    }
                }
            }
        }

        // 只读回退：解析 decrypted_dir/sns/sns.db 中的 SnsTimeLine
        let Some(dec_dir) = resolve_decrypted_vault_dir(self.decrypted_dir_override.as_deref()) else {
            return Ok(Vec::new());
        };
        let sns_db = dec_dir.join("sns/sns.db");
        if !sns_db.is_file() {
            return Ok(Vec::new());
        }
        let Ok(conn) = Connection::open_with_flags(&sns_db, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
            return Ok(Vec::new());
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT tid, user_name, content FROM SnsTimeLine WHERE user_name = ?1 LIMIT ?2",
        ) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        if let Ok(rows) = stmt.query_map(rusqlite::params![username, lim as i64 * 2], |r| {
            Ok((
                r.get::<_, rusqlite::types::Value>(0)?,
                r.get::<_, String>(1).unwrap_or_default(),
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            ))
        }) {
            for row in rows.flatten() {
                let (tid_val, user, xml) = row;
                let tid = match tid_val {
                    rusqlite::types::Value::Text(s) => s,
                    rusqlite::types::Value::Integer(i) => i.to_string(),
                    _ => format!("sns-{}", out.len()),
                };
                let content = crate::wechat_xml::extract_tag_text(&xml, "contentDesc")
                    .or_else(|| crate::wechat_xml::extract_tag_text(&xml, "title"))
                    .unwrap_or_default();
                if content.trim().is_empty() {
                    continue;
                }
                let ts = crate::wechat_xml::extract_tag_text(&xml, "createTime")
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(0);
                let time_str = if ts > 0 {
                    chrono::DateTime::from_timestamp(ts, 0)
                        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let mut links = Vec::new();
                if let Some(u) = crate::wechat_xml::extract_tag_text(&xml, "contentUrl") {
                    if u.starts_with("http://") || u.starts_with("https://") {
                        links.push(u);
                    }
                }
                out.push(ContactMomentItem {
                    tid,
                    contact_id: if user.is_empty() {
                        username.to_string()
                    } else {
                        user
                    },
                    contact_name: contact_name.to_string(),
                    circle,
                    timestamp: ts,
                    time_str,
                    content,
                    links,
                });
            }
        }
        out.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        out.truncate(lim);
        Ok(out)
    }
}

fn parse_favorite_xml_summary(xml: &str, fav_type: i64) -> String {
    if xml.trim().is_empty() {
        return String::new();
    }
    if !xml.contains('<') {
        return xml.trim().to_string();
    }
    match fav_type {
        5 => {
            let title = crate::wechat_xml::extract_tag_text(xml, "pagetitle")
                .or_else(|| crate::wechat_xml::extract_tag_text(xml, "title"))
                .unwrap_or_default();
            let desc = crate::wechat_xml::extract_tag_text(xml, "pagedesc")
                .or_else(|| crate::wechat_xml::extract_tag_text(xml, "desc"))
                .unwrap_or_default();
            if !title.is_empty() && !desc.is_empty() {
                format!("{} — {}", title, desc)
            } else if !title.is_empty() {
                title
            } else {
                desc
            }
        }
        20 => {
            let nick = crate::wechat_xml::extract_tag_text(xml, "nickname").unwrap_or_default();
            let desc = crate::wechat_xml::extract_tag_text(xml, "desc").unwrap_or_default();
            if !nick.is_empty() && !desc.is_empty() {
                format!("视频号 @{}：{}", nick, desc)
            } else if !desc.is_empty() {
                desc
            } else {
                nick
            }
        }
        _ => crate::wechat_xml::extract_tag_text(xml, "desc")
            .or_else(|| crate::wechat_xml::extract_tag_text(xml, "title"))
            .unwrap_or_default(),
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VaultFavoriteItem {
    pub fav_id: String,
    pub fav_type: String,
    pub time_str: String,
    pub summary: String,
    pub from_name: String,
    pub source_chat: String,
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
        42 => "contact_card".to_string(),
        48 => "location".to_string(),
        49 => {
            if sub_type == 19 || sub_type == 24 || content.contains("聊天记录") {
                "forward".to_string()
            } else if sub_type == 57 {
                "quote".to_string()
            } else if sub_type == 33 || sub_type == 36 {
                "miniprogram".to_string()
            } else if sub_type == 51 {
                "video_channel".to_string()
            } else if sub_type == 2000 || sub_type == 2001 {
                "transfer".to_string()
            } else if sub_type == 5 {
                "article_link".to_string()
            } else {
                "link_or_file".to_string()
            }
        }
        _ => "text".to_string(),
    }
}

/// 解析本机已解密 wechat-local-vault 目录（仅只读访问，绝不触碰微信原始加密库）。
pub fn resolve_decrypted_vault_dir(override_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = override_dir.filter(|p| p.is_dir()) {
        return Some(dir.to_path_buf());
    }
    if let Ok(env_dir) = std::env::var("WESLACK_VAULT_DECRYPTED_DIR") {
        let p = expand_tilde(env_dir.trim());
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let cfg_path = PathBuf::from(&home).join(".config/wechat-local-vault.json");
        if let Ok(raw) = std::fs::read_to_string(&cfg_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(dec) = val.get("decrypted_dir").and_then(|v| v.as_str()) {
                    let p = expand_tilde(dec.trim());
                    if p.is_dir() {
                        return Some(p);
                    }
                }
            }
        }
        let default_dir =
            PathBuf::from(&home).join("Library/Application Support/wechat-local-vault/decrypted/current");
        if default_dir.is_dir() {
            return Some(default_dir);
        }
    }
    None
}

/// 优先选用包含完整富 XML（`<recorditem>` / `<refermsg>` / `<appmsg>` / `<msg`）的字段，
/// 修复微信 4.x `message_content` 含短发送者前缀导致 `.or_else()` 跳过 `compress_content` Zstd 载荷的缺陷。
pub fn select_richest_xml_payload(mc: Option<String>, cc: Option<String>) -> Option<String> {
    let has_xml = |s: &str| {
        s.contains("<recorditem")
            || s.contains("<refermsg")
            || s.contains("<appmsg")
            || s.contains("<appattach")
            || s.contains("<msg")
    };
    match (mc, cc) {
        (Some(m), Some(c)) => {
            let m_rich = has_xml(&m);
            let c_rich = has_xml(&c);
            if c_rich && (!m_rich || c.len() > m.len()) {
                Some(c)
            } else if m_rich {
                Some(m)
            } else if c.len() > m.len() {
                Some(c)
            } else {
                Some(m)
            }
        }
        (Some(m), None) => Some(m),
        (None, Some(c)) => Some(c),
        (None, None) => None,
    }
}

pub const MAX_ATTACHMENT_EXTRACT_BYTES: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AttachmentTextRecord {
    pub message_id: String,
    pub session_id: String,
    pub file_name: String,
    pub file_path: String,
    pub extracted_text: String,
    pub extractor: String,
    pub updated_ts: i64,
}

/// 幂等建表：存储白名单会话微信 `[文件]` 的本机离线提取文本摘要，供 Chief of Staff 与 MCP 检索。
pub fn ensure_attachment_text_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS attachment_texts (
            message_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            file_name TEXT NOT NULL DEFAULT '',
            file_path TEXT NOT NULL DEFAULT '',
            extracted_text TEXT NOT NULL DEFAULT '',
            extractor TEXT NOT NULL DEFAULT '',
            updated_ts INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_attachment_texts_session_ts
            ON attachment_texts(session_id, updated_ts DESC);",
    )?;
    Ok(())
}

/// 安全有界提取本地常见文档附件纯文本（强制 <=25 MiB + 拒绝符号链接 + PDF 魔数校验 + 离线执行）。
pub fn extract_safe_attachment_text(path: &Path, max_chars: usize) -> Result<(String, String)> {
    let bytes = crate::security::read_file_capped(path, MAX_ATTACHMENT_EXTRACT_BYTES, true)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let cap = max_chars.clamp(256, 20_000);

    match ext.as_str() {
        "txt" | "md" | "markdown" | "csv" | "json" | "yaml" | "yml" | "log" => {
            let text = String::from_utf8_lossy(&bytes).trim().to_string();
            let clipped: String = text.chars().take(cap).collect();
            Ok((clipped, "utf8-direct".to_string()))
        }
        "docx" | "doc" | "rtf" | "html" | "htm" => {
            #[cfg(target_os = "macos")]
            if Path::new("/usr/bin/textutil").is_file() {
                if let Ok(output) = Command::new("/usr/bin/textutil")
                    .args(["-convert", "txt", "-stdout"])
                    .arg(path)
                    .output()
                {
                    if output.status.success() {
                        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                        if !text.is_empty() {
                            let clipped: String = text.chars().take(cap).collect();
                            return Ok((clipped, "macos-textutil".to_string()));
                        }
                    }
                }
            }
            Err(WeSlackError::InvalidInput(format!(
                "当前环境无法离线解析该文档格式：{}",
                path.display()
            )))
        }
        "pdf" => {
            if crate::security::sniff_media_ext(&bytes) != crate::security::MediaSniffKind::Pdf {
                return Err(WeSlackError::InvalidInput(format!(
                    "PDF 文件魔数校验失败：{}",
                    path.display()
                )));
            }
            for bin in ["/opt/homebrew/bin/pdftotext", "/usr/local/bin/pdftotext", "pdftotext"] {
                if bin.starts_with('/') && !Path::new(bin).is_file() {
                    continue;
                }
                if let Ok(output) = Command::new(bin).arg(path).arg("-").output() {
                    if output.status.success() {
                        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                        if !text.is_empty() {
                            let clipped: String = text.chars().take(cap).collect();
                            return Ok((clipped, "pdftotext-local".to_string()));
                        }
                    }
                }
            }
            Err(WeSlackError::VaultUnavailable(
                "未检测到本机 pdftotext 工具，暂跳过 PDF 正文提取".to_string(),
            ))
        }
        _ => Err(WeSlackError::InvalidInput(format!(
            "暂不支持该附件扩展名离线正文提取：.{}",
            ext
        ))),
    }
}

/// 批量索引白名单非黑名单会话近窗内 `[文件]` 消息的本地文本内容（受退避表与单轮条数保护）。
pub fn index_whitelisted_attachment_texts(
    store: &crate::storage::HybridStore,
    since_ts: i64,
    limit: usize,
    now_ts: i64,
) -> Result<usize> {
    let conn = store.raw_conn();
    ensure_attachment_text_schema(conn)?;
    let _ = crate::wechat_ocr::ensure_perception_backoff_schema(conn);
    let cap = limit.clamp(1, 10) as i64;

    let mut stmt = conn.prepare(
        "SELECT m.message_id, m.session_id, m.display_text
         FROM messages m
         JOIN sessions s ON s.session_id = m.session_id
         WHERE s.whitelisted = 1 AND s.blacklisted = 0
           AND m.timestamp >= ?1
           AND (m.msg_type = 'link_or_file' OR m.display_text LIKE '[文件]%')
           AND NOT EXISTS (SELECT 1 FROM attachment_texts atx WHERE atx.message_id = m.message_id)
         ORDER BY m.timestamp DESC LIMIT ?2",
    )?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map(rusqlite::params![since_ts, cap * 4], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .filter_map(|r| r.ok())
        .collect();

    let mut indexed = 0usize;
    for (mid, sid, display_text) in rows {
        if indexed >= cap as usize {
            break;
        }
        if crate::wechat_ocr::should_skip_media_attempt(conn, &mid, "attachment", now_ts) {
            continue;
        }
        let raw_name = display_text
            .trim()
            .strip_prefix("[文件]")
            .map(str::trim)
            .unwrap_or("");
        let fname = raw_name.split(" /").next().unwrap_or("").trim();
        let explicit_path = raw_name
            .find(" /")
            .map(|idx| PathBuf::from(raw_name[idx + 1..].trim()));
        let resolved_path = explicit_path
            .filter(|p| p.is_file())
            .or_else(|| crate::agent_chat::resolve_wechat_attachment(fname));
        let Some(path) = resolved_path else {
            let _ = crate::wechat_ocr::record_media_attempt_outcome(
                conn,
                &mid,
                "attachment",
                "retry",
                "未在本机微信文件目录找到附件",
                now_ts,
            );
            continue;
        };
        match extract_safe_attachment_text(&path, 4000) {
            Ok((extracted, extractor)) if !extracted.trim().is_empty() => {
                conn.execute(
                    "INSERT INTO attachment_texts(message_id, session_id, file_name, file_path, extracted_text, extractor, updated_ts)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(message_id) DO UPDATE SET
                        file_name = excluded.file_name,
                        file_path = excluded.file_path,
                        extracted_text = excluded.extracted_text,
                        extractor = excluded.extractor,
                        updated_ts = excluded.updated_ts",
                    rusqlite::params![
                        mid,
                        sid,
                        fname,
                        path.to_string_lossy().to_string(),
                        extracted,
                        extractor,
                        now_ts
                    ],
                )?;
                let _ = crate::wechat_ocr::record_media_attempt_outcome(
                    conn,
                    &mid,
                    "attachment",
                    "done",
                    "",
                    now_ts,
                );
                indexed += 1;
            }
            Ok(_) => {
                let _ = crate::wechat_ocr::record_media_attempt_outcome(
                    conn,
                    &mid,
                    "attachment",
                    "no_text",
                    "",
                    now_ts,
                );
            }
            Err(err) => {
                let _ = crate::wechat_ocr::record_media_attempt_outcome(
                    conn,
                    &mid,
                    "attachment",
                    "retry",
                    &err.to_string(),
                    now_ts,
                );
            }
        }
    }
    Ok(indexed)
}

/// 检索已提取的微信附件正文（严格遵守白名单与 `FamilyInner` 隐私隔离）。
pub fn search_attachment_texts(
    conn: &Connection,
    query: &str,
    include_family: bool,
    limit: usize,
) -> Result<Vec<AttachmentTextRecord>> {
    ensure_attachment_text_schema(conn)?;
    let lim = limit.clamp(1, 50) as i64;
    let q = query.trim();
    let pat = format!("%{}%", q);
    let sql = if include_family {
        "SELECT a.message_id, a.session_id, a.file_name, a.file_path, a.extracted_text, a.extractor, a.updated_ts
         FROM attachment_texts a
         JOIN sessions s ON s.session_id = a.session_id
         WHERE s.whitelisted = 1 AND s.blacklisted = 0
           AND (?1 = '' OR a.file_name LIKE ?2 OR a.extracted_text LIKE ?2)
         ORDER BY a.updated_ts DESC LIMIT ?3"
    } else {
        "SELECT a.message_id, a.session_id, a.file_name, a.file_path, a.extracted_text, a.extractor, a.updated_ts
         FROM attachment_texts a
         JOIN sessions s ON s.session_id = a.session_id
         WHERE s.whitelisted = 1 AND s.blacklisted = 0
           AND s.circle != 'family_inner'
           AND (?1 = '' OR a.file_name LIKE ?2 OR a.extracted_text LIKE ?2)
         ORDER BY a.updated_ts DESC LIMIT ?3"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map(rusqlite::params![q, pat, lim], |r| {
            Ok(AttachmentTextRecord {
                message_id: r.get(0)?,
                session_id: r.get(1)?,
                file_name: r.get(2)?,
                file_path: r.get(3)?,
                extracted_text: r.get(4)?,
                extractor: r.get(5)?,
                updated_ts: r.get(6)?,
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

fn decode_sqlite_maybe_zstd(val: Option<&rusqlite::types::Value>) -> Option<String> {
    match val? {
        rusqlite::types::Value::Text(s) if !s.trim().is_empty() => Some(s.clone()),
        rusqlite::types::Value::Blob(bytes) if !bytes.is_empty() => {
            if bytes.len() >= 4 && bytes[0..4] == [0x28, 0xb5, 0x2f, 0xfd] {
                decompress_zstd_bytes(bytes).map(|d| String::from_utf8_lossy(&d).to_string())
            } else {
                Some(String::from_utf8_lossy(bytes).to_string())
            }
        }
        _ => None,
    }
}

fn decompress_zstd_bytes(data: &[u8]) -> Option<Vec<u8>> {
    let zstd_candidates = ["/opt/homebrew/bin/zstd", "/usr/local/bin/zstd", "zstd"];
    for bin in zstd_candidates {
        if let Ok(mut child) = Command::new(bin)
            .args(["-d", "-q", "-c"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(data);
            }
            if let Ok(output) = child.wait_with_output() {
                if output.status.success() && !output.stdout.is_empty() {
                    return Some(output.stdout);
                }
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let py = PathBuf::from(home).join(".local/share/wechat-local-vault/venv/bin/python");
        if py.is_file() {
            if let Ok(mut child) = Command::new(py)
                .args([
                    "-c",
                    "import sys,zstandard; sys.stdout.buffer.write(zstandard.ZstdDecompressor().decompress(sys.stdin.buffer.read(), max_output_size=2000000))",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(data);
                }
                if let Ok(output) = child.wait_with_output() {
                    if output.status.success() && !output.stdout.is_empty() {
                        return Some(output.stdout);
                    }
                }
            }
        }
    }
    None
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
