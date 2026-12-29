//! 证据驱动有界多轮推理器、360° 实体历程（否定词守护意图扫描 + 轮次停滞检测）与日历对齐周期对比。
//!
//! - 强类型只读工具集 `ToolId`，内置 `max_rounds (1..=3)` / `max_tool_calls (14)` / `timeout_ms (28_000)` 与调用签名防死循环守卫；
//! - 输出严格区分五层认知：`found / calculated / inferred / hypotheses / missing` 与精确消息引用 `MsgCitation`；
//! - `format_report_for_untrusted_llm` 强制经 `untrusted_context::wrap_untrusted_context` 隔离全部外部证据片段；
//! - 全链路执行白名单（`whitelisted = 1 AND blacklisted = 0`）与 `FamilyInner` 隐私硬闸。

use crate::error::Result;
use crate::intel_graph::graph_neighbors;
use crate::session_focus::ConversationFocus;
use crate::storage::HybridStore;
use crate::untrusted_context::wrap_untrusted_context;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone};
use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ToolId {
    SearchMessages,
    RecentSessions,
    MemoryProfiles,
    GraphNeighbors,
    EntityJourney,
    PeriodCompare,
    Commitments,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReasonBudget {
    pub max_rounds: u8,
    pub max_steps_per_round: usize,
    pub max_tool_calls: usize,
    pub timeout_ms: u64,
}

impl Default for ReasonBudget {
    fn default() -> Self {
        Self {
            max_rounds: 3,
            max_steps_per_round: 8,
            max_tool_calls: 14,
            timeout_ms: 28_000,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EvidenceLayers {
    pub found: Vec<String>,
    pub calculated: Vec<String>,
    pub inferred: Vec<String>,
    pub hypotheses: Vec<String>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MsgCitation {
    pub session_id: String,
    pub session_title: String,
    pub message_id: String,
    pub sender_name: String,
    pub timestamp: i64,
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceReport {
    pub query: String,
    pub effective_query: String,
    pub answer: String,
    pub layers: EvidenceLayers,
    pub citations: Vec<MsgCitation>,
    pub tools_used: Vec<ToolId>,
    pub rounds: u8,
    pub elapsed_ms: u64,
    pub stopped_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JourneyEventItem {
    pub kind: String,
    pub timestamp: i64,
    pub row_order: i64,
    pub source_id: String,
    pub session_id: String,
    pub title: String,
    pub detail: String,
    pub actor: String,
    pub is_owner: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JourneyStallItem {
    pub kind: String,
    pub severity: String,
    pub since_ts: i64,
    pub message_id: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SampledResponseStat {
    pub sample_size: usize,
    pub avg_minutes: f64,
    pub reliable: bool,
    pub caveat: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityJourneyReport {
    pub resolved_entity: Value,
    pub events: Vec<JourneyEventItem>,
    pub stalls: Vec<JourneyStallItem>,
    pub response_stats: Option<SampledResponseStat>,
    pub intent_hits: Vec<Value>,
    pub missing: Vec<String>,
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

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |r| r.get(0),
    )?;
    Ok(count > 0)
}

fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info(\"{}\")", table.replace('"', ""));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    for row in rows {
        cols.insert(row?);
    }
    Ok(cols)
}

fn escape_like(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn local_dt_from_ts(ts: i64) -> DateTime<Local> {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Local::now)
}

fn local_day_start_ts(date: NaiveDate) -> i64 {
    let naive = date.and_time(NaiveTime::MIN);
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp())
        .unwrap_or(0)
}

fn load_owner_identities_sql(conn: &Connection) -> Result<HashSet<String>> {
    let mut owners = HashSet::new();
    for fixed in ["self", "me", "我", "本人"] {
        owners.insert(fixed.to_string());
    }
    if table_exists(conn, "engine_meta")? {
        let mut stmt = conn.prepare(
            "SELECT val FROM engine_meta WHERE key IN ('app_settings', 'personal_agent_persona_v1')",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for row in rows {
            if let Ok(val) = serde_json::from_str::<Value>(&row?) {
                if let Some(arr) = val.get("current_user_aliases").and_then(Value::as_array) {
                    for alias in arr.iter().filter_map(Value::as_str) {
                        let clean = alias.trim().trim_start_matches('@').trim().to_lowercase();
                        if !clean.is_empty() && !matches!(clean.as_str(), "负责人" | "业务跟单") {
                            owners.insert(clean);
                        }
                    }
                }
                if let Some(name) = val.get("owner_name").and_then(Value::as_str) {
                    let clean = name.trim().to_lowercase();
                    if !clean.is_empty() && clean != "我" && clean != "主理人" {
                        owners.insert(clean);
                    }
                }
            }
        }
    }
    Ok(owners)
}

fn is_owner_actor(sender_id: &str, sender_name: &str, owners: &HashSet<String>) -> bool {
    let sid = sender_id.trim().to_lowercase();
    let sname = sender_name.trim().to_lowercase();
    (!sid.is_empty() && owners.contains(&sid)) || (!sname.is_empty() && owners.contains(&sname))
}

pub fn has_chinese_negation_before(text: &str, match_byte_start: usize) -> bool {
    let prefix = text.get(..match_byte_start).unwrap_or("");
    let tail: String = prefix
        .chars()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    const NEGATIONS: &[&str] = &[
        "不用", "别", "先不", "暂时不", "暂不", "取消", "已搞定", "不需要", "无需", "算了", "不用了",
    ];
    NEGATIONS.iter().any(|neg| tail.contains(neg))
}

pub fn scan_negation_guarded_intents(text: &str) -> Vec<(&'static str, String)> {
    static PATTERNS: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        let specs = [
            ("quote_request", r"(?:报价单|报价|单价|预算|多少钱|怎么收费)"),
            ("deadline_request", r"(?:尽快|今天内|下班前|周五前|本周前|明天前|加急|催一下)"),
            ("meeting_schedule", r"(?:约个|开会|见面|电话沟通|看房|演示|复盘会)"),
            ("delivery_issue", r"(?:延期|报错|出错|投诉|返工|缺货|卡住)"),
        ];
        specs
            .iter()
            .filter_map(|(k, p)| Regex::new(p).ok().map(|re| (*k, re)))
            .collect()
    });
    let mut hits = Vec::new();
    for (kind, re) in patterns {
        for m in re.find_iter(text) {
            if has_chinese_negation_before(text, m.start()) {
                continue;
            }
            hits.push((*kind, m.as_str().to_string()));
            break;
        }
    }
    hits
}

/// 跨人物/事项记忆、白名单会话与虚拟频道执行实体消歧。
pub fn resolve_entity(conn: &Connection, name: &str, include_family: bool) -> Result<Value> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(json!({
            "query": "",
            "status": "unknown",
            "candidates": [],
            "selected": null
        }));
    }
    let pattern = format!("%{}%", escape_like(&trimmed.to_lowercase()));
    let mut candidates: Vec<Value> = Vec::new();

    if table_exists(conn, "memory_profiles")? {
        let fam_clause = if include_family {
            "1 = 1"
        } else {
            "circle != 'family_inner'"
        };
        let sql = format!(
            "SELECT memory_id, kind, title, subtitle, circle, linked_session_ids_json
             FROM memory_profiles
             WHERE ({fam_clause}) AND LOWER(title) LIKE ?1 ESCAPE '\\'
             ORDER BY pinned DESC, updated_ts DESC
             LIMIT 8"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![pattern], |r| {
            let sids_raw: String = r.get(5)?;
            let sids: Vec<String> = serde_json::from_str(&sids_raw).unwrap_or_default();
            Ok(json!({
                "type": r.get::<_, String>(1)?,
                "id": r.get::<_, String>(0)?,
                "label": r.get::<_, String>(2)?,
                "subtitle": r.get::<_, String>(3)?,
                "circle": r.get::<_, String>(4)?,
                "session_ids": sids,
                "source": "memory_profiles"
            }))
        })?;
        for row in rows {
            candidates.push(row?);
        }
    }

    if table_exists(conn, "sessions")? {
        let fam_clause = if include_family {
            "1 = 1"
        } else {
            "circle != 'family_inner'"
        };
        let sql = format!(
            "SELECT session_id, title, is_group, circle
             FROM sessions
             WHERE whitelisted = 1 AND blacklisted = 0 AND ({fam_clause})
               AND LOWER(title) LIKE ?1 ESCAPE '\\'
             ORDER BY last_active_ts DESC
             LIMIT 8"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![pattern], |r| {
            let sid: String = r.get(0)?;
            Ok(json!({
                "type": "session",
                "id": sid.clone(),
                "label": r.get::<_, String>(1)?,
                "is_group": r.get::<_, i64>(2)? != 0,
                "circle": r.get::<_, String>(3)?,
                "session_ids": [sid],
                "source": "sessions"
            }))
        })?;
        for row in rows {
            candidates.push(row?);
        }
    }

    if table_exists(conn, "virtual_channels")? {
        let fam_clause = if include_family {
            "1 = 1"
        } else {
            "circle != 'family_inner' AND kind != 'family_private'"
        };
        let sql = format!(
            "SELECT channel_id, display_name, kind, circle
             FROM virtual_channels
             WHERE archived = 0 AND ({fam_clause})
               AND LOWER(display_name) LIKE ?1 ESCAPE '\\'
             LIMIT 6"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![pattern], |r| {
            Ok(json!({
                "type": "channel",
                "id": r.get::<_, String>(0)?,
                "label": r.get::<_, String>(1)?,
                "channel_kind": r.get::<_, String>(2)?,
                "circle": r.get::<_, String>(3)?,
                "session_ids": [],
                "source": "virtual_channels"
            }))
        })?;
        for row in rows {
            candidates.push(row?);
        }
    }

    let exact_matches: Vec<&Value> = candidates
        .iter()
        .filter(|c| {
            c.get("label")
                .and_then(Value::as_str)
                .map(|l| l.trim().eq_ignore_ascii_case(trimmed))
                .unwrap_or(false)
        })
        .collect();

    let (status, selected) = if candidates.is_empty() {
        ("unknown", Value::Null)
    } else if exact_matches.len() == 1 {
        let st = exact_matches[0]
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("person");
        (st, exact_matches[0].clone())
    } else if exact_matches.len() > 1 {
        ("ambiguous", Value::Null)
    } else if candidates.len() == 1 {
        let st = candidates[0]
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("person");
        (st, candidates[0].clone())
    } else {
        ("ambiguous", Value::Null)
    };

    Ok(json!({
        "query": trimmed,
        "status": status,
        "candidates": candidates,
        "selected": selected
    }))
}

fn load_commitments_rows(
    conn: &Connection,
    session_filter: Option<&HashSet<String>>,
    include_family: bool,
    limit: usize,
) -> Result<(bool, Vec<Value>)> {
    if !table_exists(conn, "commitments")? {
        return Ok((false, Vec::new()));
    }
    let cols = table_columns(conn, "commitments")?;
    let id_col = if cols.contains("commitment_id") {
        "commitment_id"
    } else if cols.contains("id") {
        "id"
    } else {
        return Ok((true, Vec::new()));
    };
    let title_col = if cols.contains("text") {
        "text"
    } else if cols.contains("title") {
        "title"
    } else if cols.contains("summary") {
        "summary"
    } else if cols.contains("content") {
        "content"
    } else {
        id_col
    };
    let sess_expr = if cols.contains("session_id") {
        "COALESCE(c.session_id, '')"
    } else if cols.contains("scope_kind") && cols.contains("scope_id") {
        "CASE WHEN c.scope_kind = 'session' THEN COALESCE(c.scope_id, '') ELSE '' END"
    } else {
        "''"
    };
    let status_expr = if cols.contains("status") {
        "COALESCE(c.status, 'active')"
    } else {
        "'active'"
    };
    let waiting_expr = if cols.contains("waiting_on") {
        "COALESCE(c.waiting_on, 'owner')"
    } else {
        "'owner'"
    };
    let circle_expr = if cols.contains("circle") {
        "COALESCE(c.circle, 'customer_delivery')"
    } else {
        "'customer_delivery'"
    };
    let ts_expr = if cols.contains("due_at_ts") && cols.contains("updated_at_ts") {
        "COALESCE(c.due_at_ts, c.updated_at_ts, c.created_at_ts, 0)"
    } else if cols.contains("due_at_ts") {
        "COALESCE(c.due_at_ts, 0)"
    } else if cols.contains("updated_at_ts") {
        "COALESCE(c.updated_at_ts, 0)"
    } else if cols.contains("created_ts") {
        "COALESCE(c.created_ts, 0)"
    } else if cols.contains("created_at_ts") {
        "COALESCE(c.created_at_ts, 0)"
    } else {
        "0"
    };
    let due_expr = if cols.contains("due_at_ts") {
        "c.due_at_ts"
    } else {
        "NULL"
    };
    let fam_clause = if include_family {
        "1 = 1".to_string()
    } else {
        format!("COALESCE(s.circle, {circle_expr}) != 'family_inner'")
    };
    let sql = format!(
        "SELECT CAST(c.{id_col} AS TEXT) AS cid,
                CAST(c.{title_col} AS TEXT) AS ctitle,
                {sess_expr} AS csid,
                {status_expr} AS cstatus,
                {waiting_expr} AS cwaiting,
                {circle_expr} AS c_circle,
                {ts_expr} AS cts,
                {due_expr} AS cdue,
                COALESCE(s.whitelisted, 0) AS s_wl,
                COALESCE(s.blacklisted, 0) AS s_bl
         FROM commitments c
         LEFT JOIN sessions s ON s.session_id = {sess_expr}
         WHERE ({sess_expr} = '' OR (s.whitelisted = 1 AND s.blacklisted = 0))
           AND ({fam_clause})
         ORDER BY cts DESC
         LIMIT ?1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![limit.clamp(1, 200) as i64], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, Option<i64>>(7)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (cid, title, sid, status, waiting_on, circle, ts, due_at_ts) = row?;
        if let Some(filter) = session_filter {
            if !sid.is_empty() && !filter.contains(&sid) {
                continue;
            }
            if sid.is_empty() {
                continue;
            }
        }
        out.push(json!({
            "id": cid,
            "title": title,
            "session_id": sid,
            "status": status,
            "waiting_on": waiting_on,
            "circle": circle,
            "timestamp": ts,
            "due_at_ts": due_at_ts
        }));
    }
    Ok((true, out))
}

/// 构建统一 360° 人物/事项时间线（含否定词守护意图扫描与 `(timestamp, rowid)` 停滞检测）。
pub fn build_entity_journey(
    conn: &Connection,
    memory_id: Option<&str>,
    session_id: Option<&str>,
    query: Option<&str>,
    include_family: bool,
) -> Result<EntityJourneyReport> {
    let mut missing = Vec::new();
    let mut target_sessions: HashSet<String> = HashSet::new();
    let mut entity_title = String::new();
    let resolved_entity = if let Some(mid) = memory_id.map(str::trim).filter(|s| !s.is_empty()) {
        if table_exists(conn, "memory_profiles")? {
            let fam_clause = if include_family {
                "1 = 1"
            } else {
                "circle != 'family_inner'"
            };
            let sql = format!(
                "SELECT memory_id, kind, title, circle, linked_session_ids_json
                 FROM memory_profiles
                 WHERE memory_id = ?1 AND ({fam_clause})"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query_map(params![mid], |r| {
                let sids_raw: String = r.get(4)?;
                let sids: Vec<String> = serde_json::from_str(&sids_raw).unwrap_or_default();
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    sids,
                ))
            })?;
            if let Some(row) = rows.next() {
                let (id, kind, title, circle, sids) = row?;
                entity_title = title.clone();
                for sid in &sids {
                    target_sessions.insert(sid.clone());
                }
                json!({ "status": kind, "id": id, "label": title, "circle": circle, "session_ids": sids })
            } else {
                missing.push(format!("未找到可见的长期记忆档案：{mid}"));
                json!({ "status": "unknown", "id": mid })
            }
        } else {
            missing.push("memory_profiles 表不存在".to_string());
            json!({ "status": "unknown", "id": mid })
        }
    } else if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        target_sessions.insert(sid.to_string());
        if table_exists(conn, "sessions")? {
            let fam_clause = if include_family {
                "1 = 1"
            } else {
                "circle != 'family_inner'"
            };
            let sql = format!(
                "SELECT session_id, title, circle FROM sessions
                 WHERE session_id = ?1 AND whitelisted = 1 AND blacklisted = 0 AND ({fam_clause})"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query_map(params![sid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            if let Some(row) = rows.next() {
                let (id, title, circle) = row?;
                entity_title = title.clone();
                json!({ "status": "session", "id": id.clone(), "label": title, "circle": circle, "session_ids": [id] })
            } else {
                target_sessions.clear();
                missing.push(format!("会话 {sid} 未授权白名单或受隐私锁保护"));
                json!({ "status": "unknown", "id": sid })
            }
        } else {
            target_sessions.clear();
            json!({ "status": "unknown", "id": sid })
        }
    } else if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let resolved = resolve_entity(conn, q, include_family)?;
        if let Some(lbl) = resolved.pointer("/selected/label").and_then(Value::as_str) {
            entity_title = lbl.to_string();
        }
        if let Some(arr) = resolved.pointer("/selected/session_ids").and_then(Value::as_array) {
            for sid in arr.iter().filter_map(Value::as_str) {
                target_sessions.insert(sid.to_string());
            }
        }
        resolved
    } else {
        missing.push("缺少 memory_id、session_id 或 query 参数".to_string());
        json!({ "status": "unknown" })
    };

    // 强制校验 target_sessions 均为白名单且符合 include_family
    let mut verified_sessions: HashSet<String> = HashSet::new();
    let mut session_titles: BTreeMap<String, String> = BTreeMap::new();
    if table_exists(conn, "sessions")? {
        for sid in &target_sessions {
            let fam_clause = if include_family {
                "1 = 1"
            } else {
                "circle != 'family_inner'"
            };
            let sql = format!(
                "SELECT title FROM sessions WHERE session_id = ?1 AND whitelisted = 1 AND blacklisted = 0 AND ({fam_clause})"
            );
            let title: Option<String> = conn
                .query_row(&sql, params![sid], |r| r.get(0))
                .ok();
            if let Some(t) = title {
                verified_sessions.insert(sid.clone());
                session_titles.insert(sid.clone(), t);
            }
        }
    }

    let owners = load_owner_identities_sql(conn)?;
    let mut events: Vec<JourneyEventItem> = Vec::new();
    let mut stalls: Vec<JourneyStallItem> = Vec::new();
    let mut intent_hits: Vec<Value> = Vec::new();
    let mut response_gaps_minutes: Vec<f64> = Vec::new();

    // 1. Messages + (timestamp, rowid) turn-order stall detector + negation-guarded intent scan
    if table_exists(conn, "messages")? && !verified_sessions.is_empty() {
        for sid in &verified_sessions {
            let mut stmt = conn.prepare(
                "SELECT rowid, message_id, sender_id, sender_name, timestamp, display_text
                 FROM messages
                 WHERE session_id = ?1
                 ORDER BY timestamp ASC, rowid ASC
                 LIMIT 200",
            )?;
            let rows = stmt.query_map(params![sid], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?;
            let mut session_msgs = Vec::new();
            for row in rows {
                session_msgs.push(row?);
            }

            let mut last_open_inbound: Option<(i64, i64, String, String, String)> = None;
            for (rowid, mid, sender_id, sender_name, ts, text) in &session_msgs {
                let is_owner = is_owner_actor(sender_id, sender_name, &owners);
                events.push(JourneyEventItem {
                    kind: "message".to_string(),
                    timestamp: *ts,
                    row_order: *rowid,
                    source_id: mid.clone(),
                    session_id: sid.clone(),
                    title: if is_owner {
                        "我方回复".to_string()
                    } else {
                        format!("{sender_name} 来信")
                    },
                    detail: truncate_chars(text, 140),
                    actor: sender_name.clone(),
                    is_owner,
                });

                if !is_owner {
                    let intents = scan_negation_guarded_intents(text);
                    let asks_question = text.contains('？') || text.contains('?');
                    if !intents.is_empty() {
                        for (ikind, phrase) in &intents {
                            intent_hits.push(json!({
                                "intent": ikind,
                                "matched": phrase,
                                "message_id": mid,
                                "session_id": sid,
                                "timestamp": ts,
                                "excerpt": truncate_chars(text, 96)
                            }));
                        }
                    }
                    if !intents.is_empty() || asks_question {
                        let later_owner = session_msgs.iter().find(|(r2, _, s2, n2, t2, _)| {
                            (*t2, *r2) > (*ts, *rowid) && is_owner_actor(s2, n2, &owners)
                        });
                        if let Some((_, _, _, _, reply_ts, _)) = later_owner {
                            let gap_mins = ((*reply_ts - *ts).max(0) as f64) / 60.0;
                            if gap_mins <= 14.0 * 24.0 * 60.0 {
                                response_gaps_minutes.push(gap_mins);
                            }
                            last_open_inbound = None;
                        } else {
                            last_open_inbound = Some((
                                *ts,
                                *rowid,
                                mid.clone(),
                                sender_name.clone(),
                                text.clone(),
                            ));
                        }
                    }
                }
            }

            if let Some((since_ts, _, mid, sender, text)) = last_open_inbound {
                stalls.push(JourneyStallItem {
                    kind: "no_owner_reply_after_inbound".to_string(),
                    severity: "high".to_string(),
                    since_ts,
                    message_id: mid,
                    summary: format!(
                        "{sender} 提出明确需求/问题后暂未看到后续我方回复：{}",
                        truncate_chars(&text, 72)
                    ),
                });
            }
        }
    }

    // 2. Todos
    if table_exists(conn, "todos")? && !verified_sessions.is_empty() {
        for sid in &verified_sessions {
            let mut stmt = conn.prepare(
                "SELECT todo_id, title, owner_name, completed, created_at, source_excerpt
                 FROM todos WHERE session_id = ?1 ORDER BY created_at ASC LIMIT 80",
            )?;
            let rows = stmt.query_map(params![sid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?;
            for row in rows {
                let (tid, title, owner, done, ts, excerpt) = row?;
                events.push(JourneyEventItem {
                    kind: if done { "todo_done".into() } else { "todo_open".into() },
                    timestamp: ts,
                    row_order: 0,
                    source_id: tid,
                    session_id: sid.clone(),
                    title,
                    detail: truncate_chars(&excerpt, 100),
                    actor: owner,
                    is_owner: false,
                });
            }
        }
    }

    // 3. Proactive items
    if table_exists(conn, "proactive_items")? && !verified_sessions.is_empty() {
        let fam_clause = if include_family {
            "1 = 1"
        } else {
            "circle != 'family_inner'"
        };
        for sid in &verified_sessions {
            let sql = format!(
                "SELECT item_id, title, summary, status, created_at_ts
                 FROM proactive_items WHERE session_id = ?1 AND ({fam_clause})
                 ORDER BY created_at_ts ASC LIMIT 60"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![sid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (iid, title, summary, status, ts) = row?;
                events.push(JourneyEventItem {
                    kind: format!("proactive_{status}"),
                    timestamp: ts,
                    row_order: 0,
                    source_id: iid,
                    session_id: sid.clone(),
                    title,
                    detail: truncate_chars(&summary, 120),
                    actor: "分身".to_string(),
                    is_owner: true,
                });
            }
        }
    }

    // 4. Agent tasks
    if table_exists(conn, "agent_tasks")? && !verified_sessions.is_empty() {
        for sid in &verified_sessions {
            let mut stmt = conn.prepare(
                "SELECT task_id, title, status, trigger_text, created_ts
                 FROM agent_tasks WHERE source_session_id = ?1
                 ORDER BY created_ts ASC LIMIT 40",
            )?;
            let rows = stmt.query_map(params![sid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (tid, title, status, trigger, ts) = row?;
                events.push(JourneyEventItem {
                    kind: format!("agent_task_{status}"),
                    timestamp: ts,
                    row_order: 0,
                    source_id: tid,
                    session_id: sid.clone(),
                    title,
                    detail: truncate_chars(&trigger, 100),
                    actor: "ACP 分身".to_string(),
                    is_owner: true,
                });
            }
        }
    }

    // 5. Analysis entries matched by exact session title or entity label
    if table_exists(conn, "analysis_entries")? {
        let mut match_titles: Vec<String> = session_titles
            .values()
            .filter(|t| !t.trim().is_empty())
            .cloned()
            .collect();
        if !entity_title.trim().is_empty() && !match_titles.iter().any(|t| t == &entity_title) {
            match_titles.push(entity_title.clone());
        }
        if !match_titles.is_empty() {
            let mut stmt = conn.prepare(
                "SELECT id, chat, summary, created_at FROM analysis_entries ORDER BY id DESC LIMIT 100",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (eid, chat, summary, created_at) = row?;
                let matched = match_titles
                    .iter()
                    .any(|t| !chat.trim().is_empty() && (chat.contains(t) || t.contains(chat.trim())));
                if !matched {
                    continue;
                }
                let ts = chrono::DateTime::parse_from_rfc3339(&created_at)
                    .map(|dt| dt.timestamp())
                    .unwrap_or(0);
                events.push(JourneyEventItem {
                    kind: "analysis_entry".to_string(),
                    timestamp: ts,
                    row_order: eid,
                    source_id: format!("entry:{eid}"),
                    session_id: String::new(),
                    title: truncate_chars(&chat, 48),
                    detail: truncate_chars(&summary, 120),
                    actor: "深析台账".to_string(),
                    is_owner: true,
                });
            }
        }
    }

    // 6. Optional commitments table
    let (has_commitments, commitments) = load_commitments_rows(
        conn,
        Some(&verified_sessions),
        include_family,
        60,
    )?;
    if !has_commitments {
        missing.push("commitments 表尚未初始化（承诺节点待 Wave 2B 接入）".to_string());
    } else {
        for c in commitments {
            let cid = c.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let title = c.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            let status = c.get("status").and_then(Value::as_str).unwrap_or("active");
            let waiting_on = c.get("waiting_on").and_then(Value::as_str).unwrap_or("owner");
            let sid = c.get("session_id").and_then(Value::as_str).unwrap_or("").to_string();
            let ts = c.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
            let wait_zh = match waiting_on {
                "counterparty" => "等对方",
                "external" => "等外部",
                _ => "我答应",
            };
            events.push(JourneyEventItem {
                kind: format!("commitment_{status}"),
                timestamp: ts,
                row_order: 0,
                source_id: cid,
                session_id: sid,
                title,
                detail: format!("{wait_zh} · 状态：{status}"),
                actor: "承诺账本".to_string(),
                is_owner: waiting_on == "owner",
            });
        }
    }

    events.sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then_with(|| a.row_order.cmp(&b.row_order)));

    let response_stats = if !response_gaps_minutes.is_empty() {
        let n = response_gaps_minutes.len();
        let avg = (response_gaps_minutes.iter().sum::<f64>() / n as f64 * 10.0).round() / 10.0;
        let reliable = n >= 5;
        let caveat = if reliable {
            None
        } else {
            Some(format!(
                "样本量仅 {n} 轮（< 5），平均响应时间统计仅供参考"
            ))
        };
        Some(SampledResponseStat {
            sample_size: n,
            avg_minutes: avg,
            reliable,
            caveat,
        })
    } else {
        None
    };

    if verified_sessions.is_empty() {
        missing.push("未定位到已授权白名单会话记录".to_string());
    }

    Ok(EntityJourneyReport {
        resolved_entity,
        events,
        stalls,
        response_stats,
        intent_hits,
        missing,
    })
}

fn pct_delta(current: i64, previous: i64) -> (Option<f64>, Option<String>) {
    if previous == 0 {
        (None, Some("上期为零，无法计算环比".to_string()))
    } else {
        let pct = (((current as f64 - previous as f64) / previous as f64) * 1000.0).round() / 10.0;
        (Some(pct), None)
    }
}

fn resolve_period_windows(query: &str, now_ts: i64) -> (String, (i64, i64, String), (i64, i64, String)) {
    let now_dt = local_dt_from_ts(now_ts);
    let today = now_dt.date_naive();
    let lower = query.to_lowercase();

    static LAST_N_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let last_n_re = LAST_N_RE.get_or_init(|| Regex::new(r"(?:近|最近|last\s*)(\d{1,3})\s*(?:天|d|days?)").ok());
    if let Some(cap) = last_n_re.as_ref().and_then(|re| re.captures(&lower)) {
        if let Some(days) = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            let n = days.clamp(1, 180);
            let cur_start = now_ts - n * 86_400;
            let prev_start = cur_start - n * 86_400;
            return (
                format!("近{n}天 vs 前{n}天"),
                (cur_start, now_ts + 1, format!("近{n}天")),
                (prev_start, cur_start, format!("前{n}天")),
            );
        }
    }

    if lower.contains("今天") || lower.contains("昨天") || lower.contains("today") || lower.contains("yesterday") {
        let cur_start = local_day_start_ts(today);
        let cur_end = local_day_start_ts(today + Duration::days(1));
        let prev_start = local_day_start_ts(today - Duration::days(1));
        return (
            "今天 vs 昨天".to_string(),
            (cur_start, cur_end, "今天".to_string()),
            (prev_start, cur_start, "昨天".to_string()),
        );
    }

    if lower.contains("本周") || lower.contains("这周") || lower.contains("上周") || lower.contains("week") {
        let offset = today.weekday().num_days_from_monday() as i64;
        let this_mon = today - Duration::days(offset);
        let next_mon = this_mon + Duration::days(7);
        let last_mon = this_mon - Duration::days(7);
        return (
            "本周 vs 上周".to_string(),
            (local_day_start_ts(this_mon), local_day_start_ts(next_mon), "本周".to_string()),
            (local_day_start_ts(last_mon), local_day_start_ts(this_mon), "上周".to_string()),
        );
    }

    if lower.contains("本月") || lower.contains("这个月") || lower.contains("上月") || lower.contains("上个月") || lower.contains("month") {
        let cur_year = today.year();
        let cur_month = today.month();
        let (prev_year, prev_month) = if cur_month == 1 {
            (cur_year - 1, 12)
        } else {
            (cur_year, cur_month - 1)
        };
        let (next_year, next_month) = if cur_month == 12 {
            (cur_year + 1, 1)
        } else {
            (cur_year, cur_month + 1)
        };
        let cur_start = NaiveDate::from_ymd_opt(cur_year, cur_month, 1).unwrap_or(today);
        let next_start = NaiveDate::from_ymd_opt(next_year, next_month, 1).unwrap_or(today + Duration::days(1));
        let prev_start = NaiveDate::from_ymd_opt(prev_year, prev_month, 1).unwrap_or(today - Duration::days(30));
        return (
            "本月 vs 上月".to_string(),
            (local_day_start_ts(cur_start), local_day_start_ts(next_start), format!("{cur_month}月")),
            (local_day_start_ts(prev_start), local_day_start_ts(cur_start), format!("{prev_month}月")),
        );
    }

    let cur_start = now_ts - 7 * 86_400;
    let prev_start = cur_start - 7 * 86_400;
    (
        "近7天 vs 前7天".to_string(),
        (cur_start, now_ts + 1, "近7天".to_string()),
        (prev_start, cur_start, "前7天".to_string()),
    )
}

fn count_period_metrics(
    conn: &Connection,
    start_ts: i64,
    end_ts: i64,
    include_family: bool,
) -> Result<BTreeMap<&'static str, i64>> {
    let mut metrics = BTreeMap::new();
    let fam_s = if include_family {
        "1 = 1"
    } else {
        "s.circle != 'family_inner'"
    };
    let fam_p = if include_family {
        "1 = 1"
    } else {
        "circle != 'family_inner'"
    };

    let msgs: i64 = if table_exists(conn, "messages")? && table_exists(conn, "sessions")? {
        let sql = format!(
            "SELECT COUNT(1)
             FROM messages m
             INNER JOIN sessions s ON s.session_id = m.session_id
             WHERE s.whitelisted = 1 AND s.blacklisted = 0 AND ({fam_s})
               AND m.timestamp >= ?1 AND m.timestamp < ?2"
        );
        conn.query_row(&sql, params![start_ts, end_ts], |r| r.get(0))?
    } else {
        0
    };
    metrics.insert("messages", msgs);

    let proactive: i64 = if table_exists(conn, "proactive_items")? {
        let sql = format!(
            "SELECT COUNT(1)
             FROM proactive_items
             WHERE ({fam_p}) AND created_at_ts >= ?1 AND created_at_ts < ?2"
        );
        conn.query_row(&sql, params![start_ts, end_ts], |r| r.get(0))?
    } else {
        0
    };
    metrics.insert("proactive_items", proactive);

    let tasks: i64 = if table_exists(conn, "agent_tasks")? && table_exists(conn, "sessions")? {
        let sql = format!(
            "SELECT COUNT(1)
             FROM agent_tasks t
             LEFT JOIN sessions s ON s.session_id = t.source_session_id
             WHERE (t.source_session_id = '' OR (s.whitelisted = 1 AND s.blacklisted = 0 AND ({fam_s})))
               AND t.created_ts >= ?1 AND t.created_ts < ?2"
        );
        conn.query_row(&sql, params![start_ts, end_ts], |r| r.get(0))?
    } else {
        0
    };
    metrics.insert("agent_tasks", tasks);

    let ai_tokens: i64 = if table_exists(conn, "ai_usage_events")? {
        conn.query_row(
            "SELECT COALESCE(SUM(input_tokens + output_tokens), 0)
             FROM ai_usage_events
             WHERE created_at_ts >= ?1 AND created_at_ts < ?2",
            params![start_ts, end_ts],
            |r| r.get(0),
        )?
    } else {
        0
    };
    metrics.insert("ai_tokens", ai_tokens);

    Ok(metrics)
}

