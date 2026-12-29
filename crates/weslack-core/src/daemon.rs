//! 常驻守护运行时（Tauri 菜单栏托盘与 `weslack-cli daemon` 共用单核）：
//! - 基于 `std::fs::metadata` 零依赖文件指纹监测（4 秒静默防抖 + 最小冷却），杜绝轮询风暴；
//! - 15 秒墙钟调度循环 + 休眠补发 + macOS 原生系统通知 + 离席 Webhook 推送；
//! - macOS LaunchAgent 开机自启配置管理。

use crate::beeper_adapter::BeeperAdapter;
use crate::connectors::{deliver_webhook_json, format_im_webhook_payload_for_url};
use crate::error::{Result, WeSlackError};
use crate::models::{CircleTier, DaemonRuntimeStatus, IngestionMode, MaterialAsset, MaterialKind};
use crate::proactive::{
    dispatch_due_notifications, evaluate_ambient_watchdogs, evaluate_session_proactive_events,
    NotificationPayload,
};
use crate::security::write_secure_file;
use crate::storage::HybridStore;
use crate::vault_adapter::WechatVaultAdapter;
use chrono::Timelike;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, UNIX_EPOCH};

const LAUNCH_AGENT_LABEL: &str = "io.weslack.daemon";
const UI_LAUNCH_AGENT_LABEL: &str = "io.weslack.ui";
const APP_LAUNCH_AGENT_LABEL: &str = "io.weslack.app";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonTickReport {
    pub now_ts: i64,
    pub cdc_synced_messages: usize,
    pub new_proactive_items: usize,
    pub notifications: Vec<NotificationPayload>,
    pub proactive_rev: u64,
    pub pending_p0_count: usize,
    pub pending_total_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdcTrigger {
    Idle,
    Settling,
    Ready,
}

/// 轻量级零轮询风暴文件指纹跟踪器（4 秒尾随静默防抖 / 20 秒最大等待 / 15 秒最小冷却）。
pub struct CdcFingerprintTracker {
    last_snapshot: BTreeMap<PathBuf, (u64, u64)>,
    dirty_since: Option<Instant>,
    last_mutation: Option<Instant>,
    last_triggered: Option<Instant>,
    pub quiet_settle: Duration,
    pub max_coalesce: Duration,
    pub min_cooldown: Duration,
}

impl Default for CdcFingerprintTracker {
    fn default() -> Self {
        Self {
            last_snapshot: BTreeMap::new(),
            dirty_since: None,
            last_mutation: None,
            last_triggered: None,
            quiet_settle: Duration::from_secs(4),
            max_coalesce: Duration::from_secs(20),
            min_cooldown: Duration::from_secs(15),
        }
    }
}

impl CdcFingerprintTracker {
    pub fn observe(&mut self, paths: &[PathBuf], now: Instant) -> CdcTrigger {
        let mut current = BTreeMap::new();
        for path in paths {
            if let Ok(meta) = std::fs::metadata(path) {
                let mtime_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                current.insert(path.clone(), (mtime_ms, meta.len()));
            }
        }
        if self.last_snapshot.is_empty() && !current.is_empty() {
            self.last_snapshot = current;
            return CdcTrigger::Idle;
        }
        if current != self.last_snapshot {
            self.last_snapshot = current;
            self.last_mutation = Some(now);
            if self.dirty_since.is_none() {
                self.dirty_since = Some(now);
            }
            return CdcTrigger::Settling;
        }

        let (Some(dirty_start), Some(last_mut)) = (self.dirty_since, self.last_mutation) else {
            return CdcTrigger::Idle;
        };
        let cooled = self
            .last_triggered
            .map(|t| now.saturating_duration_since(t) >= self.min_cooldown)
            .unwrap_or(true);
        if !cooled {
            return CdcTrigger::Settling;
        }
        let settled = now.saturating_duration_since(last_mut) >= self.quiet_settle;
        let maxed = now.saturating_duration_since(dirty_start) >= self.max_coalesce;
        if settled || maxed {
            self.dirty_since = None;
            self.last_mutation = None;
            self.last_triggered = Some(now);
            CdcTrigger::Ready
        } else {
            CdcTrigger::Settling
        }
    }
}

/// 收集可观测只读数据源文件路径（仅做 `stat` 元数据比对，绝不触碰微信进程或密钥）。
pub fn resolve_watch_paths(staging_dir: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let staging = PathBuf::from(staging_dir);
    if staging.exists() {
        paths.push(staging);
    }
    if let Ok(home) = std::env::var("HOME") {
        let home_dir = PathBuf::from(home);
        let decrypted = home_dir.join("Library/Application Support/wechat-local-vault/decrypted/current");
        for rel in [
            "session/session.db",
            "message/message_0.db",
            "message/message_1.db",
            "message/message_2.db",
            "message/message_3.db",
            "message/message_4.db",
            "message/message_5.db",
            "message/message_6.db",
            "message/message_7.db",
            "favorite/favorite.db",
            "sns/sns.db",
        ] {
            let candidate = decrypted.join(rel);
            if candidate.exists() {
                paths.push(candidate);
            }
        }
        collect_media_db_paths(&decrypted.join("media"), false, &mut paths);
        // 读取外部 wechat-local-vault.json 定位 WAL 文件（仅 stat mtime/len，不读内容）
        let cfg_path = home_dir.join(".config/wechat-local-vault.json");
        if let Ok(raw) = std::fs::read_to_string(&cfg_path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                let db_base = val
                    .get("db_base_path")
                    .and_then(|v| v.as_str())
                    .map(PathBuf::from)
                    .or_else(|| {
                        val.get("wxid").and_then(|v| v.as_str()).map(|wxid| {
                            home_dir
                                .join("Library/Containers/com.tencent.xinWeChat/Data/Documents/xwechat_files")
                                .join(wxid)
                                .join("db_storage")
                        })
                    });
                if let Some(base) = db_base {
                    for rel in [
                        "session/session.db",
                        "session/session.db-wal",
                        "message/message_0.db",
                        "message/message_0.db-wal",
                        "message/message_1.db",
                        "message/message_1.db-wal",
                        "message/message_2.db",
                        "message/message_2.db-wal",
                        "message/message_3.db",
                        "message/message_3.db-wal",
                        "message/message_4.db",
                        "message/message_4.db-wal",
                        "message/message_5.db",
                        "message/message_5.db-wal",
                        "message/message_6.db",
                        "message/message_6.db-wal",
                        "message/message_7.db",
                        "message/message_7.db-wal",
                        "favorite/favorite.db",
                        "favorite/favorite.db-wal",
                        "sns/sns.db",
                        "sns/sns.db-wal",
                    ] {
                        let wal = base.join(rel);
                        if wal.exists() {
                            paths.push(wal);
                        }
                    }
                    collect_media_db_paths(&base.join("media"), true, &mut paths);
                }
            }
        }
    }
    paths
}

