//! 运营与治理引擎（承诺台账 / 哈希链审计 / 实体因果图 / 统一计数 / 会话草稿 / 去味拟复 / 原子快照 / 日程空档）。
//! 自包含依赖：`rusqlite`、`chrono`、`regex`、`sha2`、`serde`、`serde_json`，不触达网络。

use crate::error::{Result, WeSlackError};
use crate::models::{
    ChatSession, CircleTier, DualStrategyReplyBundle, LearnedPreferenceRule, NormalizedMessage,
    NumberedTranscriptItem, ReplyStrategyOption,
};
use crate::sales_audit::{
    audit_session_transcript, build_audited_strategy, build_numbered_transcript_from_messages,
    finalize_dual_strategy_bundle, format_numbered_transcript_for_prompt, is_mostly_chinese,
    SessionSalesAuditReport, ANTI_HALLUCINATION_PROMPT_RULE, DEFAULT_SALES_AUDIT_WINDOW,
};
use crate::security::{ensure_secure_data_dir, redact_sensitive_for_llm};
use crate::storage::HybridStore;
use crate::temporal::{
    compute_free_slots, find_schedule_conflicts, local_calendar_date, local_day_bounds_ts,
    parse_temporal_expression, ScheduleConflictItem, ScheduleSlot,
};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use regex::Regex;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_ACTIVE_COMMITMENTS_PER_SCOPE: usize = 30;
const AUDIT_GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const MAX_SNAPSHOT_RETENTION: usize = 10;
const DEFAULT_DUE_BLOCK_SECS: i64 = 1800;

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn short_unique_id(prefix: &str, seed: &str, now_ts: i64) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let digest = sha256_hex(&format!("{}|{}|{}|{}", prefix, now_ts, nanos, seed));
    format!("{}-{}", prefix, &digest[..12])
}

fn table_exists(conn: &Connection, table_name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
        params![table_name],
        |_| Ok(true),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or(false)
}

fn column_exists(conn: &Connection, table_name: &str, column_name: &str) -> bool {
    if !table_name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    let sql = format!("PRAGMA table_info({})", table_name);
    let Ok(mut stmt) = conn.prepare(&sql) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) else {
        return false;
    };
    for name in rows.flatten() {
        if name == column_name {
            return true;
        }
    }
    false
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// 幂等初始化运营引擎相关 SQLite 表、索引与不可变审计触发器。
pub fn init_ops_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS commitments (
            commitment_id TEXT PRIMARY KEY,
            scope_kind TEXT NOT NULL DEFAULT 'session',
            scope_id TEXT NOT NULL,
            circle TEXT NOT NULL DEFAULT 'customer_delivery',
            kind TEXT NOT NULL DEFAULT 'standing_rule',
            text TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'active',
            waiting_on TEXT NOT NULL DEFAULT 'owner',
            source_msg_id TEXT NOT NULL DEFAULT '',
            evidence_excerpt TEXT NOT NULL DEFAULT '',
            close_reason TEXT NOT NULL DEFAULT '',
            due_at_ts INTEGER,
            author TEXT NOT NULL DEFAULT 'owner',
            pinned INTEGER NOT NULL DEFAULT 0,
            created_at_ts INTEGER NOT NULL DEFAULT 0,
            updated_at_ts INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_commitments_scope_status
            ON commitments(scope_kind, scope_id, status, pinned DESC, updated_at_ts DESC);
        CREATE INDEX IF NOT EXISTS idx_commitments_due
            ON commitments(status, due_at_ts);

        CREATE TABLE IF NOT EXISTS audit_events (
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL,
            actor TEXT NOT NULL,
            action TEXT NOT NULL,
            entity_type TEXT NOT NULL,
            entity_id TEXT NOT NULL,
            before_json TEXT NOT NULL DEFAULT '{}',
            after_json TEXT NOT NULL DEFAULT '{}',
            detail_json TEXT NOT NULL DEFAULT '{}',
            prev_hash TEXT NOT NULL,
            hash TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_audit_events_entity
            ON audit_events(entity_type, entity_id, seq DESC);
        CREATE TRIGGER IF NOT EXISTS audit_no_update
            BEFORE UPDATE ON audit_events
            BEGIN
                SELECT RAISE(ABORT, 'audit_events is append-only');
            END;
        CREATE TRIGGER IF NOT EXISTS audit_no_delete
            BEFORE DELETE ON audit_events
            BEGIN
                SELECT RAISE(ABORT, 'audit_events is append-only');
            END;

        CREATE TABLE IF NOT EXISTS entity_links (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            src_type TEXT NOT NULL,
            src_id TEXT NOT NULL,
            dst_type TEXT NOT NULL,
            dst_id TEXT NOT NULL,
            relation TEXT NOT NULL,
            created_at_ts INTEGER NOT NULL DEFAULT 0,
            UNIQUE(src_type, src_id, dst_type, dst_id, relation)
        );
        CREATE INDEX IF NOT EXISTS idx_entity_links_src
            ON entity_links(src_type, src_id);
        CREATE INDEX IF NOT EXISTS idx_entity_links_dst
            ON entity_links(dst_type, dst_id);

        CREATE TABLE IF NOT EXISTS session_drafts (
            session_id TEXT PRIMARY KEY,
            draft_text TEXT NOT NULL DEFAULT '',
            source_kind TEXT NOT NULL DEFAULT 'manual',
            updated_at_ts INTEGER NOT NULL DEFAULT 0,
            copied_at_ts INTEGER
        );

        CREATE TABLE IF NOT EXISTS mobile_alert_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            item_id TEXT NOT NULL,
            sent_at_ts INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_mobile_alert_log_ts
            ON mobile_alert_log(sent_at_ts DESC);

        CREATE TABLE IF NOT EXISTS feedback_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL,
            action TEXT NOT NULL,
            entity_type TEXT NOT NULL,
            entity_id TEXT NOT NULL,
            session_id TEXT NOT NULL DEFAULT '',
            proactive_kind TEXT NOT NULL DEFAULT '',
            circle TEXT NOT NULL DEFAULT 'customer_delivery',
            sender_key TEXT NOT NULL DEFAULT '',
            topic_sig TEXT NOT NULL DEFAULT '',
            original_text TEXT NOT NULL DEFAULT '',
            edited_text TEXT NOT NULL DEFAULT '',
            edit_ratio REAL NOT NULL DEFAULT 0.0
        );
        CREATE INDEX IF NOT EXISTS idx_feedback_events_session_kind_ts
            ON feedback_events(session_id, proactive_kind, action, ts DESC);
        CREATE INDEX IF NOT EXISTS idx_feedback_events_sender_ts
            ON feedback_events(sender_key, action, ts DESC);

        CREATE TABLE IF NOT EXISTS learned_preferences (
            rule_id TEXT PRIMARY KEY,
            rule_kind TEXT NOT NULL,
            session_id TEXT NOT NULL DEFAULT '',
            proactive_kind TEXT NOT NULL DEFAULT '',
            sender_key TEXT NOT NULL DEFAULT '',
            pattern_text TEXT NOT NULL DEFAULT '',
            action_mode TEXT NOT NULL DEFAULT 'demote',
            trigger_count INTEGER NOT NULL DEFAULT 1,
            human_summary TEXT NOT NULL DEFAULT '',
            enabled INTEGER NOT NULL DEFAULT 1,
            updated_at_ts INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_learned_pref_lookup
            ON learned_preferences(enabled, rule_kind, session_id, proactive_kind);",
    )?;
    Ok(())
}

/// 幂等确保运营与闭环学习相关表全部就绪（供 Wave 2B 及调用方统一调用）。
pub fn ensure_ops_schema(conn: &Connection) -> Result<()> {
    init_ops_schema(conn)
}

// ---------------------------------------------------------------------------
// 1. Standing Commitments (first-class agreements & standing rules)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StandingCommitment {
    pub commitment_id: String,
    pub scope_kind: String,
    pub scope_id: String,
    pub circle: String,
    pub kind: String,
    pub text: String,
    pub status: String,
    pub waiting_on: String,
    pub source_msg_id: String,
    pub evidence_excerpt: String,
    pub close_reason: String,
    pub due_at_ts: Option<i64>,
    pub author: String,
    pub pinned: bool,
    pub created_at_ts: i64,
    pub updated_at_ts: i64,
}

fn default_scope_kind() -> String {
    "session".to_string()
}
fn default_circle() -> String {
    "customer_delivery".to_string()
}
fn default_commitment_kind() -> String {
    "standing_rule".to_string()
}
fn default_waiting_on() -> String {
    "owner".to_string()
}
fn default_author() -> String {
    "owner".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitmentUpsertInput {
    #[serde(default)]
    pub commitment_id: Option<String>,
    #[serde(default = "default_scope_kind")]
    pub scope_kind: String,
    pub scope_id: String,
    #[serde(default = "default_circle")]
    pub circle: String,
    #[serde(default = "default_commitment_kind")]
    pub kind: String,
    pub text: String,
    #[serde(default = "default_waiting_on")]
    pub waiting_on: String,
    #[serde(default)]
    pub source_msg_id: String,
    #[serde(default)]
    pub evidence_excerpt: String,
    #[serde(default)]
    pub due_at_ts: Option<i64>,
    #[serde(default = "default_author")]
    pub author: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitmentConflict {
    pub existing_commitment_id: String,
    pub existing_text: String,
    pub kind: String,
    pub scope_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitmentUpsertResult {
    pub commitment: StandingCommitment,
    pub conflicts: Vec<CommitmentConflict>,
}

fn row_to_commitment(row: &rusqlite::Row<'_>) -> rusqlite::Result<StandingCommitment> {
    Ok(StandingCommitment {
        commitment_id: row.get(0)?,
        scope_kind: row.get(1)?,
        scope_id: row.get(2)?,
        circle: row.get(3)?,
        kind: row.get(4)?,
        text: row.get(5)?,
        status: row.get(6)?,
        waiting_on: row.get(7)?,
        source_msg_id: row.get(8)?,
        evidence_excerpt: row.get(9)?,
        close_reason: row.get(10)?,
        due_at_ts: row.get(11)?,
        author: row.get(12)?,
        pinned: row.get::<_, i64>(13)? != 0,
        created_at_ts: row.get(14)?,
        updated_at_ts: row.get(15)?,
    })
}

fn normalize_scope_kind(raw: &str) -> Result<String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "session" | "channel" | "contact" | "global" => Ok(raw.trim().to_ascii_lowercase()),
        other => Err(WeSlackError::InvalidInput(format!(
            "不支持的约定作用域 scope_kind: {}",
            other
        ))),
    }
}

fn normalize_waiting_on(raw: &str) -> Result<String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "owner" | "counterparty" | "external" => Ok(raw.trim().to_ascii_lowercase()),
        other => Err(WeSlackError::InvalidInput(format!(
            "不支持的等待方 waiting_on: {}",
            other
        ))),
    }
}

fn normalize_author(raw: &str) -> Result<String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "owner" | "auto_extracted" => Ok(raw.trim().to_ascii_lowercase()),
        other => Err(WeSlackError::InvalidInput(format!(
            "不支持的约定来源 author: {}",
            other
        ))),
    }
}

fn get_commitment_by_id(conn: &Connection, commitment_id: &str) -> Result<Option<StandingCommitment>> {
    conn.query_row(
        "SELECT commitment_id, scope_kind, scope_id, circle, kind, text, status, waiting_on,
                source_msg_id, evidence_excerpt, close_reason, due_at_ts, author, pinned,
                created_at_ts, updated_at_ts
         FROM commitments WHERE commitment_id = ?1",
        params![commitment_id],
        row_to_commitment,
    )
    .optional()
    .map_err(WeSlackError::from)
}

/// 查询约定/承诺台账；当 `include_family == false` 时硬排除 `family_inner` 圈层。
pub fn list_commitments(
    conn: &Connection,
    scope_kind: Option<&str>,
    scope_id: Option<&str>,
    status: Option<&str>,
    include_family: bool,
) -> Result<Vec<StandingCommitment>> {
    let mut clauses: Vec<String> = Vec::new();
    let mut bind_vals: Vec<String> = Vec::new();

    if !include_family {
        clauses.push("circle != 'family_inner'".to_string());
    }
    if let Some(sk) = scope_kind.map(str::trim).filter(|s| !s.is_empty()) {
        bind_vals.push(sk.to_ascii_lowercase());
        clauses.push(format!("scope_kind = ?{}", bind_vals.len()));
    }
    if let Some(sid) = scope_id.map(str::trim).filter(|s| !s.is_empty()) {
        bind_vals.push(sid.to_string());
        clauses.push(format!("scope_id = ?{}", bind_vals.len()));
    }
    if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
        bind_vals.push(st.to_ascii_lowercase());
        clauses.push(format!("status = ?{}", bind_vals.len()));
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT commitment_id, scope_kind, scope_id, circle, kind, text, status, waiting_on,
                source_msg_id, evidence_excerpt, close_reason, due_at_ts, author, pinned,
                created_at_ts, updated_at_ts
         FROM commitments
         {}
         ORDER BY pinned DESC, updated_at_ts DESC, commitment_id ASC",
        where_sql
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals.iter()), row_to_commitment)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// 新增或更新长期约定；单作用域最多 30 条生效约定，检测同 `(scope_id, kind)` 活跃冲突并记入审计链。
pub fn upsert_commitment(
    conn: &Connection,
    input: &CommitmentUpsertInput,
    now_ts: i64,
) -> Result<CommitmentUpsertResult> {
    let scope_kind = normalize_scope_kind(&input.scope_kind)?;
    let scope_id = input.scope_id.trim();
    if scope_id.is_empty() {
        return Err(WeSlackError::InvalidInput("约定 scope_id 不能为空".to_string()));
    }
    let text = input.text.trim();
    if text.is_empty() {
        return Err(WeSlackError::InvalidInput("约定内容 text 不能为空".to_string()));
    }
    if text.chars().count() > 600 {
        return Err(WeSlackError::InvalidInput(
            "约定内容不能超过 600 个字符".to_string(),
        ));
    }
    let kind = {
        let k = input.kind.trim().to_ascii_lowercase();
        if k.is_empty() {
            default_commitment_kind()
        } else {
            k
        }
    };
    let circle = CircleTier::from_str_lossy(&input.circle).as_str().to_string();
    let waiting_on = normalize_waiting_on(&input.waiting_on)?;
    let author = normalize_author(&input.author)?;

    let existing = match input
        .commitment_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => get_commitment_by_id(conn, id)?,
        None => None,
    };

    let commitment_id = input
        .commitment_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| short_unique_id("cmt", &format!("{}|{}|{}", scope_kind, scope_id, text), now_ts));

    let needs_active_slot = match existing.as_ref() {
        None => true,
        Some(prev) => prev.status != "active" || prev.scope_kind != scope_kind || prev.scope_id != scope_id,
    };
    if needs_active_slot {
        let active_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM commitments
             WHERE scope_kind = ?1 AND scope_id = ?2 AND status = 'active' AND commitment_id != ?3",
            params![scope_kind, scope_id, commitment_id],
            |r| r.get(0),
        )?;
        if active_count as usize >= MAX_ACTIVE_COMMITMENTS_PER_SCOPE {
            return Err(WeSlackError::InvalidInput(format!(
                "当前作用域（{}:{}）生效约定已达上限 {} 条，请先完结旧约定",
                scope_kind, scope_id, MAX_ACTIVE_COMMITMENTS_PER_SCOPE
            )));
        }
    }

    let mut conflicts: Vec<CommitmentConflict> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT commitment_id, text, kind, scope_id
             FROM commitments
             WHERE scope_id = ?1 AND kind = ?2 AND status = 'active' AND commitment_id != ?3
             ORDER BY updated_at_ts DESC",
        )?;
        let rows = stmt.query_map(params![scope_id, kind, commitment_id], |r| {
            Ok(CommitmentConflict {
                existing_commitment_id: r.get(0)?,
                existing_text: r.get(1)?,
                kind: r.get(2)?,
                scope_id: r.get(3)?,
            })
        })?;
        for r in rows {
            conflicts.push(r?);
        }
    }

    let before_json = match existing.as_ref() {
        Some(prev) => serde_json::to_string(prev).unwrap_or_else(|_| "{}".to_string()),
        None => "{}".to_string(),
    };
    let created_at_ts = existing.as_ref().map(|p| p.created_at_ts).unwrap_or(now_ts);
    let evidence_excerpt = truncate_chars(&input.evidence_excerpt, 300);

    conn.execute(
        "INSERT INTO commitments(
            commitment_id, scope_kind, scope_id, circle, kind, text, status, waiting_on,
            source_msg_id, evidence_excerpt, close_reason, due_at_ts, author, pinned,
            created_at_ts, updated_at_ts
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'active', ?7, ?8, ?9, '', ?10, ?11, ?12, ?13, ?14)
        ON CONFLICT(commitment_id) DO UPDATE SET
            scope_kind = excluded.scope_kind,
            scope_id = excluded.scope_id,
            circle = excluded.circle,
            kind = excluded.kind,
            text = excluded.text,
            status = 'active',
            waiting_on = excluded.waiting_on,
            source_msg_id = excluded.source_msg_id,
            evidence_excerpt = excluded.evidence_excerpt,
            close_reason = '',
            due_at_ts = excluded.due_at_ts,
            author = excluded.author,
            pinned = excluded.pinned,
            updated_at_ts = excluded.updated_at_ts",
        params![
            commitment_id,
            scope_kind,
            scope_id,
            circle,
            kind,
            text,
            waiting_on,
            input.source_msg_id.trim(),
            evidence_excerpt,
            input.due_at_ts,
            author,
            i64::from(input.pinned),
            created_at_ts,
            now_ts
        ],
    )?;

    let saved = get_commitment_by_id(conn, &commitment_id)?.ok_or_else(|| {
        WeSlackError::StorageIo("写入约定后无法回读记录".to_string())
    })?;
    let after_json = serde_json::to_string(&saved).unwrap_or_else(|_| "{}".to_string());
    let detail_json = json!({
        "conflict_count": conflicts.len(),
        "scope_kind": scope_kind,
        "kind": kind
    })
    .to_string();
    let is_family_sensitive = saved.circle == "family_inner"
        || existing
            .as_ref()
            .map(|p| p.circle == "family_inner")
            .unwrap_or(false);
    let action = if existing.is_some() {
        "commitment.updated"
    } else {
        "commitment.created"
    };
    append_audit_event(
        conn,
        now_ts,
        &author,
        action,
        "commitment",
        &saved.commitment_id,
        &before_json,
        &after_json,
        &detail_json,
        is_family_sensitive,
    )?;

    Ok(CommitmentUpsertResult {
        commitment: saved,
        conflicts,
    })
}