/// 日历对齐的跨周期活动对比（零基线诚实返回 `pct: null` + 中文说明）。
pub fn compare_activity_periods_sql(
    conn: &Connection,
    query: &str,
    now_ts: i64,
    include_family: bool,
) -> Result<Value> {
    let (label, (cs, ce, clabel), (ps, pe, plabel)) = resolve_period_windows(query, now_ts);
    let cur = count_period_metrics(conn, cs, ce, include_family)?;
    let prev = count_period_metrics(conn, ps, pe, include_family)?;

    let mut deltas = serde_json::Map::new();
    for key in ["messages", "proactive_items", "agent_tasks", "ai_tokens"] {
        let c = cur.get(key).copied().unwrap_or(0);
        let p = prev.get(key).copied().unwrap_or(0);
        let (pct, note) = pct_delta(c, p);
        deltas.insert(
            key.to_string(),
            json!({
                "current": c,
                "previous": p,
                "delta": c - p,
                "pct": pct,
                "note": note
            }),
        );
    }

    Ok(json!({
        "label": label,
        "current_window": { "label": clabel, "start_ts": cs, "end_ts": ce },
        "previous_window": { "label": plabel, "start_ts": ps, "end_ts": pe },
        "metrics": deltas,
        "include_family": include_family
    }))
}