fn collect_media_db_paths(media_dir: &Path, include_wal: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(media_dir) else {
        return;
    };
    let mut found: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("media_") {
            continue;
        }
        if name.ends_with(".db") || (include_wal && name.ends_with(".db-wal")) {
            found.push(path);
        }
    }
    found.sort();
    out.extend(found.into_iter().take(16));
}

fn status_file_path(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("daemon.status.json"))
        .unwrap_or_else(|| PathBuf::from(".weslack-data/daemon.status.json"))
}

pub fn read_daemon_status(db_path: &Path, store: &HybridStore) -> DaemonRuntimeStatus {
    let (pending_p0_count, pending_total_count) = store.open_proactive_counts().unwrap_or((0, 0));
    let proactive_rev = store.current_proactive_rev().unwrap_or(0);
    let autostart_installed = is_launch_agent_installed(None);
    let path = status_file_path(db_path);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(mut parsed) = serde_json::from_str::<DaemonRuntimeStatus>(&raw) {
            let now_ts = chrono::Utc::now().timestamp();
            parsed.running = now_ts.saturating_sub(parsed.last_tick_ts) <= 90;
            parsed.proactive_rev = proactive_rev;
            parsed.pending_p0_count = pending_p0_count;
            parsed.pending_total_count = pending_total_count;
            parsed.autostart_installed = autostart_installed;
            return parsed;
        }
    }
    DaemonRuntimeStatus {
        running: false,
        pid: None,
        last_tick_ts: 0,
        last_cdc_ts: 0,
        proactive_rev,
        pending_p0_count,
        pending_total_count,
        autostart_installed,
        mode_label: "standby".to_string(),
        last_sync_error: None,
    }
}

fn write_daemon_status(db_path: &Path, status: &DaemonRuntimeStatus) {
    let path = status_file_path(db_path);
    if let Ok(bytes) = serde_json::to_vec_pretty(status) {
        let _ = write_secure_file(&path, &bytes);
    }
}

/// 桌面通知统一由 WeSlack.app 原生宿主（macOS UNUserNotificationCenter + 应用内微信提醒专栏）投递，
/// 严禁在 core/daemon 中调用 AppleScript（脚本编辑器）弹窗，确保图标归属 WeSlack 且点击直达应用内定位。
fn deliver_os_notification(_payload: &NotificationPayload) {}

