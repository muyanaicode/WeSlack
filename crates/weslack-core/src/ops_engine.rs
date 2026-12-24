//! 运营与治理引擎（承诺台账 / 哈希链审计 / 实体因果图 / 统一计数 / 会话草稿 / 去味拟复 / 原子快照 / 日程空档）。
//! 自包含依赖：`rusqlite`、`chrono`、`regex`、`sha2`、`serde`、`serde_json`，不触达网络。

use crate::error::{Result, WeSlackError};
use crate::models::CircleTier;
use crate::security::{ensure_secure_data_dir, redact_sensitive_for_llm};
use crate::temporal::{
    compute_free_slots, find_schedule_conflicts, local_day_bounds_ts, ScheduleConflictItem,
    ScheduleSlot,
};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use regex::Regex;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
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
            ON mobile_alert_log(sent_at_ts DESC);",
    )?;
    Ok(())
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

fn load_owner_identities_from_conn(conn: &Connection) -> HashSet<String> {
    let mut set = HashSet::new();
    for fixed in ["self", "me", "我", "本人"] {
        set.insert(fixed.to_string());
    }
    if !table_exists(conn, "engine_meta") {
        return set;
    }
    if let Ok(Some(raw)) = conn
        .query_row(
            "SELECT val FROM engine_meta WHERE key = 'app_settings'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
    {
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
    if let Ok(Some(raw)) = conn
        .query_row(
            "SELECT val FROM engine_meta WHERE key = 'agent_persona'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
    {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(name) = val.get("owner_name").and_then(|v| v.as_str()) {
                let clean = name.trim().to_ascii_lowercase();
                if !clean.is_empty() && clean != "我" && clean != "主理人" {
                    set.insert(clean);
                }
            }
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
        let open_base = "status IN ('pending', 'notified', 'snoozed')";
        c.proactive_actionable = count_query_i64(
            conn,
            &format!("SELECT COUNT(*) FROM proactive_items WHERE {}{}", open_base, fam_filter),
            &[],
        );
        c.proactive_p0 = count_query_i64(
            conn,
            &format!(
                "SELECT COUNT(*) FROM proactive_items WHERE {} AND priority = 'p0_urgent'{}",
                open_base, fam_filter
            ),
            &[],
        );
        if include_family_local {
            c.proactive_family_local = count_query_i64(
                conn,
                &format!(
                    "SELECT COUNT(*) FROM proactive_items WHERE {} AND circle = 'family_inner'",
                    open_base
                ),
                &[],
            );
        }
        c.proactive_company = count_query_i64(
            conn,
            &format!(
                "SELECT COUNT(*) FROM proactive_items WHERE {} AND dedup_key LIKE 'company-run:%'{}",
                open_base, fam_filter
            ),
            &[],
        );
        c.proactive_cloud = count_query_i64(
            conn,
            &format!(
                "SELECT COUNT(*) FROM proactive_items WHERE {} AND dedup_key LIKE 'cloud-approval:%'{}",
                open_base, fam_filter
            ),
            &[],
        );
        c.proactive_ledger = count_query_i64(
            conn,
            &format!(
                "SELECT COUNT(*) FROM proactive_items WHERE {} AND dedup_key LIKE 'decision-ledger:%'{}",
                open_base, fam_filter
            ),
            &[],
        );
    }

    if table_exists(conn, "agent_tasks") {
        c.tasks_proposed = count_query_i64(
            conn,
            "SELECT COUNT(*) FROM agent_tasks WHERE status = 'proposed'",
            &[],
        );
        c.tasks_running = count_query_i64(
            conn,
            "SELECT COUNT(*) FROM agent_tasks WHERE status = 'running'",
            &[],
        );
        c.tasks_needs_confirmation = count_query_i64(
            conn,
            "SELECT COUNT(*) FROM agent_tasks WHERE status = 'needs_confirmation'",
            &[],
        );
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
                " AND circle != 'family_inner'"
            } else {
                ""
            };
            let paused_filter = if has_paused_col {
                " AND (agent_paused_until IS NULL OR agent_paused_until <= ?1)"
            } else {
                ""
            };
            let sql = format!(
                "SELECT session_id FROM sessions WHERE whitelisted = 1 AND blacklisted = 0{}{}",
                circle_filter, paused_filter
            );
            let mut session_ids = Vec::new();
            if let Ok(mut stmt) = conn.prepare(&sql) {
                fn row_string0(r: &rusqlite::Row<'_>) -> rusqlite::Result<String> {
                    r.get(0)
                }
                let iter_res = if has_paused_col {
                    stmt.query_map(params![now_ts], row_string0)
                } else {
                    stmt.query_map([], row_string0)
                };
                if let Ok(rows) = iter_res {
                    for sid in rows.flatten() {
                        session_ids.push(sid);
                    }
                }
            }
            let mut awaiting = 0usize;
            for sid in session_ids {
                if let Ok(Some((sender_id, sender_name))) = conn
                    .query_row(
                        "SELECT sender_id, sender_name FROM messages
                         WHERE session_id = ?1
                         ORDER BY timestamp DESC, message_id DESC LIMIT 1",
                        params![sid],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                    )
                    .optional()
                {
                    let sid_l = sender_id.trim().to_ascii_lowercase();
                    let sname_l = sender_name.trim().to_ascii_lowercase();
                    if !owners.contains(&sid_l) && !owners.contains(&sname_l) {
                        awaiting += 1;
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

/// 严格只读生成会话跟进草稿（红线 #1：绝不写入 `messages` 或外发）；依据生效约定、记忆档案与最近对方消息主题拟复。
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
    let session_opt: Option<(String, i64, i64)> = conn
        .query_row(
            "SELECT title, whitelisted, blacklisted FROM sessions WHERE session_id = ?1",
            params![sid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let (_title, whitelisted, blacklisted) = session_opt
        .ok_or_else(|| WeSlackError::SessionNotWhitelisted(sid.to_string()))?;
    if whitelisted == 0 || blacklisted != 0 {
        return Err(WeSlackError::SessionNotWhitelisted(sid.to_string()));
    }

    let mut sources: Vec<String> = Vec::new();
    let mut commitment_hint: Option<String> = None;
    if table_exists(conn, "commitments") {
        let active = list_commitments(conn, None, Some(sid), Some("active"), true)?;
        if let Some(first) = active.first() {
            commitment_hint = Some(truncate_chars(&first.text, 60));
            sources.push(format!("commitment:{}", first.commitment_id));
        }
    }

    let mut memory_hint: Option<String> = None;
    if table_exists(conn, "memory_profiles") {
        let pattern = format!("%\"{}\"%", sid);
        if let Ok(Some((mid, mtitle, msummary))) = conn
            .query_row(
                "SELECT memory_id, title, summary FROM memory_profiles
                 WHERE linked_session_ids_json LIKE ?1
                 ORDER BY pinned DESC, updated_ts DESC LIMIT 1",
                params![pattern],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()
        {
            sources.push(format!("memory:{}", mid));
            let label = if !msummary.trim().is_empty() {
                truncate_chars(&msummary, 40)
            } else {
                truncate_chars(&mtitle, 30)
            };
            if !label.is_empty() {
                memory_hint = Some(label);
            }
        }
    }

    let mut peer_topic: Option<String> = None;
    if table_exists(conn, "messages") {
        let owners = load_owner_identities_from_conn(conn);
        let mut stmt = conn.prepare(
            "SELECT message_id, sender_id, sender_name, display_text
             FROM messages
             WHERE session_id = ?1
             ORDER BY timestamp DESC, message_id DESC
             LIMIT 12",
        )?;
        let rows = stmt.query_map(params![sid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for row in rows.flatten() {
            let (msg_id, sender_id, sender_name, display_text) = row;
            let sid_l = sender_id.trim().to_ascii_lowercase();
            let sname_l = sender_name.trim().to_ascii_lowercase();
            if owners.contains(&sid_l) || owners.contains(&sname_l) {
                continue;
            }
            let clean = display_text.trim();
            if clean.chars().count() >= 2 {
                peer_topic = Some(truncate_chars(clean, 48));
                sources.push(format!("message:{}", msg_id));
                break;
            }
        }
    }

    let raw_draft = match (commitment_hint, peer_topic, memory_hint) {
        (Some(cmt), Some(topic), _) => format!("跟你同步一下，关于「{}」这边按「{}」推进，你看下有没有调整？", topic, cmt),
        (Some(cmt), None, Some(mem)) => format!("刚看了下{}这边进度，咱们约定的是「{}」，有需要我先配合的随时说。", mem, cmt),
        (Some(cmt), None, None) => format!("跟你跟进一下咱们之前定好的「{}」，目前进展怎么样，方便时回我一声。", cmt),
        (None, Some(topic), Some(mem)) => format!("上次你提到「{}」（{}），我这边整理好了，你看今天方便确认一下吗？", topic, mem),
        (None, Some(topic), None) => format!("上次你提到的「{}」，这边给你跟进下，现在方便继续往下推进吗？", topic),
        (None, None, Some(mem)) => format!("跟进一下{}这边的进展，有新的节点或需要我配合的地方直接说。", mem),
        (None, None, None) => "这边跟你同步下近况，有需要我协助推进的事项随时发我。".to_string(),
    };

    let draft = humanize_reply_draft(&raw_draft, uses_space_clauses);
    let source_kind = "followup_grounded".to_string();
    if save && table_exists(conn, "session_drafts") {
        save_session_draft(conn, sid, &draft, &source_kind, now_ts)?;
    }

    Ok((draft, sources, source_kind))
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