fn should_call_graph(q: &str) -> bool {
    ["关系", "关联", "谁", "一起", "哪些群", "文件", "图谱", "共同", "跟进"]
        .iter()
        .any(|k| q.contains(k))
}

fn should_call_journey(q: &str) -> bool {
    ["进展", "历程", "时间线", "未回", "没回", "卡住", "停滞", "复盘", "响应", "回复速度", "承诺"]
        .iter()
        .any(|k| q.contains(k))
}

fn should_call_compare(q: &str) -> bool {
    ["对比", "比较", "环比", "同比", "上周", "上月", "昨天", "变多", "变少", "变化", "趋势"]
        .iter()
        .any(|k| q.contains(k))
}

fn should_call_commitments(q: &str) -> bool {
    ["待办", "承诺", "答应", "提醒", "没做", "到期", "欠"].iter().any(|k| q.contains(k))
}

/// 有界多轮只读取证推理（默认 max_rounds<=3, max_tool_calls=14, timeout_ms=28_000）。
pub fn investigate_query(
    store: &HybridStore,
    conn: &Connection,
    query: &str,
    focus: Option<&ConversationFocus>,
    max_rounds: Option<u8>,
    include_family: bool,
) -> Result<EvidenceReport> {
    let started = Instant::now();
    let budget = ReasonBudget {
        max_rounds: max_rounds.unwrap_or(3).clamp(1, 3),
        ..ReasonBudget::default()
    };

    let raw_query = query.trim();
    let mut effective_parts = Vec::new();
    if let Some(f) = focus {
        for ent in &f.entity_ids {
            if !ent.trim().is_empty() && !raw_query.contains(ent.as_str()) {
                effective_parts.push(ent.trim().to_string());
            }
        }
        if let Some(ch) = f.channel_id.as_deref().filter(|s| !s.trim().is_empty()) {
            if !raw_query.contains(ch) {
                effective_parts.push(ch.to_string());
            }
        }
    }
    if !raw_query.is_empty() {
        effective_parts.push(raw_query.to_string());
    }
    let effective_query = effective_parts.join(" ").trim().to_string();
    let now_ts = chrono::Utc::now().timestamp();

    let mut layers = EvidenceLayers::default();
    let mut citations: Vec<MsgCitation> = Vec::new();
    let mut tools_used: Vec<ToolId> = Vec::new();
    let mut seen_sigs: HashSet<String> = HashSet::new();
    let mut seen_citations: HashSet<String> = HashSet::new();
    let mut tool_calls = 0usize;
    let mut rounds_executed = 0u8;
    let mut stopped_reason = "completed".to_string();

    // 记录可见白名单会话集合（用于过滤 hybrid_search 结果，严守 FamilyInner 硬锁）
    let mut allowed_sessions: HashSet<String> = HashSet::new();
    let mut session_count = 0usize;
    let mut top_memory_id: Option<String> = None;
    let mut top_session_id: Option<String> = None;

    // 预构建第 1 轮计划（强类型 ToolId）
    let mut pending_steps: Vec<(ToolId, String)> = vec![
        (ToolId::RecentSessions, "all".to_string()),
        (ToolId::SearchMessages, effective_query.clone()),
        (ToolId::MemoryProfiles, effective_query.clone()),
    ];
    if should_call_graph(&effective_query) || focus.map(|f| !f.entity_ids.is_empty()).unwrap_or(false) {
        pending_steps.push((ToolId::GraphNeighbors, effective_query.clone()));
    }
    if should_call_journey(&effective_query) {
        pending_steps.push((ToolId::EntityJourney, effective_query.clone()));
    }
    if should_call_compare(&effective_query) {
        pending_steps.push((ToolId::PeriodCompare, effective_query.clone()));
    }
    if should_call_commitments(&effective_query) {
        pending_steps.push((ToolId::Commitments, "open".to_string()));
    }

    for round in 1..=budget.max_rounds {
        if pending_steps.is_empty() {
            break;
        }
        rounds_executed = round;
        let round_steps: Vec<(ToolId, String)> = pending_steps
            .drain(..)
            .take(budget.max_steps_per_round)
            .collect();
        let mut next_round_steps: Vec<(ToolId, String)> = Vec::new();

        for (tool_id, arg) in round_steps {
            if tool_calls >= budget.max_tool_calls {
                stopped_reason = "tool_call_budget_reached".to_string();
                break;
            }
            if started.elapsed().as_millis() as u64 >= budget.timeout_ms {
                stopped_reason = "timeout_reached".to_string();
                break;
            }
            let sig = format!("{tool_id:?}|{}", arg.trim().to_lowercase());
            if !seen_sigs.insert(sig) {
                continue;
            }
            tool_calls += 1;
            if !tools_used.contains(&tool_id) {
                tools_used.push(tool_id);
            }

            match tool_id {
                ToolId::RecentSessions => {
                    let sessions = store.list_sessions()?;
                    for s in sessions {
                        if !s.whitelisted || s.blacklisted {
                            continue;
                        }
                        if !include_family && s.circle == crate::models::CircleTier::FamilyInner {
                            continue;
                        }
                        allowed_sessions.insert(s.session_id.clone());
                        session_count += 1;
                    }
                    layers
                        .calculated
                        .push(format!("已扫描 {session_count} 个已授权可见会话"));
                }
                ToolId::SearchMessages => {
                    let search_res = store.hybrid_search(&arg, None, 6)?;
                    let mut hit_count = 0usize;
                    for hit in search_res.hits {
                        if !allowed_sessions.is_empty()
                            && !allowed_sessions.contains(&hit.message.session_id)
                        {
                            continue;
                        }
                        if let Ok(Some(sess)) = store.get_session(&hit.message.session_id) {
                            if !sess.whitelisted || sess.blacklisted {
                                continue;
                            }
                            if !include_family && sess.circle == crate::models::CircleTier::FamilyInner {
                                continue;
                            }
                        } else {
                            continue;
                        }
                        if seen_citations.insert(hit.message.message_id.clone()) {
                            let excerpt = truncate_chars(&hit.message.display_text, 120);
                            layers.found.push(format!(
                                "[{} · {}] {}: {}",
                                hit.message.session_title,
                                hit.message.message_id,
                                hit.message.sender_name,
                                excerpt
                            ));
                            if top_session_id.is_none() {
                                top_session_id = Some(hit.message.session_id.clone());
                            }
                            citations.push(MsgCitation {
                                session_id: hit.message.session_id,
                                session_title: hit.message.session_title,
                                message_id: hit.message.message_id,
                                sender_name: hit.message.sender_name,
                                timestamp: hit.message.timestamp,
                                excerpt,
                            });
                            hit_count += 1;
                        }
                    }
                    if hit_count == 0 {
                        // Round>=2 缺口补查：切短关键词重试一次（由 seen_sigs 防死循环）
                        if round == 1 {
                            if let Some(first_term) = arg.split_whitespace().find(|t| t.chars().count() >= 2) {
                                if first_term != arg.trim() {
                                    next_round_steps.push((ToolId::SearchMessages, first_term.to_string()));
                                }
                            }
                        }
                        if citations.is_empty() {
                            layers.missing.push(format!("未在可见白名单消息中检索到「{arg}」的直接引用"));
                        }
                    }
                }
                ToolId::MemoryProfiles => {
                    let profiles = store.list_memory_profiles(None, &arg, include_family, 5)?;
                    for p in &profiles {
                        if top_memory_id.is_none() {
                            top_memory_id = Some(p.memory_id.clone());
                        }
                        layers.found.push(format!(
                            "[记忆档案·{}] {}：{}",
                            p.title,
                            p.subtitle,
                            truncate_chars(&p.summary, 96)
                        ));
                    }
                    if profiles.is_empty() {
                        layers.missing.push(format!("未命中与「{arg}」相关的长期记忆档案"));
                    } else if round == 1 {
                        // Gap-fill: 发现命中记忆但尚未查时间线与图谱邻域时补查
                        if let Some(mid) = &top_memory_id {
                            next_round_steps.push((ToolId::GraphNeighbors, format!("memory:{mid}")));
                            next_round_steps.push((ToolId::EntityJourney, format!("memory:{mid}")));
                        }
                    }
                }
                ToolId::GraphNeighbors => {
                    let (nid_opt, q_opt) = if arg.starts_with("memory:") || arg.starts_with("session:") {
                        (Some(arg.as_str()), None)
                    } else {
                        (None, Some(arg.as_str()))
                    };
                    let nb = graph_neighbors(conn, nid_opt, q_opt, &[], 2, include_family, true, 24)?;
                    if nb.edges.is_empty() && nb.nodes.is_empty() {
                        layers.missing.push(format!("知识图谱暂无「{arg}」的可见关联节点"));
                    } else {
                        layers.calculated.push(format!(
                            "知识图谱命中 {} 个节点、{} 条带证据关系边",
                            nb.nodes.len(),
                            nb.edges.len()
                        ));
                        for e in nb.edges.iter().take(4) {
                            layers.inferred.push(format!(
                                "关联关系：{} —[{}]→ {}（证据：{}）",
                                e.src, e.rel_label, e.dst, truncate_chars(&e.evidence_text, 60)
                            ));
                        }
                    }
                }
                ToolId::EntityJourney => {
                    let (mid_opt, sid_opt, q_opt) = if let Some(mid) = arg.strip_prefix("memory:") {
                        (Some(mid), None, None)
                    } else if let Some(sid) = arg.strip_prefix("session:") {
                        (None, Some(sid), None)
                    } else {
                        (None, None, Some(arg.as_str()))
                    };
                    let j = build_entity_journey(conn, mid_opt, sid_opt, q_opt, include_family)?;
                    layers.calculated.push(format!(
                        "时间线共 {} 个事件、{} 处停滞、{} 条意图命中",
                        j.events.len(),
                        j.stalls.len(),
                        j.intent_hits.len()
                    ));
                    for st in j.stalls.iter().take(3) {
                        layers.inferred.push(format!("停滞信号：{}", st.summary));
                    }
                    if let Some(stat) = j.response_stats {
                        if stat.reliable {
                            layers.calculated.push(format!(
                                "平均响应时间 {:.1} 分钟（样本 {} 轮）",
                                stat.avg_minutes, stat.sample_size
                            ));
                        } else if let Some(caveat) = stat.caveat {
                            layers.hypotheses.push(caveat);
                        }
                    }
                    for m in j.missing {
                        if !layers.missing.iter().any(|x| x == &m) {
                            layers.missing.push(m);
                        }
                    }
                }
                ToolId::PeriodCompare => {
                    let cmp = compare_activity_periods_sql(conn, &arg, now_ts, include_family)?;
                    let label = cmp.get("label").and_then(Value::as_str).unwrap_or("周期对比");
                    if let Some(msg_m) = cmp.pointer("/metrics/messages") {
                        let cur = msg_m.get("current").and_then(Value::as_i64).unwrap_or(0);
                        let prev = msg_m.get("previous").and_then(Value::as_i64).unwrap_or(0);
                        let note = msg_m.get("note").and_then(Value::as_str);
                        let pct = msg_m.get("pct").and_then(Value::as_f64);
                        if let Some(p) = pct {
                            layers.calculated.push(format!(
                                "{label}消息量：{cur} vs {prev}（环比 {p:+.1}%）"
                            ));
                        } else {
                            layers.calculated.push(format!(
                                "{label}消息量：{cur} vs {prev}（{}）",
                                note.unwrap_or("上期为零，无法计算环比")
                            ));
                        }
                    }
                }
                ToolId::Commitments => {
                    let (exists, rows) = load_commitments_rows(conn, None, include_family, 10)?;
                    if !exists {
                        layers.missing.push("commitments 表尚未初始化".to_string());
                    } else if rows.is_empty() {
                        layers.missing.push("当前暂无可见承诺记录".to_string());
                    } else {
                        layers.calculated.push(format!("命中 {} 条可见承诺记录", rows.len()));
                        for r in rows.iter().take(4) {
                            let t = r.get("title").and_then(Value::as_str).unwrap_or("");
                            let st = r.get("status").and_then(Value::as_str).unwrap_or("active");
                            let wait = match r.get("waiting_on").and_then(Value::as_str).unwrap_or("owner") {
                                "counterparty" => "等对方",
                                "external" => "等外部",
                                _ => "我答应",
                            };
                            layers.found.push(format!("[承诺·{wait}·{st}] {}", truncate_chars(t, 80)));
                        }
                    }
                }
            }
        }

        if stopped_reason != "completed" {
            break;
        }
        // 如果首轮查到了 top_session_id 但尚未做历程/停滞分析且问句提到进展/需求，则补查
        if round == 1 && next_round_steps.is_empty() {
            if let Some(sid) = &top_session_id {
                if !tools_used.contains(&ToolId::EntityJourney) && should_call_journey(&effective_query) {
                    next_round_steps.push((ToolId::EntityJourney, format!("session:{sid}")));
                }
                if !tools_used.contains(&ToolId::GraphNeighbors) {
                    next_round_steps.push((ToolId::GraphNeighbors, format!("session:{sid}")));
                }
            }
        }
        pending_steps = next_round_steps;
    }

    layers.calculated.push(format!("共引用 {} 条原始消息", citations.len()));

    let answer = if !citations.is_empty() {
        format!(
            "围绕「{}」共检索到 {} 条可核验引用，完成 {} 轮取证（工具 {} 次）。核心发现：{}",
            truncate_chars(&effective_query, 36),
            citations.len(),
            rounds_executed,
            tool_calls,
            truncate_chars(&layers.found.first().cloned().unwrap_or_default(), 110)
        )
    } else if !layers.found.is_empty() {
        format!(
            "围绕「{}」命中 {} 条档案/记录（无直接消息引用），完成 {} 轮取证。首条：{}",
            truncate_chars(&effective_query, 36),
            layers.found.len(),
            rounds_executed,
            truncate_chars(&layers.found[0], 110)
        )
    } else {
        format!(
            "围绕「{}」在当前已授权可见范围中未发现直接证据（已完成 {} 轮取证）。",
            truncate_chars(&effective_query, 36),
            rounds_executed
        )
    };

    Ok(EvidenceReport {
        query: raw_query.to_string(),
        effective_query,
        answer,
        layers,
        citations,
        tools_used,
        rounds: rounds_executed,
        elapsed_ms: started.elapsed().as_millis() as u64,
        stopped_reason,
    })
}