/// 执行单次完整的常驻守护巡检周期（增量同步白名单源 → 主动分诊 → SLA 巡检 → 到期通知分发）。
pub fn run_daemon_tick(
    db_path: &Path,
    now_ts: i64,
    trigger_external_sync: bool,
    send_os_notification: bool,
) -> Result<DaemonTickReport> {
    let mut store = HybridStore::open_pooled(db_path)?;
    let _ = crate::personal_brain::maybe_run_auto_hygiene(&mut store, now_ts);
    let _ = crate::living_brain::ensure_living_brain_bootstrapped(&store, now_ts);
    let p_cfg = store.load_proactive_settings()?;
    let app_settings = store.load_settings()?;
    let prev_status = read_daemon_status(db_path, &store);
    let mut cdc_synced_messages = 0usize;
    let mut last_cdc_ts = 0i64;
    let mut sync_error = prev_status.last_sync_error.clone();
    // 复用会话列表，杜绝单 tick 重复全量读取 4 次 list_sessions()
    let mut local_sessions = store.list_sessions().unwrap_or_default();

    if trigger_external_sync && p_cfg.daemon_enabled {
        // 1. 若配置了本机 wechat-vault，静默增量刷新并只拉取白名单会话游标之后的新消息
        if app_settings.ingestion_mode == IngestionMode::WechatVault {
            let vault = WechatVaultAdapter::new(
                Some(app_settings.vault_cli_path.as_str()),
                None,
                Some(app_settings.windows_snapshot_dir.as_str()).filter(|s| !s.trim().is_empty()),
            );
            if vault.is_installed() {
                match vault.refresh_incremental_quiet() {
                    Ok(_) => {
                        sync_error = None;
                    }
                    Err(err) => {
                        let raw = err.to_string();
                        if raw.contains("Operation not permitted") {
                            sync_error = Some(
                                "macOS 完全磁盘访问权限受阻：请在「系统设置 → 隐私与安全性 → 完全磁盘访问权限」勾选 /Applications/WeSlack.app 后生效".to_string(),
                            );
                        } else {
                            sync_error = Some(raw);
                        }
                    }
                }
                if let Ok(remote_sessions) = vault.fetch_recent_sessions(5000) {
                    let mut step1_backfills = 0usize;
                    for ls in local_sessions.iter().filter(|s| s.whitelisted && !s.blacklisted) {
                        if let Some(rs) = remote_sessions.iter().find(|r| r.session_id == ls.session_id) {
                            // 仅对尚未完成首次回填的会话执行历史回填；空历史会话记入 backfill_done，避免反复扫 150+ 空会话拖慢实时同步。
                            let cursor = store
                                .get_ingestion_cursor(&ls.session_id)
                                .ok()
                                .flatten();
                            let done_key = format!("backfill_done:{}", ls.session_id);
                            let already_backfilled =
                                store.engine_get(&done_key).ok().flatten().is_some();
                            let (cursor_ts, backfill) = match cursor {
                                Some((ts, _)) => (ts, false),
                                None if !already_backfilled => (0, true),
                                None => (ls.last_active_ts, false),
                            };
                            if backfill || rs.last_active_ts > cursor_ts {
                                if backfill && step1_backfills >= 5 {
                                    continue;
                                }
                                let limit = if backfill { 200 } else { 60 };
                                if let Ok(raws) = vault.fetch_chat_history(&ls.session_id, None, limit) {
                                    for raw in &raws {
                                        if backfill || raw.timestamp > cursor_ts {
                                            if store.ingest_raw_message(raw, None)?.is_some() {
                                                cdc_synced_messages += 1;
                                                last_cdc_ts = now_ts;
                                            }
                                        }
                                    }
                                    if backfill {
                                        let _ = store.engine_set(&done_key, "1");
                                        step1_backfills += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 2. 若配置了 Beeper 本地回环，拉取白名单 Beeper 会话增量
        if let Ok(beeper) = BeeperAdapter::from_settings(&app_settings) {
            for ls in local_sessions
                .iter()
                .filter(|s| s.whitelisted && !s.blacklisted && s.session_id.starts_with("beeper:"))
            {
                let cursor_ts = store
                    .get_ingestion_cursor(&ls.session_id)
                    .ok()
                    .flatten()
                    .map(|(ts, _)| ts)
                    .unwrap_or(ls.last_active_ts);
                if let Ok(raws) = beeper.fetch_history(&ls.session_id, 40) {
                    for raw in &raws {
                        if raw.timestamp > cursor_ts {
                            if store.ingest_raw_message(raw, None)?.is_some() {
                                cdc_synced_messages += 1;
                                last_cdc_ts = now_ts;
                            }
                        }
                    }
                }
            }
        }
        if cdc_synced_messages > 0 {
            let _ = crate::channels::rebuild_virtual_channels(&mut store);
            let _ = crate::memory::synthesize_memories(&store, now_ts);
        }
    }

    // 1.5 全量但不阻塞：每轮最多回填 10 个尚无游标的会话，每个 200 条，剩余留给后续 tick。
    if p_cfg.daemon_enabled {
        let vault = WechatVaultAdapter::new(
            Some(app_settings.vault_cli_path.as_str()),
            None,
            Some(app_settings.windows_snapshot_dir.as_str()).filter(|s| !s.trim().is_empty()),
        );
        let mut backfilled = 0usize;
        let backfill_ready = vault.is_installed();
        for ls in local_sessions
            .iter()
            .filter(|s| s.whitelisted && !s.blacklisted)
            .filter(|_| backfill_ready)
        {
            if backfilled >= 10 {
                break;
            }
            let has_cursor = store
                .get_ingestion_cursor(&ls.session_id)
                .ok()
                .flatten()
                .is_some();
            let done_key = format!("backfill_done:{}", ls.session_id);
            let done = store.engine_get(&done_key).ok().flatten().is_some();
            if has_cursor || done {
                continue;
            }
            if let Ok(raws) = vault.fetch_chat_history(&ls.session_id, None, 200) {
                for raw in &raws {
                    if store.ingest_raw_message(raw, None)?.is_some() {
                        cdc_synced_messages += 1;
                        last_cdc_ts = now_ts;
                    }
                }
            }
            let _ = store.engine_set(&done_key, "1");
            backfilled += 1;
        }
    }

    // 1.8 全模态后台静默感知（毒丸免疫 + 指数退避）：近 48h 优先会话语音转写与图片 OCR
    if p_cfg.daemon_enabled {
        let recent_media_since = now_ts - 48 * 3600;
        if crate::wechat_voice::has_fast_offline_asr() {
            if let Ok(done_voices) = crate::wechat_voice::process_recent_untranscribed_voices_with_backoff(
                &store,
                recent_media_since,
                3,
                now_ts,
            ) {
                for (_, updated) in done_voices {
                    let _ = store.update_open_items_for_transcribed_message(
                        &updated.message_id,
                        &updated.display_text,
                    );
                }
            }
        }
        if let Ok(done_images) = crate::wechat_ocr::process_recent_unocrd_images_with_backoff(
            &store,
            recent_media_since,
            2,
            now_ts,
        ) {
            for (_, updated) in done_images {
                let _ = store.update_open_items_for_transcribed_message(
                    &updated.message_id,
                    &updated.display_text,
                );
            }
        }
    }

    // 1.9 微信「文件传输助手（filehelper）」随身遥控指令闭环
    if p_cfg.daemon_enabled {
        let _ = crate::personal_brain::process_filehelper_remote_commands(
            db_path,
            now_ts,
            true,
            false,
        );
    }

    // 1.10 D-031 公司待拍板下行同步：本机工厂 awaiting_human 运行对账进分身待拍板流
    if p_cfg.daemon_enabled {
        let _ = crate::personal_brain::sync_company_pending_approvals(db_path, now_ts);
    }

    // 1.11 D-031 P2 云端 Needs You 回程：telegram-local-bridge 同步的云端 awaiting_approval 对账进分身
    if p_cfg.daemon_enabled {
        let _ = crate::personal_brain::sync_cloud_pending_approvals(db_path, now_ts);
    }

    // 1.12 D-032 决策账本：本机 daemon decision_ledger.db pending 决策对账进分身统一待拍板
    if p_cfg.daemon_enabled {
        let _ = crate::personal_brain::sync_decision_ledger(db_path, now_ts);
    }

    // 3. 逐个白名单会话运行主动事件分诊（仅近 7 天活跃 + 全局积压封顶，避免全量会话洪泛）
    // 先检测主理人非客套外发回复 -> 自动暂停对应会话的跟进与派单（绝不抑制 filehelper 或未来定时提醒）
    let mut new_proactive_items = 0usize;
    if cdc_synced_messages > 0 {
        local_sessions = store.list_sessions()?;
    }
    if p_cfg.owner_takeover_pause_hours > 0 {
        let pause_secs = (p_cfg.owner_takeover_pause_hours as i64).saturating_mul(3600);
        for session in local_sessions.iter_mut().filter(|s| {
            s.whitelisted
                && !s.blacklisted
                && s.session_id != "filehelper"
                && s.session_id != "paste-archive"
        }) {
            let reply_ts = store
                .latest_non_ack_owner_reply_ts(&session.session_id)
                .unwrap_or(0);
            if reply_ts <= 0 {
                continue;
            }
            let seen_key = format!("owner_takeover_seen_ts:{}", session.session_id);
            let seen_ts = store
                .engine_get(&seen_key)
                .ok()
                .flatten()
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            if reply_ts > seen_ts {
                let _ = store.engine_set(&seen_key, &reply_ts.to_string());
                let paused_until = reply_ts.saturating_add(pause_secs);
                if paused_until > now_ts {
                    let _ = store.set_session_agent_pause(
                        &session.session_id,
                        paused_until,
                        "owner_replied_in_wechat",
                    );
                    session.agent_paused_until = paused_until;
                    session.pause_reason = "owner_replied_in_wechat".to_string();
                }
            }
        }
    }
    // 旧积压自动归档，避免历史回填把待处理数量顶爆。
    let _ = store.archive_stale_proactive_items(now_ts - 7 * 24 * 3600);
    let recent_cutoff = now_ts - 7 * 24 * 3600;
    for session in local_sessions
        .iter()
        .filter(|s| s.whitelisted && !s.blacklisted && s.last_active_ts >= recent_cutoff)
    {
        if new_proactive_items >= 50 {
            break;
        }
        new_proactive_items += evaluate_session_proactive_events(&store, session, now_ts, false)?;
    }

    // 3.5 双向承诺自动提取与履约核销（覆盖被主理人接管暂停的会话，确保本人回复也能自动核销旧承诺或登记新答应）
    let owners = crate::personal_brain::resolve_owner_identities(&store);
    let mut cmt_sessions_scanned = 0usize;
    for session in local_sessions.iter().filter(|s| {
        s.whitelisted
            && !s.blacklisted
            && s.last_active_ts >= recent_cutoff
            && s.circle != CircleTier::CommunityRadar
            && s.session_id != "filehelper"
            && s.session_id != "paste-archive"
    }) {
        if cmt_sessions_scanned >= 20 {
            break;
        }
        let cursor_key = format!("cmt_reconcile_ts:{}", session.session_id);
        let prev_ts = store
            .engine_get(&cursor_key)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        if session.last_active_ts <= prev_ts {
            continue;
        }
        if let Ok(msgs) = store.get_session_messages(&session.session_id, 24) {
            let fresh: Vec<_> = msgs.into_iter().filter(|m| m.timestamp > prev_ts).collect();
            if !fresh.is_empty() {
                let latest_ts = fresh.iter().map(|m| m.timestamp).max().unwrap_or(prev_ts);
                let _ = crate::ops_engine::extract_and_reconcile_commitments(
                    &store,
                    session,
                    &fresh,
                    &owners,
                    now_ts,
                );
                let _ = store.engine_set(&cursor_key, &latest_ts.to_string());
                cmt_sessions_scanned += 1;
            }
        }
    }

    // 4. 运行双向 SLA、商机跟进、承诺雷达与好友保温巡检
    new_proactive_items += evaluate_ambient_watchdogs(&store, now_ts)?;

    // 4.2 活体大脑条件守望者与例行任务静默心跳（无触发返回 HEARTBEAT_OK，零打扰）
    if p_cfg.daemon_enabled {
        if let Ok(hb) = crate::living_brain::evaluate_watchers_heartbeat(&store, now_ts) {
            new_proactive_items += hb.triggered_count;
        }
    }

    // 4.5 事件驱动本地智能体：主理人已回自动消单 → 回收完成结果 → 扫描新消息聚合成单 → 已绑定客户交付群自动单飞派单 → 泛个人事务预办
    if p_cfg.daemon_enabled {
        let _ = crate::agent_tasks::reconcile_owner_replied_tasks(&store, now_ts);
        let _ = crate::agent_tasks::refresh_agent_tasks(db_path);
        let _ = crate::agent_tasks::scan_actionable_events(&store);
        let _ = crate::agent_tasks::auto_dispatch_bound_delivery_tasks(db_path);
        let _ = crate::personal_brain::auto_prepare_personal_tasks(db_path, true);
        let _ = crate::agent_tasks::refresh_agent_tasks(db_path);
    }

    // 4.6 后台智能节流闭环：知识图谱增量同步（>=5m）、附件正文/收藏/非家人朋友圈同步（30m）、晨晚节奏简报预热
    if p_cfg.daemon_enabled && !local_sessions.is_empty() {
        let cur_rev = store.current_proactive_rev().unwrap_or(0);
        let last_kg_ts = store
            .engine_get("daemon_kg_last_sync_ts")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let last_kg_rev = store
            .engine_get("daemon_kg_last_rev")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(u64::MAX);
        let db_changed = cdc_synced_messages > 0
            || new_proactive_items > 0
            || cmt_sessions_scanned > 0
            || cur_rev != last_kg_rev
            || last_kg_ts == 0;
        if db_changed && now_ts.saturating_sub(last_kg_ts) >= 300 {
            let _ = crate::intel_graph::sync_knowledge_graph(store.raw_conn(), now_ts);
            let _ = store.engine_set("daemon_kg_last_sync_ts", &now_ts.to_string());
            let _ = store.engine_set("daemon_kg_last_rev", &cur_rev.to_string());
        }

        if trigger_external_sync {
            let last_enrich_ts = store
                .engine_get("daemon_media_enrich_last_ts")
                .ok()
                .flatten()
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            if now_ts.saturating_sub(last_enrich_ts) >= 1800 {
                let _ = store.engine_set("daemon_media_enrich_last_ts", &now_ts.to_string());
                let _ = crate::vault_adapter::index_whitelisted_attachment_texts(
                    &store,
                    now_ts - 7 * 24 * 3600,
                    4,
                    now_ts,
                );
                if app_settings.ingestion_mode == IngestionMode::WechatVault {
                    let vault = WechatVaultAdapter::new(
                        Some(app_settings.vault_cli_path.as_str()),
                        None,
                        Some(app_settings.windows_snapshot_dir.as_str())
                            .filter(|s| !s.trim().is_empty()),
                    );
                    if vault.is_installed() {
                        if let Ok(favorites) = vault.fetch_favorites(20, None) {
                            for fav in &favorites {
                                let title_preview: String = fav.summary.chars().take(36).collect();
                                let asset = MaterialAsset {
                                    asset_id: format!("fav-{}", fav.fav_id),
                                    title: if title_preview.is_empty() {
                                        format!("微信收藏 · {}", fav.fav_type)
                                    } else {
                                        title_preview
                                    },
                                    kind: if fav.summary.contains("http://")
                                        || fav.summary.contains("https://")
                                    {
                                        MaterialKind::Link
                                    } else {
                                        MaterialKind::Snippet
                                    },
                                    file_path: String::new(),
                                    content_or_url: fav.summary.clone(),
                                    tags: format!("微信收藏,{}", fav.fav_type),
                                    use_count: 0,
                                    last_used_ts: 0,
                                    updated_at: now_ts,
                                };
                                let _ = store.upsert_material(&asset);
                            }
                        }
                        for contact in local_sessions
                            .iter()
                            .filter(|s| {
                                s.whitelisted
                                    && !s.blacklisted
                                    && !s.is_group
                                    && s.circle != CircleTier::FamilyInner
                                    && s.session_id != "filehelper"
                                    && s.session_id != "paste-archive"
                                    && s.last_active_ts >= recent_cutoff
                            })
                            .take(5)
                        {
                            if let Ok(moments) = vault.fetch_contact_moments(
                                &contact.session_id,
                                &contact.title,
                                contact.circle,
                                3,
                            ) {
                                for m in &moments {
                                    let _ = store.upsert_contact_moment(m);
                                }
                            }
                        }
                    }
                }
            }
        }

        // 晨报（07:00–10:59）与晚间复盘（18:00–21:59）窗口按 rev 缓存预热
        let local_hour = chrono::TimeZone::timestamp_opt(&chrono::Local, now_ts, 0)
            .single()
            .map(|dt| dt.hour())
            .unwrap_or(12);
        if (7..=10).contains(&local_hour) || (18..=21).contains(&local_hour) {
            let _ = crate::memory::build_daily_rhythm_brief(&store, "auto", now_ts, true, false);
        }

        // 4.7 闲时睡眠反思算力（Sleep-Time Compute，内部自节流 >=4h：14天承诺回填 + 双时态图谱软淘汰 + MEMORY.md 提纯）
        if local_sessions.iter().any(|s| s.whitelisted && !s.blacklisted) {
            let _ = crate::living_brain::run_sleep_time_compute(&store, false, now_ts);
        }
    }

    // 5. 调度到期提醒、晨晚报与反打扰通知分发
    let notifications = dispatch_due_notifications(&store, now_ts)?;
    if send_os_notification && p_cfg.desktop_notifications {
        for note in &notifications {
            deliver_os_notification(note);
            if note.urgent && !p_cfg.mobile_alert_webhook_url.trim().is_empty() {
                if crate::proactive::can_send_mobile_alert(&store, now_ts).unwrap_or(false) {
                    let fallback_payload = json!({
                        "weslack_schema": "weslack-proactive-alert/v1",
                        "title": note.title,
                        "subtitle": note.subtitle,
                        "body": note.body,
                        "coalesced": note.coalesced,
                        "triggered_at": chrono::Utc::now().to_rfc3339(),
                    });
                    let alert_body = if note.subtitle.trim().is_empty() {
                        note.body.clone()
                    } else {
                        format!("**{}**\n{}", note.subtitle, note.body)
                    };
                    let payload = format_im_webhook_payload_for_url(
                        &p_cfg.mobile_alert_webhook_url,
                        &note.title,
                        &alert_body,
                        fallback_payload,
                    );
                    if deliver_webhook_json("离席手机推送", &p_cfg.mobile_alert_webhook_url, payload).is_ok() {
                        let first_id = note.item_ids.first().map(String::as_str).unwrap_or("batch");
                        let _ = crate::ops_engine::record_mobile_alert(
                            store.raw_conn(),
                            "daemon",
                            first_id,
                            now_ts,
                        );
                    }
                }
            }
        }
    }

    let (pending_p0_count, pending_total_count) = store.open_proactive_counts()?;
    let proactive_rev = store.current_proactive_rev()?;

    let status = DaemonRuntimeStatus {
        running: true,
        pid: Some(std::process::id()),
        last_tick_ts: now_ts,
        last_cdc_ts: if last_cdc_ts > 0 {
            last_cdc_ts
        } else {
            prev_status.last_cdc_ts
        },
        proactive_rev,
        pending_p0_count,
        pending_total_count,
        autostart_installed: is_launch_agent_installed(None),
        mode_label: if sync_error.is_some() {
            "sync_degraded".to_string()
        } else {
            "resident_active".to_string()
        },
        last_sync_error: sync_error,
    };
    write_daemon_status(db_path, &status);

    Ok(DaemonTickReport {
        now_ts,
        cdc_synced_messages,
        new_proactive_items,
        notifications,
        proactive_rev,
        pending_p0_count,
        pending_total_count,
    })
}

pub struct BackgroundDaemonHandle {
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl BackgroundDaemonHandle {
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BackgroundDaemonHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

/// 启动共享常驻守护线程（兼容旧签名的包装器）。
pub fn spawn_background_daemon<F>(db_path: PathBuf, on_delta: F) -> BackgroundDaemonHandle
where
    F: Fn(u64, usize) + Send + 'static,
{
    spawn_background_daemon_with_notifications(db_path, move |rev, total, _| {
        on_delta(rev, total);
    })
}

/// 启动共享常驻守护线程：每 2 秒做零开销文件指纹监测，每 15 秒跑一次墙钟提醒调度，
/// 并把到期微信提醒直接回调给 WeSlack.app 原生通知中心与应用内提醒流（零脚本弹窗）。
pub fn spawn_background_daemon_with_notifications<F>(
    db_path: PathBuf,
    on_tick: F,
) -> BackgroundDaemonHandle
where
    F: Fn(u64, usize, &[NotificationPayload]) + Send + 'static,
{
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_flag);
    let join_handle = thread::spawn(move || {
        let mut tracker = CdcFingerprintTracker::default();
        let mut last_rev: Option<u64> = None;
        let mut last_pending_total: Option<usize> = None;
        let mut last_sched_tick = Instant::now() - Duration::from_secs(15);
        let mut last_external_sync = Instant::now() - Duration::from_secs(60);
        let mut first_boot_sync = true;

        while !stop_clone.load(Ordering::Relaxed) {
            let now_inst = Instant::now();
            let staging_dir = HybridStore::open_pooled(&db_path)
                .ok()
                .and_then(|s| s.load_settings().ok())
                .map(|s| s.staging_dir)
                .unwrap_or_else(|| ".weslack-data/staging".to_string());
            let watch_paths = resolve_watch_paths(&staging_dir);
            let cdc_ready = matches!(tracker.observe(&watch_paths, now_inst), CdcTrigger::Ready);
            let sched_due = now_inst.saturating_duration_since(last_sched_tick) >= Duration::from_secs(15);
            let periodic_sync_due =
                now_inst.saturating_duration_since(last_external_sync) >= Duration::from_secs(45);

            if first_boot_sync || cdc_ready || sched_due || periodic_sync_due {
                let do_sync = first_boot_sync || cdc_ready || periodic_sync_due;
                first_boot_sync = false;
                last_sched_tick = now_inst;
                if do_sync {
                    last_external_sync = now_inst;
                }
                let now_ts = chrono::Utc::now().timestamp();
                if let Ok(report) = run_daemon_tick(&db_path, now_ts, do_sync, true) {
                    let desktop_enabled = HybridStore::open_pooled(&db_path)
                        .ok()
                        .and_then(|s| s.load_proactive_settings().ok())
                        .map(|c| c.desktop_notifications)
                        .unwrap_or(true);
                    let active_notes: &[NotificationPayload] = if desktop_enabled {
                        &report.notifications
                    } else {
                        &[]
                    };
                    let rev_changed = last_rev != Some(report.proactive_rev);
                    let pending_changed = last_pending_total != Some(report.pending_total_count);
                    if rev_changed || pending_changed || !active_notes.is_empty() {
                        last_rev = Some(report.proactive_rev);
                        last_pending_total = Some(report.pending_total_count);
                        on_tick(report.proactive_rev, report.pending_total_count, active_notes);
                    }
                }
            }
            thread::sleep(Duration::from_secs(2));
        }
    });

    BackgroundDaemonHandle {
        stop_flag,
        join_handle: Some(join_handle),
    }
}

fn resolve_plist_path_for(label: &str, override_dir: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = override_dir {
        return Ok(dir.join(format!("{}.plist", label)));
    }
    let home = std::env::var("HOME")
        .map_err(|_| WeSlackError::StorageIo("无法解析用户 HOME 目录".into()))?;
    Ok(PathBuf::from(home)
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", label)))
}

fn resolve_abs_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

pub fn is_launch_agent_installed(override_dir: Option<&Path>) -> bool {
    let app_installed = resolve_plist_path_for(APP_LAUNCH_AGENT_LABEL, override_dir)
        .map(|p| p.exists())
        .unwrap_or(false);
    let daemon_installed = resolve_plist_path_for(LAUNCH_AGENT_LABEL, override_dir)
        .map(|p| p.exists())
        .unwrap_or(false);
    app_installed || daemon_installed
}

pub fn install_macos_launch_agent(
    cli_bin_path: &Path,
    db_path: &Path,
    override_dir: Option<&Path>,
) -> Result<PathBuf> {
    let plist_path = resolve_plist_path_for(LAUNCH_AGENT_LABEL, override_dir)?;
    if let Some(parent) = plist_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let abs_bin = resolve_abs_path(cli_bin_path);
    let abs_db = resolve_abs_path(db_path);
    let log_dir = abs_db
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _ = std::fs::create_dir_all(&log_dir);
    let work_dir = log_dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| log_dir.clone());
    let home_str = std::env::var("HOME").unwrap_or_else(|_| "/Users/clarkfan".to_string());
    let env_path = format!(
        "{}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        home_str
    );
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{bin}</string>
    <string>daemon</string>
    <string>--db</string>
    <string>{db}</string>
  </array>
  <key>WorkingDirectory</key>
  <string>{work_dir}</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>{home}</string>
    <key>PATH</key>
    <string>{env_path}</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardOutPath</key>
  <string>{out_log}</string>
  <key>StandardErrorPath</key>
  <string>{err_log}</string>
</dict>
</plist>
"#,
        label = LAUNCH_AGENT_LABEL,
        bin = abs_bin.display(),
        db = abs_db.display(),
        work_dir = work_dir.display(),
        home = home_str,
        env_path = env_path,
        out_log = log_dir.join("daemon.out.log").display(),
        err_log = log_dir.join("daemon.err.log").display(),
    );
    write_secure_file(&plist_path, plist.as_bytes())?;
    Ok(plist_path)
}

pub fn uninstall_macos_launch_agent(override_dir: Option<&Path>) -> Result<bool> {
    let plist_path = resolve_plist_path_for(LAUNCH_AGENT_LABEL, override_dir)?;
    if plist_path.exists() {
        std::fs::remove_file(&plist_path)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn install_macos_ui_launch_agent(
    node_bin_path: &Path,
    script_path: &Path,
    db_path: &Path,
    port: u16,
    override_dir: Option<&Path>,
) -> Result<PathBuf> {
    let plist_path = resolve_plist_path_for(UI_LAUNCH_AGENT_LABEL, override_dir)?;
    if let Some(parent) = plist_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let abs_node = resolve_abs_path(node_bin_path);
    let abs_script = resolve_abs_path(script_path);
    let abs_db = resolve_abs_path(db_path);
    let log_dir = abs_db
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _ = std::fs::create_dir_all(&log_dir);
    let repo_root = abs_script
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| log_dir.clone());
    let home_str = std::env::var("HOME").unwrap_or_else(|_| "/Users/clarkfan".to_string());
    let env_path = format!(
        "{}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        home_str
    );
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{node}</string>
    <string>{script}</string>
  </array>
  <key>WorkingDirectory</key>
  <string>{work_dir}</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>{home}</string>
    <key>PATH</key>
    <string>{env_path}</string>
    <key>PORT</key>
    <string>{port}</string>
    <key>WESLACK_DB_PATH</key>
    <string>{db}</string>
    <key>WESLACK_EXTERNAL_DAEMON</key>
    <string>1</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardOutPath</key>
  <string>{out_log}</string>
  <key>StandardErrorPath</key>
  <string>{err_log}</string>
</dict>
</plist>
"#,
        label = UI_LAUNCH_AGENT_LABEL,
        node = abs_node.display(),
        script = abs_script.display(),
        work_dir = repo_root.display(),
        home = home_str,
        env_path = env_path,
        port = port,
        db = abs_db.display(),
        out_log = log_dir.join("ui.out.log").display(),
        err_log = log_dir.join("ui.err.log").display(),
    );
    write_secure_file(&plist_path, plist.as_bytes())?;
    Ok(plist_path)
}

pub fn uninstall_macos_ui_launch_agent(override_dir: Option<&Path>) -> Result<bool> {
    let plist_path = resolve_plist_path_for(UI_LAUNCH_AGENT_LABEL, override_dir)?;
    if plist_path.exists() {
        std::fs::remove_file(&plist_path)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn install_macos_app_launch_agent(
    app_exec_path: &Path,
    db_path: &Path,
    override_dir: Option<&Path>,
) -> Result<PathBuf> {
    let plist_path = resolve_plist_path_for(APP_LAUNCH_AGENT_LABEL, override_dir)?;
    if let Some(parent) = plist_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let abs_exec = resolve_abs_path(app_exec_path);
    let abs_db = resolve_abs_path(db_path);
    let log_dir = abs_db
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let _ = std::fs::create_dir_all(&log_dir);
    let home_str = std::env::var("HOME").unwrap_or_else(|_| "/Users/clarkfan".to_string());
    let env_path = format!(
        "{}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        home_str
    );
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exec}</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>{home}</string>
    <key>PATH</key>
    <string>{env_path}</string>
    <key>WESLACK_DB_PATH</key>
    <string>{db}</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>{out_log}</string>
  <key>StandardErrorPath</key>
  <string>{err_log}</string>
</dict>
</plist>
"#,
        label = APP_LAUNCH_AGENT_LABEL,
        exec = abs_exec.display(),
        home = home_str,
        env_path = env_path,
        db = abs_db.display(),
        out_log = log_dir.join("app.out.log").display(),
        err_log = log_dir.join("app.err.log").display(),
    );
    write_secure_file(&plist_path, plist.as_bytes())?;
    Ok(plist_path)
}

pub fn uninstall_macos_app_launch_agent(override_dir: Option<&Path>) -> Result<bool> {
    let plist_path = resolve_plist_path_for(APP_LAUNCH_AGENT_LABEL, override_dir)?;
    if plist_path.exists() {
        std::fs::remove_file(&plist_path)?;
        return Ok(true);
    }
    Ok(false)
}