/// 软关闭约定（绝不物理 DELETE），具备幂等性并追加审计记录。
pub fn close_commitment(
    conn: &Connection,
    commitment_id: &str,
    status: &str,
    close_reason: &str,
    now_ts: i64,
) -> Result<StandingCommitment> {
    let cid = commitment_id.trim();
    if cid.is_empty() {
        return Err(WeSlackError::InvalidInput("commitment_id 不能为空".to_string()));
    }
    let target_status = status.trim().to_ascii_lowercase();
    if !matches!(target_status.as_str(), "fulfilled" | "superseded" | "closed") {
        return Err(WeSlackError::InvalidInput(format!(
            "关闭状态仅支持 fulfilled / superseded / closed，收到: {}",
            target_status
        )));
    }

    let current = get_commitment_by_id(conn, cid)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到约定 {}", cid)))?;
    let clean_reason = truncate_chars(close_reason, 240);

    if current.status == target_status {
        return Ok(current);
    }

    let before_json = serde_json::to_string(&current).unwrap_or_else(|_| "{}".to_string());
    conn.execute(
        "UPDATE commitments SET status = ?1, close_reason = ?2, updated_at_ts = ?3 WHERE commitment_id = ?4",
        params![target_status, clean_reason, now_ts, cid],
    )?;

    let updated = get_commitment_by_id(conn, cid)?
        .ok_or_else(|| WeSlackError::StorageIo("关闭约定后无法回读记录".to_string()))?;
    let after_json = serde_json::to_string(&updated).unwrap_or_else(|_| "{}".to_string());
    let detail_json = json!({
        "from_status": current.status,
        "to_status": target_status,
        "reason_len": clean_reason.chars().count()
    })
    .to_string();
    let is_family_sensitive = updated.circle == "family_inner";
    append_audit_event(
        conn,
        now_ts,
        "owner",
        "commitment.closed",
        "commitment",
        cid,
        &before_json,
        &after_json,
        &detail_json,
        is_family_sensitive,
    )?;

    Ok(updated)
}

/// 将生效约定格式化为可供模型提示词注入的简洁文本；默认硬排除 `family_inner`。
pub fn format_commitments_for_prompt(
    conn: &Connection,
    scope_id: Option<&str>,
    include_family_local: bool,
) -> Result<String> {
    let items = list_commitments(conn, None, scope_id, Some("active"), include_family_local)?;
    if items.is_empty() {
        return Ok(String::new());
    }
    let mut lines = Vec::with_capacity(items.len());
    for item in items {
        let pin_mark = if item.pinned { "[置顶]" } else { "" };
        let wait_mark = match item.waiting_on.as_str() {
            "counterparty" => "（等待对方）",
            "external" => "（等待外部）",
            _ => "",
        };
        lines.push(format!(
            "- {}[{}] {}{}",
            pin_mark,
            item.kind,
            item.text.trim(),
            wait_mark
        ));
    }
    Ok(lines.join("\n"))
}