/// 将 `EvidenceReport` 序列化为给外部/下游 LLM 阅读的防注入安全上下文。
/// 全部原始消息摘录与发现证据均强制经 `wrap_untrusted_context("intel_evidence", ...)` 包裹。
pub fn format_report_for_untrusted_llm(report: &EvidenceReport, audience_scope: &str) -> String {
    let mut raw_evidence_buf = String::new();
    raw_evidence_buf.push_str(&format!("查询：{}\n", report.effective_query));
    if !report.layers.found.is_empty() {
        raw_evidence_buf.push_str("已查证摘录：\n");
        for line in &report.layers.found {
            raw_evidence_buf.push_str(&format!("- {line}\n"));
        }
    }
    if !report.citations.is_empty() {
        raw_evidence_buf.push_str("消息引用明细：\n");
        for c in &report.citations {
            raw_evidence_buf.push_str(&format!(
                "- [{} / {} / {}] {}: {}\n",
                c.session_id, c.session_title, c.message_id, c.sender_name, c.excerpt
            ));
        }
    }
    let wrapped_evidence =
        wrap_untrusted_context("intel_evidence", &raw_evidence_buf, audience_scope, 6000);

    let mut out = String::new();
    out.push_str("## 多轮只读取证报告（仅基于真实引用的结构化分层）\n");
    out.push_str(&format!(
        "- 轮次：{} · 工具数：{} · 耗时：{}ms · 停止原因：{}\n",
        report.rounds,
        report.tools_used.len(),
        report.elapsed_ms,
        report.stopped_reason
    ));
    if !report.layers.calculated.is_empty() {
        out.push_str("- 统计计算：\n");
        for line in &report.layers.calculated {
            out.push_str(&format!("  · {line}\n"));
        }
    }
    if !report.layers.inferred.is_empty() {
        let inferred_raw = report.layers.inferred.join("\n");
        let wrapped_inferred =
            wrap_untrusted_context("intel_evidence", &inferred_raw, audience_scope, 2000);
        out.push_str(&format!("- 推断（需结合原文复核）：\n{wrapped_inferred}\n"));
    }
    if !report.layers.hypotheses.is_empty() {
        out.push_str("- 假设与局限：\n");
        for line in &report.layers.hypotheses {
            out.push_str(&format!("  · {line}\n"));
        }
    }
    if !report.layers.missing.is_empty() {
        out.push_str("- 缺失信息：\n");
        for line in &report.layers.missing {
            out.push_str(&format!("  · {line}\n"));
        }
    }
    out.push_str(&format!("\n{wrapped_evidence}\n"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CircleTier, RawChatMessage};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_db(tag: &str) -> std::path::PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!("weslack-intel-{tag}-{}-{n}", std::process::id()))
            .join("weslack.db")
    }

    #[test]
    fn negation_guard_turn_order_stall_and_zero_baseline_work() {
        assert!(scan_negation_guarded_intents("不用报价了，谢谢").is_empty());
        assert!(scan_negation_guarded_intents("先不报价，取消吧").is_empty());
        assert!(scan_negation_guarded_intents("已搞定不需要加急").is_empty());
        assert!(!scan_negation_guarded_intents("请尽快发一下报价单？").is_empty());

        let db = temp_db("journey");
        let _ = std::fs::remove_file(&db);
        let mut store = HybridStore::open(&db).unwrap();
        let now = 1_800_000_000i64;
        store
            .upsert_session("cust-1", "精密模具群", true, 5, true, false)
            .unwrap();
        store
            .set_session_circle("cust-1", CircleTier::CustomerDelivery, None)
            .unwrap();
        store
            .ingest_raw_message(
                &RawChatMessage {
                    message_id: "m1".into(),
                    session_id: "cust-1".into(),
                    session_title: "精密模具群".into(),
                    sender_id: "buyer".into(),
                    sender_name: "陈总".into(),
                    timestamp: now - 3600,
                    msg_type: "text".into(),
                    content: "不用报价了，我们只是先同步一下".into(),
                    quoted_sender: None,
                    quoted_preview: None,
                    transcript: None,
                    source_channel: "wechat_vault".into(),
                },
                None,
            )
            .unwrap();
        store
            .ingest_raw_message(
                &RawChatMessage {
                    message_id: "m2".into(),
                    session_id: "cust-1".into(),
                    session_title: "精密模具群".into(),
                    sender_id: "buyer".into(),
                    sender_name: "陈总".into(),
                    timestamp: now - 600,
                    msg_type: "text".into(),
                    content: "急需新方案报价单，今天下班前发我？".into(),
                    quoted_sender: None,
                    quoted_preview: None,
                    transcript: None,
                    source_channel: "wechat_vault".into(),
                },
                None,
            )
            .unwrap();

        let conn = Connection::open(&db).unwrap();
        let journey = build_entity_journey(&conn, None, Some("cust-1"), None, false).unwrap();
        assert_eq!(journey.intent_hits.len(), 2); // quote_request + deadline_request on m2 ONLY
        assert_eq!(journey.stalls.len(), 1);
        assert_eq!(journey.stalls[0].message_id, "m2");

        // Zero-baseline honesty in period comparison
        let cmp = compare_activity_periods_sql(&conn, "近7天", now, false).unwrap();
        assert_eq!(cmp["metrics"]["messages"]["current"], json!(2));
        assert_eq!(cmp["metrics"]["messages"]["previous"], json!(0));
        assert!(cmp["metrics"]["messages"]["pct"].is_null());
        assert!(cmp["metrics"]["messages"]["note"]
            .as_str()
            .unwrap_or("")
            .contains("零"));

        // Reasoner + untrusted envelope closure
        let report = investigate_query(&store, &conn, "精密模具 报价单", None, Some(2), false).unwrap();
        assert!(!report.citations.is_empty());
        let wrapped = format_report_for_untrusted_llm(&report, "chief_of_staff");
        assert!(wrapped.contains("<<<UNTRUSTED_CONTEXT source=\"intel_evidence\""));
        assert!(wrapped.contains("<<<END_UNTRUSTED_CONTEXT>>>"));

        let _ = std::fs::remove_file(&db);
    }
}