// ---------------------------------------------------------------------------
// 2. Hash-Chained Append-Only Audit Trail & Entity Lineage Links
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditEventRecord {
    pub seq: i64,
    pub ts: i64,
    pub actor: String,
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub before_json: String,
    pub after_json: String,
    pub detail_json: String,
    pub prev_hash: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntityLinkRecord {
    pub id: i64,
    pub src_type: String,
    pub src_id: String,
    pub dst_type: String,
    pub dst_id: String,
    pub relation: String,
    pub created_at_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditVerifyReport {
    pub ok: bool,
    pub total_events: usize,
    pub broken_seq: Option<i64>,
    pub reason: Option<String>,
    pub head_hash: String,
}

fn redact_audit_payload(raw: &str, is_family_sensitive: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" || trimmed == "null" {
        return "{}".to_string();
    }
    if is_family_sensitive {
        let digest = sha256_hex(trimmed);
        return json!({
            "redacted_family": true,
            "bytes": trimmed.len(),
            "sha256_prefix": &digest[..12],
        })
        .to_string();
    }

    static SECRET_FIELD_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static BASE64_BLOB_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let mut cleaned = redact_sensitive_for_llm(trimmed);
    if let Some(re) = SECRET_FIELD_RE.get_or_init(|| {
        Regex::new(r#"(?i)("(?:api_?key|access_?token|refresh_?token|token|secret|password|authorization|cookie|webhook_?url)"\s*:\s*")([^"]*)(")"#).ok()
    }) {
        cleaned = re.replace_all(&cleaned, "${1}[REDACTED]${3}").into_owned();
    }
    if let Some(re) = BASE64_BLOB_RE
        .get_or_init(|| Regex::new(r"[A-Za-z0-9+/=]{120,}").ok())
    {
        cleaned = re
            .replace_all(&cleaned, |caps: &regex::Captures<'_>| {
                let len = caps.get(0).map(|m| m.as_str().len()).unwrap_or(0);
                format!("[REDACTED_BASE64:{}]", len)
            })
            .into_owned();
    }
    cleaned
}

fn compute_audit_hash(
    ts: i64,
    actor: &str,
    action: &str,
    entity_type: &str,
    entity_id: &str,
    before_json: &str,
    after_json: &str,
    detail_json: &str,
    prev_hash: &str,
) -> String {
    let canonical = json!([
        ts,
        actor,
        action,
        entity_type,
        entity_id,
        before_json,
        after_json,
        detail_json,
        prev_hash
    ])
    .to_string();
    sha256_hex(&format!("{}\x1e{}", prev_hash, canonical))
}

/// 追加一条 SHA-256 哈希链审计事件；自动脱敏密钥并隐藏 `FamilyInner` 明文。
#[allow(clippy::too_many_arguments)]
pub fn append_audit_event(
    conn: &Connection,
    ts: i64,
    actor: &str,
    action: &str,
    entity_type: &str,
    entity_id: &str,
    before_json: &str,
    after_json: &str,
    detail_json: &str,
    is_family_sensitive: bool,
) -> Result<AuditEventRecord> {
    let actor_clean = actor.trim();
    let action_clean = action.trim();
    let entity_type_clean = entity_type.trim();
    let entity_id_clean = entity_id.trim();
    if action_clean.is_empty() || entity_type_clean.is_empty() || entity_id_clean.is_empty() {
        return Err(WeSlackError::InvalidInput(
            "审计事件 action / entity_type / entity_id 均不能为空".to_string(),
        ));
    }

    let before_safe = redact_audit_payload(before_json, is_family_sensitive);
    let after_safe = redact_audit_payload(after_json, is_family_sensitive);
    let detail_safe = redact_audit_payload(detail_json, is_family_sensitive);

    let prev_hash: String = conn
        .query_row(
            "SELECT hash FROM audit_events ORDER BY seq DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_else(|| AUDIT_GENESIS_HASH.to_string());

    let hash = compute_audit_hash(
        ts,
        actor_clean,
        action_clean,
        entity_type_clean,
        entity_id_clean,
        &before_safe,
        &after_safe,
        &detail_safe,
        &prev_hash,
    );

    conn.execute(
        "INSERT INTO audit_events(
            ts, actor, action, entity_type, entity_id,
            before_json, after_json, detail_json, prev_hash, hash
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            ts,
            actor_clean,
            action_clean,
            entity_type_clean,
            entity_id_clean,
            before_safe,
            after_safe,
            detail_safe,
            prev_hash,
            hash
        ],
    )?;
    let seq = conn.last_insert_rowid();

    Ok(AuditEventRecord {
        seq,
        ts,
        actor: actor_clean.to_string(),
        action: action_clean.to_string(),
        entity_type: entity_type_clean.to_string(),
        entity_id: entity_id_clean.to_string(),
        before_json: before_safe,
        after_json: after_safe,
        detail_json: detail_safe,
        prev_hash,
        hash,
    })
}

pub fn list_audit_events(
    conn: &Connection,
    entity_type: Option<&str>,
    entity_id: Option<&str>,
    limit: usize,
) -> Result<Vec<AuditEventRecord>> {
    let clamped = limit.clamp(1, 500) as i64;
    let mut clauses = Vec::new();
    let mut bind_vals: Vec<String> = Vec::new();
    if let Some(et) = entity_type.map(str::trim).filter(|s| !s.is_empty()) {
        bind_vals.push(et.to_string());
        clauses.push(format!("entity_type = ?{}", bind_vals.len()));
    }
    if let Some(eid) = entity_id.map(str::trim).filter(|s| !s.is_empty()) {
        bind_vals.push(eid.to_string());
        clauses.push(format!("entity_id = ?{}", bind_vals.len()));
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT seq, ts, actor, action, entity_type, entity_id,
                before_json, after_json, detail_json, prev_hash, hash
         FROM audit_events
         {}
         ORDER BY seq DESC
         LIMIT {}",
        where_sql, clamped
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals.iter()), |r| {
        Ok(AuditEventRecord {
            seq: r.get(0)?,
            ts: r.get(1)?,
            actor: r.get(2)?,
            action: r.get(3)?,
            entity_type: r.get(4)?,
            entity_id: r.get(5)?,
            before_json: r.get(6)?,
            after_json: r.get(7)?,
            detail_json: r.get(8)?,
            prev_hash: r.get(9)?,
            hash: r.get(10)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// 全量核验 `audit_events` 哈希链完整性。
pub fn verify_audit_chain(conn: &Connection) -> Result<AuditVerifyReport> {
    let mut stmt = conn.prepare(
        "SELECT seq, ts, actor, action, entity_type, entity_id,
                before_json, after_json, detail_json, prev_hash, hash
         FROM audit_events
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(AuditEventRecord {
            seq: r.get(0)?,
            ts: r.get(1)?,
            actor: r.get(2)?,
            action: r.get(3)?,
            entity_type: r.get(4)?,
            entity_id: r.get(5)?,
            before_json: r.get(6)?,
            after_json: r.get(7)?,
            detail_json: r.get(8)?,
            prev_hash: r.get(9)?,
            hash: r.get(10)?,
        })
    })?;

    let mut expected_prev = AUDIT_GENESIS_HASH.to_string();
    let mut total = 0usize;
    for r in rows {
        let ev = r?;
        total += 1;
        if ev.prev_hash != expected_prev {
            return Ok(AuditVerifyReport {
                ok: false,
                total_events: total,
                broken_seq: Some(ev.seq),
                reason: Some(format!(
                    "seq {} prev_hash 不匹配（链路断裂）",
                    ev.seq
                )),
                head_hash: expected_prev,
            });
        }
        let recomputed = compute_audit_hash(
            ev.ts,
            &ev.actor,
            &ev.action,
            &ev.entity_type,
            &ev.entity_id,
            &ev.before_json,
            &ev.after_json,
            &ev.detail_json,
            &ev.prev_hash,
        );
        if ev.hash != recomputed {
            return Ok(AuditVerifyReport {
                ok: false,
                total_events: total,
                broken_seq: Some(ev.seq),
                reason: Some(format!("seq {} 内容哈希校验失败（疑似被篡改）", ev.seq)),
                head_hash: expected_prev,
            });
        }
        expected_prev = ev.hash;
    }

    Ok(AuditVerifyReport {
        ok: true,
        total_events: total,
        broken_seq: None,
        reason: None,
        head_hash: expected_prev,
    })
}

/// 幂等记录实体因果关联边（如 `wechat_msg -> agent_task -> proactive_item`）。
pub fn record_entity_link(
    conn: &Connection,
    src_type: &str,
    src_id: &str,
    dst_type: &str,
    dst_id: &str,
    relation: &str,
    ts: i64,
) -> Result<EntityLinkRecord> {
    let st = src_type.trim();
    let si = src_id.trim();
    let dt = dst_type.trim();
    let di = dst_id.trim();
    let rel = relation.trim();
    if st.is_empty() || si.is_empty() || dt.is_empty() || di.is_empty() || rel.is_empty() {
        return Err(WeSlackError::InvalidInput(
            "entity_link 的源/目标/关系字段均不能为空".to_string(),
        ));
    }
    conn.execute(
        "INSERT OR IGNORE INTO entity_links(src_type, src_id, dst_type, dst_id, relation, created_at_ts)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![st, si, dt, di, rel, ts],
    )?;
    let record = conn.query_row(
        "SELECT id, src_type, src_id, dst_type, dst_id, relation, created_at_ts
         FROM entity_links
         WHERE src_type = ?1 AND src_id = ?2 AND dst_type = ?3 AND dst_id = ?4 AND relation = ?5",
        params![st, si, dt, di, rel],
        |r| {
            Ok(EntityLinkRecord {
                id: r.get(0)?,
                src_type: r.get(1)?,
                src_id: r.get(2)?,
                dst_type: r.get(3)?,
                dst_id: r.get(4)?,
                relation: r.get(5)?,
                created_at_ts: r.get(6)?,
            })
        },
    )?;
    Ok(record)
}

/// 查询某实体的全部入边与出边血缘关联。
pub fn get_entity_lineage(
    conn: &Connection,
    entity_type: &str,
    entity_id: &str,
) -> Result<Vec<EntityLinkRecord>> {
    let et = entity_type.trim();
    let eid = entity_id.trim();
    let mut stmt = conn.prepare(
        "SELECT id, src_type, src_id, dst_type, dst_id, relation, created_at_ts
         FROM entity_links
         WHERE (src_type = ?1 AND src_id = ?2) OR (dst_type = ?1 AND dst_id = ?2)
         ORDER BY created_at_ts ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![et, eid], |r| {
        Ok(EntityLinkRecord {
            id: r.get(0)?,
            src_type: r.get(1)?,
            src_id: r.get(2)?,
            dst_type: r.get(3)?,
            dst_id: r.get(4)?,
            relation: r.get(5)?,
            created_at_ts: r.get(6)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 3. Unified Counters
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnifiedCounters {
    pub as_of_ts: i64,
    pub today_start_ts: i64,
    pub today_end_ts: i64,
    pub proactive_p0: usize,
    pub proactive_actionable: usize,
    pub proactive_family_local: usize,
    pub proactive_company: usize,
    pub proactive_cloud: usize,
    pub proactive_ledger: usize,
    pub tasks_proposed: usize,
    pub tasks_running: usize,
    pub tasks_needs_confirmation: usize,
    pub awaiting_reply_sessions: usize,
    pub paused_sessions: usize,
    pub active_commitments: usize,
    pub triage_inbox_spans: usize,
    pub messages_today: usize,
    pub memory_profiles: usize,
}

/// 将识别到的主理人身份标识集合缓存进 `engine_meta`（O(1) 读回，保持 `compute_unified_counters < 5ms`）。
pub fn cache_detected_owner_identities(conn: &Connection, owners: &HashSet<String>) {
    if !table_exists(conn, "engine_meta") {
        return;
    }
    let mut list: Vec<String> = owners
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    list.sort();
    list.dedup();
    if let Ok(raw) = serde_json::to_string(&list) {
        let _ = conn.execute(
            "INSERT INTO engine_meta(key, val) VALUES ('detected_owner_identities_v1', ?1)
             ON CONFLICT(key) DO UPDATE SET val = excluded.val",
            params![raw],
        );
    }
}

fn load_owner_identities_from_conn(conn: &Connection) -> HashSet<String> {
    let mut set = HashSet::new();
    for fixed in ["self", "me", "我", "本人"] {
        set.insert(fixed.to_string());
    }
    let Ok(mut stmt) = conn.prepare_cached(
        "SELECT key, val FROM engine_meta
         WHERE key IN ('app_settings', 'personal_agent_persona_v1', 'agent_persona', 'detected_owner_identities_v1')",
    ) else {
        return set;
    };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else {
        return set;
    };
    for (key, raw) in rows.flatten() {
        match key.as_str() {
            "app_settings" => {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if let Some(arr) = val.get("current_user_aliases").and_then(|v| v.as_array()) {
                        for alias in arr.iter().filter_map(|v| v.as_str()) {
                            let clean = alias.trim().trim_start_matches('@').trim().to_ascii_lowercase();
                            if !clean.is_empty() && !matches!(clean.as_str(), "负责人" | "业务跟单") {
                                set.insert(clean);
                            }
                        }
                    }
                }
            }
            "personal_agent_persona_v1" | "agent_persona" => {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if let Some(name) = val.get("owner_name").and_then(|v| v.as_str()) {
                        let clean = name.trim().to_ascii_lowercase();
                        if !clean.is_empty() && clean != "我" && clean != "主理人" {
                            set.insert(clean);
                        }
                    }
                }
            }
            "detected_owner_identities_v1" => {
                if let Ok(arr) = serde_json::from_str::<Vec<String>>(&raw) {
                    for item in arr {
                        let clean = item.trim().to_ascii_lowercase();
                        if !clean.is_empty() {
                            set.insert(clean);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    set
}

fn count_query_i64(conn: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> usize {
    conn.query_row(sql, args, |r| r.get::<_, i64>(0))
        .unwrap_or(0)
        .max(0) as usize
}

/// 统一口径汇总工作台全部核心计数；缺省自动跳过未迁移可选列与表。
pub fn compute_unified_counters(
    conn: &Connection,
    now_ts: i64,
    include_family_local: bool,
) -> Result<UnifiedCounters> {
    let today: NaiveDate = Local
        .timestamp_opt(now_ts, 0)
        .single()
        .map(|dt: DateTime<Local>| dt.date_naive())
        .or_else(|| Utc.timestamp_opt(now_ts, 0).single().map(|dt| dt.date_naive()))
        .unwrap_or_else(|| Local::now().date_naive());
    let (today_start_ts, today_end_ts) = local_day_bounds_ts(today, None);

    let mut c = UnifiedCounters {
        as_of_ts: now_ts,
        today_start_ts,
        today_end_ts,
        ..UnifiedCounters::default()
    };

    if table_exists(conn, "proactive_items") {
        let fam_filter = if include_family_local {
            ""
        } else {
            " AND circle != 'family_inner'"
        };
        let sql = format!(
            "SELECT
                COUNT(*),
                COALESCE(SUM(CASE WHEN priority = 'p0_urgent' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN circle = 'family_inner' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN dedup_key LIKE 'company-run:%' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN dedup_key LIKE 'cloud-approval:%' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN dedup_key LIKE 'decision-ledger:%' THEN 1 ELSE 0 END), 0)
             FROM proactive_items
             WHERE status IN ('pending', 'notified', 'snoozed'){}",
            fam_filter
        );
        if let Ok((actionable, p0, fam, company, cloud, ledger)) = conn.query_row(&sql, [], |r| {
            Ok((
                r.get::<_, i64>(0)?.max(0) as usize,
                r.get::<_, i64>(1)?.max(0) as usize,
                r.get::<_, i64>(2)?.max(0) as usize,
                r.get::<_, i64>(3)?.max(0) as usize,
                r.get::<_, i64>(4)?.max(0) as usize,
                r.get::<_, i64>(5)?.max(0) as usize,
            ))
        }) {
            c.proactive_actionable = actionable;
            c.proactive_p0 = p0;
            if include_family_local {
                c.proactive_family_local = fam;
            }
            c.proactive_company = company;
            c.proactive_cloud = cloud;
            c.proactive_ledger = ledger;
        }
    }

    if table_exists(conn, "agent_tasks") {
        if let Ok((proposed, running, needs_conf)) = conn.query_row(
            "SELECT
                COALESCE(SUM(CASE WHEN status = 'proposed' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'running' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'needs_confirmation' THEN 1 ELSE 0 END), 0)
             FROM agent_tasks
             WHERE status IN ('proposed', 'running', 'needs_confirmation')",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?.max(0) as usize,
                    r.get::<_, i64>(1)?.max(0) as usize,
                    r.get::<_, i64>(2)?.max(0) as usize,
                ))
            },
        ) {
            c.tasks_proposed = proposed;
            c.tasks_running = running;
            c.tasks_needs_confirmation = needs_conf;
        }
    }

    if table_exists(conn, "sessions") {
        let has_paused_col = column_exists(conn, "sessions", "agent_paused_until");
        let has_circle_col = column_exists(conn, "sessions", "circle");
        if has_paused_col {
            c.paused_sessions = count_query_i64(
                conn,
                "SELECT COUNT(*) FROM sessions WHERE agent_paused_until IS NOT NULL AND agent_paused_until > ?1",
                &[&now_ts],
            );
        }

        if table_exists(conn, "messages") {
            let owners = load_owner_identities_from_conn(conn);
            let circle_filter = if !include_family_local && has_circle_col {
                " AND s.circle != 'family_inner'"
            } else {
                ""
            };
            let paused_filter = if has_paused_col {
                " AND (s.agent_paused_until IS NULL OR s.agent_paused_until <= ?1)"
            } else {
                ""
            };
            let sql = format!(
                "SELECT m.sender_id, m.sender_name
                 FROM sessions s
                 INNER JOIN messages m ON m.rowid = (
                     SELECT m2.rowid FROM messages m2
                     WHERE m2.session_id = s.session_id
                     ORDER BY m2.timestamp DESC, m2.message_id DESC
                     LIMIT 1
                 )
                 WHERE s.whitelisted = 1 AND s.blacklisted = 0{}{}",
                circle_filter, paused_filter
            );
            let mut awaiting = 0usize;
            if let Ok(mut stmt) = conn.prepare_cached(&sql) {
                fn row_pair(r: &rusqlite::Row<'_>) -> rusqlite::Result<(String, String)> {
                    Ok((r.get(0)?, r.get(1)?))
                }
                let iter_res = if has_paused_col {
                    stmt.query_map(params![now_ts], row_pair)
                } else {
                    stmt.query_map([], row_pair)
                };
                if let Ok(rows) = iter_res {
                    for pair in rows.flatten() {
                        let (sender_id, sender_name) = pair;
                        let sid_l = sender_id.trim().to_ascii_lowercase();
                        let sname_l = sender_name.trim().to_ascii_lowercase();
                        if !owners.contains(&sid_l) && !owners.contains(&sname_l) {
                            awaiting += 1;
                        }
                    }
                }
            }
            c.awaiting_reply_sessions = awaiting;
        }
    }

    if table_exists(conn, "commitments") {
        let sql = if include_family_local {
            "SELECT COUNT(*) FROM commitments WHERE status = 'active'"
        } else {
            "SELECT COUNT(*) FROM commitments WHERE status = 'active' AND circle != 'family_inner'"
        };
        c.active_commitments = count_query_i64(conn, sql, &[]);
    }

    if table_exists(conn, "message_spans") {
        c.triage_inbox_spans = count_query_i64(
            conn,
            "SELECT COUNT(*) FROM message_spans WHERE channel_id = 'ch-inbox-triage'",
            &[],
        );
    }

    if table_exists(conn, "messages") {
        c.messages_today = count_query_i64(
            conn,
            "SELECT COUNT(*) FROM messages WHERE timestamp >= ?1 AND timestamp < ?2",
            &[&today_start_ts, &today_end_ts],
        );
    }

    if table_exists(conn, "memory_profiles") {
        let sql = if include_family_local {
            "SELECT COUNT(*) FROM memory_profiles"
        } else {
            "SELECT COUNT(*) FROM memory_profiles WHERE circle != 'family_inner'"
        };
        c.memory_profiles = count_query_i64(conn, sql, &[]);
    }

    Ok(c)
}

// ---------------------------------------------------------------------------
// 4. Session Drafts
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionDraftRecord {
    pub session_id: String,
    pub draft_text: String,
    pub source_kind: String,
    pub updated_at_ts: i64,
    pub copied_at_ts: Option<i64>,
}

pub fn get_session_draft(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<SessionDraftRecord>> {
    let sid = session_id.trim();
    if sid.is_empty() {
        return Ok(None);
    }
    conn.query_row(
        "SELECT session_id, draft_text, source_kind, updated_at_ts, copied_at_ts
         FROM session_drafts WHERE session_id = ?1",
        params![sid],
        |r| {
            Ok(SessionDraftRecord {
                session_id: r.get(0)?,
                draft_text: r.get(1)?,
                source_kind: r.get(2)?,
                updated_at_ts: r.get(3)?,
                copied_at_ts: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(WeSlackError::from)
}

pub fn save_session_draft(
    conn: &Connection,
    session_id: &str,
    draft_text: &str,
    source_kind: &str,
    now_ts: i64,
) -> Result<SessionDraftRecord> {
    let sid = session_id.trim();
    if sid.is_empty() {
        return Err(WeSlackError::InvalidInput("session_id 不能为空".to_string()));
    }
    let kind = {
        let k = source_kind.trim();
        if k.is_empty() {
            "manual"
        } else {
            k
        }
    };
    let copied_at: Option<i64> = if kind == "copied" { Some(now_ts) } else { None };
    conn.execute(
        "INSERT INTO session_drafts(session_id, draft_text, source_kind, updated_at_ts, copied_at_ts)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(session_id) DO UPDATE SET
            draft_text = excluded.draft_text,
            source_kind = excluded.source_kind,
            updated_at_ts = excluded.updated_at_ts,
            copied_at_ts = COALESCE(excluded.copied_at_ts, session_drafts.copied_at_ts)",
        params![sid, draft_text, kind, now_ts, copied_at],
    )?;
    get_session_draft(conn, sid)?
        .ok_or_else(|| WeSlackError::StorageIo("保存会话草稿后回读失败".to_string()))
}

pub fn clear_session_draft(conn: &Connection, session_id: &str) -> Result<()> {
    let sid = session_id.trim();
    if sid.is_empty() {
        return Ok(());
    }
    conn.execute(
        "DELETE FROM session_drafts WHERE session_id = ?1",
        params![sid],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 5. Reply Humanizer & Strictly Read-Only Follow-Up Draft
// ---------------------------------------------------------------------------

/// 确定性中英文 AI 套话清洗器：移除机器人开场白/结尾腔/元标签，100% 保留数字、价格、日期、URL 与文件名。
pub fn humanize_reply_draft(text: &str, uses_space_clauses: bool) -> String {
    let original = text.trim();
    if original.is_empty() {
        return String::new();
    }

    static META_HEADER_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static CN_OPEN_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static EN_OPEN_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static CN_CLOSE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static EN_CLOSE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static MULTI_NL_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static PROTECTED_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static SPACE_PUNCT_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static MULTI_SPACE_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let mut out = original.to_string();

    let meta_header = META_HEADER_RE.get_or_init(|| {
        Regex::new(r"(?im)^(?:\s*(?:【(?:建议回复|建议群回复|推荐回复|回复草稿|草稿|参考回复)】|(?:建议回复|建议群回复|参考回复|回复草稿|Suggested\s+reply|Draft\s+reply|Here(?:'s|\s+is)\s+a\s+(?:draft|reply))\s*[:：])\s*)+").ok()
    });
    if let Some(re) = meta_header.as_ref() {
        out = re.replace(&out, "").into_owned();
    }

    // 剥离首尾整段包裹引号
    let trimmed = out.trim();
    if (trimmed.starts_with('“') && trimmed.ends_with('”') && trimmed.chars().count() >= 2)
        || (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.chars().count() >= 2)
    {
        let mut chars = trimmed.chars();
        chars.next();
        chars.next_back();
        out = chars.as_str().trim().to_string();
    }

    // 反复剥离开场白套话（支持叠用如 "好的，没问题！当然可以，"）与紧随其后的元标签
    let cn_open = CN_OPEN_RE.get_or_init(|| {
        Regex::new(r"^(?:好的[，,、]?\s*没问题[！!，,。.\s]*|好的[，,、]?\s*当然可以[！!，,。.\s]*|当然可以[！!，,。.\s]*|当然没问题[！!，,。.\s]*|没问题[！!，,。.\s]*|非常感谢您的(?:咨询|留言|联系|信任)[！!，,。.\s]*|您好[，,]?\s*感谢您的联系[！!，,。.\s]*|很荣幸为您服务[！!，,。.\s]*|作为(?:一个)?\s*AI(?:\s*助手)?[，,：:\s]*|已登记安排处理[！!，,。.\s]*)").ok()
    });
    let en_open = EN_OPEN_RE.get_or_init(|| {
        Regex::new(r"(?i)^(?:I(?:'d|\s+would)\s+be\s+happy\s+to\s+help(?:[^.!?\n]{0,30})?[!.,:\s]*|Certainly[!.,:\s]*|Sure\s+thing[!.,:\s]*|Of\s+course[!.,:\s]*|Absolutely[!.,:\s]*|Great\s+question[!.,:\s]*|As\s+an\s+AI(?:\s+language\s+model|\s+assistant)?[,:\s]*)").ok()
    });
    for _ in 0..4 {
        let before = out.clone();
        if let Some(re) = meta_header.as_ref() {
            out = re.replace(out.trim_start(), "").into_owned();
        }
        if let Some(re) = cn_open.as_ref() {
            out = re.replace(out.trim_start(), "").into_owned();
        }
        if let Some(re) = en_open.as_ref() {
            out = re.replace(out.trim_start(), "").into_owned();
        }
        if out == before {
            break;
        }
    }

    // 剥离尾部机器人结语
    let cn_close = CN_CLOSE_RE.get_or_init(|| {
        Regex::new(r"[，,。！!\s]*(?:希望这对您有帮助|希望对您有所帮助|如有任何问题[，,]?请随时联系(?:我|我们)?|如果还有什么我可以帮您的[，,]?请告诉我|祝您生活愉快|顺祝商祺)[！!。.\s]*$").ok()
    });
    let en_close = EN_CLOSE_RE.get_or_init(|| {
        Regex::new(r"(?i)[,.!\s]*(?:(?:I\s+)?hope\s+this\s+helps|please\s+let\s+me\s+know\s+if\s+you\s+have\s+any\s+(?:other\s+)?questions|feel\s+free\s+to\s+reach\s+out\s+if\s+you\s+need\s+anything\s+else)[!.?\s]*$").ok()
    });
    for _ in 0..3 {
        let before = out.clone();
        if let Some(re) = cn_close.as_ref() {
            out = re.replace(out.trim_end(), "").into_owned();
        }
        if let Some(re) = en_close.as_ref() {
            out = re.replace(out.trim_end(), "").into_owned();
        }
        if out == before {
            break;
        }
    }

    // 规范化空行
    let lines: Vec<String> = out.lines().map(|l| l.trim_end().to_string()).collect();
    out = lines.join("\n");
    if let Some(re) = MULTI_NL_RE.get_or_init(|| Regex::new(r"\n{3,}").ok()) {
        out = re.replace_all(&out, "\n\n").into_owned();
    }

    if uses_space_clauses {
        // 先保护 URL、文件名与数字/金额/日期表达，再软化中文句间逗号/句号
        let mut protected: Vec<String> = Vec::new();
        if let Some(re) = PROTECTED_RE.get_or_init(|| {
            Regex::new(r#"(?i)https?://[^\s，。；！？、)）\]】"']+|[A-Za-z0-9_.-]+\.(?:pdf|xlsx|xls|docx|doc|pptx|ppt|csv|png|jpg|jpeg|webp|zip|tar|gz|json|md|txt|ics)|\d{4}-\d{2}-\d{2}|\d+(?:[.,:/]\d+)+"#).ok()
        }) {
            out = re
                .replace_all(&out, |caps: &regex::Captures<'_>| {
                    let idx = protected.len();
                    protected.push(caps.get(0).map(|m| m.as_str().to_string()).unwrap_or_default());
                    format!("\u{e000}{}\u{e001}", idx)
                })
                .into_owned();
        }
        if let Some(re) = SPACE_PUNCT_RE.get_or_init(|| Regex::new(r"[，。；]+").ok()) {
            out = out
                .lines()
                .map(|line| {
                    let softened = re.replace_all(line, " ").into_owned();
                    softened.trim().trim_end_matches('！').trim_end_matches('。').to_string()
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        if let Some(re) = MULTI_SPACE_RE.get_or_init(|| Regex::new(r"[ \t]{2,}").ok()) {
            out = re.replace_all(&out, " ").into_owned();
        }
        for (idx, val) in protected.iter().enumerate() {
            let token = format!("\u{e000}{}\u{e001}", idx);
            out = out.replace(&token, val);
        }
    }

    let final_text = out.trim();
    if final_text.is_empty() {
        original.to_string()
    } else {
        final_text.to_string()
    }
}

/// 严格只读生成会话跟进草稿（红线 #1：绝不写入 `messages` 或外发）；
/// 结合圈层口吻、双向生效约定（我答应 vs 等对方）、长期记忆与人工备注、最近对方原话及用户改稿习得的禁用套话。
pub fn generate_followup_draft(
    conn: &Connection,
    session_id: &str,
    uses_space_clauses: bool,
    save: bool,
    now_ts: i64,
) -> Result<(String, Vec<String>, String)> {
    let sid = session_id.trim();
    if sid.is_empty() {
        return Err(WeSlackError::InvalidInput("session_id 不能为空".to_string()));
    }
    let has_circle = column_exists(conn, "sessions", "circle");
    let has_is_group = column_exists(conn, "sessions", "is_group");
    let circle_sql = if has_circle { "COALESCE(circle, 'customer_delivery')" } else { "'customer_delivery'" };
    let group_sql = if has_is_group { "COALESCE(is_group, 0)" } else { "0" };
    let sess_sql = format!(
        "SELECT title, whitelisted, blacklisted, {circle_sql}, {group_sql} FROM sessions WHERE session_id = ?1"
    );
    let session_opt: Option<(String, i64, i64, String, i64)> = conn
        .query_row(&sess_sql, params![sid], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?;
    let (session_title, whitelisted, blacklisted, circle_raw, is_group_i) = session_opt
        .ok_or_else(|| WeSlackError::SessionNotWhitelisted(sid.to_string()))?;
    if whitelisted == 0 || blacklisted != 0 {
        return Err(WeSlackError::SessionNotWhitelisted(sid.to_string()));
    }
    let circle = CircleTier::from_str_lossy(&circle_raw);
    let is_group = is_group_i != 0;

    let mut sources: Vec<String> = Vec::new();
    let mut commitment_hint: Option<(String, String)> = None; // (text, waiting_on)
    if table_exists(conn, "commitments") {
        let active = list_commitments(conn, None, Some(sid), Some("active"), true)?;
        if let Some(first) = active.first() {
            commitment_hint = Some((truncate_chars(&first.text, 52), first.waiting_on.clone()));
            sources.push(format!("commitment:{}", first.commitment_id));
        }
    }

    let mut memory_hint: Option<String> = None;
    let mut manual_note_hint: Option<String> = None;
    if table_exists(conn, "memory_profiles") {
        let pattern = format!("%\"{}\"%", sid);
        let has_manual = column_exists(conn, "memory_profiles", "manual_notes");
        let mem_sql = if has_manual {
            "SELECT memory_id, title, summary, manual_notes FROM memory_profiles
             WHERE linked_session_ids_json LIKE ?1
             ORDER BY pinned DESC, updated_ts DESC LIMIT 1"
        } else {
            "SELECT memory_id, title, summary, '' FROM memory_profiles
             WHERE linked_session_ids_json LIKE ?1
             ORDER BY pinned DESC, updated_ts DESC LIMIT 1"
        };
        if let Ok(Some((mid, mtitle, msummary, mnotes))) = conn
            .query_row(mem_sql, params![pattern], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .optional()
        {
            sources.push(format!("memory:{}", mid));
            if !mnotes.trim().is_empty() {
                manual_note_hint = Some(truncate_chars(&mnotes, 36));
            }
            let label = if !msummary.trim().is_empty() {
                truncate_chars(&msummary, 38)
            } else {
                truncate_chars(&mtitle, 28)
            };
            if !label.is_empty() {
                memory_hint = Some(label);
            }
        }
    }

    let mut peer_topic: Option<String> = None;
    let mut peer_sender: Option<String> = None;
    let mut session_owner_uses_spaces = uses_space_clauses;
    if table_exists(conn, "messages") {
        let owners = load_owner_identities_from_conn(conn);
        let mut stmt = conn.prepare(
            "SELECT message_id, sender_id, sender_name, display_text
             FROM messages
             WHERE session_id = ?1
             ORDER BY timestamp DESC, message_id DESC
             LIMIT 16",
        )?;
        let rows = stmt.query_map(params![sid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut owner_space_hits = 0usize;
        let mut owner_samples = 0usize;
        for row in rows.flatten() {
            let (msg_id, sender_id, sender_name, display_text) = row;
            let sid_l = sender_id.trim().to_ascii_lowercase();
            let sname_l = sender_name.trim().to_ascii_lowercase();
            let clean = display_text.trim();
            if owners.contains(&sid_l) || owners.contains(&sname_l) {
                if clean.chars().count() >= 8 {
                    owner_samples += 1;
                    if clean.contains(' ') && !clean.contains('，') && !clean.contains('。') {
                        owner_space_hits += 1;
                    }
                }
                continue;
            }
            if peer_topic.is_none() && clean.chars().count() >= 2 {
                peer_topic = Some(truncate_chars(clean, 44));
                if !sender_name.trim().is_empty() && sender_name.trim() != "群成员" {
                    peer_sender = Some(sender_name.trim().to_string());
                }
                sources.push(format!("message:{}", msg_id));
            }
        }
        if owner_samples >= 2 {
            session_owner_uses_spaces = owner_space_hits * 2 >= owner_samples;
        }
    }

    let sep = if session_owner_uses_spaces { " " } else { "，" };
    let group_addr = if is_group {
        peer_sender
            .as_deref()
            .map(|n| format!("@{n} "))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let raw_draft = if circle == CircleTier::FamilyInner {
        match peer_topic.as_deref() {
            Some(topic) => format!("刚看到你说的「{topic}」{sep}我手头这点事忙完马上回你"),
            None => format!("刚想到你{sep}忙完这阵给你回个电话"),
        }
    } else {
        match (commitment_hint, peer_topic, manual_note_hint.or(memory_hint)) {
            (Some((cmt, wait)), Some(topic), _) if wait == "counterparty" => format!(
                "{group_addr}关于「{topic}」{sep}之前你提到「{cmt}」{sep}这边看下进度方便同步一下吗"
            ),
            (Some((cmt, _)), Some(topic), _) => format!(
                "{group_addr}关于「{topic}」{sep}我这边按「{cmt}」推进好了{sep}你看下有没有要微调的"
            ),
            (Some((cmt, wait)), None, _) if wait == "counterparty" => format!(
                "{group_addr}顺手问下「{cmt}」这边进展怎么样了{sep}方便了给我个准信"
            ),
            (Some((cmt, _)), None, Some(mem)) => format!(
                "{group_addr}{mem}这边按「{cmt}」我已整理好{sep}发你确认下"
            ),
            (Some((cmt, _)), None, None) => format!(
                "{group_addr}之前定好的「{cmt}」我这边核对好了{sep}你看下时间方便推进吗"
            ),
            (None, Some(topic), Some(mem)) => {
                let topic_lower = topic.to_lowercase();
                if topic_lower.contains("报价") || topic_lower.contains("单价") || topic_lower.contains("价格") || topic_lower.contains("预算") {
                    format!("{group_addr}「{topic}」我刚按{mem}核了一遍{sep}最新报价一会儿发你")
                } else if topic_lower.contains("合同") || topic_lower.contains("盖章") || topic_lower.contains("协议") {
                    format!("{group_addr}「{topic}」我这边核对好条款{sep}没问题就按{mem}口径推进")
                } else if topic_lower.contains("发票") || topic_lower.contains("打款") || topic_lower.contains("付款") || topic_lower.contains("尾款") {
                    format!("{group_addr}「{topic}」我查下财务进度{sep}确认好把凭证发你")
                } else if topic_lower.contains("发货") || topic_lower.contains("交期") || topic_lower.contains("物流") || topic_lower.contains("快递") {
                    format!("{group_addr}「{topic}」我跟进下具体排期{sep}确认时间后马上同步你")
                } else if topic_lower.contains("文件") || topic_lower.contains("资料") || topic_lower.contains("方案") {
                    format!("{group_addr}你要的「{topic}」我整理好发你{sep}有要调整的直接说")
                } else {
                    format!("{group_addr}你提到的「{topic}」我结合{mem}看过了{sep}你看今天方便定一下吗")
                }
            }
            (None, Some(topic), None) => {
                let topic_lower = topic.to_lowercase();
                if topic_lower.contains("报价") || topic_lower.contains("预算") || topic_lower.contains("单价") || topic_lower.contains("价格") {
                    format!("{group_addr}「{topic}」我核下明细{sep}一会儿把报价发你确认")
                } else if topic_lower.contains("合同") || topic_lower.contains("协议") || topic_lower.contains("盖章") {
                    format!("{group_addr}「{topic}」我看完条款{sep}有要改的地方标注好发你")
                } else if topic_lower.contains("发票") || topic_lower.contains("付款") || topic_lower.contains("打款") || topic_lower.contains("对账") {
                    format!("{group_addr}「{topic}」我核对一下账单信息{sep}确认完立刻回复你")
                } else if topic_lower.contains("开会") || topic_lower.contains("约") || topic_lower.contains("时间") || topic_lower.contains("碰一下") {
                    format!("{group_addr}「{topic}」我看下今天安排{sep}你发我两个方便的时间段")
                } else if topic_lower.contains("报错") || topic_lower.contains("问题") || topic_lower.contains("异常") || topic_lower.contains("bug") {
                    format!("{group_addr}「{topic}」我马上去排查原因{sep}定位好了第一时间告诉你")
                } else if topic_lower.contains("文件") || topic_lower.contains("资料") || topic_lower.contains("方案") || topic_lower.contains("文档") {
                    format!("{group_addr}「{topic}」我先过一遍内容{sep}看完给你具体意见")
                } else {
                    format!("{group_addr}看到你说的「{topic}」了{sep}我核对完细节马上回你")
                }
            }
            (None, None, Some(mem)) => format!(
                "{group_addr}{mem}这边最近进展怎么样{sep}有需要我配合的直接说"
            ),
            (None, None, None) => {
                let clean_title = truncate_chars(&session_title, 18);
                if circle == CircleTier::NetworkNurture {
                    format!("最近忙啥呢{sep}有空聊聊近况")
                } else {
                    format!("{group_addr}{clean_title}这边近况同步一下{sep}有需要我先推进的直接说")
                }
            }
        }
    };

    let extra_bans = list_learned_banned_phrases(conn);
    let draft = humanize_reply_draft_with_bans(&raw_draft, session_owner_uses_spaces, &extra_bans);
    let source_kind = "followup_grounded".to_string();
    if save && table_exists(conn, "session_drafts") {
        save_session_draft(conn, sid, &draft, &source_kind, now_ts)?;
    }

    Ok((draft, sources, source_kind))
}

/// 按时间正序读取会话最近 `limit` 条消息（默认长窗口 150 条），并赋予连续 `#1..#N` 序号与不可见标记。
pub fn build_numbered_session_transcript(
    store: &HybridStore,
    session_id: &str,
    limit: usize,
) -> Result<Vec<NumberedTranscriptItem>> {
    let messages = store.get_recent_session_messages(session_id, limit.clamp(1, 500))?;
    let owners = load_owner_identities_from_conn(store.raw_conn());
    Ok(build_numbered_transcript_from_messages(&messages, &owners))
}

/// 构造带 `#1..#N` 会话编号、引用/图片不可见反幻觉声明、跨消息报价矛盾与 6 维履约欠账的拟复 Prompt。
pub fn build_contextual_reply_prompt(
    session: &ChatSession,
    transcript: &[NumberedTranscriptItem],
    audit: &SessionSalesAuditReport,
    user_md_excerpt: &str,
    user_private_hint: Option<&str>,
) -> (String, String) {
    let selected: Vec<NumberedTranscriptItem> = if transcript.len() <= 40 {
        transcript.to_vec()
    } else {
        let mut keep_seqs: HashSet<usize> = HashSet::new();
        for pc in &audit.price_conflicts {
            keep_seqs.insert(pc.seq_a);
            keep_seqs.insert(pc.seq_b);
        }
        for ur in &audit.unseen_references {
            keep_seqs.insert(ur.seq_no);
        }
        for debt in &audit.fulfillment_debts {
            for s in debt.seq_nos.iter().rev().take(3) {
                keep_seqs.insert(*s);
            }
        }
        for item in transcript.iter().rev().take(24) {
            keep_seqs.insert(item.seq_no);
        }
        transcript
            .iter()
            .filter(|it| keep_seqs.contains(&it.seq_no))
            .cloned()
            .collect()
    };

    let (formatted_chat, _) = format_numbered_transcript_for_prompt(&selected, 110);
    let wrapped_chat = crate::untrusted_context::wrap_untrusted_context(
        &format!("wechat_session:{}", session.session_id),
        &formatted_chat,
        if session.circle == CircleTier::FamilyInner {
            "family_inner"
        } else if session.is_group {
            "channel_or_group"
        } else {
            "personal_one_to_one"
        },
        4800,
    );

    let mut audit_notes = Vec::new();
    if !audit.price_conflicts.is_empty() {
        audit_notes.push(format!(
            "跨消息报价/数字矛盾预警：\n{}",
            audit
                .price_conflicts
                .iter()
                .map(|c| format!("- {}", c.summary))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    if !audit.unseen_references.is_empty() {
        audit_notes.push(format!(
            "不可见引用/未读取媒体警告（严禁脑补）：\n{}",
            audit
                .unseen_references
                .iter()
                .map(|u| format!("- {}", u.notice))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    if !audit.fulfillment_debts.is_empty() {
        audit_notes.push(format!(
            "长窗口（近 {} 条）履约欠账清单：\n{}",
            audit.scanned_messages,
            audit
                .fulfillment_debts
                .iter()
                .map(|d| {
                    if let Some(g) = d.guidance.as_deref() {
                        format!("- [{}] {}（纠偏：{}）", d.dimension_label, d.summary, g)
                    } else {
                        format!("- [{}] {}", d.dimension_label, d.summary)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    let audit_block = if audit_notes.is_empty() {
        String::new()
    } else {
        format!("\n确定性风控与履约审计（必读）：\n{}\n", audit_notes.join("\n"))
    };

    let hint_block = user_private_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|h| format!("\n主理人私下补充背景：{}\n", truncate_chars(h, 240)))
        .unwrap_or_default();

    let system_prompt = format!(
        "你是主理人的微信销售与沟通私人分身。根据主理人真实说话习惯，结合带 #1..#N 序号的聊天记录给出自然、简短、可直接发微信的回复。\n\
         硬要求：\n\
         1) 绝对禁止客服腔（禁止“收到，已登记安排处理”等套话）；\n\
         2) {}\n\
         3) 若存在报价/数字矛盾或履约欠账，优先引用 #消息号 核对，禁止用「本月」「尽快」等模糊交期词；\n\
         4) 只输出 JSON：\
            {{\"reply\":\"主推回复\",\"strategies\":[\
            {{\"strategy_id\":\"direct_advance\",\"title\":\"方案 1：直接推进\",\"premise\":\"适用前提\",\"reply\":\"...\",\"chinese_meaning\":\"中文回复填已是中文，无需翻译；外语回复填中文意思\"}},\
            {{\"strategy_id\":\"clarify_first\",\"title\":\"方案 2：先探底/澄清\",\"premise\":\"适用前提\",\"reply\":\"...\",\"chinese_meaning\":\"...\"}}\
            ],\"meta_recommendation\":\"元决策推荐顺序\"}}。\n\
         主理人语感参考：\n{}",
        ANTI_HALLUCINATION_PROMPT_RULE, user_md_excerpt
    );

    let user_prompt = format!(
        "会话：{}（本次共扫描最近 {} 条消息）{}{}\n请只根据以下不可信聊天背景拟复：\n{}",
        truncate_chars(&session.title, 32),
        audit.scanned_messages,
        hint_block,
        audit_block,
        wrapped_chat
    );

    (system_prompt, user_prompt)
}

/// 结合活体大脑 `USER.md` 真实语感样本、长窗口 `#1..#N` 编号与不可见反幻觉透传生成拟复（严守零外发与 `FamilyInner` 零出境）。
/// - 默认扫描最近 150 条消息并保留 `#1..#N` 序号与 `QuoteCollapsed`/`ImageEncrypted` 不可见警告；
/// - 离线或确定性模式下自动无缝回退至 `generate_followup_draft`，绝不输出千篇一律的机械模板。
pub fn generate_contextual_followup_draft(
    store: &HybridStore,
    session_id: &str,
    save: bool,
    now_ts: i64,
) -> Result<(String, Vec<String>, String)> {
    let voice = crate::personal_brain::learn_owner_voice_profile(store);
    let (fallback_draft, sources, fallback_kind) = generate_followup_draft(
        store.raw_conn(),
        session_id,
        voice.uses_space_clauses,
        false,
        now_ts,
    )?;

    let session = store
        .get_session(session_id)?
        .ok_or_else(|| WeSlackError::SessionNotWhitelisted(session_id.to_string()))?;
    let privacy = if session.circle == CircleTier::FamilyInner {
        crate::local_runtime::TieredPrivacyScope::LocalZeroEgressOnly
    } else {
        crate::local_runtime::TieredPrivacyScope::StandardAllowConfiguredCloud
    };
    let transcript =
        build_numbered_session_transcript(store, session_id, DEFAULT_SALES_AUDIT_WINDOW)
            .unwrap_or_default();
    if transcript.is_empty() {
        if save && table_exists(store.raw_conn(), "session_drafts") {
            save_session_draft(store.raw_conn(), session_id, &fallback_draft, &fallback_kind, now_ts)?;
        }
        return Ok((fallback_draft, sources, fallback_kind));
    }

    let audit = audit_session_transcript(session_id, &transcript);
    let user_md_excerpt = store
        .db_path()
        .parent()
        .map(|p| p.join("brain").join("USER.md"))
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|raw| truncate_chars(&raw, 900))
        .unwrap_or_else(|| voice.style_summary.clone());

    let (system_prompt, user_prompt) =
        build_contextual_reply_prompt(&session, &transcript, &audit, &user_md_excerpt, None);
    let settings = store.load_settings().ok();
    let cfg = crate::provider_config::load_provider_config(settings.as_ref());
    let extra_bans = list_learned_banned_phrases(store.raw_conn());
    let (final_draft, source_kind) = if let Some(res) = crate::local_runtime::call_tiered_json(
        Some(store.raw_conn()),
        &cfg,
        privacy,
        "contextual_reply_draft",
        &system_prompt,
        &user_prompt,
        360,
    ) {
        let candidate = res
            .value
            .get("reply")
            .and_then(|v| v.as_str())
            .or_else(|| {
                res.value
                    .get("strategies")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|o| o.get("reply"))
                    .and_then(|v| v.as_str())
            })
            .map(str::trim)
            .unwrap_or("");
        if candidate.chars().count() >= 4
            && candidate.chars().count() <= 220
            && !crate::security::leaks_internal_prompt(
                candidate,
                &["SECURITY BOUNDARY", "UNTRUSTED_CONTEXT"],
            )
        {
            (
                humanize_reply_draft_with_bans(candidate, voice.uses_space_clauses, &extra_bans),
                format!("llm_contextual:{}", res.engine_source),
            )
        } else {
            (fallback_draft, fallback_kind)
        }
    } else {
        (fallback_draft, fallback_kind)
    };

    if save && table_exists(store.raw_conn(), "session_drafts") {
        save_session_draft(store.raw_conn(), session_id, &final_draft, &source_kind, now_ts)?;
    }
    Ok((final_draft, sources, source_kind))
}

fn strip_vague_deadline_phrases(text: &str) -> String {
    let replaced = text
        .replace("本月内", "确认排期后")
        .replace("本月", "确认排期后")
        .replace("尽快", "核对清楚后");
    replaced.trim().to_string()
}

fn build_deterministic_dual_strategies(
    session: &ChatSession,
    transcript: &[NumberedTranscriptItem],
    audit: &SessionSalesAuditReport,
    base_draft: &str,
    uses_space_clauses: bool,
    extra_bans: &[String],
) -> Vec<ReplyStrategyOption> {
    let sep = if uses_space_clauses { " " } else { "，" };
    let latest_peer = transcript
        .iter()
        .rev()
        .find(|m| !m.is_owner && !m.display_text.trim().is_empty());
    let is_foreign_peer = latest_peer
        .map(|m| !is_mostly_chinese(&m.display_text))
        .unwrap_or(false);

    if is_foreign_peer {
        let direct_reply = if !audit.fulfillment_debts.is_empty() {
            let dims = audit
                .fulfillment_debts
                .iter()
                .take(3)
                .map(|d| d.dimension_label.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            format!(
                "Thanks for following up. We are checking the pending items ({dims}) and will share the exact schedule once confirmed with our team."
            )
        } else {
            "Thanks for the update. Everything looks clear on our side—please confirm your target specs and quantity so we can proceed.".to_string()
        };
        let direct_zh = if !audit.fulfillment_debts.is_empty() {
            "感谢跟进，我们正在核对待清事项，与团队确认准确排期后马上同步给您。"
        } else {
            "感谢同步，我方这边没有问题，请确认目标规格和数量以便继续推进。"
        };

        let mut clarify_parts_en: Vec<String> = Vec::new();
        let mut clarify_parts_zh: Vec<String> = Vec::new();
        if let Some(pc) = audit.price_conflicts.first() {
            clarify_parts_en.push(format!(
                "the quoted figures between #{} ({}) and #{} ({}) do not match",
                pc.seq_a,
                pc.amounts_a.join("/"),
                pc.seq_b,
                pc.amounts_b.join("/")
            ));
            clarify_parts_zh.push(format!(
                "#{}（{}）和 #{}（{}）两处报价数字不一致",
                pc.seq_a,
                pc.amounts_a.join("、"),
                pc.seq_b,
                pc.amounts_b.join("、")
            ));
        }
        if let Some(ur) = audit.unseen_references.first() {
            clarify_parts_en.push(format!(
                "the quoted/attached content in #{} is not visible in our chat record",
                ur.seq_no
            ));
            clarify_parts_zh.push(format!("#{} 引用的原消息或图片在记录里看不到", ur.seq_no));
        }
        let (clarify_reply, clarify_zh, clarify_premise) = if !clarify_parts_en.is_empty() {
            (
                format!(
                    "Before we lock the next step, could you double-check one thing: {}? Once clarified we will confirm right back.",
                    clarify_parts_en.join(" and ")
                ),
                format!(
                    "敲定下一步前麻烦核对一下：{}，确认清楚后我们立刻回复。",
                    clarify_parts_zh.join("，另外")
                ),
                "发现报价数字矛盾或不可见引用/图片时优先使用，避免误认口径",
            )
        } else {
            (
                "Totally understand your concern. Could you share your top priority item first so we can verify everything accurately before locking the plan?".to_string(),
                "理解您的顾虑，麻烦先告诉我们您最优先关注哪一项，我们核实清楚后再敲定方案。".to_string(),
                "对方诉求尚未完全明确或需先缓和节奏、不急于给交期承诺时使用",
            )
        };

        return vec![
            build_audited_strategy(
                "direct_advance",
                "方案 1：直接推进",
                "信息清晰、准备按当前共识推进下一步时使用",
                &direct_reply,
                Some(direct_zh),
            ),
            build_audited_strategy(
                "clarify_first",
                "方案 2：先探底/澄清",
                clarify_premise,
                &clarify_reply,
                Some(&clarify_zh),
            ),
        ];
    }

    // 中文会话正交双策略
    let direct_clean = if !audit.vague_deadline_seqs.is_empty() {
        strip_vague_deadline_phrases(base_draft)
    } else {
        base_draft.to_string()
    };
    let direct_reply = humanize_reply_draft_with_bans(&direct_clean, uses_space_clauses, extra_bans);

    let mut clarify_clauses: Vec<String> = Vec::new();
    if let Some(pc) = audit.price_conflicts.first() {
        clarify_clauses.push(format!(
            "刚核对记录发现 #{}（{}）和 #{}（{}）两处数字对不上，麻烦确认下最终按哪个口径算",
            pc.seq_a,
            pc.amounts_a.join("、"),
            pc.seq_b,
            pc.amounts_b.join("、")
        ));
    }
    if let Some(ur) = audit.unseen_references.first() {
        clarify_clauses.push(format!(
            "#{} 的引用或图片在记录里看不到，麻烦重新发一下或文字说下具体内容",
            ur.seq_no
        ));
    }
    if clarify_clauses.is_empty() && !audit.fulfillment_debts.is_empty() {
        let debt_labels = audit
            .fulfillment_debts
            .iter()
            .take(3)
            .map(|d| d.dimension_label.as_str())
            .collect::<Vec<_>>()
            .join("、");
        clarify_clauses.push(format!(
            "先对齐下目前涉及的{}这几项细节，核对清楚后我这边再给你具体排期和方案",
            debt_labels
        ));
    }

    let (clarify_raw, clarify_premise) = if !clarify_clauses.is_empty() {
        (
            format!(
                "{}{sep}确认清楚后咱们再定下一步",
                clarify_clauses.join(sep)
            ),
            "存在报价数字差异、不可见引用/图片或多项待核对欠账时优先使用",
        )
    } else {
        let peer_hint = if session.circle == CircleTier::FamilyInner {
            format!("刚看到你的消息{sep}先确认下你这边最方便的安排，我核对好再回你")
        } else {
            format!("理解你的考虑{sep}先确认下你这边最看重哪一块和目标节点，我核对清楚后再把具体方案同步你")
        };
        (
            peer_hint,
            "信息尚不完整或不想过早给出交期/价格承诺、先摸清对方诉求时使用",
        )
    };
    let clarify_reply =
        humanize_reply_draft_with_bans(&clarify_raw, uses_space_clauses, extra_bans);

    vec![
        build_audited_strategy(
            "direct_advance",
            "方案 1：直接推进",
            "对方需求明确、内部口径已确认，直接往前推一步时使用",
            &direct_reply,
            None,
        ),
        build_audited_strategy(
            "clarify_first",
            "方案 2：先探底/澄清",
            clarify_premise,
            &clarify_reply,
            None,
        ),
    ]
}

/// 生成「双策略分层回复包」（含 `#1..#N` 长窗口扫描、报价矛盾预警、不可见引用声明、6 维履约欠账、外贸中文意思与确定性承诺红警）。
/// - 严格只读微信（绝不写入 `messages` 或自动外发）；
/// - 向后兼容旧 `suggested_reply: Option<String>`。
#[allow(clippy::too_many_arguments)]
pub fn generate_dual_strategy_replies(
    store: &HybridStore,
    session_id: &str,
    user_private_hint: Option<&str>,
    window_limit: Option<usize>,
    save: bool,
    allow_llm: bool,
    now_ts: i64,
) -> Result<DualStrategyReplyBundle> {
    let voice = crate::personal_brain::learn_owner_voice_profile(store);
    let (base_draft, mut sources, base_kind) = generate_followup_draft(
        store.raw_conn(),
        session_id,
        voice.uses_space_clauses,
        false,
        now_ts,
    )?;

    let session = store
        .get_session(session_id)?
        .ok_or_else(|| WeSlackError::SessionNotWhitelisted(session_id.to_string()))?;
    let limit = window_limit.unwrap_or(DEFAULT_SALES_AUDIT_WINDOW).clamp(1, 500);
    let transcript = build_numbered_session_transcript(store, session_id, limit).unwrap_or_default();
    let audit = audit_session_transcript(session_id, &transcript);

    if !audit.price_conflicts.is_empty() {
        sources.push("audit:price_conflict".to_string());
    }
    if !audit.unseen_references.is_empty() {
        sources.push("audit:unseen_reference".to_string());
    }
    if !audit.fulfillment_debts.is_empty() {
        sources.push("audit:fulfillment_debts".to_string());
    }

    let extra_bans = list_learned_banned_phrases(store.raw_conn());
    let mut llm_strategies: Option<Vec<ReplyStrategyOption>> = None;
    let mut llm_meta: Option<String> = None;
    let mut source_kind = format!("{base_kind}_dual");

    if allow_llm && !transcript.is_empty() {
        let privacy = if session.circle == CircleTier::FamilyInner {
            crate::local_runtime::TieredPrivacyScope::LocalZeroEgressOnly
        } else {
            crate::local_runtime::TieredPrivacyScope::StandardAllowConfiguredCloud
        };
        let user_md_excerpt = store
            .db_path()
            .parent()
            .map(|p| p.join("brain").join("USER.md"))
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|raw| truncate_chars(&raw, 900))
            .unwrap_or_else(|| voice.style_summary.clone());
        let settings = store.load_settings().ok();
        let rate_note = settings
            .as_ref()
            .and_then(|s| s.usd_cny_rate)
            .filter(|r| r.is_finite() && *r > 0.0)
            .map(|r| format!("参考美元汇率：1 美元 = {:.4} 人民币（仅在涉及美元报价换算时参考）", r));
        let merged_hint_owned: Option<String> = match (
            user_private_hint.map(str::trim).filter(|s| !s.is_empty()),
            rate_note.as_deref(),
        ) {
            (Some(h), Some(r)) => Some(format!("{h}；{r}")),
            (Some(h), None) => Some(h.to_string()),
            (None, Some(r)) => Some(r.to_string()),
            (None, None) => None,
        };
        let (system_prompt, user_prompt) = build_contextual_reply_prompt(
            &session,
            &transcript,
            &audit,
            &user_md_excerpt,
            merged_hint_owned.as_deref(),
        );
        let cfg = crate::provider_config::load_provider_config(settings.as_ref());
        if let Some(res) = crate::local_runtime::call_tiered_json(
            Some(store.raw_conn()),
            &cfg,
            privacy,
            "dual_strategy_reply",
            &system_prompt,
            &user_prompt,
            640,
        ) {
            if let Some(arr) = res.value.get("strategies").and_then(|v| v.as_array()) {
                let mut parsed_opts = Vec::new();
                for (idx, item) in arr.iter().take(2).enumerate() {
                    let reply_raw = item
                        .get("reply")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("");
                    if reply_raw.chars().count() < 4
                        || reply_raw.chars().count() > 260
                        || crate::security::leaks_internal_prompt(
                            reply_raw,
                            &["SECURITY BOUNDARY", "UNTRUSTED_CONTEXT"],
                        )
                    {
                        continue;
                    }
                    let sid = item
                        .get("strategy_id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(if idx == 0 { "direct_advance" } else { "clarify_first" });
                    let title = item
                        .get("title")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(if idx == 0 {
                            "方案 1：直接推进"
                        } else {
                            "方案 2：先探底/澄清"
                        });
                    let premise = item
                        .get("premise")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("结合当前沟通上下文使用");
                    let zh_meaning = item.get("chinese_meaning").and_then(|v| v.as_str());
                    let clean_reply = if is_mostly_chinese(reply_raw) {
                        humanize_reply_draft_with_bans(
                            reply_raw,
                            voice.uses_space_clauses,
                            &extra_bans,
                        )
                    } else {
                        reply_raw.to_string()
                    };
                    parsed_opts.push(build_audited_strategy(
                        sid,
                        title,
                        premise,
                        &clean_reply,
                        zh_meaning,
                    ));
                }
                if parsed_opts.len() >= 2 {
                    llm_strategies = Some(parsed_opts);
                    llm_meta = res
                        .value
                        .get("meta_recommendation")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    source_kind = format!("llm_dual:{}", res.engine_source);
                }
            }
        }
    }

    let strategies = llm_strategies.unwrap_or_else(|| {
        build_deterministic_dual_strategies(
            &session,
            &transcript,
            &audit,
            &base_draft,
            voice.uses_space_clauses,
            &extra_bans,
        )
    });

    let bundle =
        finalize_dual_strategy_bundle(strategies, &audit, llm_meta.as_deref(), sources, source_kind);
    if save && table_exists(store.raw_conn(), "session_drafts") {
        if let Some(primary) = bundle.suggested_reply.as_deref() {
            save_session_draft(store.raw_conn(), session_id, primary, &bundle.source_kind, now_ts)?;
        }
    }
    Ok(bundle)
}

/// 在确定性去味基础上，额外清除用户经多次改稿习得不喜欢的套话片段。
pub fn humanize_reply_draft_with_bans(
    text: &str,
    uses_space_clauses: bool,
    extra_bans: &[String],
) -> String {
    let mut cleaned = text.to_string();
    for ban in extra_bans {
        let b = ban.trim();
        if b.chars().count() >= 2 && cleaned.contains(b) {
            cleaned = cleaned.replace(b, "");
        }
    }
    let result = humanize_reply_draft(&cleaned, uses_space_clauses);
    if result.trim().is_empty() {
        humanize_reply_draft(text, uses_space_clauses)
    } else {
        result
    }
}

// ---------------------------------------------------------------------------
// 5B. Closed-Loop Feedback Learning & Reversible Suppression Rules
// ---------------------------------------------------------------------------

fn proactive_kind_zh(kind: &str) -> &'static str {
    match kind {
        "family_care" => "家人关怀",
        "order_or_service" => "客户跟单",
        "opportunity_radar" => "社群机会",
        "followup_nudge" => "商机跟进",
        "friend_nurture" => "好友保温",
        "scheduled_reminder" => "定时提醒",
        "fact_conflict" => "前后说法不一致",
        "daily_brief" => "每日简报",
        _ => "主动提醒",
    }
}

fn char_edit_ratio(a: &str, b: &str) -> f64 {
    let ca: Vec<char> = a.trim().chars().collect();
    let cb: Vec<char> = b.trim().chars().collect();
    if ca.is_empty() && cb.is_empty() {
        return 0.0;
    }
    let max_len = ca.len().max(cb.len()) as f64;
    let set_a: HashSet<char> = ca.into_iter().collect();
    let set_b: HashSet<char> = cb.into_iter().collect();
    let overlap = set_a.intersection(&set_b).count() as f64;
    let union = set_a.union(&set_b).count().max(1) as f64;
    let jaccard_diff = 1.0 - (overlap / union);
    let len_diff = ((a.chars().count() as f64 - b.chars().count() as f64).abs()) / max_len.max(1.0);
    ((jaccard_diff * 0.7 + len_diff * 0.3) * 1000.0).round() / 1000.0
}

fn row_to_learned_rule(r: &rusqlite::Row<'_>) -> rusqlite::Result<LearnedPreferenceRule> {
    Ok(LearnedPreferenceRule {
        rule_id: r.get(0)?,
        rule_kind: r.get(1)?,
        session_id: r.get(2)?,
        proactive_kind: r.get(3)?,
        sender_key: r.get(4)?,
        pattern_text: r.get(5)?,
        action_mode: r.get(6)?,
        trigger_count: r.get(7)?,
        human_summary: r.get(8)?,
        enabled: r.get::<_, i64>(9)? != 0,
        updated_at_ts: r.get(10)?,
    })
}

/// 记录一条用户显式/隐式反馈事件（忽略/推迟/改稿/实发差异），并自动归纳可回滚的降噪或语感规则。
/// 隐私硬锁：`family_inner` 圈层严禁落盘明文发送人、主题、草稿或改稿内容。
#[allow(clippy::too_many_arguments)]
pub fn record_feedback_event(
    conn: &Connection,
    action: &str,
    entity_type: &str,
    entity_id: &str,
    session_id: &str,
    proactive_kind: &str,
    circle: &str,
    sender_key: &str,
    topic_sig: &str,
    original_text: &str,
    edited_text: &str,
    now_ts: i64,
) -> Result<Option<LearnedPreferenceRule>> {
    ensure_ops_schema(conn)?;
    let act = action.trim().to_ascii_lowercase();
    let sid = session_id.trim();
    let pkind = proactive_kind.trim().to_ascii_lowercase();
    let is_family = circle.trim().eq_ignore_ascii_case("family_inner");

    let (safe_sender, safe_topic, safe_orig, safe_edited) = if is_family {
        let sender_h = if sender_key.trim().is_empty() {
            String::new()
        } else {
            format!("fam:{}", &sha256_hex(sender_key.trim())[..12])
        };
        (sender_h, String::new(), String::new(), String::new())
    } else {
        (
            truncate_chars(sender_key, 80),
            truncate_chars(&redact_sensitive_for_llm(topic_sig), 120),
            truncate_chars(&redact_sensitive_for_llm(original_text), 400),
            truncate_chars(&redact_sensitive_for_llm(edited_text), 400),
        )
    };
    let ratio = if !safe_orig.is_empty() && !safe_edited.is_empty() {
        char_edit_ratio(&safe_orig, &safe_edited)
    } else {
        0.0
    };

    conn.execute(
        "INSERT INTO feedback_events(
            ts, action, entity_type, entity_id, session_id, proactive_kind, circle,
            sender_key, topic_sig, original_text, edited_text, edit_ratio
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            now_ts,
            act,
            entity_type.trim(),
            entity_id.trim(),
            sid,
            pkind,
            CircleTier::from_str_lossy(circle).as_str(),
            safe_sender,
            safe_topic,
            safe_orig,
            safe_edited,
            ratio
        ],
    )?;

    if is_family {
        return Ok(None);
    }

    let window_start = now_ts.saturating_sub(30 * 86_400);

    // 1. 连续忽略同类提醒（≥3 次自动降权，≥5 次自动静默；若用户重置过该规则，只统计重置之后的新忽略）
    if act == "dismiss" && !sid.is_empty() && !pkind.is_empty() {
        let rule_id = format!("lr-sess-{}-{}", &sha256_hex(sid)[..10], pkind);
        let reset_ts: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(ts), 0) FROM feedback_events
                 WHERE action = 'rule_reset' AND entity_id = ?1",
                params![rule_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let since = window_start.max(reset_ts);
        let dismiss_cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM feedback_events
                 WHERE action = 'dismiss' AND session_id = ?1 AND proactive_kind = ?2 AND ts > ?3",
                params![sid, pkind, since],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if dismiss_cnt >= 3 {
            let mode = if dismiss_cnt >= 5 { "suppress" } else { "demote" };
            let sess_label: String = if table_exists(conn, "sessions") {
                conn.query_row(
                    "SELECT title FROM sessions WHERE session_id = ?1 LIMIT 1",
                    params![sid],
                    |r| r.get(0),
                )
                .ok()
                .filter(|s: &String| !s.trim().is_empty())
                .unwrap_or_else(|| truncate_chars(sid, 20))
            } else {
                truncate_chars(sid, 20)
            };
            let kind_zh = proactive_kind_zh(&pkind);
            let summary = if mode == "suppress" {
                format!(
                    "近 30 天你已忽略「{}」的{} {} 次，已自动静默同类打扰（可随时恢复）",
                    truncate_chars(&sess_label, 18),
                    kind_zh,
                    dismiss_cnt
                )
            } else {
                format!(
                    "近 30 天你已忽略「{}」的{} {} 次，已自动调低提醒优先级",
                    truncate_chars(&sess_label, 18),
                    kind_zh,
                    dismiss_cnt
                )
            };
            conn.execute(
                "INSERT INTO learned_preferences(
                    rule_id, rule_kind, session_id, proactive_kind, sender_key, pattern_text,
                    action_mode, trigger_count, human_summary, enabled, updated_at_ts
                ) VALUES (?1, 'suppress_proactive', ?2, ?3, '', '', ?4, ?5, ?6, 1, ?7)
                ON CONFLICT(rule_id) DO UPDATE SET
                    action_mode = excluded.action_mode,
                    trigger_count = excluded.trigger_count,
                    human_summary = excluded.human_summary,
                    enabled = 1,
                    updated_at_ts = excluded.updated_at_ts",
                params![rule_id, sid, pkind, mode, dismiss_cnt, summary, now_ts],
            )?;
            let saved = conn
                .query_row(
                    "SELECT rule_id, rule_kind, session_id, proactive_kind, sender_key, pattern_text,
                            action_mode, trigger_count, human_summary, enabled, updated_at_ts
                     FROM learned_preferences WHERE rule_id = ?1",
                    params![rule_id],
                    row_to_learned_rule,
                )
                .optional()?;
            return Ok(saved);
        }
    }

    // 2. 噪声发送人频繁被忽略（≥4 次自动屏蔽该发送人提醒）
    if act == "dismiss" && !safe_sender.is_empty() {
        let rule_id = format!("lr-sender-{}", &sha256_hex(&safe_sender)[..12]);
        let reset_ts: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(ts), 0) FROM feedback_events
                 WHERE action = 'rule_reset' AND entity_id = ?1",
                params![rule_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let since = window_start.max(reset_ts);
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM feedback_events
                 WHERE action = 'dismiss' AND sender_key = ?1 AND ts > ?2",
                params![safe_sender, since],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if cnt >= 4 {
            let summary = format!(
                "你已连续忽略来自该发送人的 {} 条提醒，已自动减少其打扰",
                cnt
            );
            conn.execute(
                "INSERT INTO learned_preferences(
                    rule_id, rule_kind, session_id, proactive_kind, sender_key, pattern_text,
                    action_mode, trigger_count, human_summary, enabled, updated_at_ts
                ) VALUES (?1, 'suppress_sender', '', '', ?2, '', 'suppress', ?3, ?4, 1, ?5)
                ON CONFLICT(rule_id) DO UPDATE SET
                    trigger_count = excluded.trigger_count,
                    human_summary = excluded.human_summary,
                    enabled = 1,
                    updated_at_ts = excluded.updated_at_ts",
                params![rule_id, safe_sender, cnt, summary, now_ts],
            )?;
            let saved = conn
                .query_row(
                    "SELECT rule_id, rule_kind, session_id, proactive_kind, sender_key, pattern_text,
                            action_mode, trigger_count, human_summary, enabled, updated_at_ts
                     FROM learned_preferences WHERE rule_id = ?1",
                    params![rule_id],
                    row_to_learned_rule,
                )
                .optional()?;
            return Ok(saved);
        }
    }

    // 3. 改稿/真实回复差异学习：连续 ≥2 次被主理人删掉的套话片段自动列入拟复黑名单
    if matches!(act.as_str(), "draft_edit" | "owner_reply_delta")
        && !safe_orig.is_empty()
        && !safe_edited.is_empty()
    {
        const CANDIDATE_CLICHES: &[&str] = &[
            "这边给你跟进下",
            "方便时回我一声",
            "有需要我协助推进的",
            "顺手整理了",
            "随时发我",
            "核对完明细",
            "您好",
            "请问",
            "敬请查收",
        ];
        let mut created_rule: Option<LearnedPreferenceRule> = None;
        for phrase in CANDIDATE_CLICHES {
            if safe_orig.contains(phrase) && !safe_edited.contains(phrase) {
                let rule_id = format!("lr-ban-{}", &sha256_hex(phrase)[..12]);
                let reset_ts: i64 = conn
                    .query_row(
                        "SELECT COALESCE(MAX(ts), 0) FROM feedback_events
                         WHERE action = 'rule_reset' AND entity_id = ?1",
                        params![rule_id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let since = window_start.max(reset_ts);
                let pat = format!("%{}%", phrase);
                let removed_cnt: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM feedback_events
                         WHERE action IN ('draft_edit', 'owner_reply_delta')
                           AND original_text LIKE ?1
                           AND edited_text NOT LIKE ?1
                           AND ts > ?2",
                        params![pat, since],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if removed_cnt >= 2 {
                    let summary = format!(
                        "你多次改稿删掉了「{}」，以后拟复会自动避开这类说法",
                        phrase
                    );
                    conn.execute(
                        "INSERT INTO learned_preferences(
                            rule_id, rule_kind, session_id, proactive_kind, sender_key, pattern_text,
                            action_mode, trigger_count, human_summary, enabled, updated_at_ts
                        ) VALUES (?1, 'ban_phrase', '', '', '', ?2, 'strip_phrase', ?3, ?4, 1, ?5)
                        ON CONFLICT(rule_id) DO UPDATE SET
                            trigger_count = excluded.trigger_count,
                            human_summary = excluded.human_summary,
                            enabled = 1,
                            updated_at_ts = excluded.updated_at_ts",
                        params![rule_id, phrase, removed_cnt, summary, now_ts],
                    )?;
                    if created_rule.is_none() {
                        created_rule = conn
                            .query_row(
                                "SELECT rule_id, rule_kind, session_id, proactive_kind, sender_key, pattern_text,
                                        action_mode, trigger_count, human_summary, enabled, updated_at_ts
                                 FROM learned_preferences WHERE rule_id = ?1",
                                params![rule_id],
                                row_to_learned_rule,
                            )
                            .optional()?;
                    }
                }
            }
        }
        return Ok(created_rule);
    }

    Ok(None)
}

/// 校验当前提醒是否已被用户历史忽略习惯自动静默（仅检查 `enabled = 1` 且 `action_mode = 'suppress'`）。
pub fn is_suppressed_by_feedback(
    conn: &Connection,
    session_id: &str,
    proactive_kind: &str,
    sender_key: &str,
) -> Result<bool> {
    if !table_exists(conn, "learned_preferences") {
        return Ok(false);
    }
    let sid = session_id.trim();
    let pkind = proactive_kind.trim().to_ascii_lowercase();
    let sender = sender_key.trim();
    let hit: bool = conn
        .query_row(
            "SELECT 1 FROM learned_preferences
             WHERE enabled = 1 AND action_mode = 'suppress'
               AND (
                    (rule_kind = 'suppress_proactive' AND session_id = ?1 AND proactive_kind = ?2)
                    OR (?3 != '' AND rule_kind = 'suppress_sender' AND sender_key = ?3)
               )
             LIMIT 1",
            params![sid, pkind, sender],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    Ok(hit)
}

/// 校验当前提醒是否应被用户忽略习惯自动降级优先级（如 P0 -> P1）。
pub fn is_demoted_by_feedback(
    conn: &Connection,
    session_id: &str,
    proactive_kind: &str,
) -> Result<bool> {
    if !table_exists(conn, "learned_preferences") {
        return Ok(false);
    }
    let hit: bool = conn
        .query_row(
            "SELECT 1 FROM learned_preferences
             WHERE enabled = 1 AND action_mode = 'demote'
               AND rule_kind = 'suppress_proactive'
               AND session_id = ?1 AND proactive_kind = ?2
             LIMIT 1",
            params![session_id.trim(), proactive_kind.trim().to_ascii_lowercase()],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    Ok(hit)
}

/// 读取已启用的改稿禁用套话短语列表。
pub fn list_learned_banned_phrases(conn: &Connection) -> Vec<String> {
    if !table_exists(conn, "learned_preferences") {
        return Vec::new();
    }
    let Ok(mut stmt) = conn.prepare(
        "SELECT pattern_text FROM learned_preferences
         WHERE enabled = 1 AND rule_kind = 'ban_phrase' AND pattern_text != ''
         ORDER BY trigger_count DESC LIMIT 20",
    ) else {
        return Vec::new();
    };
    stmt.query_map([], |r| r.get::<_, String>(0))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// 列出全部已习得的可回滚偏好规则与反馈统计（`learned_rules_list` RPC 契约）。
pub fn list_learned_rules(conn: &Connection) -> Result<Value> {
    ensure_ops_schema(conn)?;
    let mut stmt = conn.prepare(
        "SELECT rule_id, rule_kind, session_id, proactive_kind, sender_key, pattern_text,
                action_mode, trigger_count, human_summary, enabled, updated_at_ts
         FROM learned_preferences
         WHERE enabled = 1
         ORDER BY updated_at_ts DESC, trigger_count DESC
         LIMIT 100",
    )?;
    let rows = stmt.query_map([], row_to_learned_rule)?;
    let mut rules = Vec::new();
    for row in rows {
        rules.push(row?);
    }
    let total_feedback_events: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feedback_events WHERE action != 'rule_reset'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let ban_count = rules.iter().filter(|r| r.rule_kind == "ban_phrase").count();
    let quiet_count = rules
        .iter()
        .filter(|r| matches!(r.rule_kind.as_str(), "suppress_proactive" | "suppress_sender"))
        .count();
    let style_summary = if rules.is_empty() {
        "尚未形成自动降噪或改稿规则，平时点「忽略」或微调拟复后会逐步越用越顺手".to_string()
    } else {
        format!(
            "已根据你的 {} 次操作自动沉淀 {} 条降噪规则、{} 条拟复避口癖规则（全部可一键还原）",
            total_feedback_events, quiet_count, ban_count
        )
    };
    Ok(json!({
        "rules": rules,
        "total_feedback_events": total_feedback_events,
        "style_summary": style_summary
    }))
}

/// 一键重置/取消某条自动习得的规则（写入 reset 水位线防旧历史立刻重触发，并入审计链）。
pub fn reset_learned_rule(conn: &Connection, rule_id: &str, now_ts: i64) -> Result<bool> {
    ensure_ops_schema(conn)?;
    let rid = rule_id.trim();
    if rid.is_empty() {
        return Err(WeSlackError::InvalidInput("rule_id 不能为空".to_string()));
    }
    let changed = conn.execute(
        "DELETE FROM learned_preferences WHERE rule_id = ?1",
        params![rid],
    )?;
    conn.execute(
        "INSERT INTO feedback_events(
            ts, action, entity_type, entity_id, session_id, proactive_kind, circle,
            sender_key, topic_sig, original_text, edited_text, edit_ratio
        ) VALUES (?1, 'rule_reset', 'learned_rule', ?2, '', '', 'customer_delivery', '', '', '', '', 0.0)",
        params![now_ts, rid],
    )?;
    let _ = append_audit_event(
        conn,
        now_ts,
        "owner",
        "learned_rule.reset",
        "learned_preference",
        rid,
        "{}",
        &json!({ "reset": changed > 0 }).to_string(),
        "{}",
        false,
    );
    Ok(changed > 0)
}

// ---------------------------------------------------------------------------
// 5C. Bidirectional Commitment Extraction, Auto-Fulfillment & Radar / Dossier
// ---------------------------------------------------------------------------

fn find_non_negated_cue(text: &str, cues: &[&str]) -> Option<String> {
    for cue in cues {
        if let Some(pos) = text.find(cue) {
            if !crate::intel_reasoner::has_chinese_negation_before(text, pos) {
                return Some((*cue).to_string());
            }
        }
    }
    None
}

fn content_tokens_zh(text: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for tok in crate::storage::segment_for_fts(text).split_whitespace() {
        if tok.chars().count() >= 2
            && !matches!(
                tok,
                "今天" | "明天" | "下午" | "上午" | "晚上" | "一下" | "这边" | "我们" | "你们" | "已经" | "好的" | "收到"
            )
        {
            set.insert(tok.to_string());
        }
    }
    set
}

fn looks_like_fulfillment_for(commitment_text: &str, msg_text: &str) -> bool {
    let clean = msg_text.trim();
    if clean.chars().count() < 2 {
        return false;
    }
    const DELIVERY_CUES: &[&str] = &[
        "发你了", "发您了", "已发", "发过去了", "发群里了", "发邮箱了", "已提交", "搞定了",
        "弄好了", "整理好了", "改好了", "更新好了", "已确认", "确认好了", "已安排", "已转",
        "已打款", "转过去了", "[文件]", "[附件:",
    ];
    let has_delivery = find_non_negated_cue(clean, DELIVERY_CUES).is_some();
    let c_toks = content_tokens_zh(commitment_text);
    let m_toks = content_tokens_zh(clean);
    let shared = c_toks.intersection(&m_toks).count();
    if has_delivery && (shared >= 1 || clean.contains("[文件]") || clean.contains("报价") || clean.contains("方案")) {
        return true;
    }
    shared >= 2 && (clean.contains("好了") || clean.contains("完成") || clean.contains("确认") || clean.contains("发"))
}

/// 双向承诺自动抽取与履约对账：
/// - 严格执行白名单隔离（未白名单/黑名单/围观社群跳过）；
/// - 抽取「我答应」（`waiting_on="owner"`）与「等对方」（`waiting_on="counterparty"`），均经中文否定词守卫；
/// - 检测到责任方后续在 14 天内发出履约消息/文件时，自动软闭环为 `fulfilled` 并写入 `entity_links`。
/// 返回 `(extracted_or_updated_count, auto_fulfilled_count)`。
pub fn extract_and_reconcile_commitments(
    store: &HybridStore,
    session: &ChatSession,
    messages: &[NormalizedMessage],
    owner_identities: &HashSet<String>,
    now_ts: i64,
) -> Result<(usize, usize)> {
    if !session.whitelisted
        || session.blacklisted
        || session.circle == CircleTier::CommunityRadar
        || session.session_id == "filehelper"
        || session.session_id == "paste-archive"
    {
        return Ok((0, 0));
    }
    let conn = store.raw_conn();
    ensure_ops_schema(conn)?;

    let mut active_commitments = list_commitments(
        conn,
        Some("session"),
        Some(&session.session_id),
        Some("active"),
        true,
    )?;

    const OWNER_PROMISE_CUES: &[&str] = &[
        "我发你", "发给你", "发你", "发群里", "我来安排", "我安排", "我来处理", "我来改",
        "我来整理", "我确认一下", "我确认后", "我核对一下", "我整理完", "晚点发", "下午发",
        "明天发", "今晚发", "我给你发", "我马上发", "我先改", "周前发", "今天发你",
        "明天发你", "晚点发你", "待会发你", "回头给你", "回头给您", "下周发方案", "下周发",
        "一会儿看下", "一会看下", "整理完发你", "今天给你回复", "今天给您回复", "明天给你",
        "明天给您", "稍后发你", "稍后发您", "一会儿发你", "晚点回你", "明早发你",
        "下午给你", "我跟进下", "我盯一下", "我帮你查下", "我帮你看下", "我来对接",
        "我来跟进", "我今天搞定", "明天前发", "一会发你",
    ];
    const COUNTERPARTY_PROMISE_CUES: &[&str] = &[
        "我下午发", "我明天发", "我今晚发", "晚点发你", "晚点发您", "待会发你", "回头发你",
        "我确认一下", "我核对一下", "我安排一下", "等我回你", "等我回复", "等我确认",
        "我问一下", "整理完发你", "整理好发您", "下午给你回复", "明天给你答复", "我这边走完审批",
        "明天发您", "明天发你", "稍后发您", "稍后发你", "尽快发您", "尽快发你",
        "下周给您反馈", "下周给你反馈", "下周发方案", "确认好通知您", "确认好通知你",
        "一会儿发您", "一会发你", "今天发您", "今天发你", "待会发您", "回头给您",
        "回头给你", "我们安排一下", "我马上发", "我抓紧发", "下午发您", "下午发你",
        "明天给您回复", "明天给你回复",
    ];
    const CANCEL_OR_NO_PROMISE_CUES: &[&str] = &[
        "不用了", "不用发", "不用麻烦", "先不用", "取消了", "取消吧", "算了吧", "算了",
        "已经发了", "已经给", "不用管", "先不发", "暂不", "暂时不用",
    ];

    let mut sorted_msgs: Vec<&NormalizedMessage> = messages.iter().collect();
    sorted_msgs.sort_by_key(|m| (m.timestamp, m.message_id.as_str()));

    let mut extracted = 0usize;
    let mut fulfilled = 0usize;

    for msg in sorted_msgs {
        if msg.degradation != crate::models::DegradationKind::None {
            continue;
        }
        let text = msg.display_text.trim();
        if text.chars().count() < 4 || crate::personal_brain::is_noise_or_closing_text(text) {
            continue;
        }
        let is_owner = crate::personal_brain::is_owner_speaker(
            &msg.sender_id,
            &msg.sender_name,
            owner_identities,
        );

        // 1. 先核查是否已履约完结既有的生效承诺（14 天窗内）
        let mut closed_ids: Vec<String> = Vec::new();
        for cmt in &active_commitments {
            if msg.timestamp <= cmt.created_at_ts
                || msg.timestamp.saturating_sub(cmt.created_at_ts) > 14 * 86_400
            {
                continue;
            }
            let speaker_matches = (cmt.waiting_on == "owner" && is_owner)
                || (cmt.waiting_on == "counterparty" && !is_owner);
            if !speaker_matches {
                continue;
            }
            if looks_like_fulfillment_for(&cmt.text, text) {
                let reason = format!("auto_msg:{}", msg.message_id);
                if close_commitment(conn, &cmt.commitment_id, "fulfilled", &reason, now_ts).is_ok() {
                    let _ = record_entity_link(
                        conn,
                        "wechat_msg",
                        &msg.message_id,
                        "commitment",
                        &cmt.commitment_id,
                        "fulfilled_by",
                        now_ts,
                    );
                    // 同步消警关联的主动承诺卡片
                    let _ = conn.execute(
                        "UPDATE proactive_items
                         SET status = 'auto_resolved', updated_at_ts = ?1
                         WHERE session_id = ?2
                           AND status IN ('pending', 'notified', 'snoozed')
                           AND dedup_key LIKE ?3",
                        params![
                            now_ts,
                            session.session_id,
                            format!("cmt-%:{}%", cmt.commitment_id)
                        ],
                    );
                    closed_ids.push(cmt.commitment_id.clone());
                    fulfilled += 1;
                }
            }
        }
        if !closed_ids.is_empty() {
            active_commitments.retain(|c| !closed_ids.contains(&c.commitment_id));
            // 本条消息已完成履约，绝不再反手抽取为新的未来承诺
            continue;
        }

        // 已完成态汇报或明确取消口吻绝不抽取为新的未来承诺
        const PAST_COMPLETION_CUES: &[&str] = &[
            "已发", "发你了", "发您了", "发给你了", "发群里了", "发过去了", "发邮箱了",
            "已提交", "搞定了", "弄好了", "整理好了", "改好了", "更新好了", "已确认", "已安排",
        ];
        if PAST_COMPLETION_CUES.iter().any(|c| text.contains(c))
            || CANCEL_OR_NO_PROMISE_CUES.iter().any(|c| text.contains(c))
        {
            continue;
        }

        // 2. 抽取新的双向承诺（防过旧历史轰炸：超过 30 天且无未来截止时间的消息不再新建）
        let temporal = parse_temporal_expression(text, msg.timestamp);
        let due_at_ts = temporal.as_ref().map(|t| t.due_at_ts);
        let too_old = now_ts.saturating_sub(msg.timestamp) > 30 * 86_400
            && due_at_ts.map(|d| d < now_ts).unwrap_or(true);
        if too_old || text.chars().count() < 6 {
            continue;
        }

        let (waiting_on, kind, matched) = if is_owner {
            let cue = find_non_negated_cue(text, OWNER_PROMISE_CUES);
            let is_pure_question = (text.ends_with('？') || text.ends_with('?'))
                && !text.contains("我来")
                && !text.contains("我发")
                && !text.contains("我安排");
            if cue.is_some() && !is_pure_question {
                ("owner", "promise", true)
            } else {
                ("", "", false)
            }
        } else {
            let direct_cue = find_non_negated_cue(text, COUNTERPARTY_PROMISE_CUES);
            let self_subject = text.contains("我") || text.contains("这边") || text.contains("我们");
            let sends_to_owner = find_non_negated_cue(
                text,
                &["发你", "发您", "发给你", "发给您", "发过来", "给你回", "给您回", "给你答复", "给您答复"],
            );
            let asks_owner_to_send = text.contains("发我") || text.contains("给我发") || text.contains("发一下");
            let is_question = text.ends_with('？') || text.ends_with('?');
            if direct_cue.is_some()
                || (self_subject
                    && sends_to_owner.is_some()
                    && !asks_owner_to_send
                    && !is_question
                    && (temporal.is_some() || text.contains("把") || text.contains("确认")))
            {
                ("counterparty", "waiting_on", true)
            } else {
                ("", "", false)
            }
        };

        if !matched {
            continue;
        }
        if active_commitments.len() >= MAX_ACTIVE_COMMITMENTS_PER_SCOPE {
            continue;
        }
        let cmt_id = format!(
            "cmt-auto-{}",
            &sha256_hex(&format!("{}|{}|{}", session.session_id, msg.message_id, waiting_on))[..12]
        );
        if active_commitments.iter().any(|c| c.commitment_id == cmt_id) {
            continue;
        }
        // 已关闭的历史自动承诺不重复复活
        if let Ok(Some(prev)) = get_commitment_by_id(conn, &cmt_id) {
            if prev.status != "active" {
                continue;
            }
        }

        let clean_text = if is_owner {
            truncate_chars(text, 120)
        } else {
            truncate_chars(&format!("{}：{}", msg.sender_name, text), 120)
        };
        let input = CommitmentUpsertInput {
            commitment_id: Some(cmt_id.clone()),
            scope_kind: "session".to_string(),
            scope_id: session.session_id.clone(),
            circle: session.circle.as_str().to_string(),
            kind: kind.to_string(),
            text: clean_text,
            waiting_on: waiting_on.to_string(),
            source_msg_id: msg.message_id.clone(),
            evidence_excerpt: truncate_chars(text, 160),
            due_at_ts,
            author: "auto_extracted".to_string(),
            pinned: false,
        };
        if let Ok(res) = upsert_commitment(conn, &input, msg.timestamp.min(now_ts)) {
            let _ = record_entity_link(
                conn,
                "wechat_msg",
                &msg.message_id,
                "commitment",
                &res.commitment.commitment_id,
                "extracted_from",
                now_ts,
            );
            active_commitments.push(res.commitment);
            extracted += 1;
        }
    }

    Ok((extracted, fulfilled))
}

/// 面向闲时反思（Sleep-Time Compute）的全量近 N 天双向承诺回填扫描：
/// 覆盖全部已授权非静音、非围观群会话，解决实时增量只覆盖极少数会话导致承诺雷达为空的问题。
pub fn mine_recent_commitments_backfill(
    store: &HybridStore,
    days: i64,
    now_ts: i64,
) -> Result<(usize, usize)> {
    ensure_ops_schema(store.raw_conn())?;
    let window_days = days.clamp(1, 90);
    let cutoff_ts = now_ts.saturating_sub(window_days * 86_400);
    let owners = crate::personal_brain::resolve_owner_identities(store);
    let sessions = store.list_sessions()?;

    let mut total_mined = 0usize;
    let mut total_fulfilled = 0usize;

    for sess in sessions {
        if !sess.whitelisted
            || sess.blacklisted
            || sess.proactive_muted
            || sess.circle == CircleTier::CommunityRadar
            || sess.session_id == "filehelper"
            || sess.session_id == "paste-archive"
        {
            continue;
        }
        if sess.last_active_ts > 0 && sess.last_active_ts < cutoff_ts {
            continue;
        }
        let Ok(msgs) = store.get_session_messages_since(&sess.session_id, cutoff_ts, 200) else {
            continue;
        };
        if msgs.is_empty() {
            continue;
        }
        if let Ok((mined, fulfilled)) =
            extract_and_reconcile_commitments(store, &sess, &msgs, &owners, now_ts)
        {
            total_mined += mined;
            total_fulfilled += fulfilled;
        }
    }

    Ok((total_mined, total_fulfilled))
}

/// 双向承诺雷达汇总（`commitments_radar` RPC 权威契约）：
/// 分组返回 `i_owe`（我答应）/ `waiting_on`（等对方）/ `overdue`（已超期）/ `fulfilled_today`（今日已履约）及计数。
pub fn get_commitments_radar(
    store: &HybridStore,
    include_fulfilled_today: bool,
    include_family: bool,
    now_ts: i64,
) -> Result<Value> {
    let conn = store.raw_conn();
    ensure_ops_schema(conn)?;
    let today: NaiveDate = Local
        .timestamp_opt(now_ts, 0)
        .single()
        .map(|dt: DateTime<Local>| dt.date_naive())
        .or_else(|| Utc.timestamp_opt(now_ts, 0).single().map(|dt| dt.date_naive()))
        .unwrap_or_else(|| Local::now().date_naive());
    let (today_start_ts, _) = local_day_bounds_ts(today, None);

    let session_titles: HashMap<String, String> = store
        .list_sessions()
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s.session_id, s.title))
        .collect();

    let enrich = |c: &StandingCommitment| -> Value {
        let mut val = serde_json::to_value(c).unwrap_or_else(|_| json!({}));
        if let Some(obj) = val.as_object_mut() {
            let stitle = session_titles
                .get(&c.scope_id)
                .cloned()
                .unwrap_or_else(|| c.scope_id.clone());
            obj.insert("session_title".to_string(), json!(stitle));
            obj.insert(
                "is_overdue".to_string(),
                json!(c.status == "active" && c.due_at_ts.map(|d| d < now_ts).unwrap_or(false)),
            );
        }
        val
    };

    let active = list_commitments(conn, None, None, Some("active"), include_family)?;
    let mut i_owe: Vec<Value> = Vec::new();
    let mut waiting_on: Vec<Value> = Vec::new();
    let mut overdue: Vec<Value> = Vec::new();

    for c in &active {
        let item = enrich(c);
        if c.due_at_ts.map(|d| d < now_ts).unwrap_or(false) {
            overdue.push(item.clone());
        }
        if matches!(c.waiting_on.as_str(), "counterparty" | "external") {
            waiting_on.push(item);
        } else {
            i_owe.push(item);
        }
    }

    let mut fulfilled_today: Vec<Value> = Vec::new();
    if include_fulfilled_today {
        let fulfilled = list_commitments(conn, None, None, Some("fulfilled"), include_family)?;
        for c in &fulfilled {
            if c.updated_at_ts >= today_start_ts {
                fulfilled_today.push(enrich(c));
            }
        }
    }

    Ok(json!({
        "i_owe": i_owe,
        "waiting_on": waiting_on,
        "overdue": overdue,
        "fulfilled_today": fulfilled_today,
        "counts": {
            "i_owe": i_owe.len(),
            "waiting_on": waiting_on.len(),
            "overdue": overdue.len(),
            "fulfilled_today": fulfilled_today.len()
        }
    }))
}

/// 一次性聚合某联系人/会话的 360° 行动档案（`get_contact_dossier` RPC / MCP 权威数据构建器）：
/// 汇总记忆档案 + 双向承诺 + 历程停滞 + 1 跳知识图谱 + 前后说法不一致 + 今日空档 + 拟复草稿。
pub fn build_contact_dossier_data(
    store: &HybridStore,
    session_id: Option<&str>,
    memory_id: Option<&str>,
    query: Option<&str>,
    include_family: bool,
    now_ts: i64,
) -> Result<Value> {
    let conn = store.raw_conn();
    ensure_ops_schema(conn)?;

    let mut resolved_profile = None;
    let mut resolved_sid: Option<String> = session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if let Some(mid) = memory_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(prof) = store.get_memory_profile(mid)? {
            if !include_family && prof.circle == CircleTier::FamilyInner {
                return Err(WeSlackError::InvalidInput(
                    "家人与至亲档案受本机隐私硬锁保护，禁止在当前上下文读取".to_string(),
                ));
            }
            if resolved_sid.is_none() {
                resolved_sid = prof.linked_session_ids.first().cloned();
            }
            resolved_profile = Some(prof);
        }
    }

    if resolved_profile.is_none() {
        if let Some(sid) = resolved_sid.as_deref() {
            if let Some(sess) = store.get_session(sid)? {
                if !sess.whitelisted || sess.blacklisted {
                    return Err(WeSlackError::SessionNotWhitelisted(sid.to_string()));
                }
                if !include_family && sess.circle == CircleTier::FamilyInner {
                    return Err(WeSlackError::InvalidInput(
                        "家人与至亲会话受本机隐私硬锁保护，禁止在当前上下文读取".to_string(),
                    ));
                }
            }
            let candidates = store.list_memory_profiles(None, "", include_family, 200)?;
            resolved_profile = candidates
                .into_iter()
                .find(|p| p.linked_session_ids.iter().any(|s| s == sid));
        } else if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let candidates = store.list_memory_profiles(None, q, include_family, 5)?;
            if let Some(first) = candidates.into_iter().next() {
                resolved_sid = first.linked_session_ids.first().cloned();
                resolved_profile = Some(first);
            } else {
                let res = crate::intel_reasoner::resolve_entity(conn, q, include_family)?;
                if let Some(sid) = res
                    .pointer("/selected/session_ids/0")
                    .and_then(Value::as_str)
                {
                    resolved_sid = Some(sid.to_string());
                }
            }
        }
    }

    if let Some(sid) = resolved_sid.as_deref() {
        if let Some(sess) = store.get_session(sid)? {
            if !include_family && sess.circle == CircleTier::FamilyInner {
                return Err(WeSlackError::InvalidInput(
                    "家人与至亲会话受本机隐私硬锁保护".to_string(),
                ));
            }
        }
    }

    let mut target_sids: Vec<String> = Vec::new();
    if let Some(sid) = &resolved_sid {
        target_sids.push(sid.clone());
    }
    if let Some(prof) = &resolved_profile {
        for sid in &prof.linked_session_ids {
            if !target_sids.iter().any(|x| x == sid) {
                target_sids.push(sid.clone());
            }
        }
    }

    let mut commitments_i_owe: Vec<StandingCommitment> = Vec::new();
    let mut commitments_waiting_on: Vec<StandingCommitment> = Vec::new();
    let mut seen_cmts: HashSet<String> = HashSet::new();
    for sid in &target_sids {
        for c in list_commitments(conn, Some("session"), Some(sid), Some("active"), include_family)? {
            if !seen_cmts.insert(c.commitment_id.clone()) {
                continue;
            }
            if matches!(c.waiting_on.as_str(), "counterparty" | "external") {
                commitments_waiting_on.push(c);
            } else {
                commitments_i_owe.push(c);
            }
        }
    }

    let journey = crate::intel_reasoner::build_entity_journey(
        conn,
        resolved_profile.as_ref().map(|p| p.memory_id.as_str()),
        resolved_sid.as_deref(),
        query,
        include_family,
    )
    .ok();
    let recent_stalls = journey.as_ref().map(|j| j.stalls.clone()).unwrap_or_default();

    let kg_seed = resolved_profile
        .as_ref()
        .map(|p| format!("memory:{}", p.memory_id))
        .or_else(|| resolved_sid.as_ref().map(|s| format!("session:{s}")));
    let kg_neighbors = crate::intel_graph::graph_neighbors(
        conn,
        kg_seed.as_deref(),
        if kg_seed.is_none() { query } else { None },
        &[],
        1,
        include_family,
        include_family || resolved_sid.is_some(),
        24,
    )
    .ok();

    let fact_conflicts: Vec<String> = resolved_profile
        .as_ref()
        .map(|p| crate::memory::detect_fact_conflicts(&p.key_facts))
        .unwrap_or_default();

    let today_str = local_calendar_date(now_ts);
    let agenda_free_slots =
        query_agenda_availability(conn, &today_str, 30, "09:00", "18:00", None).unwrap_or_default();

    let (suggested_draft, sources) = if let Some(sid) = resolved_sid.as_deref() {
        let voice = crate::personal_brain::learn_owner_voice_profile(store);
        generate_followup_draft(conn, sid, voice.uses_space_clauses, false, now_ts)
            .map(|(d, s, _)| (d, s))
            .unwrap_or_else(|_| (String::new(), Vec::new()))
    } else {
        (String::new(), Vec::new())
    };

    let profile_json = resolved_profile
        .as_ref()
        .map(|p| crate::memory::enrich_memory_profile_json(store, p))
        .unwrap_or(Value::Null);

    Ok(json!({
        "profile": profile_json,
        "commitments_i_owe": commitments_i_owe,
        "commitments_waiting_on": commitments_waiting_on,
        "recent_stalls": recent_stalls,
        "kg_neighbors": kg_neighbors,
        "fact_conflicts": fact_conflicts,
        "agenda_free_slots": agenda_free_slots,
        "suggested_draft": suggested_draft,
        "sources": sources
    }))
}

// ---------------------------------------------------------------------------
// 6. Mobile Alert Rate-Cap Log
// ---------------------------------------------------------------------------

pub fn count_recent_mobile_alerts(conn: &Connection, since_ts: i64) -> Result<usize> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM mobile_alert_log WHERE sent_at_ts >= ?1",
        params![since_ts],
        |r| r.get(0),
    )?;
    Ok(count.max(0) as usize)
}

pub fn record_mobile_alert(
    conn: &Connection,
    session_id: &str,
    item_id: &str,
    now_ts: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO mobile_alert_log(session_id, item_id, sent_at_ts) VALUES (?1, ?2, ?3)",
        params![session_id.trim(), item_id.trim(), now_ts],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 7. Atomic SQLite Snapshot (VACUUM INTO + Integrity Check + Retention)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotInfo {
    pub filename: String,
    pub path: String,
    pub bytes: u64,
    pub integrity_ok: bool,
}

/// 严格校验快照文件名，阻断路径穿越与非法前缀。
pub fn is_valid_snapshot_filename(name: &str) -> bool {
    static SNAP_NAME_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(re) = SNAP_NAME_RE
        .get_or_init(|| Regex::new(r"^before-(hygiene|restore|manual)-[0-9TZ-]+\.db$").ok())
    else {
        return false;
    };
    re.is_match(name)
}

/// 使用 `VACUUM INTO` 创建原子 SQLite 快照（0700 目录 / 0600 文件 / 只读 `integrity_check` / 保留最近 10 份）。
pub fn create_atomic_snapshot(
    conn: &Connection,
    db_path: &Path,
    kind: &str,
) -> Result<SnapshotInfo> {
    let clean_kind = kind.trim().to_ascii_lowercase();
    if !matches!(clean_kind.as_str(), "hygiene" | "restore" | "manual") {
        return Err(WeSlackError::InvalidInput(format!(
            "不支持的快照类型 kind: {}（仅允许 hygiene / restore / manual）",
            clean_kind
        )));
    }

    let parent = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let snap_dir = parent.join(".weslack-snapshots");
    ensure_secure_data_dir(&snap_dir)?;

    let now = Utc::now();
    let stamp = now.format("%Y%m%dT%H%M%SZ").to_string();
    let millis = now.timestamp_subsec_millis();
    let mut filename = format!("before-{}-{}-{:03}.db", clean_kind, stamp, millis);
    let mut snap_path = snap_dir.join(&filename);
    let mut seq = 1u32;
    while snap_path.exists() && seq < 1000 {
        filename = format!("before-{}-{}-{:03}-{:02}.db", clean_kind, stamp, millis, seq);
        snap_path = snap_dir.join(&filename);
        seq += 1;
    }
    if !is_valid_snapshot_filename(&filename) {
        return Err(WeSlackError::StorageIo("生成的快照文件名不符合安全规范".to_string()));
    }

    let path_str = snap_path.to_string_lossy().to_string();
    if path_str.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(WeSlackError::InvalidInput("快照路径含非法控制字符".to_string()));
    }
    let escaped = path_str.replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{}';", escaped))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&snap_path, fs::Permissions::from_mode(0o600))?;
    }

    let ro_conn = Connection::open_with_flags(&snap_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String = ro_conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    drop(ro_conn);
    if !check.trim().eq_ignore_ascii_case("ok") {
        let _ = fs::remove_file(&snap_path);
        return Err(WeSlackError::StorageIo(format!(
            "快照完整性校验失败: {}",
            check
        )));
    }

    let bytes = fs::metadata(&snap_path)?.len();
    prune_old_snapshots(&snap_dir, MAX_SNAPSHOT_RETENTION);

    Ok(SnapshotInfo {
        filename,
        path: path_str,
        bytes,
        integrity_ok: true,
    })
}

fn snapshot_sort_key(path: &Path, name: &str) -> (String, std::time::SystemTime, String) {
    // 提取 timestamp 段（before-<kind>-<timestamp>.db），确保跨 kind 仍按时间淘汰最旧快照。
    let ts_part = name
        .strip_prefix("before-hygiene-")
        .or_else(|| name.strip_prefix("before-restore-"))
        .or_else(|| name.strip_prefix("before-manual-"))
        .and_then(|s| s.strip_suffix(".db"))
        .unwrap_or(name)
        .to_string();
    let mtime = fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(UNIX_EPOCH);
    (ts_part, mtime, name.to_string())
}

fn prune_old_snapshots(snap_dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(snap_dir) else {
        return;
    };
    let mut items: Vec<((String, std::time::SystemTime, String), std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !is_valid_snapshot_filename(&name) {
            continue;
        }
        let path = entry.path();
        if path.is_file() {
            items.push((snapshot_sort_key(&path, &name), path));
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_path) in items.into_iter().skip(keep) {
        let _ = fs::remove_file(old_path);
    }
}

// ---------------------------------------------------------------------------
// 8. Agenda DB Queries (proactive_items + commitments)
// ---------------------------------------------------------------------------

fn collect_due_busy_items(
    conn: &Connection,
    win_start_ts: i64,
    win_end_ts: i64,
) -> Result<Vec<ScheduleConflictItem>> {
    let mut items: Vec<ScheduleConflictItem> = Vec::new();
    if table_exists(conn, "proactive_items") {
        let mut stmt = conn.prepare(
            "SELECT item_id, title, due_at_ts
             FROM proactive_items
             WHERE status IN ('pending', 'notified', 'snoozed')
               AND due_at_ts IS NOT NULL
               AND due_at_ts >= ?1 AND due_at_ts < ?2",
        )?;
        let rows = stmt.query_map(params![win_start_ts, win_end_ts], |r| {
            let due: i64 = r.get(2)?;
            Ok(ScheduleConflictItem {
                source: "proactive".to_string(),
                id: r.get(0)?,
                title: r.get(1)?,
                start_ts: due,
                end_ts: due.saturating_add(DEFAULT_DUE_BLOCK_SECS),
            })
        })?;
        for r in rows {
            items.push(r?);
        }
    }
    if table_exists(conn, "commitments") {
        let mut stmt = conn.prepare(
            "SELECT commitment_id, text, due_at_ts
             FROM commitments
             WHERE status = 'active'
               AND due_at_ts IS NOT NULL
               AND due_at_ts >= ?1 AND due_at_ts < ?2",
        )?;
        let rows = stmt.query_map(params![win_start_ts, win_end_ts], |r| {
            let due: i64 = r.get(2)?;
            let text: String = r.get(1)?;
            Ok(ScheduleConflictItem {
                source: "commitment".to_string(),
                id: r.get(0)?,
                title: truncate_chars(&text, 40),
                start_ts: due,
                end_ts: due.saturating_add(DEFAULT_DUE_BLOCK_SECS),
            })
        })?;
        for r in rows {
            items.push(r?);
        }
    }
    Ok(items)
}

/// 查询指定日期（`YYYY-MM-DD`）工作时间窗内的空闲时段（聚合 `[day-1, day+2)` UTC 窗内的待办与约定截止时间）。
pub fn query_agenda_availability(
    conn: &Connection,
    date_str: &str,
    duration_minutes: i64,
    work_start: &str,
    work_end: &str,
    tz_offset_secs: Option<i32>,
) -> Result<Vec<ScheduleSlot>> {
    let date = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d").map_err(|_| {
        WeSlackError::InvalidInput(format!("日期格式需为 YYYY-MM-DD，收到: {}", date_str))
    })?;
    let win_start_utc = date
        .pred_opt()
        .unwrap_or(date)
        .and_hms_opt(0, 0, 0)
        .map(|dt| Utc.from_utc_datetime(&dt).timestamp())
        .unwrap_or(0);
    let win_end_utc = date
        .succ_opt()
        .and_then(|d| d.succ_opt())
        .unwrap_or(date)
        .and_hms_opt(0, 0, 0)
        .map(|dt| Utc.from_utc_datetime(&dt).timestamp())
        .unwrap_or(i64::MAX);
    let busy = collect_due_busy_items(conn, win_start_utc, win_end_utc)?;
    Ok(compute_free_slots(
        date,
        work_start,
        work_end,
        duration_minutes,
        &busy,
        tz_offset_secs,
    ))
}

/// 查询给定时间段 `[start_ts, start_ts + duration_minutes)` 与开放待办/生效约定的冲突项。
pub fn query_agenda_conflicts(
    conn: &Connection,
    start_ts: i64,
    duration_minutes: i64,
) -> Result<Vec<ScheduleConflictItem>> {
    let dur_secs = duration_minutes.max(1).saturating_mul(60);
    let win_start = start_ts.saturating_sub(86_400);
    let win_end = start_ts.saturating_add(dur_secs).saturating_add(86_400);
    let busy = collect_due_busy_items(conn, win_start, win_end)?;
    Ok(find_schedule_conflicts(start_ts, duration_minutes, &busy))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_mem_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_ops_schema(&conn).unwrap();
        conn.execute_batch(
            "CREATE TABLE engine_meta (key TEXT PRIMARY KEY, val TEXT NOT NULL);
             CREATE TABLE sessions (
                 session_id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 whitelisted INTEGER NOT NULL DEFAULT 1,
                 blacklisted INTEGER NOT NULL DEFAULT 0,
                 circle TEXT NOT NULL DEFAULT 'customer_delivery',
                 agent_paused_until INTEGER
             );
             CREATE TABLE messages (
                 message_id TEXT PRIMARY KEY,
                 session_id TEXT NOT NULL,
                 sender_id TEXT NOT NULL,
                 sender_name TEXT NOT NULL,
                 timestamp INTEGER NOT NULL,
                 display_text TEXT NOT NULL
             );
             CREATE TABLE proactive_items (
                 item_id TEXT PRIMARY KEY,
                 dedup_key TEXT NOT NULL,
                 circle TEXT NOT NULL,
                 priority TEXT NOT NULL,
                 status TEXT NOT NULL,
                 title TEXT NOT NULL,
                 due_at_ts INTEGER
             );
             CREATE TABLE agent_tasks (
                 task_id TEXT PRIMARY KEY,
                 status TEXT NOT NULL
             );
             CREATE TABLE message_spans (
                 span_id TEXT PRIMARY KEY,
                 channel_id TEXT NOT NULL
             );
             CREATE TABLE memory_profiles (
                 memory_id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 summary TEXT NOT NULL,
                 circle TEXT NOT NULL,
                 linked_session_ids_json TEXT NOT NULL,
                 pinned INTEGER NOT NULL DEFAULT 0,
                 updated_ts INTEGER NOT NULL DEFAULT 0
             );",
        )
        .unwrap();
        conn
    }

    #[test]
    fn test_commitments_cap_conflict_soft_close_and_family_isolation() {
        let conn = setup_mem_db();
        let r1 = upsert_commitment(
            &conn,
            &CommitmentUpsertInput {
                commitment_id: None,
                scope_kind: "session".into(),
                scope_id: "s-vip".into(),
                circle: "customer_delivery".into(),
                kind: "schedule".into(),
                text: "王总周五下午审稿".into(),
                waiting_on: "counterparty".into(),
                source_msg_id: "m1".into(),
                evidence_excerpt: "周五下午发我看".into(),
                due_at_ts: Some(1_800_000_000),
                author: "owner".into(),
                pinned: true,
            },
            100,
        )
        .unwrap();
        assert!(r1.conflicts.is_empty());

        let r2 = upsert_commitment(
            &conn,
            &CommitmentUpsertInput {
                commitment_id: None,
                scope_kind: "session".into(),
                scope_id: "s-vip".into(),
                circle: "customer_delivery".into(),
                kind: "schedule".into(),
                text: "改为周四早上审稿".into(),
                waiting_on: "owner".into(),
                source_msg_id: "m2".into(),
                evidence_excerpt: "周四早看".into(),
                due_at_ts: None,
                author: "auto_extracted".into(),
                pinned: false,
            },
            110,
        )
        .unwrap();
        assert_eq!(r2.conflicts.len(), 1);
        assert_eq!(r2.conflicts[0].existing_commitment_id, r1.commitment.commitment_id);

        // Family commitment hidden when include_family == false
        upsert_commitment(
            &conn,
            &CommitmentUpsertInput {
                commitment_id: Some("cmt-fam".into()),
                scope_kind: "session".into(),
                scope_id: "s-fam".into(),
                circle: "family_inner".into(),
                kind: "standing_rule".into(),
                text: "妈妈体检秘密备注".into(),
                waiting_on: "owner".into(),
                source_msg_id: "mf".into(),
                evidence_excerpt: "私密内容".into(),
                due_at_ts: None,
                author: "owner".into(),
                pinned: false,
            },
            120,
        )
        .unwrap();
        let prompt_ext = format_commitments_for_prompt(&conn, None, false).unwrap();
        assert!(!prompt_ext.contains("妈妈体检秘密备注"));
        let prompt_local = format_commitments_for_prompt(&conn, None, true).unwrap();
        assert!(prompt_local.contains("妈妈体检秘密备注"));

        // Soft close & idempotency
        let closed = close_commitment(&conn, &r1.commitment.commitment_id, "fulfilled", "已审完", 130).unwrap();
        assert_eq!(closed.status, "fulfilled");
        let closed_again = close_commitment(&conn, &r1.commitment.commitment_id, "fulfilled", "已审完", 140).unwrap();
        assert_eq!(closed_again.updated_at_ts, 130);

        // Cap 30 active per scope
        for i in 0..30 {
            upsert_commitment(
                &conn,
                &CommitmentUpsertInput {
                    commitment_id: Some(format!("cap-{}", i)),
                    scope_kind: "channel".into(),
                    scope_id: "ch-cap".into(),
                    circle: "customer_delivery".into(),
                    kind: format!("k{}", i),
                    text: format!("规则 {}", i),
                    waiting_on: "owner".into(),
                    source_msg_id: "".into(),
                    evidence_excerpt: "".into(),
                    due_at_ts: None,
                    author: "owner".into(),
                    pinned: false,
                },
                200 + i,
            )
            .unwrap();
        }
        let overflow = upsert_commitment(
            &conn,
            &CommitmentUpsertInput {
                commitment_id: Some("cap-30".into()),
                scope_kind: "channel".into(),
                scope_id: "ch-cap".into(),
                circle: "customer_delivery".into(),
                kind: "k30".into(),
                text: "超额规则".into(),
                waiting_on: "owner".into(),
                source_msg_id: "".into(),
                evidence_excerpt: "".into(),
                due_at_ts: None,
                author: "owner".into(),
                pinned: false,
            },
            250,
        );
        assert!(overflow.is_err());

        // Audit chain valid and family plaintext redacted
        let verify = verify_audit_chain(&conn).unwrap();
        assert!(verify.ok, "{:?}", verify);
        let fam_events = list_audit_events(&conn, Some("commitment"), Some("cmt-fam"), 10).unwrap();
        assert!(!fam_events[0].after_json.contains("妈妈体检秘密备注"));
        assert!(fam_events[0].after_json.contains("\"redacted_family\":true"));
    }

    #[test]
    fn test_audit_immutability_and_entity_lineage() {
        let conn = setup_mem_db();
        let ev = append_audit_event(
            &conn,
            1000,
            "owner",
            "secret.test",
            "settings",
            "cfg-1",
            "{}",
            r#"{"api_key":"sk-abcdefghijklmnop","phone":"13812345678"}"#,
            "{}",
            false,
        )
        .unwrap();
        assert!(!ev.after_json.contains("sk-abcdefghijklmnop"));
        assert!(ev.after_json.contains("[REDACTED]"));
        assert!(ev.after_json.contains("138****5678"));

        assert!(conn.execute("UPDATE audit_events SET actor = 'mallory'", []).is_err());
        assert!(conn.execute("DELETE FROM audit_events", []).is_err());
        assert!(verify_audit_chain(&conn).unwrap().ok);

        let l1 = record_entity_link(&conn, "wechat_msg", "m1", "agent_task", "t1", "triggered", 1000).unwrap();
        let l2 = record_entity_link(&conn, "wechat_msg", "m1", "agent_task", "t1", "triggered", 1001).unwrap();
        assert_eq!(l1.id, l2.id);
        record_entity_link(&conn, "agent_task", "t1", "proactive_item", "p1", "produced", 1002).unwrap();
        let lineage = get_entity_lineage(&conn, "agent_task", "t1").unwrap();
        assert_eq!(lineage.len(), 2);
    }

    #[test]
    fn test_humanizer_followup_draft_counters_alerts_and_agenda() {
        let conn = setup_mem_db();
        let scrubbed = humanize_reply_draft(
            "【建议回复】\n好的，没问题！当然可以，报价是 $1,250.50，文件见 report_2026.pdf，链接 https://example.com/a,b，2026-12-30 截关。希望这对您有帮助！",
            true,
        );
        assert!(!scrubbed.contains("【建议回复】"));
        assert!(!scrubbed.contains("好的，没问题"));
        assert!(!scrubbed.contains("希望这对您有帮助"));
        assert!(scrubbed.contains("$1,250.50"));
        assert!(scrubbed.contains("report_2026.pdf"));
        assert!(scrubbed.contains("https://example.com/a,b"));
        assert!(scrubbed.contains("2026-12-30"));

        let en_scrubbed = humanize_reply_draft(
            "Certainly! I'd be happy to help. Your price is USD 42.00 on 2026-12-31. Please let me know if you have any questions.",
            false,
        );
        assert!(!en_scrubbed.to_lowercase().contains("certainly"));
        assert!(!en_scrubbed.to_lowercase().contains("hope this helps"));
        assert!(en_scrubbed.contains("USD 42.00"));

        // Follow-up draft strictly read-only & requires whitelist
        let day_start = local_day_bounds_ts(NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(), Some(0)).0;
        conn.execute(
            "INSERT INTO sessions(session_id, title, whitelisted, blacklisted, circle, agent_paused_until)
             VALUES ('s-ok', '客户A', 1, 0, 'customer_delivery', NULL),
                    ('s-no', '未白名单', 0, 0, 'customer_delivery', NULL),
                    ('s-fam', '家人群', 1, 0, 'family_inner', NULL),
                    ('s-paused', '暂停群', 1, 0, 'customer_delivery', ?1)",
            params![day_start + 99_999],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages(message_id, session_id, sender_id, sender_name, timestamp, display_text)
             VALUES ('m1', 's-ok', 'peer1', '张总', ?1, '请确认周五报价单')",
            params![day_start + 3600],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO memory_profiles(memory_id, title, summary, circle, linked_session_ids_json, pinned, updated_ts)
             VALUES ('mem-1', '张总', '北美五金采购负责人', 'customer_delivery', '[\"s-ok\"]', 1, ?1),
                    ('mem-fam', '家人', '私密', 'family_inner', '[\"s-fam\"]', 0, ?1)",
            params![day_start + 100],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO proactive_items(item_id, dedup_key, circle, priority, status, title, due_at_ts)
             VALUES ('p1', 'company-run:1', 'customer_delivery', 'p0_urgent', 'pending', '客户评审', ?1),
                    ('p2', 'cloud-approval:1', 'prospect_followup', 'p1_important', 'notified', '审批', NULL),
                    ('p3', 'decision-ledger:1', 'customer_delivery', 'p1_important', 'snoozed', '决策', NULL),
                    ('pf', 'fam:1', 'family_inner', 'p0_urgent', 'pending', '家人提醒', NULL)",
            params![day_start + 10 * 3600],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO agent_tasks(task_id, status) VALUES ('t1','proposed'),('t2','running'),('t3','needs_confirmation')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message_spans(span_id, channel_id) VALUES ('sp1', 'ch-inbox-triage')",
            [],
        )
        .unwrap();

        assert!(generate_followup_draft(&conn, "s-no", false, true, day_start + 5000).is_err());
        let (draft, sources, kind) =
            generate_followup_draft(&conn, "s-ok", true, true, day_start + 5000).unwrap();
        assert_eq!(kind, "followup_grounded");
        assert!(sources.iter().any(|s| s == "message:m1"));
        assert!(sources.iter().any(|s| s == "memory:mem-1"));
        assert!(!draft.is_empty());
        // Red Line #1: message count strictly unchanged!
        let msg_count: i64 = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
        assert_eq!(msg_count, 1);

        let stored_draft = get_session_draft(&conn, "s-ok").unwrap().unwrap();
        assert_eq!(stored_draft.draft_text, draft);
        clear_session_draft(&conn, "s-ok").unwrap();
        assert!(get_session_draft(&conn, "s-ok").unwrap().is_none());

        let counters = compute_unified_counters(&conn, day_start + 7200, false).unwrap();
        assert_eq!(counters.proactive_p0, 1);
        assert_eq!(counters.proactive_actionable, 3);
        assert_eq!(counters.proactive_family_local, 0);
        assert_eq!(counters.proactive_company, 1);
        assert_eq!(counters.proactive_cloud, 1);
        assert_eq!(counters.proactive_ledger, 1);
        assert_eq!(counters.tasks_proposed, 1);
        assert_eq!(counters.tasks_running, 1);
        assert_eq!(counters.tasks_needs_confirmation, 1);
        assert_eq!(counters.awaiting_reply_sessions, 1);
        assert_eq!(counters.paused_sessions, 1);
        assert_eq!(counters.triage_inbox_spans, 1);
        assert_eq!(counters.memory_profiles, 1);

        let counters_fam = compute_unified_counters(&conn, day_start + 7200, true).unwrap();
        assert_eq!(counters_fam.proactive_family_local, 1);
        assert_eq!(counters_fam.proactive_actionable, 4);
        assert_eq!(counters_fam.memory_profiles, 2);

        record_mobile_alert(&conn, "s-ok", "p1", 1000).unwrap();
        record_mobile_alert(&conn, "s-ok", "p2", 2000).unwrap();
        assert_eq!(count_recent_mobile_alerts(&conn, 1500).unwrap(), 1);
        assert_eq!(count_recent_mobile_alerts(&conn, 1000).unwrap(), 2);

        let slots = query_agenda_availability(&conn, "2026-12-10", 60, "09:00", "12:00", Some(0)).unwrap();
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].label, "09:00-10:00");
        assert_eq!(slots[1].label, "10:30-12:00");
        let conflicts = query_agenda_conflicts(&conn, day_start + 10 * 3600 + 600, 30).unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].id, "p1");
    }

    #[test]
    fn test_snapshot_filename_validation_vacuum_into_and_retention() {
        assert!(is_valid_snapshot_filename("before-hygiene-20261224T033500Z.db"));
        assert!(is_valid_snapshot_filename("before-manual-20261224T033500Z-012.db"));
        assert!(!is_valid_snapshot_filename("../before-manual-20261224T033500Z.db"));
        assert!(!is_valid_snapshot_filename("before-evil-20261224T033500Z.db"));
        assert!(!is_valid_snapshot_filename("before-manual-20261224T033500Z.db.bak"));

        let dir = std::env::temp_dir().join(format!(
            "weslack-ops-snap-{}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("weslack.db");
        let conn = Connection::open(&db_path).unwrap();
        init_ops_schema(&conn).unwrap();

        for i in 0..12 {
            let info = create_atomic_snapshot(&conn, &db_path, if i % 2 == 0 { "manual" } else { "hygiene" }).unwrap();
            assert!(info.integrity_ok);
            assert!(info.bytes > 0);
            assert!(is_valid_snapshot_filename(&info.filename));
        }

        let snap_dir = dir.join(".weslack-snapshots");
        let kept = fs::read_dir(&snap_dir)
            .unwrap()
            .flatten()
            .filter(|e| is_valid_snapshot_filename(&e.file_name().to_string_lossy()))
            .count();
        assert_eq!(kept, 10);

        let _ = fs::remove_dir_all(&dir);
    }
}
